//! Song requests. Port of queue_music, download_music_thread, tick_music_engine and
//! check_copyright, plus the music_queue / current_song bits other code touches.

use crate::app::App;
use crate::logging::{log_music_action, plog, run_capture, trace};
use crate::state::now_f;
use parking_lot::{Condvar, Mutex};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub title: String,
    pub path: String,
    pub user: String,
}

/// (url, user, is_owner, is_mod, bypass)
pub type MusicJob = (String, String, bool, bool, bool);

#[derive(Default)]
pub struct MusicState {
    pub queue: Vec<Song>,
    pub current: Option<Song>,
    pub downloads: VecDeque<MusicJob>,
    pub busy: Option<String>,
    pub worker_started: bool,
    pub banned_users: HashMap<String, f64>,
}

#[derive(Default)]
pub struct Music {
    pub st: Mutex<MusicState>,
    evt: Condvar,
}

fn sv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn music_dir_default() -> String {
    if cfg!(windows) && std::path::Path::new("D:/").is_dir() {
        "D:/Music".into()
    } else {
        let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| ".".into());
        std::path::Path::new(&home).join("Music").to_string_lossy().into_owned()
    }
}

impl App {
    pub fn check_copyright(&self, url: &str) -> (bool, String) {
        let Some(r) = run_capture(&sv(&["yt-dlp", "-J", url]), Duration::from_secs(15)) else {
            return (false, "Metadata fetch failed.".into());
        };
        let Ok(data) = serde_json::from_str::<Value>(&r.stdout) else {
            return (false, "Metadata fetch failed.".into());
        };
        if data["duration"].as_f64().unwrap_or(0.0) > 1200.0 {
            return (false, "Song is over 20 minutes.".into());
        }
        let s = |k: &str| match &data[k] {
            Value::String(s) => s.to_lowercase(),
            Value::Null => "none".into(),
            v => v.to_string().to_lowercase(),
        };
        if s("uploader").contains("nocopyrightsounds") || s("channel").contains("nocopyrightsounds") || s("license").contains("creative commons") {
            return (true, data["title"].as_str().unwrap_or("Unknown").to_string());
        }
        (false, "Copyright detected.".into())
    }

    pub fn queue_music(&self, url: &str, user: &str, is_owner: bool, is_mod: bool, bypass: bool) {
        let fresh = {
            let mut m = self.music.st.lock();
            !std::mem::replace(&mut m.worker_started, true)
        };
        if let (true, Some(me)) = (fresh, self.shared()) {
            let _ = std::thread::Builder::new().name("music-downloader".into()).spawn(move || me.music_worker());
        }
        let privileged = is_owner || is_mod || user == "[console]";
        let key = user.to_lowercase();
        let max = self.cfg.read().i64("music_queue_max", 8);
        let max = if max == 0 { 8 } else { max };
        let (why, n) = {
            let mut m = self.music.st.lock();
            let mine = m.downloads.iter().filter(|j| j.1.to_lowercase() == key).count()
                + usize::from(m.busy.as_deref().unwrap_or("").to_lowercase() == key);
            if !privileged && mine >= 1 {
                (Some("you already have a song downloading or waiting"), 0)
            } else if !privileged && m.downloads.len() as i64 >= max {
                (Some("the download line is full, try again in a minute"), 0)
            } else {
                m.downloads.push_back((url.into(), user.into(), is_owner, is_mod, bypass));
                (None, m.downloads.len())
            }
        };
        if let Some(why) = why {
            let show = {
                let mut st = self.st.lock();
                let k = (key.clone(), "music".to_string());
                let show = now_f() - st.warn_seen.get(&k).copied().unwrap_or(0.0) > 30.0;
                if show {
                    st.warn_seen.insert(k, now_f());
                }
                show
            };
            if show {
                self.log("[music]", &format!("{user}: {why}."), "sysmsg");
            }
            plog("MUSIC", format!("request from {user} refused: {why}"));
            return;
        }
        plog("MUSIC", format!("request from {user} queued ({n} waiting)"));
        self.music.evt.notify_all();
    }

    fn music_worker(&self) {
        while self.running() {
            {
                let mut m = self.music.st.lock();
                if m.downloads.is_empty() {
                    self.music.evt.wait_for(&mut m, Duration::from_secs(2));
                }
            }
            loop {
                let job = {
                    let mut m = self.music.st.lock();
                    let j = m.downloads.pop_front();
                    m.busy = j.as_ref().map(|j| j.1.clone());
                    j
                };
                let Some(job) = job else { break };
                let t0 = now_f();
                let who = job.1.clone();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.download_music_thread(&job.0, &job.1, job.2, job.3, job.4)));
                if let Err(e) = r {
                    plog("MUSIC", format!("download for {who} crashed: {:?}", e.downcast_ref::<String>()));
                }
                let left = {
                    let mut m = self.music.st.lock();
                    m.busy = None;
                    m.downloads.len()
                };
                plog("MUSIC", format!("download for {who} finished in {:.0}s ({left} waiting)", now_f() - t0));
            }
        }
    }

    pub fn download_music_thread(&self, url: &str, user: &str, is_owner: bool, _is_mod: bool, bypass: bool) {
        if self.music.st.lock().banned_users.get(user).map(|t| now_f() < *t).unwrap_or(false) {
            self.log("[music]", &format!("{user} is banned from music."), "sysmsg");
            return;
        }
        let (safe, msg) = self.check_copyright(url);
        if !safe && !bypass && !is_owner {
            if msg.contains("20 minutes") {
                self.music.st.lock().banned_users.insert(user.into(), now_f() + 172800.0);
                self.log("[music]", &format!("{user} banned for 48h (Storage limit)."), "sysmsg");
            } else {
                self.log("[music]", &format!("Blocked {url} for {user}: {msg}"), "sysmsg");
            }
            return;
        }
        let title = if safe { msg } else { "Bypassed URL".to_string() };
        self.log("[music]", &format!("Downloading {title}..."), "info");
        let mut music_dir = self.cfg.read().str("music_dir", "");
        if music_dir.is_empty() {
            music_dir = music_dir_default();
        }
        if let Err(e) = std::fs::create_dir_all(&music_dir) {
            trace("download_music_thread", &e);
        }
        let out_path = std::path::Path::new(&music_dir).join("%(title)s.%(ext)s").to_string_lossy().into_owned();
        let mut mp3: Option<String> = None;
        let dl = run_capture(
            &sv(&["yt-dlp", "-x", "--audio-format", "mp3", "--no-simulate", "--print", "after_move:filepath", "-o", &out_path, url]),
            Duration::from_secs(600),
        );
        match dl {
            None => {
                self.log("[music]", "Download error: timed out after 600 seconds", "err");
                return;
            }
            Some(r) if r.code == 0 && !r.stdout.trim().is_empty() => {
                for line in r.stdout.trim().lines().rev() {
                    let line = line.trim();
                    if line.to_lowercase().ends_with(".mp3") && std::path::Path::new(line).exists() {
                        mp3 = Some(line.to_string());
                        break;
                    }
                }
            }
            Some(_) => {}
        }
        let mp3 = match mp3 {
            Some(p) => p,
            None => {
                let guess = std::path::Path::new(&music_dir).join(format!("{title}.mp3"));
                if guess.exists() {
                    guess.to_string_lossy().into_owned()
                } else {
                    self.log("[music]", &format!("[warn] downloaded but output path not found for {title}."), "err");
                    return;
                }
            }
        };
        let item = Song { title: title.clone(), path: mp3, user: user.into() };
        if is_owner {
            {
                let mut m = self.music.st.lock();
                m.queue.insert(0, item);
                m.current = None;
            }
            crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP");
        } else {
            self.music.st.lock().queue.push(item);
        }
        log_music_action("queue", user, &title, url);
    }

    /// The music engine thread: when nothing plays, load the next song into OBS's "Media" input.
    pub fn tick_music_engine(&self) {
        while self.running() {
            let next = {
                let mut m = self.music.st.lock();
                if m.current.is_none() && !m.queue.is_empty() {
                    let s = m.queue.remove(0);
                    m.current = Some(s.clone());
                    Some(s)
                } else {
                    None
                }
            };
            if let Some(song) = next {
                if !crate::obs::obs_reachable() {
                    return;
                }
                match crate::obs::obs_client() {
                    Ok(mut cl) => {
                        let r = cl.request("SetInputSettings", json!({"inputName": "Media", "inputSettings": {"local_file": song.path}}));
                        cl.disconnect();
                        match r {
                            Ok(_) => {
                                crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART");
                                std::thread::sleep(Duration::from_secs(1));
                                crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY");
                                log_music_action("play", &song.user, &song.title, "");
                            }
                            Err(e) => trace("tick_music_engine", &e),
                        }
                    }
                    Err(e) => trace("tick_music_engine", &e),
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    pub fn clear_current_song(&self) {
        self.music.st.lock().current = None;
    }

    pub fn shuffle_music_queue(&self) {
        use rand::seq::SliceRandom;
        self.music.st.lock().queue.shuffle(&mut rand::thread_rng());
    }

    pub fn clear_music_queue(&self) {
        self.music.st.lock().queue.clear();
        self.log("[system]", "music queue cleared.", "sysmsg");
    }

    /// (current song title, songs queued)
    pub fn music_now(&self) -> (String, usize) {
        let m = self.music.st.lock();
        (m.current.as_ref().map(|s| s.title.clone()).unwrap_or_else(|| "nothing".into()), m.queue.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_rules() {
        let a = App::new_arc(crate::config::Config(crate::config::default_config("T", "")));
        a.music.st.lock().worker_started = true; // no downloads in tests
        a.queue_music("u1", "bob", false, false, false);
        a.queue_music("u2", "bob", false, false, false); // one per viewer
        a.queue_music("u3", "[console]", false, false, false);
        a.queue_music("u4", "[console]", false, false, false);
        assert_eq!(a.music.st.lock().downloads.len(), 3);
        a.music.st.lock().queue.push(Song { title: "A".into(), path: "a".into(), user: "x".into() });
        assert_eq!(a.music_now(), ("nothing".into(), 1));
    }
}
