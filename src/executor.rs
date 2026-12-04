//! Runs queued commands on the VM. Port of executor_loop, run_cmd_worker, _run_watched,
//! _vm_is_running, _vm_is_running_blocking, _maint_messages and _maint_who.

use crate::app::App;
use crate::keyboard::{parse_xy, safe_int, safe_int_or, scancode, wait_seconds};
use crate::logging::{console_log, dbg, log_crash, plog, plog_throttled, run_capture};
use crate::state::{now_f, STATS};
use crate::vbox;
use crate::vminput::break_codes;
use rand::Rng;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// Windows Run box stops at ~259 characters; longer `!run` goes through a cmd window.
pub const RUN_BOX_MAX: usize = 240;

const MAINTENANCE: &[&str] = &["startvm", "revert", "restartvm", "shutdown", "changevm", "fixvm", "forcefixvm", "makesnapshot", "remake2"];

/// (start, done, failed) texts for the VM status banner and Discord.
pub fn maint_messages(base: &str) -> (String, String, String) {
    let t = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    match base {
        "revert" => t("Reverting!", "Reverted Successfully!", "Revert Failed :("),
        "restartvm" => t("Restarting VM...", "Restarted VM!", "Restart Failed :("),
        "startvm" => t("Starting VM...", "Started VM!", "Start VM Failed :("),
        "shutdown" => t("Shutting Down VM...", "VM Shut Down!", "Shutdown Failed :("),
        "changevm" => t("Switching VM...", "Switched VM!", "Switch VM Failed :("),
        "fixvm" => t("Fixing VM...", "Fixed VM!", "Fix VM Failed :("),
        "forcefixvm" => t("Force Fixing VM...", "Fixed VM!", "Force Fix Failed :("),
        "makesnapshot" => t("Taking Snapshot...", "Snapshot Saved!", "Snapshot Failed :("),
        "remake2" => t("Rebuilding Snapshot...", "Snapshot Rebuilt!", "Rebuild Failed :("),
        _ => (format!("Running {base}..."), format!("{base} Done!"), format!("{base} Failed :(")),
    }
}

/// "vote passed", "auto recovery", "by <name>" or "" for internal users.
pub fn maint_who(user: &str) -> String {
    let u = user.trim();
    if u == "vote_passed" {
        return "vote passed".into();
    }
    if u == "[watchdog]" {
        return "auto recovery".into();
    }
    if u.is_empty() || u.starts_with('[') {
        return String::new();
    }
    let u = u.strip_prefix("dc_").unwrap_or(u);
    format!("by {}", u.trim_start_matches('@'))
}

fn delay(app: &App, key: &str, dflt: f64) -> f64 {
    let v = app.cfg.read().f64(key, dflt);
    if v.is_nan() { dflt } else { v.clamp(0.0, 2.0) }
}

fn sleep_s(s: f64) {
    if s > 0.0 {
        std::thread::sleep(Duration::from_secs_f64(s));
    }
}

fn sc(name: &str) -> Vec<u32> {
    scancode(name).cloned().unwrap_or_default()
}

impl App {
    pub fn vm_is_running(&self) -> bool {
        if let Some((t, r)) = self.st.lock().vmrun_cache {
            if now_f() - t < 3.0 {
                return r;
            }
        }
        self.vm_is_running_blocking()
    }

    pub fn vm_is_running_blocking(&self) -> bool {
        let prev = self.st.lock().vmrun_cache;
        let t0 = now_f();
        let backend = self.st.lock().backend.clone();
        let vm = vbox::vm_name();
        let r = if backend == "vmware" {
            match self.vmware_is_running() {
                Ok(r) => r,
                Err(e) => {
                    plog_throttled("vmstate", "VM", &format!("vmware is_running check failed: {e}"), 60.0, true);
                    false
                }
            }
        } else {
            match run_capture(&[vbox::vbox_manage_cmd(), "list".into(), "runningvms".into()], Duration::from_secs(4)) {
                Some(res) => res.stdout.contains(&format!("\"{vm}\"")),
                None => {
                    plog_throttled("vmstate", "VM", "VBoxManage list runningvms timed out (4s) - VBoxSVC busy or hung", 20.0, true);
                    return prev.map(|p| p.1).unwrap_or(false);
                }
            }
        };
        self.st.lock().vmrun_cache = Some((now_f(), r));
        let el = now_f() - t0;
        if prev.map(|p| p.1 != r).unwrap_or(true) {
            plog("VM", format!("vm '{vm}' state -> {} (checked in {:.0}ms via {backend})", if r { "RUNNING" } else { "STOPPED" }, el * 1000.0));
        } else if el > 3.0 {
            plog("VM", format!("vm state check was slow: {el:.1}s"));
        }
        r
    }

    /// Run one command on the VM. Errors are counted and logged (at most every 8 s).
    pub fn run_cmd_worker(&self, cmd: &str, arg: &str, user: &str) {
        let display = format!("{cmd} {arg}").trim().to_string();
        let backend = self.st.lock().backend.clone();
        if backend == "vmware" {
            match self.vmware_exec(cmd, arg) {
                Ok(()) => self.st.lock().last_cmd_ok_t = now_f(),
                Err(e) => {
                    STATS.failed.fetch_add(1, Ordering::Relaxed);
                    let mut st = self.st.lock();
                    if now_f() - st.last_vmw_err_t > 8.0 {
                        st.last_vmw_err_t = now_f();
                        drop(st);
                        console_log("ERROR", &format!("vmware cmd '{display}' failed: {e}"));
                    }
                }
            }
            return;
        }
        let (pico_on, pico_target) = { let st = self.st.lock(); (st.pico_enabled, st.pico_target.clone()) };
        if pico_on && self.pico_connected() && (pico_target == "pico" || pico_target == "both") {
            if let Err(e) = self.pico_dispatch(cmd, arg) {
                console_log("ERROR", &format!("pico dispatch failed: {e}"));
            }
            if pico_target == "pico" {
                return;
            }
        }
        match self.run_cmd_inner(cmd, arg, user) {
            Ok(()) => {
                let mut st = self.st.lock();
                st.last_cmd_ok_t = now_f();
                st.efail_count = 0;
                st.consecutive_failures = 0;
                st.watchdog_action_level = 0;
            }
            Err(e) => {
                STATS.failed.fetch_add(1, Ordering::Relaxed);
                self.flag_com_error(&e);
                let mut st = self.st.lock();
                if now_f() - st.last_cmd_err_t > 8.0 {
                    st.last_cmd_err_t = now_f();
                    drop(st);
                    console_log("ERROR", &format!("cmd '{display}' failed: {e}"));
                }
            }
        }
    }

    fn run_cmd_inner(&self, cmd: &str, arg: &str, user: &str) -> Result<(), String> {
        let ultra = self.st.lock().ultra_speed;
        let key_delay = if ultra { 0.0 } else { delay(self, "key_delay", 0.015) };
        let type_delay = if ultra { 0.0 } else { delay(self, "typing_speed", 0.015) };
        let td = type_delay.max(0.006);
        let base = cmd.strip_prefix('!').unwrap_or(cmd);
        let mut arg = arg.to_string();
        let key = || scancode(arg.to_lowercase().trim()).cloned();
        match base {
            "type" | "send" => {
                if arg.chars().count() > 4000 {
                    arg = arg.chars().take(4000).collect();
                    self.log("[system]", "[warn] input truncated to 4000 chars.", "sysmsg");
                }
                self.vb_type(&arg, td);
                if base == "send" {
                    sleep_s(key_delay.max(0.05));
                    let enter = sc("enter");
                    if self.cli_input() {
                        self.cli_put_scancodes(&enter);
                        self.cli_put_scancodes(&break_codes(&enter));
                    } else {
                        self.tap(&enter);
                    }
                }
            }
            "key" => {
                if let Some(s) = key() {
                    self.tap(&s);
                }
            }
            "keydown" => {
                if let Some(s) = key() {
                    self.press(&s);
                }
            }
            "keyup" => {
                if let Some(s) = key() {
                    self.release(&s);
                }
            }
            "combo" => {
                let seqs: Vec<Vec<u32>> = arg
                    .replace(' ', "+")
                    .split('+')
                    .map(|k| k.trim().to_lowercase())
                    .filter(|k| !k.is_empty())
                    .filter_map(|k| scancode(&k).cloned().filter(|s| !s.is_empty()))
                    .collect();
                for s in &seqs {
                    self.press(s);
                }
                sleep_s(key_delay);
                for s in seqs.iter().rev() {
                    self.release(s);
                }
            }
            "click" | "lclick" => self.mouse_click(1, safe_int_or(&arg, 1, Some(1), Some(20)))?,
            "rclick" => self.mouse_click(2, safe_int_or(&arg, 1, Some(1), Some(20)))?,
            "mclick" => self.mouse_click(4, 1)?,
            "move" => {
                let p: Vec<&str> = arg.split_whitespace().collect();
                if p.len() == 2 {
                    let d = p[0].to_lowercase();
                    let amt = safe_int(p[1], Some(-5000), Some(5000));
                    if matches!(d.as_str(), "left" | "right" | "up" | "down") {
                        if let Some(a) = amt {
                            let dx = match d.as_str() { "left" => -a, "right" => a, _ => 0 };
                            let dy = match d.as_str() { "up" => -a, "down" => a, _ => 0 };
                            self.mouse_event(dx, dy, 0, 0)?;
                        }
                    } else if let Some((x, y)) = parse_xy(&arg, -5000, 5000) {
                        self.mouse_event(x, y, 0, 0)?;
                    }
                }
            }
            "abs" => {
                if let Some((x, y)) = parse_xy(&arg, 0, 16384) {
                    self.mouse_abs(x, y, 0)?;
                }
            }
            "scroll" => self.mouse_event(0, 0, safe_int_or(&arg, -1, Some(-20), Some(20)), 0)?,
            "drag" => {
                if let Some((x, y)) = parse_xy(&arg, -5000, 5000) {
                    self.mouse_drag(x, y)?;
                }
            }
            "run" if arg.chars().count() > RUN_BOX_MAX => {
                plog("TYPE", format!("!run is {} chars - the Windows Run box stops at ~259, sending it through a cmd window instead", arg.chars().count()));
                return self.run_cmd_inner("cmd", &arg, user);
            }
            "run" | "cmd" => {
                self.release_all_mods();
                let (lw, rk) = (sc("lwin"), sc("r"));
                let mut seq = lw.clone();
                seq.extend(&rk);
                seq.extend(break_codes(&rk));
                seq.extend(break_codes(&lw));
                self.send_scancodes(&seq);
                sleep_s(0.7);
                if base == "cmd" {
                    self.vb_type("cmd", td);
                    self.tap(&sc("enter"));
                    sleep_s(1.2);
                }
                self.vb_type(&arg, td);
                sleep_s(0.2);
                self.tap(&sc("enter"));
            }
            "roll" => {
                let n = rand::thread_rng().gen_range(1..=100);
                self.log("[system]", &format!("{user} rolled {n}!"), "sysmsg");
            }
            "coinflip" => {
                let side = if rand::thread_rng().gen_bool(0.5) { "heads" } else { "tails" };
                self.log("[system]", &format!("{user} flipped {side}!"), "sysmsg");
            }
            "volumeup" | "volumedown" => {
                let seq = sc(if base == "volumeup" { "vol_up" } else { "vol_down" });
                let t = arg.trim();
                let reps = if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) { t.parse::<i64>().unwrap_or(1) } else { 1 };
                for _ in 0..reps.clamp(1, 50) {
                    self.tap(&seq);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// VMware: run with a time limit; on timeout drop the VNC session so the next command recovers.
    pub fn run_watched(self: &Arc<Self>, cmd: &str, arg: &str, user: &str, timeout: Option<f64>) {
        let timeout = timeout.unwrap_or_else(|| {
            let settle = { let v = self.cfg.read().f64("vmware_settle", 1.0); if v == 0.0 { 1.0 } else { v } };
            (45.0 + arg.chars().count() as f64 * 0.12 * settle.max(1.0)).min(900.0)
        });
        let (tx, rx) = crossbeam_channel::bounded::<()>(1);
        let me = self.clone();
        let (c, a, u) = (cmd.to_string(), arg.to_string(), user.to_string());
        let _ = std::thread::Builder::new().name("cmd-worker".into()).spawn(move || {
            me.run_cmd_worker(&c, &a, &u);
            let _ = tx.send(());
        });
        let end = now_f() + timeout;
        loop {
            if rx.recv_timeout(Duration::from_secs(1)).is_ok() {
                return;
            }
            self.executor_tick();
            if now_f() >= end || !self.running() {
                break;
            }
        }
        let short: String = arg.chars().take(30).collect();
        plog("EXEC", format!("'{cmd} {short}' still running after {timeout:.0}s - dropping the vnc session"));
        dbg("exec", &format!("command '{cmd} {short}' exceeded {timeout}s - dropping vnc session"));
        self.log("[system]", &format!("[warn] '{cmd}' took too long; recovering."), "sysmsg");
        self.vmware_disconnect();
    }

    fn exec_done(&self, current: &str) {
        self.st.lock().exec_current = current.into();
    }

    /// The command executor. Runs until the app stops or a newer executor takes over.
    pub fn executor_loop(self: &Arc<Self>, thread_id: u64) {
        while self.running() && self.st.lock().executor_id == thread_id {
            self.executor_tick();
            let finished = {
                let mut st = self.st.lock();
                st.exec_user = None;
                st.exec_done.take()
            };
            if let Some((c, a, u)) = finished {
                self.discord_press(&c, &a, &u);
            }
            let Some(action) = self.cmd_queue.get(Some(Duration::from_millis(500))) else { continue };
            let (cmd, arg, user) = (action.cmd, action.arg, action.user);
            self.st.lock().exec_user = Some(user.clone());
            if cmd == "__wait__" {
                let w = wait_seconds(&arg, 0.5, 30.0);
                dbg("exec", &format!("wait {w}s"));
                self.exec_done(&format!("wait {w}s"));
                let end = now_f() + w;
                while now_f() < end && self.running() {
                    self.executor_tick();
                    sleep_s((end - now_f()).clamp(0.0, 0.2));
                }
                self.exec_done("");
                continue;
            }
            let short: String = arg.chars().take(40).collect();
            let started = now_f();
            {
                let mut st = self.st.lock();
                st.exec_current = format!("{cmd} {short}");
                st.exec_started = started;
                st.exec_done = Some((cmd.clone(), arg.clone(), user.clone()));
            }
            self.ai_on_exec(&cmd, &arg, &user);
            let a60: String = arg.chars().take(60).collect();
            plog("EXEC", format!("> {cmd} {a60:?} from {user}  (left in queue={})", self.cmd_queue.qsize()));
            dbg("exec", &format!("START {cmd} {a60:?} from {user} (queue={})", self.cmd_queue.qsize()));
            let p = self.prefix();
            let mut base = cmd.to_lowercase();
            if let Some(b) = base.strip_prefix(&p) {
                base = b.to_string();
            }
            let base = base.strip_prefix('!').unwrap_or(&base).to_string();
            if MAINTENANCE.contains(&base.as_str()) {
                self.st.lock().exec_done = None;
                let (start_msg, done_msg, fail_msg) = maint_messages(&base);
                if !start_msg.is_empty() {
                    self.discord_maint(&start_msg, false);
                }
                plog("EXEC", format!("maintenance action {base} starting"));
                let ok = self.do_vm_maintenance(&base, &arg, &user);
                plog("EXEC", format!("maintenance action {base} finished in {:.1}s", now_f() - started));
                self.discord_maint(if ok { &done_msg } else { &fail_msg }, ok);
                self.exec_done("");
                continue;
            }
            let (maint, pico_on, pico_target, backend) = {
                let st = self.st.lock();
                (st.vm_maintenance, st.pico_enabled, st.pico_target.clone(), st.backend.clone())
            };
            if maint {
                plog("EXEC", format!("skipped {cmd} - vm maintenance in progress"));
                self.exec_done("");
                continue;
            }
            if pico_on && pico_target == "pico" {
                if self.pico_connected() {
                    self.run_cmd_worker(&cmd, &arg, &user);
                }
                self.exec_done("");
                continue;
            }
            let took = |tag: &str| {
                let el = now_f() - started;
                plog("EXEC", format!("< {cmd} done in {:.0}ms{tag}{}", el * 1000.0, if el > 5.0 { "  (SLOW)" } else { "" }));
            };
            if backend == "vmware" {
                self.run_watched(&cmd, &arg, &user, None);
                took("");
                self.exec_done("");
                continue;
            }
            if !self.vm_is_running() {
                plog_throttled("exec-novm", "EXEC", &format!("skipping commands - vm is not running (last: {cmd})"), 15.0, false);
                self.exec_done("");
                continue;
            }
            if self.cli_input() {
                self.run_cmd_worker(&cmd, &arg, &user);
                took(" (cli)");
                self.exec_done("");
                continue;
            }
            // COM path (not reached until the COM session is ported: cli_input() is always true)
            if !self.ensure_com_session() {
                plog("EXEC", format!("skipped {cmd} - no COM session to the vm (will retry session)"));
                self.st.lock().force_session_refresh = true;
                sleep_s(0.2);
                self.exec_done("");
                continue;
            }
            self.run_cmd_worker(&cmd, &arg, &user);
            took("");
            dbg("exec", &format!("DONE  {cmd} in {:.0}ms", (now_f() - started) * 1000.0));
            self.exec_done("");
            self.st.lock().exec_err_streak = 0;
        }
    }

    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Start a new executor thread; any older one stops at its next loop.
    pub fn start_executor(self: &Arc<Self>) -> u64 {
        let id = {
            let mut st = self.st.lock();
            st.executor_id += 1;
            st.executor_id
        };
        let me = self.clone();
        let _ = std::thread::Builder::new().name(format!("executor-{id}")).spawn(move || {
            // Python catches every error inside the loop body; a Rust panic here is a bug,
            // so log it as a crash and restart the loop like the Python handler keeps going.
            loop {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.executor_loop(id)));
                match r {
                    Ok(()) => break,
                    Err(e) => {
                        let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                        let cur = me.st.lock().exec_current.clone();
                        log_crash(&format!("executor '{cur}'"), &msg);
                        console_log("ERROR", &format!("executor loop error: {msg}"));
                        me.st.lock().force_session_refresh = true;
                        sleep_s(0.5);
                    }
                }
            }
        });
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maint_text() {
        assert_eq!(maint_who("vote_passed"), "vote passed");
        assert_eq!(maint_who("dc_@Bob"), "by Bob");
        assert_eq!(maint_who("[console]"), "");
        assert_eq!(maint_messages("revert").0, "Reverting!");
        assert_eq!(maint_messages("xyz").2, "xyz Failed :(");
    }
}
