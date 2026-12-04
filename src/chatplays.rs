//! ChatPlaysApp logic that isn't tied to one widget: OS votes and VM switching, help text,
//! automations, chat replay, the watchdog threads, start_app_threads, the terminal listener
//! and shutdown.

use crate::app::{Action, App, UiEvent};
use crate::logging::{console_log, dbg, dump_all_stacks, log_crash, log_event, log_vote_action, plog, plog_verbose, spawn, trace, write_log};
use crate::state::now_f;
use crate::votes::Vote;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

pub const HELP_VIEWER: &[(&str, &str)] = &[
    ("!type <text>", "type text into the VM"),
    ("!send <text>", "type text, then press Enter"),
    ("!key <key>", "press one key (enter, tab, f5, esc ...)"),
    ("!combo <a+b>", "press keys together (win+r, ctrl+c)"),
    ("!keydown <key> / !keyup <key>", "hold a key down / release it"),
    ("!click / !rclick / !mclick", "left / right / middle mouse click"),
    ("!move <x> <y> / !abs <x> <y>", "move the mouse by, or to, x y"),
    ("!scroll <n> / !drag <x> <y>", "scroll the wheel / drag the mouse"),
    ("!wait <time>", "pause in a chain - !wait 2, !wait 2s, !wait 500ms"),
    ("!run <cmd> / !cmd <cmd>", "run a program / run a line in CMD"),
    ("!screenshot / !screen / !s", "post a screenshot of the VM to Discord"),
    ("!roll / !coinflip", "roll a dice / flip a coin"),
    ("!revert", "vote to revert the VM (mods revert instantly)"),
    ("!music <url>", "queue a song"),
    ("!skipsong / !pausesong / !resumesong", "vote song controls"),
    ("!ai <message>", "talk to the AI player while it plays"),
    ("!teach <text>", "teach the AI something, e.g. !teach !combo win+r opens the Run box"),
    ("chaining", "join commands with | : !combo win+r | !wait 1 | !send notepad"),
    ("!help", "show this list"),
];
pub const HELP_MOD: &[(&str, &str)] = &[
    ("!ban @user / !unban @user", "ban or unban a user from using commands"),
    ("!timeout @user <min>", "mute a user for some minutes"),
    ("!lock / !unlock", "lock commands to mods only / re-open to everyone"),
    ("!purge", "clear the command queue"),
    ("!slowmode <sec>", "set the viewer cooldown"),
    ("!sendfile + file", "Discord, admins and owner only: put the attached file on the VM desktop"),
    ("!whois @user / !strikes @user", "show / clear a user's status"),
    ("!clearvotes", "clear the active votes"),
    ("!revertnow / !restartnow / !snapshotnow", "run VM maintenance right now"),
    ("!vmstatus / !stats / !queue", "status info"),
    ("!flash <text> / !announce <text>", "show a message on stream"),
    ("!protect", "toggle blocking dangerous VM commands"),
    ("!aitask <task>", "give the AI player a new task"),
    ("!aistart / !aistop", "start or stop the AI player"),
];
pub const HELP_OWNER: &[(&str, &str)] = &[
    ("!tob64 / !eb64", "turn the encoding filter off / on"),
    ("!unblock @user", "remove a user from the encoding filter block list"),
    ("!pausechat / !enablechat", "owner-only chat pause"),
];

/// Background-thread bookkeeping that Python kept as loose attributes (_flask_started, listener_thread ...).
#[derive(Default)]
pub struct Threads {
    pub started: Mutex<HashSet<&'static str>>,
    pub handles: Mutex<HashMap<&'static str, JoinHandle<()>>>,
    pub bg_busy: Mutex<HashSet<String>>,
    pub replaying: AtomicBool,
    /// The replay page's speed and max-gap boxes (Python replay_speed / replay_maxgap).
    pub replay_opts: Mutex<Option<(String, String)>>,
    pub closing: AtomicBool,
    pub help_last: Mutex<HashMap<&'static str, f64>>,
    pub manual_tx: Mutex<Option<crossbeam_channel::Sender<String>>>,
    pub dll: Mutex<DllWatch>,
    pub health: Mutex<Health>,
}

#[derive(Default)]
pub struct DllWatch {
    pub t: f64,
    pub known: Option<HashSet<String>>,
    pub new: Vec<String>,
}

#[derive(Default)]
pub struct Health {
    pub checked_t: f64,
    pub relaunching: bool,
    pub gave_up: bool,
}

fn alive(h: Option<&JoinHandle<()>>) -> bool {
    h.map(|h| !h.is_finished()).unwrap_or(false)
}

impl App {
    // ------------------------------------------------------------------ help
    pub fn help_oneliner(&self) -> String {
        static BANG: Lazy<Regex> = Lazy::new(|| Regex::new(r"!\w+").unwrap());
        let mut names: Vec<&str> = Vec::new();
        for (c, _) in HELP_VIEWER {
            for m in BANG.find_iter(c) {
                if m.as_str() != "!help" && !names.contains(&m.as_str()) {
                    names.push(m.as_str());
                }
            }
        }
        format!("Commands: {}  |  chain with |  e.g. !combo win+r | !wait 1 | !send notepad", names.join(" "))
    }

    pub fn send_help(&self, _user: &str, _is_mod: bool, is_admin: bool, is_owner: bool, src: &str) {
        let now = now_f();
        let key = if src == "discord" { "discord" } else { "local" };
        {
            let mut last = self.threads.help_last.lock();
            if !is_owner && now - last.get(key).copied().unwrap_or(0.0) < 20.0 {
                return;
            }
            last.insert(key, now);
        }
        let mut sections = vec![("Commands", HELP_VIEWER)];
        if is_admin {
            sections.push(("Mod commands", HELP_MOD));
        }
        if is_owner {
            sections.push(("Owner commands", HELP_OWNER));
        }
        if src == "discord" && self.discord.running() {
            for (title, items) in &sections {
                self.discord.announce(&format!("**{title}**"));
                for (c, d) in items.iter() {
                    self.discord.announce(&format!("`{c}` - {d}"));
                }
            }
        } else {
            self.log("[announcement]", &self.help_oneliner(), "sysmsg");
            for (title, items) in &sections {
                console_log("HELP", &format!("-- {title} --"));
                for (c, d) in items.iter() {
                    console_log("HELP", &format!("{c}  -  {d}"));
                }
            }
        }
    }

    pub fn trace_report(&self, n: usize) -> String {
        let mut items = crate::logging::trace_counts();
        items.sort_by(|a, b| b.1.cmp(&a.1));
        let mut lines = vec!["--- most frequent swallowed exceptions (where:type -> count) ---".to_string()];
        if items.is_empty() {
            lines.push("  (none yet - nothing has silently failed)".into());
        }
        for (k, v) in items.iter().take(n) {
            lines.push(format!("  {v:>6}x  {k}"));
        }
        lines.join("\n")
    }

    // ------------------------------------------------------------------ OS votes / VM switching
    pub fn set_osvoting(&self, on: bool) {
        self.st.lock().osvoting_enabled = on;
        self.cfg.write().set("osvoting_enabled", json!(on));
        self.save_settings();
        self.log("[system]", &format!("os voting {}.", if on { "enabled" } else { "disabled" }), "sysmsg");
        let cv = self.st.lock().changevm_enabled;
        if on && !cv {
            self.toast("OS voting is on, but !changevm is turned off on the ChangeVM page", "warn");
        } else if on && self.votable_vms().is_empty() {
            self.toast("OS voting is on - now pick the votable VMs below", "info");
        }
    }

    /// Runs the switch on a "vm-switch" thread. False when a switch is already running.
    pub fn switch_to_vm(&self, name: &str, snapshot: &str, user: &str) -> bool {
        {
            let mut st = self.st.lock();
            if st.switching_vm {
                drop(st);
                self.log("[system]", "[warn] already switching VMs, wait for it to finish.", "sysmsg");
                return false;
            }
            st.switching_vm = true;
        }
        self.votes.lock().list.retain(|(_, v)| !v.os);
        let Some(me) = self.shared() else {
            self.st.lock().switching_vm = false;
            return false;
        };
        let arg = format!("{name}\0{snapshot}");
        let u = user.to_string();
        let r = std::thread::Builder::new().name("vm-switch".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.do_vm_maintenance("changevm", &arg, &u)));
            if r.is_err() {
                console_log("ERROR", "switch_to_vm failed: panic");
            }
            me.st.lock().switching_vm = false;
            me.ui(UiEvent::Call("_update_vm_label".into()));
            me.ui(UiEvent::Call("_refresh_osvote".into()));
        });
        if r.is_err() {
            self.st.lock().switching_vm = false;
            return false;
        }
        if !name.is_empty() {
            let snap = if snapshot.is_empty() { String::new() } else { format!(" -> {snapshot}") };
            self.log("[system]", &format!("switching to {name}{snap}..."), "sysmsg");
        }
        true
    }

    pub fn os_vote(&self, user: &str, arg: &str, direct: bool) {
        let (on, cv, maint, switching, last_switch) = {
            let st = self.st.lock();
            (st.osvoting_enabled, st.changevm_enabled, st.vm_maintenance, st.switching_vm, st.os_last_switch)
        };
        if !(on && cv) {
            self.vote_say("OS voting is off right now.", Some("os-off"), 20.0);
            return;
        }
        if maint || switching {
            self.vote_say("the VM is busy right now, try the OS vote again in a moment.", Some("paused"), 10.0);
            return;
        }
        let cool = self.cfg_int("osvote_cooldown", 300, 0, 7200);
        let left = (last_switch + cool as f64 - now_f()) as i64;
        if left > 0 {
            self.vote_say(&format!("next OS vote opens in {}m {:02}s.", left / 60, left % 60), Some("os-cool"), 15.0);
            return;
        }
        let opts = self.votable_vms();
        let cur = crate::vbox::vm_name();
        let others: Vec<_> = opts.iter().filter(|o| o.0 != cur).cloned().collect();
        if others.is_empty() {
            self.vote_say("there's no other OS to vote for right now.", Some("os-none"), 20.0);
            return;
        }
        if self.osvote_style() == "direct" && !direct {
            self.vote_say(&format!("vote by typing the OS: {}", self.osvote_options_text(&opts)), Some("os-help"), 10.0);
            return;
        }
        let pick = if arg.trim().is_empty() {
            if others.len() == 1 {
                others[0].clone()
            } else {
                self.vote_say(&format!("pick an OS: {}", self.osvote_options_text(&opts)), Some("os-help"), 10.0);
                return;
            }
        } else {
            let Some(p) = App::resolve_vm(arg, &opts) else {
                let a: String = arg.trim().chars().take(24).collect();
                self.vote_say(&format!("no OS called '{a}'. Options: {}", self.osvote_options_text(&opts)), Some("os-bad"), 8.0);
                return;
            };
            if p.0 == cur {
                self.vote_say(&format!("we're already on {}. Options: {}", p.0, self.osvote_options_text(&opts)), Some("os-cur"), 8.0);
                return;
            }
            p
        };
        let (name, alias) = pick;
        let key = self.os_word(&alias);
        let need = self.cfg_int("osvote_needed", 3, 1, 200);
        let dur = self.cfg_int("osvote_time", 90, 15, 1800);
        let now = now_f();
        let (msg, passed);
        {
            let mut votes = self.votes.lock();
            let mut moved = None;
            for (k, v) in votes.list.iter_mut() {
                if v.os && *k != key && v.voters.remove(user) {
                    moved = Some(v.os_name.clone());
                }
            }
            votes.list.retain(|(k, v)| !(v.os && *k != key && v.voters.is_empty()));
            let started = votes.get_mut(&key).is_none();
            if started {
                votes.list.push((key.clone(), Vote { target: need, start_time: now, expires: now + dur as f64, os: true, os_name: name.clone(), ..Default::default() }));
            }
            let entry = votes.get_mut(&key).unwrap();
            if !entry.voters.insert(user.to_string()) {
                plog_verbose("VOTE", format!("{user} already voted for {name}"));
                return;
            }
            let n = entry.voters.len() as i64;
            let target = entry.target;
            log_vote_action("vote_os", user, &key, target, n);
            plog("VOTE", format!("{user} -> OS {name} {n}/{target}"));
            if n >= target {
                passed = true;
                votes.list.retain(|(_, v)| !v.os);
                msg = format!("{name} won the OS vote ({n}/{target}), switching now.");
            } else {
                passed = false;
                msg = if started {
                    format!("{user} started an OS vote for {name}: {n}/{target}. Type {key} to join ({dur}s).")
                } else {
                    format!("{key}: {n}/{target} votes{}.", moved.map(|m| format!(" ({user} switched from {m})")).unwrap_or_default())
                };
            }
        }
        self.vote_say(&msg, None, 0.0);
        if passed {
            self.st.lock().os_last_switch = now_f();
            let snap = self.st.lock().changevm_snapshots.get(&name).and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            self.switch_to_vm(&name, &snap, "vote_passed");
        }
    }

    pub fn mod_changevm(&self, user: &str, arg: &str, is_owner: bool) {
        if !self.st.lock().changevm_enabled && !is_owner {
            self.log("[system]", "[warn] changevm is disabled.", "sysmsg");
            return;
        }
        let target = arg.trim();
        if target.is_empty() {
            self.switch_to_vm("", "", user);
            return;
        }
        let mut hit = App::resolve_vm(target, &self.votable_vms());
        if hit.is_none() && is_owner {
            let all: Vec<(String, String)> = self.vm_list(true).into_iter().map(|n| (n.clone(), App::vm_slug(&n))).collect();
            hit = App::resolve_vm(target, &all);
        }
        let Some((name, _)) = hit else {
            let v: Vec<String> = self.votable_vms().into_iter().map(|(_, a)| a).collect();
            self.log("[system]", &format!("[warn] '{target}' isn't a votable VM. Votable: {}", if v.is_empty() { "none".into() } else { v.join(", ") }), "sysmsg");
            return;
        };
        if name == crate::vbox::vm_name() {
            self.log("[system]", &format!("already running {name}."), "sysmsg");
            return;
        }
        let snap = self.st.lock().changevm_snapshots.get(&name).and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        self.switch_to_vm(&name, &snap, user);
    }

    // ------------------------------------------------------------------ VM quick actions
    pub fn pause_vm(&self) {
        let vm = crate::vbox::vm_name();
        std::thread::spawn(move || {
            crate::vbox::run_vbox(&["controlvm", &vm, "pause"], 15);
        });
        self.log("[system]", "vm paused.", "sysmsg");
    }

    pub fn resume_vm(&self) {
        let vm = crate::vbox::vm_name();
        std::thread::spawn(move || {
            crate::vbox::run_vbox(&["controlvm", &vm, "resume"], 15);
        });
        self.log("[system]", "vm resumed.", "sysmsg");
    }

    pub fn quick_snapshot(&self) {
        self.trigger_command(Action::new("makesnapshot", "", "[console]"));
        self.log("[system]", "quick snapshot requested.", "sysmsg");
    }

    // ------------------------------------------------------------------ automations
    pub fn automations(&self) -> Vec<Value> {
        self.st.lock().automations.clone()
    }

    fn save_automations(&self) {
        let a = Value::Array(self.st.lock().automations.clone());
        self.cfg.write().set("automations", a);
        self.save_settings();
        self.ui(UiEvent::Call("_refresh_auto_list".into()));
    }

    /// add_automation: the window passes the interval box and command box text.
    pub fn add_automation(&self, interval: &str, cmd: &str) -> bool {
        let Ok(iv) = interval.trim().parse::<f64>() else { return false };
        let cmd = cmd.trim();
        if cmd.is_empty() || iv <= 0.0 || !iv.is_finite() {
            return false;
        }
        self.st.lock().automations.push(json!({"interval": iv, "cmd": cmd, "last": 0}));
        self.save_automations();
        true
    }

    pub fn del_automation(&self, idx: usize) {
        {
            let mut st = self.st.lock();
            if idx >= st.automations.len() {
                return;
            }
            st.automations.remove(idx);
        }
        self.save_automations();
    }

    pub fn clear_automations(&self) {
        self.st.lock().automations.clear();
        self.save_automations();
    }

    pub fn add_automation_preset(&self, interval: f64, cmd: &str) {
        self.st.lock().automations.push(json!({"interval": interval, "cmd": cmd, "last": 0}));
        self.save_automations();
    }

    pub fn run_automation_now(&self, idx: usize) {
        let cmd = self.st.lock().automations.get(idx).and_then(|a| a["cmd"].as_str().map(String::from));
        if let Some(c) = cmd {
            self.parse_command(&c, "[console]", true, true, &Default::default());
        }
    }

    pub fn automation_loop(&self) {
        while self.running() {
            let now = now_f();
            let due: Vec<String> = {
                let mut st = self.st.lock();
                let mut due = Vec::new();
                for a in st.automations.iter_mut() {
                    let Some(iv) = a["interval"].as_f64() else {
                        trace("ChatPlaysApp.automation_loop", &"bad interval");
                        continue;
                    };
                    if now - a["last"].as_f64().unwrap_or(0.0) >= iv {
                        a["last"] = json!(now);
                        due.push(a["cmd"].as_str().unwrap_or("").to_string());
                    }
                }
                due
            };
            for c in due {
                self.parse_command(&c, "[console]", true, true, &Default::default());
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    // ------------------------------------------------------------------ replay
    pub fn replay_status_text(&self) -> String {
        if self.threads.replaying.load(Ordering::SeqCst) {
            "replaying...".into()
        } else {
            format!("{} messages buffered", self.st.lock().replay_buffer.len())
        }
    }

    pub fn replay_update(&self) {
        self.ui(UiEvent::Call("_replay_update".into()));
    }

    /// start_replay: speed and max gap come from the replay page's boxes (set in threads.replay_opts).
    pub fn start_replay(&self) {
        let (speed, maxgap) = self.threads.replay_opts.lock().clone().unwrap_or(("1.0".into(), "8".into()));
        if self.threads.replaying.load(Ordering::SeqCst) {
            return;
        }
        if self.st.lock().replay_buffer.is_empty() {
            self.ui(UiEvent::Status("nothing to replay yet".into()));
            return;
        }
        let speed = speed.trim().parse::<f64>().map(|v| v.max(0.1)).unwrap_or(1.0);
        let maxgap = maxgap.trim().parse::<f64>().map(|v| v.max(0.0)).unwrap_or(8.0);
        self.threads.replaying.store(true, Ordering::SeqCst);
        self.replay_update();
        if let Some(me) = self.shared() {
            std::thread::spawn(move || me.replay_loop(speed, maxgap));
        } else {
            self.threads.replaying.store(false, Ordering::SeqCst);
        }
    }

    pub fn stop_replay(&self) {
        self.threads.replaying.store(false, Ordering::SeqCst);
        self.replay_update();
    }

    pub fn replay_loop(&self, speed: f64, maxgap: f64) {
        static OLD: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?is)^\[(discord|youtube)\]\s+(.*)$").unwrap());
        let snap: Vec<Value> = self.st.lock().replay_buffer.iter().cloned().collect();
        let mut prev_t: Option<f64> = None;
        for item in snap {
            if !self.threads.replaying.load(Ordering::SeqCst) || !self.running() {
                break;
            }
            let t = item["t"].as_f64().unwrap_or(0.0);
            if let Some(p) = prev_t {
                let gap = (t - p) / speed;
                if gap > 0.0 {
                    std::thread::sleep(Duration::from_secs_f64(gap.min(maxgap)));
                }
            }
            prev_t = Some(t);
            let mut ru = match &item["u"] {
                Value::String(s) => s.clone(),
                Value::Null => "?".into(),
                v => v.to_string(),
            };
            let mut rsrc = item["src"].as_str().unwrap_or("").to_string();
            if rsrc.is_empty() {
                if let Some(c) = OLD.captures(&ru.clone()) {
                    rsrc = c[1].to_lowercase();
                    ru = c[2].to_string();
                }
            }
            crate::state::add_to_history(
                &format!("[replay] {ru}"),
                item["m"].as_str().unwrap_or(""),
                "user",
                item["mod"].as_bool().unwrap_or(false),
                item["owner"].as_bool().unwrap_or(false),
                &rsrc,
                "",
            );
        }
        self.threads.replaying.store(false, Ordering::SeqCst);
        self.replay_update();
    }

    // ------------------------------------------------------------------ background jobs
    /// _run_bg: one thread per key; false if that key is already running.
    pub fn run_bg(&self, key: &str, f: impl FnOnce() + Send + 'static) -> bool {
        if !self.threads.bg_busy.lock().insert(key.to_string()) {
            return false;
        }
        let Some(me) = self.shared() else {
            self.threads.bg_busy.lock().remove(key);
            return false;
        };
        let k = key.to_string();
        let ok = std::thread::Builder::new()
            .name(format!("bg-{key}"))
            .spawn(move || {
                let t0 = now_f();
                if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
                    let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                    plog("BG", format!("background job '{k}' failed: panic: {m}"));
                    trace("ChatPlaysApp._run_bg", &m);
                }
                me.threads.bg_busy.lock().remove(&k);
                let el = now_f() - t0;
                if el > 8.0 {
                    plog("BG", format!("background job '{k}' took {el:.1}s"));
                } else {
                    plog_verbose("BG", format!("background job '{k}' done in {:.0}ms", el * 1000.0));
                }
            })
            .is_ok();
        if !ok {
            self.threads.bg_busy.lock().remove(key);
        }
        ok
    }

    pub fn save_session_data_threadsafe(&self) {
        let (url, mode) = {
            let st = self.st.lock();
            (st.active_url.clone(), st.twenty_four_seven_mode)
        };
        let mode = if mode { "True" } else { "False" };
        if let Err(e) = std::fs::write(crate::paths::session_file(), format!("{url}|{mode}|{}", crate::vbox::keyboard_layout())) {
            trace("ChatPlaysApp.save_session_data_threadsafe", &e);
        }
    }

    // ------------------------------------------------------------------ console / terminal
    pub fn manual_cmd(&self, cmd: &str) {
        let mut g = self.threads.manual_tx.lock();
        if g.is_none() {
            let (tx, rx) = crossbeam_channel::unbounded::<String>();
            *g = Some(tx);
            if let Some(me) = self.shared() {
                let _ = std::thread::Builder::new().name("manual-cmd".into()).spawn(move || {
                    while me.running() {
                        let Ok(c) = rx.recv_timeout(Duration::from_secs(1)) else { continue };
                        let t0 = now_f();
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.parse_command(&c, "[console]", true, true, &Default::default())));
                        if r.is_err() {
                            log_crash(&format!("manual command {c:?}"), &"panic");
                        }
                        let el = now_f() - t0;
                        if el > 2.0 {
                            plog("CMD", format!("manual command {c:?} took {el:.1}s to parse"));
                        }
                    }
                });
            }
        }
        plog("CMD", format!("manual command: {cmd}"));
        if let Some(tx) = g.as_ref() {
            let _ = tx.send(cmd.to_string());
        }
    }

    pub fn handle_terminal_cmd(&self, cmd: &str) {
        self.log_full("[console]", cmd, "user", true, true);
        self.manual_cmd(cmd);
    }

    pub fn start_terminal_thread(self: &Arc<Self>) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("terminal".into()).spawn(move || {
            use std::io::BufRead;
            let stdin = std::io::stdin();
            let mut eofs = 0;
            while me.running() {
                let mut raw = String::new();
                match stdin.lock().read_line(&mut raw) {
                    Ok(0) => {
                        eofs += 1;
                        if eofs >= 5 {
                            plog("TERMINAL", "stdin is closed (EOF) - terminal command listener stopped");
                            return;
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    Ok(_) => {
                        eofs = 0;
                        let mut cmd = raw.trim().to_string();
                        if cmd.is_empty() {
                            continue;
                        }
                        let pre = me.st.lock().command_prefix.clone();
                        if !cmd.starts_with(&pre) && !cmd.starts_with('!') {
                            cmd = format!("{pre}{cmd}");
                        } else if cmd.starts_with('!') && !cmd.starts_with(&pre) {
                            cmd = format!("{pre}{}", &cmd[1..]);
                        }
                        plog("TERMINAL", format!("typed: {cmd}"));
                        me.handle_terminal_cmd(&cmd);
                    }
                    Err(e) => {
                        plog("TERMINAL", format!("stdin read error: {e}"));
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            }
        });
    }

    /// extract_all_msgs: the window asks for `save_path` first. Returns the number of messages written.
    pub fn extract_all_msgs(&self, save_path: &str) -> Result<usize, String> {
        let src = crate::paths::allmsglogs_file();
        if !std::path::Path::new(&src).exists() {
            return Err("no messages logged yet.".into());
        }
        let r = (|| -> std::io::Result<usize> {
            use std::io::{BufRead, Write};
            let mut out = std::io::BufWriter::new(std::fs::File::create(save_path)?);
            let mut count = 0;
            for line in std::io::BufReader::new(std::fs::File::open(&src)?).lines() {
                let line = line?;
                let line = line.trim();
                if line.is_empty() || line == "[" || line == "]" {
                    continue;
                }
                match serde_json::from_str::<Value>(line.trim_end_matches(',')) {
                    Ok(e) => {
                        let s = |k: &str| match &e[k] {
                            Value::String(s) => s.clone(),
                            Value::Null => String::new(),
                            v => v.to_string(),
                        };
                        writeln!(out, "[{}] {}: {}", s("time"), s("username"), s("message"))?;
                        count += 1;
                    }
                    Err(e) => trace("ChatPlaysApp.extract_all_msgs", &e),
                }
            }
            out.flush()?;
            Ok(count)
        })();
        match r {
            Ok(count) => {
                self.log("[system]", &format!("extracted {count} messages to {save_path}"), "sysmsg");
                Ok(count)
            }
            Err(e) => {
                self.log("[system]", &format!("[error] extract failed: {e}"), "err");
                Err(e.to_string())
            }
        }
    }

    /// Start another copy of the app as a multistream instance (Python copied the script; we run the same exe).
    pub fn spawn_multistream(&self, suffix_id: &str) -> Result<(), String> {
        self.log("[system]", &format!("[debug] spawning multi-stream instance {suffix_id}..."), "sysmsg");
        let r = std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| {
            let mut c = std::process::Command::new(exe);
            c.arg(format!("--multistream{suffix_id}"));
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x00000010);
            }
            c.spawn().map(|_| ()).map_err(|e| e.to_string())
        });
        match &r {
            Ok(()) => self.log("[system]", &format!("[debug] successfully spawned instance {suffix_id}!"), "sysmsg"),
            Err(e) => {
                let m = format!("[error] spawn_multistream crashed: {e}");
                console_log("ERROR", &m);
                self.log("[system]", &m, "err");
            }
        }
        r
    }

    // ------------------------------------------------------------------ watchdogs
    pub fn check_runtime_health(&self, why: &str, force: bool) {
        let now = now_f();
        {
            let mut h = self.threads.health.lock();
            if now - h.checked_t < 5.0 && !force {
                return;
            }
            h.checked_t = now;
        }
        // Rust has no interpreter that can break, so only a forced check (repeated crashes) acts.
        if !force {
            return;
        }
        let detail = "the same error keeps repeating and nothing works any more";
        let new = self.threads.dll.lock().new.clone();
        let tail = &new[new.len().saturating_sub(40)..];
        let bar = "=".repeat(70);
        write_log(
            &crate::paths::crash_log(),
            &format!(
                "\n{bar}\n[{}] RUNTIME BROKEN: {why}\n   {detail}\n   yt2vm {}\n   new dlls since start: {}\n{bar}\n",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
                crate::paths::VERSION,
                if tail.is_empty() { "-".into() } else { tail.join(", ") }
            ),
        );
        let mut h = self.threads.health.lock();
        if h.relaunching {
            return;
        }
        if crate::crash::relaunch_allowed(3, 600.0) {
            h.relaunching = true;
            drop(h);
            console_log("ERROR", &format!("{detail} - restarting YT2VM clean to recover."));
            crate::crash::quick_save(Duration::from_secs(2));
            crate::vmctl::relaunch_self(&format!("runtime broken: {why}"));
        } else if !h.gave_up {
            h.gave_up = true;
            console_log(
                "ERROR",
                &format!("{detail}. YT2VM already restarted 3 times in 10 minutes for this, so it stops restarting. Close it and send crash_log.txt."),
            );
        }
    }

    pub fn dll_watch(&self) {
        if !cfg!(windows) {
            return;
        }
        let now = now_f();
        let mut w = self.threads.dll.lock();
        if now - w.t < 30.0 {
            return;
        }
        w.t = now;
        let dlls = crate::crash::loaded_dlls();
        if dlls.is_empty() {
            return;
        }
        let cur: HashSet<String> = dlls.iter().map(|d| d.to_lowercase().replace('/', "\\")).collect();
        let Some(known) = &w.known else {
            w.known = Some(cur);
            w.new.clear();
            return;
        };
        let mut new: Vec<String> = cur.difference(known).cloned().collect();
        if new.is_empty() {
            return;
        }
        new.sort();
        let base = |d: &str| d.rsplit(['\\', '/']).next().unwrap_or(d).to_string();
        w.known = Some(cur);
        w.new.extend(new.iter().map(|d| base(d)));
        let n = w.new.len();
        if n > 200 {
            w.new.drain(..n - 200);
        }
        plog_verbose("DLL", format!("loaded: {}", new.iter().map(|d| base(d)).collect::<Vec<_>>().join(", ")));
    }

    pub fn error_watcher_loop(self: &Arc<Self>) {
        let mut crashes = 0;
        while self.running() {
            std::thread::sleep(Duration::from_secs(5));
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.dll_watch();
                if self.st.lock().vm_maintenance {
                    return;
                }
                let now = now_f();
                let (etick, ltick, cur, started, fails) = {
                    let st = self.st.lock();
                    (st.executor_tick, st.listener_tick, st.exec_current.clone(), st.exec_started, st.consecutive_failures)
                };
                if etick > 0.0 && now - etick > 60.0 {
                    let stuck = if cur.is_empty() { "(idle)".to_string() } else { cur };
                    dump_all_stacks(&format!("executor stalled on {stuck:?}"));
                    self.restart_executor();
                    let dur = now_f() - if started > 0.0 { started } else { now_f() };
                    let backend = self.st.lock().backend.clone();
                    console_log("SYSTEM", &format!("executor stalled on {stuck:?} for {dur:.0}s; restarted. (backend={backend})"));
                    dbg("exec", &format!("STALL on {stuck:?} after {dur:.0}s - restarting executor"));
                }
                if ltick > 0.0 && now - ltick > 90.0 {
                    dump_all_stacks("chat listener stalled > 90s");
                    self.restart_listener();
                    console_log("SYSTEM", "listener thread was stalled; restarted.");
                }
                if fails >= 3 {
                    self.st.lock().force_session_refresh = true;
                }
                let (tfs, url, maint, vst) = {
                    let st = self.st.lock();
                    (st.twenty_four_seven_mode, st.active_url.clone(), st.vm_maintenance, st.vm_start_time)
                };
                if tfs && !url.is_empty() && !maint && !self.vm_is_running() && now - vst > 30.0 {
                    console_log("SYSTEM", "24/7 mode: vm is down, auto-starting.");
                    self.trigger_command(Action::new("startvm", "", "[watchdog]"));
                    self.st.lock().vm_start_time = now;
                }
            }));
            match r {
                Ok(()) => crashes = 0,
                Err(e) => {
                    crashes += 1;
                    let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                    console_log("ERROR", &format!("error watcher crashed: {m}"));
                    log_crash("error watcher", &m);
                    if crashes >= 2 {
                        self.check_runtime_health(&format!("error watcher crashed {crashes} times in a row (panic: {m})"), crashes >= 4);
                    }
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        }
    }

    pub fn freeze_watchdog(&self) {
        let mut last_dump = 0.0;
        let mut frozen_since: Option<f64> = None;
        while self.running() {
            std::thread::sleep(Duration::from_secs(2));
            let last = self.st.lock().main_heartbeat;
            if last == 0.0 || !crate::crash::MAINLOOP_LIVE.load(Ordering::SeqCst) {
                continue;
            }
            let stalled = now_f() - last;
            if stalled > 6.0 {
                if frozen_since.is_none() {
                    frozen_since = Some(last);
                    plog("FROZEN", format!("UI thread has not ticked for {stalled:.0}s - Windows will show 'Not Responding'. dumping every thread:"));
                    log_event("FROZEN", &format!("UI stalled {}s", stalled as i64));
                    dump_all_stacks(&format!("UI FROZEN for {}s", stalled as i64));
                    last_dump = now_f();
                } else if now_f() - last_dump > 30.0 {
                    plog("FROZEN", format!("UI still frozen ({stalled:.0}s). dumping again:"));
                    dump_all_stacks(&format!("UI STILL FROZEN for {}s", stalled as i64));
                    last_dump = now_f();
                }
            } else if let Some(f) = frozen_since.take() {
                plog("FROZEN", format!("UI recovered after being stuck for ~{:.0}s", now_f() - f));
                log_event("FROZEN", "UI recovered");
            }
        }
    }

    pub fn heartbeat_loop(&self) {
        let mut n = 0u64;
        while self.running() {
            std::thread::sleep(Duration::from_secs(30));
            n += 1;
            let now = now_f();
            let (parts, backend, cur, maint) = {
                let st = self.st.lock();
                let age = |t: f64| if t > 0.0 { (now - t) as i64 } else { -1 };
                (
                    format!("exec={}s listen={}s ui={}s", age(st.executor_tick), age(st.listener_tick), age(st.main_heartbeat)),
                    st.backend.clone(),
                    st.exec_current.clone(),
                    st.vm_maintenance,
                )
            };
            let up = (now - *crate::state::SCRIPT_START).max(0.0) as i64;
            let qs = self.cmd_queue.stats();
            log_event(
                "HEARTBEAT",
                &format!(
                    "up={}h{:02}m threads={} queue={} waiting_viewers={} dropped[old={} per_user={} full={}] backend={backend} last_tick[{parts}] \
mem={:.0}MB ui_backlog={} msg_ids={} votes={} executing={:?} maint={}",
                    up / 3600,
                    (up % 3600) / 60,
                    crate::logging::thread_count(),
                    self.cmd_queue.qsize(),
                    self.cmd_queue.waiting_viewers(),
                    qs.stale,
                    qs.capped,
                    qs.overflow,
                    crate::crash::rss_mb(),
                    self.ui_rx.len(),
                    self.processed_msg_ids.lock().len(),
                    self.votes.lock().len(),
                    if cur.is_empty() { "-".to_string() } else { cur },
                    if maint { "True" } else { "False" },
                ),
            );
            if n % 10 == 0 {
                let mut names: Vec<String> = crate::logging::THREADS.lock().iter().map(|t| t.0.clone()).collect();
                names.push("MainThread".into());
                names.sort();
                plog("THREADS", names.join(", "));
                let mut top = crate::logging::trace_counts();
                top.sort_by(|a, b| b.1.cmp(&a.1));
                if !top.is_empty() {
                    plog("SWALLOWED", format!("most frequent swallowed errors: {}", top.iter().take(6).map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ")));
                }
            }
        }
    }

    fn restart_executor(self: &Arc<Self>) {
        let id = {
            let mut st = self.st.lock();
            st.executor_id += 1;
            st.executor_id
        };
        let me = self.clone();
        if let Some(h) = spawn(&format!("executor-{id}"), move || me.executor_loop(id)) {
            self.threads.handles.lock().insert("executor", h);
        }
    }

    fn restart_listener(self: &Arc<Self>) {
        let id = {
            let mut st = self.st.lock();
            st.listener_id += 1;
            st.listener_id
        };
        let me = self.clone();
        if let Some(h) = spawn(&format!("chat-listener-{id}"), move || me.chat_listener_loop(id)) {
            self.threads.handles.lock().insert("listener", h);
        }
    }

    /// Start every background thread that isn't running yet (safe to call again).
    pub fn start_app_threads(self: &Arc<Self>) {
        let once = |name: &'static str| self.threads.started.lock().insert(name);
        if once("flask") {
            plog("FLASK", format!("starting overlay server on port {}", crate::web::FLASK_PORT.load(Ordering::Relaxed)));
            spawn("flask", crate::web::start_flask);
        }
        macro_rules! bg {
            ($flag:literal, $name:literal, $body:expr) => {
                if once($flag) {
                    let me = self.clone();
                    spawn($name, move || $body(&me));
                }
            };
        }
        bg!("music", "music-engine", |m: &Arc<App>| m.tick_music_engine());
        bg!("watcher", "error-watcher", |m: &Arc<App>| m.error_watcher_loop());
        bg!("hardwatchdog", "hard-watchdog", |m: &Arc<App>| m.hard_watchdog_loop());
        bg!("freezewatch", "freeze-watchdog", |m: &Arc<App>| m.freeze_watchdog());
        bg!("automation", "automation", |m: &Arc<App>| m.automation_loop());
        bg!("health", "vm-health", |m: &Arc<App>| m.vm_health_watchdog());
        bg!("hb", "heartbeat", |m: &Arc<App>| m.heartbeat_loop());
        bg!("dialogwatch", "dialog-watcher", |m: &Arc<App>| m.crash_dialog_watcher());
        let (lt_known, lt_alive) = {
            let h = self.threads.handles.lock();
            (h.contains_key("listener"), alive(h.get("listener")))
        };
        if !lt_alive {
            if lt_known {
                plog("THREAD", format!("chat listener was dead - starting listener #{}", self.st.lock().listener_id + 1));
            }
            self.restart_listener();
        }
        let (et_known, et_alive) = {
            let h = self.threads.handles.lock();
            (h.contains_key("executor"), alive(h.get("executor")))
        };
        if !et_alive {
            if et_known {
                plog("THREAD", format!("executor was dead - starting executor #{}", self.st.lock().executor_id + 1));
            }
            self.restart_executor();
        }
    }

    // ------------------------------------------------------------------ shutdown
    /// on_closing: save, stop the bridges, exit. The window hides itself before calling this.
    pub fn on_closing(&self) -> ! {
        if self.threads.closing.swap(true, Ordering::SeqCst) {
            crate::crash::hard_exit(0);
        }
        plog("SHUTDOWN", "window closed by user - saving and exiting");
        self.running.store(false, Ordering::SeqCst);
        self.save_settings();
        let me = self.shared();
        let (tx, rx) = crossbeam_channel::bounded::<()>(1);
        let _ = std::thread::Builder::new().name("shutdown".into()).spawn(move || {
            crate::logging::jlog_flush();
            crate::state::save_stats();
            if let Some(me) = me {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.ai_shutdown()));
                if r.is_err() {
                    plog("SHUTDOWN", "ai cleanup failed");
                }
                me.discord.stop();
            }
            crate::logging::out_flush(Duration::from_millis(600));
            let _ = tx.send(());
        });
        if rx.recv_timeout(Duration::from_millis(2500)).is_err() {
            plog("SHUTDOWN", "cleanup still busy after 2.5s - exiting anyway");
            crate::logging::out_flush(Duration::from_millis(300));
        }
        crate::crash::hard_exit(0)
    }
}
