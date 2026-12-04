//! Chat votes. Port of process_vote, _vote_run, _vote_say and the vote expiry part of
//! the UI timer (current_vote_info).

use crate::app::{Action, App};
use crate::logging::{log_vote_action, plog, plog_verbose};
use crate::state::{now_f, LIVE};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Seconds a vote stays open (yt2vm.py global `vote_timeout`, config "vote_time", 15-900).
static VOTE_TIMEOUT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(60);

pub fn vote_timeout() -> i64 {
    VOTE_TIMEOUT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Startup: clamp to 15-900 (bad values fall back to 60). The settings page sets it unclamped, like Python.
pub fn set_vote_timeout(v: i64) {
    VOTE_TIMEOUT.store(v, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Clone, Debug, Default)]
pub struct Vote {
    pub voters: HashSet<String>,
    pub target: i64,
    pub start_time: f64,
    pub expires: f64,
    /// OS votes (!osvote) share the table but don't count toward the 3-vote limit.
    pub os: bool,
    /// The VM an OS vote is for (Python entry["os"]).
    pub os_name: String,
    /// Extra keys OS votes keep (options, tallies). Unused until os_vote is ported.
    pub extra: serde_json::Map<String, Value>,
}

impl Vote {
    fn new(user: &str, target: i64, now: f64) -> Self {
        Vote { voters: HashSet::from([user.to_string()]), target, start_time: now, expires: now + vote_timeout() as f64, ..Default::default() }
    }
    fn end(&self) -> f64 {
        if self.expires > 0.0 { self.expires } else { self.start_time + vote_timeout() as f64 }
    }
}

/// Insertion-ordered vote table (Python dict order matters for the overlay text).
#[derive(Default)]
pub struct Votes {
    pub list: Vec<(String, Vote)>,
    said: HashMap<String, f64>,
    full_note: f64,
}

impl Votes {
    pub fn get_mut(&mut self, k: &str) -> Option<&mut Vote> {
        self.list.iter_mut().find(|(n, _)| n == k).map(|(_, v)| v)
    }
    pub fn pop(&mut self, k: &str) -> Option<Vote> {
        let i = self.list.iter().position(|(n, _)| n == k)?;
        Some(self.list.remove(i).1)
    }
    pub fn insert(&mut self, k: &str, v: Vote) {
        match self.get_mut(k) {
            Some(slot) => *slot = v,
            None => self.list.push((k.to_string(), v)),
        }
    }
    pub fn clear(&mut self) {
        self.list.clear();
    }
    pub fn len(&self) -> usize {
        self.list.len()
    }
}

pub type VoteTable = Mutex<Votes>;

fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

impl App {
    /// Say a vote message in the console log and on Discord. With `key`, at most once per `every` seconds.
    pub fn vote_say(&self, msg: &str, key: Option<&str>, every: f64) {
        if let Some(k) = key {
            let now = now_f();
            let mut v = self.votes.lock();
            if now - v.said.get(k).copied().unwrap_or(0.0) < every {
                return;
            }
            if v.said.len() > 2000 {
                v.said.clear();
            }
            v.said.insert(k.to_string(), now);
        }
        self.log("[system]", &format!("[vote] {msg}"), "sysmsg");
        self.discord_announce(&cap_first(msg));
    }

    pub fn process_vote(&self, user: &str, vote_type: &str, target: i64, force: bool) {
        if force {
            let was = self.votes.lock().pop(vote_type);
            plog("VOTE", format!("{user} skipped the {vote_type} vote (staff)"));
            log_vote_action("vote_forced", user, vote_type, target, was.map(|w| w.voters.len() as i64).unwrap_or(0));
            self.vote_say(&format!("{user} skipped the vote: {} runs now.", vote_type.to_lowercase()), None, 0.0);
            self.vote_run(vote_type);
            return;
        }
        if self.st.lock().vm_maintenance {
            plog("VOTE", format!("{user} voted {vote_type} but votes are paused (vm maintenance)"));
            self.vote_say("the VM is busy right now, votes are paused for a moment.", Some("paused"), 10.0);
            return;
        }
        let mut msgs = Vec::new();
        let mut passed = false;
        let now = now_f();
        let low = vote_type.to_lowercase();
        {
            let mut votes = self.votes.lock();
            if let Some(vote) = votes.get_mut(vote_type) {
                if target < vote.target {
                    vote.target = target;
                }
                if vote.voters.insert(user.to_string()) {
                    let cur = vote.voters.len() as i64;
                    let tgt = vote.target;
                    log_vote_action("vote_progress", user, vote_type, tgt, cur);
                    plog("VOTE", format!("{user} -> {vote_type} {cur}/{tgt}"));
                    if cur >= tgt {
                        msgs.push(format!("{low} passed ({cur}/{tgt}), running it now."));
                        log_vote_action("vote_passed", user, vote_type, tgt, cur);
                        passed = true;
                        votes.pop(vote_type);
                    } else {
                        msgs.push(format!("{low}: {cur}/{tgt} votes."));
                    }
                } else {
                    plog_verbose("VOTE", format!("{user} already voted {vote_type}"));
                }
            } else if votes.list.iter().filter(|(_, v)| !v.os).count() < 3 {
                votes.insert(vote_type, Vote::new(user, target, now));
                log_vote_action("vote_started", user, vote_type, target, 1);
                plog("VOTE", format!("{user} started {vote_type} vote (needs {target})"));
                if target <= 1 {
                    passed = true;
                    votes.pop(vote_type);
                    msgs.push(format!("{low} passed, running it now."));
                } else {
                    msgs.push(format!("{user} started a {low} vote: 1/{target}. Type {low} to join ({}s).", vote_timeout()));
                }
            } else {
                plog("VOTE", format!("{user} tried to start {vote_type} but 3 votes are already running"));
                if now - votes.full_note > 10.0 {
                    votes.full_note = now;
                    msgs.push("3 votes are already running, wait for one to finish.".into());
                }
            }
        }
        for m in &msgs {
            self.vote_say(m, None, 0.0);
        }
        if passed {
            self.vote_run(vote_type);
        }
    }

    pub fn vote_run(&self, passed: &str) {
        let p = self.prefix();
        let clean = passed.strip_prefix(p.as_str()).unwrap_or(passed);
        plog("VOTE", format!("vote PASSED: {clean} - executing"));
        match clean {
            "skipsong" | "stopsong" => {
                crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP");
                self.clear_current_song();
            }
            "pausesong" => crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE"),
            "resumesong" => crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY"),
            "votereplay" => {
                crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART");
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY");
                });
            }
            "voteshuffle" | "voterandom" => {
                self.shuffle_music_queue();
                self.log("[system]", "[vote] music queue shuffled.", "sysmsg");
            }
            "votedrop" => {
                crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP");
                self.clear_current_song();
                self.log("[system]", "[vote] current song dropped.", "sysmsg");
            }
            "forcefixvm" => {
                self.clear_commands();
                self.trigger_command(Action::new("forcefixvm", "", "vote_passed"));
            }
            _ => self.trigger_command(Action::new(clean, "", "vote_passed")),
        }
    }

    pub fn clear_votes(&self) {
        self.votes.lock().clear();
    }

    /// The vote part of the UI timer: drop expired votes and refresh the overlay vote text.
    /// Skips this round if the table is busy (Python: vote_lock.acquire(blocking=False)).
    pub fn votes_tick(&self) {
        let mut expired = Vec::new();
        if let Some(mut votes) = self.votes.try_lock() {
            let now = now_f();
            votes.list.retain(|(k, v)| {
                if now > v.end() {
                    expired.push((k.clone(), v.voters.len(), v.target));
                    plog("VOTE", format!("vote {k} expired"));
                    false
                } else {
                    true
                }
            });
            let mut live = LIVE.lock();
            if votes.list.is_empty() {
                live.vote_active = false;
                live.vote_text = "no active votes".into();
                live.vote_items.clear();
            } else {
                let mut parts = Vec::new();
                let mut items = Vec::new();
                for (k, v) in &votes.list {
                    let left = (v.end() - now).max(0.0) as i64;
                    parts.push(format!("{}: {}/{} ({left}s)", k.to_lowercase(), v.voters.len(), v.target));
                    items.push(json!({"type": k.to_lowercase(), "have": v.voters.len(), "need": v.target, "left": left}));
                }
                live.vote_active = true;
                live.vote_text = format!("[vote] {}", parts.join(" | "));
                live.vote_items = items;
            }
        }
        for (k, n, need) in expired {
            self.vote_say(&format!("vote {} ran out of time ({n}/{need}).", k.to_lowercase()), None, 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{default_config, Config};

    fn app() -> App {
        App::new(Config(default_config("TestVM", "")))
    }

    #[test]
    fn vote_flow() {
        let a = app();
        a.process_vote("alice", "!revert", 3, false);
        assert_eq!(a.votes.lock().len(), 1);
        a.process_vote("alice", "!revert", 3, false); // same voter twice
        a.process_vote("bob", "!revert", 3, false);
        assert_eq!(a.votes.lock().get_mut("!revert").unwrap().voters.len(), 2);
        assert_eq!(a.cmd_queue.qsize(), 0);
        a.process_vote("carol", "!revert", 3, false);
        assert_eq!(a.votes.lock().len(), 0);
        let act = a.cmd_queue.get_nowait().unwrap();
        assert_eq!((act.cmd.as_str(), act.user.as_str()), ("revert", "vote_passed"));
    }

    #[test]
    fn three_vote_limit_and_target_one() {
        let a = app();
        for t in ["!a", "!b", "!c", "!d"] {
            a.process_vote("u", t, 5, false);
        }
        assert_eq!(a.votes.lock().len(), 3);
        a.process_vote("u", "!e", 1, false); // full: not started
        assert_eq!(a.cmd_queue.qsize(), 0);
        a.clear_votes();
        a.process_vote("u", "!e", 1, false);
        assert_eq!(a.cmd_queue.get_nowait().unwrap().cmd, "e");
    }

    #[test]
    fn expiry() {
        let a = app();
        a.process_vote("u", "!revert", 5, false);
        a.votes.lock().get_mut("!revert").unwrap().expires = now_f() - 1.0;
        a.votes_tick();
        assert_eq!(a.votes.lock().len(), 0);
        assert_eq!(LIVE.lock().vote_text, "no active votes");
    }
}
