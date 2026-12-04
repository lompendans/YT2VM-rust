//! Staff commands. Port of _handle_mod_command and send_flash.

use crate::app::{py_float_str, Action, App, UiEvent};
use crate::keyboard::DPL;
use crate::logging::trace;
use crate::state::{now_f, HISTORY, LIVE, STATS};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::io::Write;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// yt2vm.py `app_flash`: the banner the overlay shows (served at /api/flash).
pub static APP_FLASH: Lazy<Mutex<Value>> = Lazy::new(|| Mutex::new(json!({"text": "", "kind": "info", "n": 0, "dur": 6})));

/// Python `float(s)`.
fn py_float(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok()
}

/// Python `str(value)` for a number or string config value.
fn py_str(v: Option<&Value>, dflt: &str) -> String {
    match v {
        Some(Value::Number(n)) if n.is_f64() => py_float_str(n.as_f64().unwrap_or(0.0)),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True".into() } else { "False".into() },
        Some(other) => other.to_string(),
        None => dflt.into(),
    }
}

fn on_off(v: bool) -> &'static str {
    if v { "ON" } else { "OFF" }
}

/// POST the flash to the relay so the overlay on another machine shows it too.
fn post_flash(host: &str, port: i64, body: &str) -> std::io::Result<()> {
    use std::net::ToSocketAddrs;
    let addr = (host, port as u16).to_socket_addrs()?.next().ok_or_else(|| std::io::Error::other("no address"))?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    s.set_write_timeout(Some(Duration::from_secs(3)))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    write!(s, "POST /api/flash HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())?;
    let mut buf = [0u8; 256];
    let _ = std::io::Read::read(&mut s, &mut buf);
    Ok(())
}

impl App {
    fn cfg_toggle(&self, key: &str, dflt: bool) -> bool {
        let v = !self.cfg.read().bool(key, dflt);
        self.cfg.write().set(key, v);
        self.save_settings();
        v
    }

    fn cfg_set(&self, key: &str, v: impl Into<Value>) {
        self.cfg.write().set(key, v);
        self.save_settings();
    }

    pub fn send_flash(&self, text: &str, kind: &str, dur: i64) {
        {
            let mut f = APP_FLASH.lock();
            let n = f.get("n").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
            if let Some(o) = f.as_object_mut() {
                o.insert("text".into(), text.into());
                o.insert("kind".into(), kind.into());
                o.insert("dur".into(), dur.into());
                o.insert("n".into(), n.into());
            }
        }
        let (host, port) = {
            let c = self.cfg.read();
            (c.str("relay_host", "127.0.0.1"), c.i64("relay_port", 8080))
        };
        let body = json!({"text": text, "kind": kind, "dur": dur}).to_string();
        let _ = std::thread::Builder::new().name("flash-post".into()).spawn(move || {
            if let Err(e) = post_flash(&host, port, &body) {
                trace("send_flash._post", &e);
            }
        });
        self.log("[system]", &format!("flashed: {text}"), "sysmsg");
    }

    /// Returns true when `cmd` was a staff command (handled here).
    pub fn handle_mod_command(&self, cmd: &str, arg: &str, user: &str, is_owner: bool) -> bool {
        let a = arg.trim();
        let toks: Vec<&str> = a.split_whitespace().collect();
        let target = toks.first().map(|t| t.replace('@', "").to_lowercase().trim().to_string()).unwrap_or_default();
        let rest = toks.get(1..).map(|r| r.join(" ")).unwrap_or_default();
        let rest = rest.trim();
        let flash = |t: &str, k: &str, d: i64| self.send_flash(t, k, d);
        let sys = |m: &str| self.log("[system]", m, "sysmsg");

        match cmd {
            "!tob64" | "!eb64" => {
                if !is_owner {
                    sys(&format!("[warn] {user}: only the owner can switch the encoding filter."));
                    return true;
                }
                let want_off = cmd == "!tob64";
                self.cfg_set("b64_filter", !want_off);
                if want_off {
                    flash("encoding filter OFF", "err", 5);
                    sys(&format!("[warn] encoding filter turned OFF by {user}. !eb64 turns it back on."));
                } else {
                    flash("encoding filter ON", "good", 5);
                    sys(&format!("encoding filter turned ON by {user}."));
                }
                self.ui(UiEvent::SyncSecurityMarks);
            }
            "!unblock" | "!unb64" => {
                if !target.is_empty() {
                    self.st.lock().enc_strikes.remove(&target);
                }
                let listed = !target.is_empty() && self.offenders.lock().0.contains_key(&target);
                if listed {
                    self.offenders.lock().discard(&target);
                    self.save_offenders();
                    flash(&format!("{target} un-blocked"), "good", 5);
                    sys(&format!("{target} removed from the encoding filter block list by {user}."));
                    self.ui(UiEvent::SyncSecurityMarks);
                } else if !target.is_empty() {
                    sys(&format!("{target} is not on the encoding filter block list."));
                }
            }
            "!ban" => {
                if !target.is_empty() {
                    {
                        let mut st = self.st.lock();
                        st.blacklisted_users.insert(target.clone());
                        st.timed_bans.remove(&target);
                    }
                    flash(&format!("{target} was banned"), "err", 6);
                    sys(&format!("[ban] {target} banned by {user}"));
                }
            }
            "!unban" | "!unmute" | "!pardon" => {
                if !target.is_empty() {
                    {
                        let mut st = self.st.lock();
                        st.blacklisted_users.remove(&target);
                        st.timed_bans.remove(&target);
                    }
                    flash(&format!("{target} was unbanned"), "good", 5);
                    sys(&format!("[ban] {target} unbanned by {user}"));
                }
            }
            "!timeout" | "!mute" => {
                let mut mins = 5.0;
                if toks.len() > 1 {
                    mins = py_float(toks[1]).unwrap_or(5.0);
                    mins = if mins.is_nan() { 5.0 } else { mins.clamp(0.1, 525600.0) };
                }
                if !target.is_empty() {
                    self.st.lock().timed_bans.insert(target.clone(), now_f() + mins * 60.0);
                    flash(&format!("{target} timed out {}m", mins as i64), "warn", 6);
                    sys(&format!("[ban] {target} timed out {}m by {user}", py_float_str(mins)));
                }
            }
            "!blacklist" => {
                if !target.is_empty() {
                    self.st.lock().blacklisted_users.insert(target.clone());
                }
            }
            "!bans" => {
                let n = { let st = self.st.lock(); st.blacklisted_users.len() + st.timed_bans.len() };
                flash(&format!("{n} users banned/timed out"), "info", 5);
            }
            "!warn" => {
                let who = if target.is_empty() { "chat".to_string() } else { format!("@{target}") };
                flash(&format!("{who}: {}", if rest.is_empty() { "behave!" } else { rest }), "warn", 7);
            }
            "!scene" => {
                if !a.is_empty() {
                    crate::obs::set_obs_scene(a);
                    sys(&format!("scene -> {a}"));
                }
            }
            "!shout" => {
                if !a.is_empty() {
                    flash(&a.to_uppercase(), "warn", 8);
                }
            }
            "!alert" => {
                if !a.is_empty() {
                    flash(a, "err", 8);
                }
            }
            "!pin" => {
                if !a.is_empty() {
                    flash(a, "info", 20);
                }
            }
            "!announce" => {
                if !a.is_empty() {
                    self.log("[announcement]", a, "sysmsg");
                }
            }
            "!nuke" => {
                HISTORY.lock().web_chat.clear();
                flash("CHAT NUKED", "err", 5);
            }
            "!whois" => {
                if !target.is_empty() {
                    let info = {
                        let st = self.st.lock();
                        let banned = st.blacklisted_users.contains(&target);
                        let t_left = (st.timed_bans.get(&target).copied().unwrap_or(0.0) - now_f()).max(0.0) as i64;
                        let strikes = st.user_strikes.get(&target).copied().unwrap_or(0);
                        let state = if banned { "BANNED".to_string() } else if t_left != 0 { format!("timeout {t_left}s") } else { "ok".into() };
                        format!("{target}: {state}, {strikes} strikes")
                    };
                    flash(&info, "info", 8);
                    sys(&info);
                }
            }
            "!cooldown" => match py_float(&target) {
                Some(v) => {
                    let v = v.max(0.0);
                    self.cfg_set("viewer_cooldown", v);
                    flash(&format!("cooldown set to {}s", py_float_str(v)), "info", 5);
                }
                None => trace("_handle_mod_command !cooldown", &format!("could not convert string to float: '{target}'")),
            },
            "!slowmode" => {
                let v = if target.is_empty() { Some(5.0) } else { py_float(&target).map(|v| v.max(0.0)) };
                match v {
                    Some(v) => {
                        self.cfg_set("viewer_cooldown", v);
                        flash(&format!("slowmode {}s", py_float_str(v)), "warn", 6);
                    }
                    None => trace("_handle_mod_command !slowmode", &format!("could not convert string to float: '{target}'")),
                }
            }
            "!queue" => {
                let (cur, n) = self.music_now();
                flash(&format!("playing: {cur} | {n} queued"), "info", 7);
            }
            "!purge" => {
                self.clear_commands();
                flash("command queue purged", "warn", 5);
            }
            "!strikes" => {
                if !target.is_empty() {
                    {
                        let mut st = self.st.lock();
                        st.user_strikes.remove(&target);
                        st.timed_bans.remove(&target);
                    }
                    flash(&format!("cleared strikes for {target}"), "good", 5);
                }
            }
            "!blockword" => {
                if !a.is_empty() {
                    DPL.write().push(a.to_lowercase());
                    flash(&format!("blocked '{a}'"), "warn", 5);
                }
            }
            "!unlock all" | "!unlockall" | "!protect" => {
                if cmd == "!protect" {
                    let v = !self.cfg.read().bool("protect_vm", false);
                    self.cfg_set("protect_vm", v);
                } else {
                    self.cfg_set("protect_vm", false);
                }
                let st = if self.cfg.read().bool("protect_vm", false) { "PROTECTED (dangerous cmds blocked)" } else { "UNLOCKED (everything allowed)" };
                flash(&format!("VM is now {st}"), "warn", 7);
                sys(&format!("vm protection -> {st}"));
            }
            "!killvnc" | "!killtightvnc" => {
                let k = crate::vmware::kill_vnc_squatters("mod command");
                flash(&if k.is_empty() { "no host vnc running".to_string() } else { format!("stopped host vnc: {}", k.join(", ")) }, "warn", 6);
            }
            "!altgr" => {
                let mode = target.to_lowercase();
                if !matches!(mode.as_str(), "alt_r" | "ctrl_alt" | "numpad") {
                    let cur = py_str(self.cfg.read().get("altgr_mode"), "alt_r");
                    flash(&format!("altgr mode is {cur} (alt_r / ctrl_alt / numpad)"), "info", 8);
                    return true;
                }
                self.cfg_set("altgr_mode", mode.clone());
                flash(&format!("altgr mode -> {mode}"), "info", 6);
            }
            "!autoclose" => {
                let v = self.cfg_toggle("auto_close_crash_dialogs", true);
                flash(&format!("auto-close crash dialogs {}", on_off(v)), "info", 6);
            }
            "!trace" | "!errors" => {
                for line in self.trace_report(10).split('\n') {
                    sys(line);
                }
            }
            "!lowpower" => {
                let v = self.cfg_toggle("low_power", false);
                self.ui(UiEvent::ApplyMotionLevel);
                flash(&format!("low power {}", on_off(v)), "info", 5);
            }
            "!settle" => match py_float(&target) {
                Some(f) => {
                    // Python max(0.0, min(nan, 5.0)) is 0.0
                    let v = if f.is_nan() { 0.0 } else { f.min(5.0).max(0.0) };
                    self.cfg_set("vmware_settle", v);
                    flash(&format!("vmware key delay {}x", py_float_str(v)), "info", 5);
                }
                None => {
                    let cur = py_str(self.cfg.read().get("vmware_settle"), "1.0");
                    flash(&format!("key delay is {cur}x"), "info", 5);
                }
            },
            "!ratelimit" => {
                let v = self.cfg_toggle("rate_limit_enabled", true);
                flash(&format!("rate limit {}", on_off(v)), "info", 5);
            }
            "!allowshell" => {
                let v = self.cfg_toggle("allow_viewer_shell", false);
                flash(&format!("viewer shell access {}", if v { "ON (risky)" } else { "OFF" }), "warn", 7);
            }
            "!vmswitch" => {
                if !a.is_empty() {
                    self.switch_to_vm(a, "", "[console]");
                }
            }
            "!backend" => {
                let b = self.st.lock().backend.clone();
                flash(&format!("backend: {b}"), "info", 5);
            }
            "!modhelp" => flash("mod cmds: ban/timeout/whois/slowmode/purge/scene/flash/lockdown/vmstatus/snapshotnow", "info", 12),
            "!skip" => {
                crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP");
                self.clear_current_song();
                flash("song skipped", "info", 4);
            }
            "!killsvc" | "!killglobal" => {
                self.kill_vbox_global();
                flash("restarting vbox interface", "warn", 5);
            }
            "!closedialog" | "!dismiss" => {
                self.dismiss_crash_dialogs();
                flash("closing crash dialogs", "warn", 4);
            }
            "!kill" => {
                self.kill_vbox_tasks();
                sys("vbox tasks killed.");
            }
            "!rebuild" => {
                self.st.lock().force_session_refresh = true;
                sys("com rebuild queued.");
            }
            "!vmstatus" => flash(&format!("VM: {}", if self.vm_is_running() { "running" } else { "stopped" }), "info", 5),
            "!stats" => {
                let viewers = LIVE.lock().viewers.clone();
                flash(&format!("{viewers} viewers | {} cmds run", STATS.executed.load(Ordering::Relaxed)), "info", 6);
            }
            "!lockdown" | "!lock" => {
                self.st.lock().chat_paused = true;
                flash("LOCKED - mods only", "warn", 6);
                sys(&format!("commands locked by {user} - mods only. !unlock re-opens."));
            }
            "!unlock" => {
                self.st.lock().chat_paused = false;
                flash("chat open again", "good", 5);
            }
            "!snapshotnow" => {
                self.trigger_command(Action::new("makesnapshot", "", "[console]"));
                flash("snapshot taken", "good", 4);
            }
            "!revertnow" => {
                self.trigger_command(Action::new("revert", "", "[console]"));
                flash("reverting VM", "warn", 5);
            }
            "!restartnow" => {
                self.trigger_command(Action::new("restartvm", "", "[console]"));
                flash("restarting VM", "warn", 5);
            }
            "!clearvotes" => {
                self.clear_votes();
                flash("votes cleared", "info", 4);
            }
            "!title" => {
                if !a.is_empty() {
                    self.ui(UiEvent::Title(a.to_string()));
                    self.log("[announcement]", a, "sysmsg");
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{default_config, Config};

    fn app() -> App {
        // port 9 (discard) on localhost: the flash POST fails quietly
        let mut c = Config(default_config("TestVM", ""));
        c.set("relay_port", 9);
        App::new(c)
    }

    #[test]
    fn bans_and_timeouts() {
        let a = app();
        assert!(a.handle_mod_command("!ban", "@Bob", "mod", false));
        assert!(a.st.lock().blacklisted_users.contains("bob"));
        assert!(a.handle_mod_command("!unban", "bob", "mod", false));
        assert!(!a.st.lock().blacklisted_users.contains("bob"));
        a.handle_mod_command("!timeout", "eve 2", "mod", false);
        let until = a.st.lock().timed_bans["eve"];
        assert!((until - now_f() - 120.0).abs() < 2.0);
        a.handle_mod_command("!mute", "eve nan", "mod", false);
        let until = a.st.lock().timed_bans["eve"];
        assert!((until - now_f() - 300.0).abs() < 2.0);
        assert_eq!(APP_FLASH.lock()["text"], "eve timed out 5m");
    }

    #[test]
    fn toggles_and_unknown() {
        let a = app();
        a.handle_mod_command("!tob64", "", "mod", false); // not owner: no change
        assert!(a.b64_filter_on());
        a.handle_mod_command("!tob64", "", "owner", true);
        assert!(!a.b64_filter_on());
        a.handle_mod_command("!lockdown", "", "mod", false);
        assert!(a.st.lock().chat_paused);
        a.handle_mod_command("!settle", "9", "mod", false);
        assert_eq!(a.cfg.read().f64("vmware_settle", 0.0), 5.0);
        assert!(!a.handle_mod_command("!notacommand", "", "mod", false));
        a.handle_mod_command("!blockword", "Evil Thing", "mod", false);
        assert_eq!(crate::keyboard::payload_is_dangerous("an evil thing here").as_deref(), Some("evil thing"));
    }
}
