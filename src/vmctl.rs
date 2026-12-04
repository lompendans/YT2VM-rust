//! VM power, recovery and switching. Port of _do_vm_maintenance (+ _run, _inner),
//! _changevm_cross, _start_vm_safely, _vmware_wait_running/_ready, _teardown_com_session,
//! _vbox_pids, _kill_vbox_global, _kill_vbox_tasks, _dismiss_crash_dialogs (+ _linux),
//! _crash_dialog_watcher, _vm_state, _escalate_recovery, _idle, vm_health_watchdog,
//! _flag_com_error, _pick_switch, _apply_switch, _advance_vm_state, switch_backend,
//! set_backend, _vmware, _vmware_exec, _vnc_status_work, _capture_vm_png, _relaunch_self,
//! hard_watchdog_loop.

use crate::app::{Action, App, UiEvent};
use crate::keyboard::{parse_xy, safe_int, safe_int_or};
use crate::logging::{console_log, dbg, dbg_err, log_crash, out_flush, plog, run_capture, trace};
use crate::obs::{scene_changevm, scene_error, scene_main, scene_revert, scene_starting, set_obs_scene};
use crate::state::{now_f, set_vm_status};
use crate::vbox::{self, get_vbox_snapshots, run_vbox, LAST_LOCK_ERR};
use crate::vmware::VMwareController;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn sleep(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s.max(0.0)));
}

fn run(args: &[&str], secs: u64) -> Option<crate::logging::RunResult> {
    run_capture(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Duration::from_secs(secs))
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(f);
}

impl App {
    fn vm(&self) -> String {
        vbox::vm_name()
    }

    fn backend(&self) -> String {
        self.st.lock().backend.clone()
    }

    fn strip_action(&self, action: &str) -> String {
        let mut act = action.to_lowercase();
        let p = self.prefix();
        if let Some(a) = act.strip_prefix(&p) {
            act = a.to_string();
        }
        act.trim_start_matches('!').to_string()
    }

    /// "running", "poweroff", "aborted", "paused", "saved", ... or "unknown".
    pub fn vm_state(&self) -> String {
        if self.backend() == "vmware" {
            return if self.vmware().is_running() { "running".into() } else { "poweroff".into() };
        }
        let r = run_capture(&[vbox::vbox_manage_cmd(), "showvminfo".into(), self.vm(), "--machinereadable".into()], Duration::from_secs(5));
        if let Some(r) = r {
            for line in r.stdout.lines() {
                if let Some(v) = line.strip_prefix("VMState=") {
                    return v.trim().trim_matches('"').to_lowercase();
                }
            }
        }
        "unknown".into()
    }

    /// Python `self._vmware()`: the controller, created on first use and synced with the settings.
    pub fn vmware(&self) -> Arc<VMwareController> {
        let (vmx, port, pw, keymap, vmrun_default) = {
            let st = self.st.lock();
            (st.vmx_path.clone(), st.vnc_port, st.vnc_password.clone(), st.vnc_keymap.clone(), st.vmrun_path.clone())
        };
        let (vmrun, host, auto_kill, layout, cfg) = {
            let c = self.cfg.read();
            (c.str("vmrun_path", &vmrun_default), c.str("vnc_host", "127.0.0.1"), c.bool("auto_kill_vnc", true), c.str("keyboard_layout", &vbox::keyboard_layout()), c.0.clone())
        };
        let mut slot = self.vmware.lock();
        let fresh = slot.is_none();
        let v = slot.get_or_insert_with(|| Arc::new(VMwareController::new(&vmrun, &vmx, &host, port, &pw, &keymap))).clone();
        drop(slot);
        v.with(|s| {
            s.auto_kill_squatters = auto_kill;
            if !fresh {
                s.vmx = vmx;
                s.vmrun_path = vmrun;
                s.port = port;
                s.host = if host.is_empty() { "127.0.0.1".into() } else { host };
                s.password = pw;
                s.keymap = keymap;
            }
            s.guest_layout = if layout.is_empty() { "US".into() } else { layout.to_uppercase() };
            s.cfg = cfg;
        });
        v
    }

    pub fn vmware_is_running(&self) -> Result<bool, String> {
        Ok(self.vmware().is_running())
    }

    pub fn vmware_disconnect(&self) {
        self.vmware().disconnect();
    }

    pub fn vmware_wait_running(&self, want: bool, timeout: f64) -> bool {
        let vm = self.vmware();
        let t0 = now_f();
        while now_f() - t0 < timeout {
            if vm.is_running() == want {
                dbg("vmware", &format!("vm reached running={} in {:.0}s", if want { "True" } else { "False" }, now_f() - t0));
                return true;
            }
            sleep(2.0);
        }
        dbg("vmware", &format!("timeout waiting for running={}", if want { "True" } else { "False" }));
        false
    }

    pub fn vmware_wait_ready(&self, timeout: f64) -> bool {
        let vm = self.vmware();
        let t0 = now_f();
        sleep(3.0);
        while now_f() - t0 < timeout {
            if vm.connect() {
                dbg("vmware", &format!("vnc ready (guest accepting input) in {:.0}s", now_f() - t0));
                self.st.lock().vm_start_time = now_f();
                return true;
            }
            sleep(2.0);
        }
        dbg("vmware", "vnc did not become ready in time (vm may still be booting)");
        false
    }

    pub fn start_vm_safely(&self) -> bool {
        if self.cfg.read().bool("enable_starting_scene", true) {
            set_obs_scene(&scene_starting());
        }
        let vm = self.vm();
        dbg("vm", &format!("starting {vm} via {}", vbox::vbox_manage_cmd()));
        self.log("[system]", &format!("[debug] executing startvm for {vm}..."), "sysmsg");
        let mut success = false;
        for _attempt in 0..5 {
            self.st.lock().vm_start_time = now_f();
            if self.vm_is_running() {
                success = true;
                break;
            }
            let res = run_capture(&[vbox::vbox_manage_cmd(), "startvm".into(), vm.clone(), "--type".into(), "gui".into()], Duration::from_secs(60));
            let Some(res) = res else {
                self.log("[system]", "[warn] startvm command timed out. killing + retrying...", "sysmsg");
                self.kill_vbox_tasks();
                continue;
            };
            let err_text = res.stderr.trim().to_string();
            let low = err_text.to_lowercase();
            if low.contains("vboxhardening") || low.contains("supr3hardened") {
                self.log("[system]", "[error] virtualbox hardening error! reboot pc.", "err");
                console_log("ERROR", &format!("hardening error: {err_text}"));
                break;
            }
            let mut confirmed = false;
            for _ in 0..40 {
                if self.vm_is_running() {
                    confirmed = true;
                    break;
                }
                sleep(0.5);
            }
            if confirmed {
                sleep(1.5);
                if self.vm_is_running() {
                    success = true;
                    self.log("[system]", "[debug] vm confirmed running.", "sysmsg");
                    break;
                }
                self.log("[system]", "[warn] vm started then vanished. cleaning up + retry...", "sysmsg");
            } else {
                self.log("[system]", &format!("[warn] startvm reported code {} but vm never appeared. retrying... {}", res.code, err_text.chars().take(100).collect::<String>()), "sysmsg");
            }
            self.kill_vbox_tasks();
            let _ = run_capture(&[vbox::vbox_manage_cmd(), "discardstate".into(), vm.clone()], Duration::from_secs(15));
            sleep(1.0);
        }
        if !success {
            self.log("[system]", "[error] vm failed to start after all retries! escalating.", "err");
            set_obs_scene(&scene_error());
        }
        self.st.lock().vm_start_time = now_f();
        success
    }

    /// Runs a maintenance action, keeping the VM status banner up to date. Returns success.
    pub fn do_vm_maintenance(&self, action: &str, arg: &str, user: &str) -> bool {
        let act = self.strip_action(action);
        let (start_msg, done_msg, fail_msg) = crate::executor::maint_messages(&act);
        let sub = crate::executor::maint_who(user);
        set_vm_status(&start_msg, "busy", &sub, &act);
        let ok = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.do_vm_maintenance_run(action, arg, user))) {
            Ok(ok) => ok,
            Err(e) => {
                let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                log_crash(&format!("vm maintenance {act}"), &m);
                self.log("[system]", &format!("[error] {act} crashed: {m}"), "err");
                false
            }
        };
        set_vm_status(if ok { &done_msg } else { &fail_msg }, if ok { "ok" } else { "err" }, &sub, &act);
        plog("VM", format!("{act} {} ({})", if ok { "succeeded" } else { "FAILED" }, if sub.is_empty() { user } else { &sub }));
        ok
    }

    fn do_vm_maintenance_run(&self, action: &str, arg: &str, user: &str) -> bool {
        let act = self.strip_action(action);
        let mut arg = arg.to_string();
        if act == "changevm" {
            let (tgt, snap) = arg.split_once('\0').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((arg.clone(), String::new()));
            let pick = self.pick_switch(if tgt.is_empty() { None } else { Some(&tgt) });
            if let Some(p) = &pick {
                if *p != self.vm() && self.vm_program(p) != self.backend() {
                    return self.changevm_cross(p, &snap, user);
                }
            }
            arg = format!("{}\0{snap}", pick.unwrap_or_else(|| self.vm()));
        }
        if self.backend() == "vmware" {
            return self.do_vm_maintenance_inner(action, &arg, user);
        }
        LAST_LOCK_ERR.store(false, Ordering::SeqCst);
        let mut ok = self.do_vm_maintenance_inner(action, &arg, user);
        let state = self.vm_state();
        if LAST_LOCK_ERR.load(Ordering::SeqCst) || (!ok && (state == "aborted" || state == "unknown")) || state == "aborted" {
            self.log("[system]", "[warn] VM session is LOCKED - killing all VirtualBox processes and retrying...", "sysmsg");
            dbg("recovery", &format!("lock detected on '{action}' (locked={}, state={state}) - full kill + retry", if LAST_LOCK_ERR.load(Ordering::SeqCst) { "True" } else { "False" }));
            self.kill_vbox_tasks();
            self.kill_vbox_global();
            self.dismiss_crash_dialogs();
            sleep(2.0);
            let s = self.vm_state();
            if s == "aborted" || s == "saved" {
                run_vbox(&["discardstate", &self.vm()], 20);
            }
            LAST_LOCK_ERR.store(false, Ordering::SeqCst);
            self.log("[system]", &format!("retrying '{action}' after unlock..."), "sysmsg");
            ok = self.do_vm_maintenance_inner(action, &arg, user);
        }
        ok
    }

    fn restore_snapshot_retry(&self, snap: &str) {
        for _ in 0..3 {
            if run_vbox(&["snapshot", &self.vm(), "restore", snap], 45).map(|r| r.code == 0).unwrap_or(false) {
                break;
            }
            self.kill_vbox_tasks();
            sleep(2.0);
        }
    }

    fn changevm_cross(&self, pick: &str, snap: &str, user: &str) -> bool {
        let old_be = self.backend();
        let new_be = self.vm_program(pick);
        let old_name = self.vm();
        {
            let mut st = self.st.lock();
            st.vm_maintenance = true;
            st.maint_start_t = now_f();
        }
        self.clear_votes();
        self.clear_commands();
        let ok = (|| {
            set_obs_scene(&scene_changevm());
            self.log("[system]", &format!("switching {old_name} ({old_be}) -> {pick} ({new_be})..."), "sysmsg");
            plog("VM", format!("cross-program switch {old_name} [{old_be}] -> {pick} [{new_be}] by {user}"));
            if old_be == "vmware" {
                let vm = self.vmware();
                if vm.is_running() {
                    vm.stop(false);
                    if !self.vmware_wait_running(false, 40.0) {
                        vm.stop(true);
                        self.vmware_wait_running(false, 20.0);
                    }
                }
                vm.disconnect();
            } else {
                self.teardown_com_session();
                if self.vm_is_running_blocking() {
                    run_vbox(&["controlvm", &old_name, "poweroff"], 20);
                    sleep(2.0);
                }
            }
            if !self.apply_switch(pick, snap) {
                self.log("[system]", &format!("[error] couldn't switch to {pick}."), "err");
                return false;
            }
            self.st.lock().vmrun_cache = None;
            self.ui(UiEvent::Call("_update_vm_label".into()));
            let cur = self.st.lock().current_snapshot.clone();
            let ok = if new_be == "vmware" {
                let vm = self.vmware();
                if !cur.is_empty() {
                    vm.revert_snapshot(&cur);
                    sleep(2.0);
                }
                vm.start(true);
                let ok = self.vmware_wait_running(true, 90.0);
                if ok {
                    self.vmware_wait_ready(60.0);
                    vm.connect();
                }
                ok
            } else {
                let _g = self.maintenance_lock.lock();
                if !cur.is_empty() {
                    self.restore_snapshot_retry(&cur);
                }
                self.start_vm_safely()
            };
            if ok {
                let mut st = self.st.lock();
                st.os_last_switch = now_f();
                st.consecutive_failures = 0;
                st.last_success_time = now_f();
                drop(st);
                set_obs_scene(&scene_main());
                self.log("[system]", &format!("now running {pick} on {new_be}."), "sysmsg");
            } else {
                set_obs_scene(&scene_error());
                self.log("[system]", &format!("[error] {pick} didn't start on {new_be}."), "err");
            }
            ok
        })();
        self.st.lock().vm_maintenance = false;
        ok
    }

    fn do_vm_maintenance_inner(&self, action: &str, arg: &str, user: &str) -> bool {
        let action = action.to_lowercase();
        dbg("vm", &format!("maintenance '{action}' requested by {user}"));
        let action = self.strip_action(&action);
        if self.backend() == "vmware" {
            return self.vmware_maintenance(&action, arg);
        }
        let _g = self.maintenance_lock.lock();
        {
            let mut st = self.st.lock();
            st.maintenance_gen += 1;
            st.vm_maintenance = true;
            st.maint_start_t = now_f();
        }
        self.clear_votes();
        self.clear_commands();
        self.teardown_com_session();
        let vm = self.vm();
        let cur_snap = || self.st.lock().current_snapshot.clone();
        let ok = match action.as_str() {
            "startvm" => self.start_vm_safely(),
            "restartvm" | "fixvm" | "forcefixvm" => {
                self.log("[system]", &format!("[debug] {action} for {vm}..."), "sysmsg");
                if self.cfg.read().bool("enable_starting_scene", true) {
                    set_obs_scene(&scene_starting());
                }
                self.kill_vbox_tasks();
                run_vbox(&["controlvm", &vm, "poweroff"], 20);
                sleep(2.0);
                self.start_vm_safely()
            }
            "shutdown" => {
                self.log("[system]", &format!("[debug] shutting down {vm}..."), "sysmsg");
                run_vbox(&["controlvm", &vm, "acpipowerbutton"], 15);
                sleep(8.0);
                if self.vm_is_running() {
                    run_vbox(&["controlvm", &vm, "poweroff"], 20);
                    sleep(2.0);
                }
                !self.vm_is_running()
            }
            "revert" => {
                self.log("[system]", &format!("[debug] reverting {vm} to snapshot {}...", cur_snap()), "sysmsg");
                set_obs_scene(&scene_revert());
                self.kill_vbox_tasks();
                if self.vm_is_running() {
                    run_vbox(&["controlvm", &vm, "poweroff"], 20);
                    sleep(2.0);
                }
                let mut restored = false;
                for _ in 0..3 {
                    let snap = cur_snap();
                    let r = if !snap.is_empty() { run_vbox(&["snapshot", &vm, "restore", &snap], 45) } else { run_vbox(&["snapshot", &vm, "restorecurrent"], 45) };
                    if r.map(|r| r.code == 0).unwrap_or(false) {
                        restored = true;
                        break;
                    }
                    self.log("[system]", "[warn] snapshot restore failed, retrying...", "sysmsg");
                    self.kill_vbox_tasks();
                    sleep(2.0);
                }
                if !restored {
                    self.log("[system]", "[error] the snapshot couldn't be restored 3 times - starting the VM as it is.", "err");
                }
                self.start_vm_safely() && restored
            }
            "changevm" => {
                let (tgt, snap) = arg.split_once('\0').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((arg.to_string(), String::new()));
                let pick = self.pick_switch(if tgt.is_empty() { None } else { Some(&tgt) });
                match pick {
                    Some(p) if p != vm => {
                        set_obs_scene(&scene_changevm());
                        self.log("[system]", &format!("switching {vm} -> {p}..."), "sysmsg");
                        self.kill_vbox_tasks();
                        if self.vm_is_running() {
                            run_vbox(&["controlvm", &vm, "poweroff"], 20);
                            sleep(2.0);
                        }
                        self.apply_switch(&p, &snap);
                        self.ui(UiEvent::Call("_update_vm_label".into()));
                        let s = cur_snap();
                        if !s.is_empty() {
                            self.restore_snapshot_retry(&s);
                        }
                        let ok = self.start_vm_safely();
                        if ok {
                            self.st.lock().os_last_switch = now_f();
                        }
                        ok
                    }
                    _ => self.vm_is_running() || self.start_vm_safely(),
                }
            }
            "makesnapshot" => {
                let snap_name = if arg.trim().is_empty() { format!("chatsnap_{}", now_f() as i64) } else { arg.trim().to_string() };
                let ok = run_vbox(&["snapshot", &vm, "take", &snap_name], 45).map(|r| r.code == 0).unwrap_or(false);
                if ok {
                    self.st.lock().current_snapshot = snap_name.clone();
                    if let Err(e) = std::fs::write(crate::paths::snap_file(), &snap_name) {
                        trace("ChatPlaysApp._do_vm_maintenance_inner", &e);
                    }
                    self.log("[system]", &format!("[debug] snapshot '{snap_name}' created."), "sysmsg");
                } else {
                    self.log("[system]", &format!("[error] snapshot '{snap_name}' failed."), "err");
                }
                ok
            }
            "remake2" => {
                set_obs_scene(&scene_revert());
                self.kill_vbox_tasks();
                if self.vm_is_running() {
                    run_vbox(&["controlvm", &vm, "poweroff"], 20);
                    sleep(2.0);
                }
                let snap = cur_snap();
                let restored = snap.is_empty() || run_vbox(&["snapshot", &vm, "restore", &snap], 45).map(|r| r.code == 0).unwrap_or(false);
                self.start_vm_safely() && restored
            }
            _ => {
                self.log("[system]", &format!("[warn] unknown maintenance action: {action}"), "sysmsg");
                false
            }
        };
        if action != "shutdown" && action != "makesnapshot" {
            if ok && self.vm_is_running() {
                set_obs_scene(&scene_main());
                let mut st = self.st.lock();
                st.consecutive_failures = 0;
                st.last_success_time = now_f();
            } else {
                self.log("[system]", &format!("[error] {action} did not leave a running vm! error scene set."), "err");
                set_obs_scene(&scene_error());
                self.st.lock().consecutive_failures += 1;
            }
        }
        self.st.lock().vm_maintenance = false;
        ok
    }

    fn vmware_maintenance(&self, action: &str, arg: &str) -> bool {
        let mut vm = self.vmware();
        {
            let mut st = self.st.lock();
            st.vm_maintenance = true;
            st.maint_start_t = now_f();
        }
        let mut ok = true;
        match action {
            "startvm" => {
                set_obs_scene(&scene_starting());
                self.log("[system]", "starting vmware vm...", "sysmsg");
                vm.start(true);
                if self.vmware_wait_running(true, 90.0) {
                    self.vmware_wait_ready(60.0);
                    set_obs_scene(&scene_main());
                    self.log("[system]", "vmware vm is up and ready.", "sysmsg");
                } else {
                    ok = false;
                    set_obs_scene(&scene_error());
                    self.log("[system]", "[error] vmware vm did not start in time.", "err");
                }
            }
            "restartvm" | "fixvm" | "forcefixvm" => {
                set_obs_scene(&scene_starting());
                self.log("[system]", "restarting vmware vm...", "sysmsg");
                vm.reset(true);
                sleep(3.0);
                if self.vmware_wait_running(true, 90.0) {
                    self.vmware_wait_ready(60.0);
                    set_obs_scene(&scene_main());
                    self.log("[system]", "vmware vm back up.", "sysmsg");
                } else {
                    ok = false;
                    set_obs_scene(&scene_error());
                    self.log("[system]", "[error] vmware vm did not come back after the restart.", "err");
                }
            }
            "shutdown" => {
                vm.stop(false);
                ok = self.vmware_wait_running(false, 40.0);
                if !ok {
                    vm.stop(true);
                    ok = self.vmware_wait_running(false, 20.0);
                }
                self.log("[system]", if ok { "vmware vm stopped." } else { "[error] vmware vm didn't stop." }, if ok { "sysmsg" } else { "err" });
            }
            "revert" | "remake2" => {
                set_obs_scene(&scene_revert());
                self.log("[system]", "reverting vmware snapshot...", "sysmsg");
                let snaps = vm.list_snapshots();
                let cur = self.st.lock().current_snapshot.clone();
                let tgt = if snaps.contains(&cur) { cur } else { snaps.last().cloned().unwrap_or_default() };
                if !tgt.is_empty() {
                    let restored = vm.revert_snapshot(&tgt).map(|r| r.code == 0).unwrap_or(false);
                    if !restored {
                        self.log("[system]", &format!("[error] vmware couldn't restore '{tgt}'."), "err");
                    }
                    sleep(2.0);
                    vm.start(true);
                    if self.vmware_wait_running(true, 90.0) {
                        self.vmware_wait_ready(60.0);
                        set_obs_scene(&scene_main());
                        ok = restored;
                        if restored {
                            self.log("[system]", &format!("reverted to '{tgt}', vm ready."), "sysmsg");
                        }
                    } else {
                        ok = false;
                        set_obs_scene(&scene_error());
                    }
                } else {
                    ok = false;
                    self.log("[system]", "[warn] no vmware snapshot to revert to.", "sysmsg");
                    set_obs_scene(&scene_main());
                }
            }
            "makesnapshot" => {
                let name = if arg.trim().is_empty() { format!("chatsnap_{}", now_f() as i64) } else { arg.trim().to_string() };
                ok = vm.take_snapshot(&name).map(|r| r.code == 0).unwrap_or(false);
                self.log("[system]", &if ok { format!("vmware snapshot '{name}' taken.") } else { format!("[error] vmware snapshot '{name}' failed.") }, if ok { "sysmsg" } else { "err" });
            }
            "changevm" => {
                let (tgt, snap) = arg.split_once('\0').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((arg.to_string(), String::new()));
                let pick = self.pick_switch(if tgt.is_empty() { None } else { Some(&tgt) });
                let cur_vm = self.vm();
                if let Some(p) = pick.filter(|p| *p != cur_vm) {
                    set_obs_scene(&scene_changevm());
                    self.log("[system]", &format!("switching {cur_vm} -> {p}..."), "sysmsg");
                    vm.stop(false);
                    self.vmware_wait_running(false, 40.0);
                    if self.apply_switch(&p, &snap) {
                        self.ui(UiEvent::Call("_update_vm_label".into()));
                        vm = self.vmware();
                        let cur = self.st.lock().current_snapshot.clone();
                        if !cur.is_empty() {
                            vm.revert_snapshot(&cur);
                            sleep(2.0);
                        }
                        vm.start(true);
                        if self.vmware_wait_running(true, 90.0) {
                            self.vmware_wait_ready(60.0);
                            set_obs_scene(&scene_main());
                            self.st.lock().os_last_switch = now_f();
                            self.log("[system]", &format!("now running {p}."), "sysmsg");
                        } else {
                            set_obs_scene(&scene_error());
                            self.st.lock().vm_maintenance = false;
                            return false;
                        }
                    } else {
                        ok = false;
                    }
                }
            }
            _ => {}
        }
        if action != "shutdown" {
            vm.connect();
        }
        self.st.lock().vm_maintenance = false;
        ok
    }

    /// Drop the input session to the VM (COM in Python; in CLI mode nothing is held open).
    pub fn teardown_com_session(&self) {
        crate::vbcom::teardown();
    }

    /// PIDs of the VirtualBoxVM processes that run this VM.
    pub fn vbox_pids(&self) -> Vec<String> {
        let target = self.vm().to_lowercase();
        let mut pids = vec![];
        if !cfg!(windows) {
            if let Some(r) = run(&["pgrep", "-f", &format!("VirtualBoxVM.*{}", self.vm())], 10) {
                pids = r.stdout.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_digit())).collect();
            }
            return pids;
        }
        if let Some(r) = run(&["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='VirtualBoxVM.exe'\" | Select-Object ProcessId,CommandLine | Format-List"], 12) {
            let (mut cur_pid, mut cur_cmd) = (String::new(), String::new());
            for line in r.stdout.lines() {
                let ls = line.trim();
                let low = ls.to_lowercase();
                if low.starts_with("processid") {
                    if !cur_pid.is_empty() && !target.is_empty() && cur_cmd.to_lowercase().contains(&target) {
                        pids.push(cur_pid.clone());
                    }
                    cur_pid = ls.split_once(':').map(|x| x.1).unwrap_or(ls).chars().filter(|c| c.is_ascii_digit()).collect();
                    cur_cmd.clear();
                } else if low.starts_with("commandline") {
                    cur_cmd = ls.split_once(':').map(|x| x.1).unwrap_or(ls).to_string();
                } else if !cur_cmd.is_empty() && !ls.is_empty() {
                    cur_cmd.push(' ');
                    cur_cmd.push_str(ls);
                }
            }
            if !cur_pid.is_empty() && !target.is_empty() && cur_cmd.to_lowercase().contains(&target) {
                pids.push(cur_pid);
            }
        }
        if pids.is_empty() {
            if let Some(r) = run(&["wmic", "process", "where", "name='VirtualBoxVM.exe'", "get", "processid,commandline", "/format:list"], 12) {
                let mut block = std::collections::HashMap::<String, String>::new();
                let flush = |b: &mut std::collections::HashMap<String, String>, pids: &mut Vec<String>| {
                    let cl = b.get("commandline").cloned().unwrap_or_default().to_lowercase();
                    let pid = b.get("processid").cloned().unwrap_or_default();
                    if !target.is_empty() && cl.contains(&target) && !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) {
                        pids.push(pid);
                    }
                    b.clear();
                };
                for line in r.stdout.lines() {
                    if let Some((k, v)) = line.split_once('=') {
                        block.insert(k.trim().to_lowercase(), v.trim().to_string());
                    } else if line.trim().is_empty() && !block.is_empty() {
                        flush(&mut block, &mut pids);
                    }
                }
                if !block.is_empty() {
                    flush(&mut block, &mut pids);
                }
            }
        }
        pids.into_iter().filter(|p| !p.is_empty()).collect()
    }

    /// Kill VBoxSVC / VBoxSDS (the global VirtualBox interface) so it restarts clean.
    pub fn kill_vbox_global(&self) -> u32 {
        let mut killed = 0;
        crate::vbcom::teardown();
        if cfg!(windows) {
            for p in ["VBoxSVC.exe", "VBoxSDS.exe"] {
                if run(&["taskkill", "/F", "/T", "/IM", p], 15).map(|r| r.code == 0).unwrap_or(false) {
                    killed += 1;
                }
            }
        } else {
            for p in ["VBoxSVC", "VBoxXPCOMIPCD", "VBoxSDS"] {
                if run(&["pkill", "-KILL", "-f", p], 10).is_some() {
                    killed += 1;
                }
            }
        }
        {
            let mut st = self.st.lock();
            st.force_session_refresh = true;
            st.efail_count = 0;
            st.last_com_rebuild_time = now_f();
        }
        sleep(2.5);
        if let Err(e) = crate::vbcom::reconnect_global() {
            console_log("ERROR", &format!("vbox global reconnect failed (will retry): {e}"));
        }
        console_log("SYSTEM", &format!("[anti-stuck] killed virtualbox global interface ({killed} process group(s))"));
        self.log("[system]", "[warn] virtualbox global interface restarted.", "sysmsg");
        killed
    }

    /// Kill this VM's VirtualBoxVM process(es) and clean up its state.
    pub fn kill_vbox_tasks(&self) {
        let vm = self.vm();
        let mut killed = 0;
        run_vbox(&["controlvm", &vm, "poweroff"], 12);
        if cfg!(windows) {
            self.dismiss_crash_dialogs();
            for pid in self.vbox_pids() {
                if let Ok(n) = pid.parse::<u32>() {
                    run(&["taskkill", "/F", "/T", "/PID", &n.to_string()], 12);
                    killed += 1;
                }
            }
            if killed == 0 {
                run(&["taskkill", "/F", "/T", "/FI", &format!("WINDOWTITLE eq *{vm}*"), "/IM", "VirtualBoxVM.exe"], 12);
            }
            if killed == 0 && self.vm_is_running() {
                run_vbox(&["startvm", &vm, "--type", "emergencystop"], 15);
                if self.vm_is_running() && self.vbox_pids().is_empty() && run(&["taskkill", "/F", "/T", "/IM", "VirtualBoxVM.exe"], 12).is_some() {
                    killed += 1;
                }
            }
        } else {
            for sig in ["-TERM", "-KILL"] {
                if run(&["pkill", sig, "-f", &format!("VirtualBoxVM.*{vm}")], 10).is_some() {
                    killed += 1;
                }
                sleep(0.4);
                if !self.vm_is_running() {
                    break;
                }
            }
        }
        if killed > 0 {
            console_log("SYSTEM", &format!("[anti-stuck] killed {killed} VirtualBoxVM process(es) for {vm}"));
        }
        crate::vbcom::teardown();
        self.st.lock().efail_count = 0;
        if self.vm_state() == "aborted" {
            run_vbox(&["discardstate", &vm], 20);
        }
        sleep(1.5);
    }

    fn dismiss_crash_dialogs_linux(&self) -> usize {
        let pats = ["virtualbox - error", "virtualbox error", "guru meditation", "virtualboxvm", "application error"];
        let have = |p: &str| which::which(p).is_ok();
        let list_windows = || -> Vec<(String, String, String)> {
            let mut out = vec![];
            if have("wmctrl") {
                if let Some(r) = run(&["wmctrl", "-l", "-p"], 8) {
                    for ln in r.stdout.lines() {
                        let parts: Vec<&str> = ln.splitn(5, char::is_whitespace).filter(|p| !p.is_empty()).collect();
                        let parts: Vec<String> = {
                            // Python split(None, 4): collapse runs of whitespace
                            let mut v: Vec<String> = vec![];
                            let mut rest = ln.trim_start();
                            for _ in 0..4 {
                                match rest.find(char::is_whitespace) {
                                    Some(i) => {
                                        v.push(rest[..i].to_string());
                                        rest = rest[i..].trim_start();
                                    }
                                    None => break,
                                }
                            }
                            if !rest.is_empty() {
                                v.push(rest.to_string());
                            }
                            let _ = parts;
                            v
                        };
                        if parts.len() >= 5 {
                            let t = parts[4].to_lowercase();
                            if (t.contains("virtualbox") || t.contains("vbox")) && pats.iter().any(|p| t.contains(p)) {
                                out.push((parts[0].clone(), parts[2].clone(), parts[4].clone()));
                            }
                        }
                    }
                }
            } else if have("xdotool") {
                if let Some(r) = run(&["xdotool", "search", "--name", "(?i)virtualbox.*(error|critical)"], 8) {
                    for wid in r.stdout.split_whitespace() {
                        out.push((wid.to_string(), String::new(), "virtualbox error".into()));
                    }
                }
            }
            out
        };
        let found = list_windows();
        for (wid, _pid, title) in &found {
            console_log("SYSTEM", &format!("[anti-stuck] crash dialog detected: {title} - sending OK"));
            if have("xdotool") {
                run(&["xdotool", "windowactivate", "--sync", wid], 6);
                run(&["xdotool", "key", "--window", wid, "Return"], 6);
            } else if have("wmctrl") {
                run(&["wmctrl", "-i", "-c", wid], 6);
            }
        }
        if !found.is_empty() {
            sleep(2.0);
            for (_wid, pid, title) in list_windows() {
                console_log("SYSTEM", &format!("[anti-stuck] dialog '{title}' still open - force killing pid {}", if pid.is_empty() { "?" } else { &pid }));
                self.log("[system]", "[warn] crash dialog would not close - force killing it.", "sysmsg");
                if !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) {
                    run(&["kill", "-9", &pid], 8);
                }
            }
            if self.vm_state() == "aborted" {
                run_vbox(&["discardstate", &self.vm()], 20);
            }
        }
        found.len()
    }

    /// Close VirtualBox crash / error dialogs (they block the VM from restarting).
    pub fn dismiss_crash_dialogs(&self) -> usize {
        #[cfg(windows)]
        {
            let found = crate::win32dlg::find_vbox_dialogs();
            for d in &found {
                console_log("SYSTEM", &format!("[anti-stuck] vbox crash dialog: {:?} (pid {}, {}) - clicking OK", d.title, d.pid, d.exe));
                crate::win32dlg::click_ok(d.hwnd);
            }
            if !found.is_empty() {
                sleep(2.0);
                for d in crate::win32dlg::find_vbox_dialogs().into_iter().filter(|d| crate::win32dlg::is_window(d.hwnd)) {
                    if d.pid == 0 || (!d.exe.is_empty() && !crate::win32dlg::VBOX_EXES.contains(&d.exe.as_str()) && d.exe != "werfault.exe") {
                        crate::win32dlg::close(d.hwnd);
                        continue;
                    }
                    console_log("SYSTEM", &format!("[anti-stuck] vbox dialog still open after 2s - killing pid {} ({})", d.pid, d.exe));
                    self.log("[system]", "[warn] vbox crash dialog force-closed.", "sysmsg");
                    run(&["taskkill", "/F", "/T", "/PID", &d.pid.to_string()], 12);
                }
                if self.vm_state() == "aborted" {
                    run_vbox(&["discardstate", &self.vm()], 20);
                }
            }
            run(&["taskkill", "/F", "/IM", "WerFault.exe"], 8);
            found.len()
        }
        #[cfg(not(windows))]
        {
            self.dismiss_crash_dialogs_linux()
        }
    }

    pub fn crash_dialog_watcher(&self) {
        while self.running() {
            let (rec, auto, low) = {
                let c = self.cfg.read();
                (c.bool("auto_recover", true), c.bool("auto_close_crash_dialogs", true), c.bool("low_power", false))
            };
            if rec && auto {
                self.dismiss_crash_dialogs();
            }
            sleep(if self.idle() || low { 20.0 } else { 8.0 });
        }
    }

    /// True when there's no live stream to serve (not listening or no URL).
    pub fn idle(&self) -> bool {
        let st = self.st.lock();
        !(st.listening_to_chat && !st.active_url.is_empty())
    }

    pub fn flag_com_error(&self, emsg: &str) {
        let e = emsg.to_lowercase();
        if e.contains("verr_pdm_no_queue_items") || e.contains("could not send all scan codes") || e.contains("-2135228411") {
            return;
        }
        let hits = ["-2147467259", "0x80004005", "e_fail", "subscriptable", "not ready", "console", "0x80bb0007", "invalid_vm_state", "aborted", "-2147418113"];
        if hits.iter().any(|h| e.contains(h)) {
            let mut st = self.st.lock();
            st.force_session_refresh = true;
            st.efail_count += 1;
            st.last_efail_t = now_f();
        }
    }

    pub fn escalate_recovery(self: &Arc<Self>, reason: &str) {
        let now = now_f();
        let lvl = {
            let mut st = self.st.lock();
            if now - st.last_escalation_t < 20.0 {
                return;
            }
            st.last_escalation_t = now;
            st.watchdog_action_level = (st.watchdog_action_level + 1).min(5);
            st.watchdog_action_level
        };
        let efail = self.st.lock().efail_count;
        dbg("recovery", &format!("ESCALATE level {lvl}: {reason} (efail={efail}, queue={})", self.cmd_queue.qsize()));
        console_log("SYSTEM", &format!("[anti-stuck] escalation L{lvl}: {reason}"));
        self.log("[system]", &format!("[warn] auto-recovery L{lvl}: {reason}"), "sysmsg");
        let me = self.clone();
        match lvl {
            1 => self.st.lock().force_session_refresh = true,
            2 => {
                self.teardown_com_session();
                self.st.lock().force_session_refresh = true;
            }
            3 => spawn("recovery-l3", move || {
                me.kill_vbox_tasks();
                me.kill_vbox_global();
                me.do_vm_maintenance("startvm", "", "[watchdog]");
            }),
            4 => {
                if !self.st.lock().revert_disabled {
                    spawn("recovery-l4", move || {
                        me.kill_vbox_tasks();
                        me.do_vm_maintenance("revert", "", "[watchdog]");
                    });
                } else {
                    spawn("recovery-l4", move || {
                        me.do_vm_maintenance("restartvm", "", "[watchdog]");
                    });
                }
            }
            _ => {
                self.kill_vbox_tasks();
                relaunch_self("auto-recovery exhausted lower levels");
            }
        }
    }

    pub fn vm_health_watchdog(self: &Arc<Self>) {
        while self.running() {
            let (low, auto) = {
                let c = self.cfg.read();
                (c.bool("low_power", false), c.bool("auto_recover", true))
            };
            let s = if self.idle() { 15.0 } else if low { 8.0 } else { 4.0 };
            sleep(s);
            if !auto || self.backend() == "vmware" {
                continue;
            }
            let now = now_f();
            {
                let mut st = self.st.lock();
                if st.vm_maintenance {
                    if now - st.maint_start_t > 200.0 {
                        console_log("SYSTEM", "[anti-stuck] maintenance stuck >200s, clearing flag.");
                        st.vm_maintenance = false;
                    }
                    continue;
                }
            }
            let state = self.vm_state();
            let vm = self.vm();
            if state == "aborted" {
                self.log("[system]", "[warn] vm aborted/crashed, killing + restarting...", "sysmsg");
                self.dismiss_crash_dialogs();
                let me = self.clone();
                spawn("fix-aborted", move || {
                    me.kill_vbox_tasks();
                    me.do_vm_maintenance("startvm", "", "[watchdog]");
                });
                self.st.lock().vm_start_time = now;
                continue;
            }
            if state == "paused" {
                run_vbox(&["controlvm", &vm, "resume"], 10);
                continue;
            }
            if state == "poweroff" || state == "saved" {
                let (t247, url, vst) = {
                    let st = self.st.lock();
                    (st.twenty_four_seven_mode, !st.active_url.is_empty(), st.vm_start_time)
                };
                if t247 && url {
                    if now - vst > 20.0 {
                        self.log("[system]", "[warn] vm down in 24/7 mode, auto-starting...", "sysmsg");
                        self.trigger_command(Action::new("startvm", "", "[watchdog]"));
                        self.st.lock().vm_start_time = now;
                    }
                    continue;
                }
            }
            if state != "running" && !self.vm_is_running() {
                self.st.lock().watchdog_action_level = 0;
                continue;
            }
            let efail = self.st.lock().efail_count;
            if efail >= 4 {
                self.dismiss_crash_dialogs();
            }
            if efail >= 8 {
                let no_kb = !crate::vbcom::has_keyboard();
                {
                    let mut st = self.st.lock();
                    if st.efail_count >= 20 || (no_kb && now - st.last_cmd_ok_t > 45.0) {
                        st.watchdog_action_level = st.watchdog_action_level.max(2);
                        st.last_escalation_t = 0.0;
                    }
                }
                self.escalate_recovery(&format!("E_FAIL storm ({efail})"));
                self.st.lock().efail_count = 0;
                continue;
            }
            let (busy, last_ok) = {
                let st = self.st.lock();
                (!st.exec_current.is_empty() && now - st.executor_tick < 8.0, st.last_cmd_ok_t)
            };
            if self.cmd_queue.qsize() > 3 && now - last_ok > 25.0 && !busy {
                self.escalate_recovery("commands queued but not executing");
                continue;
            }
            if !crate::vbcom::has_keyboard() && self.cmd_queue.qsize() > 0 && !self.cli_input() {
                self.st.lock().force_session_refresh = true;
            }
            let mut st = self.st.lock();
            if st.efail_count == 0 && now - st.last_cmd_ok_t < 15.0 && st.watchdog_action_level != 0 && now - st.last_escalation_t > 30.0 {
                st.watchdog_action_level = 0;
                st.consecutive_failures = 0;
            }
        }
    }

    /// Which VM a switch goes to: the named one, or the next votable VM.
    pub fn pick_switch(&self, target: Option<&str>) -> Option<String> {
        let names = self.vm_list(true);
        let vm = self.vm();
        if let Some(t) = target {
            let hit = names.iter().find(|n| *n == t).or_else(|| names.iter().find(|n| n.to_lowercase() == t.to_lowercase())).cloned();
            if hit.is_none() {
                self.log("[system]", &format!("[warn] VM '{t}' doesn't exist (any more)."), "sysmsg");
            }
            return hit;
        }
        let wl_set: std::collections::HashSet<String> = self.st.lock().changevm_whitelist.iter().cloned().collect();
        let wl: Vec<&String> = names.iter().filter(|n| wl_set.contains(*n)).collect();
        if wl.is_empty() {
            self.log("[system]", "[warn] no votable VMs set - pick them on the OS Voting page.", "sysmsg");
            return None;
        }
        let nxt = match wl.iter().position(|n| **n == vm) {
            Some(i) => wl[(i + 1) % wl.len()].clone(),
            None => wl[0].clone(),
        };
        if nxt == vm {
            self.log("[system]", "[warn] there is no other votable VM to switch to.", "sysmsg");
            return None;
        }
        Some(nxt)
    }

    /// Make `name` the current VM (switching backend if needed) and pick its snapshot.
    pub fn apply_switch(&self, name: &str, snapshot: &str) -> bool {
        let want = if snapshot.is_empty() {
            self.st.lock().changevm_snapshots.get(name).and_then(|v| v.as_str()).unwrap_or("").to_string()
        } else {
            snapshot.to_string()
        };
        let prog = self.vm_program(name);
        let progs = self.vm_programs();
        let entry = progs.get(name).and_then(|v| v.as_object()).cloned().unwrap_or_default();
        let mut path = String::new();
        if prog == "vmware" {
            path = entry.get("vmx").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from).or_else(|| self.vm_paths().get(name).cloned()).unwrap_or_default();
            if path.is_empty() || !Path::new(&path).is_file() {
                self.log("[system]", &format!("[error] can't find the .vmx file for {name} - set it with the Program button on the OS Voting page."), "err");
                return false;
            }
        }
        if prog != self.backend() {
            self.switch_backend(&prog, true);
        }
        self.st.lock().vmrun_cache = None;
        let snaps = if prog == "vmware" {
            let pw = entry.get("vnc_password").filter(|v| !v.is_null() && v.as_str() != Some(""));
            let pw = match pw {
                Some(v) => v.as_str().map(String::from).unwrap_or_else(|| v.to_string()).chars().take(8).collect(),
                None => self.cfg.read().str("vnc_password", ""),
            };
            {
                let mut st = self.st.lock();
                st.vnc_password = pw;
                st.vmx_path = path.clone();
            }
            {
                let mut c = self.cfg.write();
                c.set("vmx_path", path.clone());
                c.set("vm_name", name);
            }
            vbox::G.write().vm_name = name.to_string();
            self.vmware().list_snapshots()
        } else {
            vbox::G.write().vm_name = name.to_string();
            self.cfg.write().set("vm_name", name);
            get_vbox_snapshots(&vbox::vbox_manage_cmd(), name)
        };
        let cur = if snaps.contains(&want) { want } else { snaps.last().cloned().unwrap_or_default() };
        self.st.lock().current_snapshot = cur.clone();
        if let Err(e) = std::fs::write(crate::paths::snap_file(), &cur) {
            trace("ChatPlaysApp._apply_switch", &e);
        }
        self.save_settings();
        self.log("[system]", &format!("switched to vm: {name}{}", if cur.is_empty() { String::new() } else { format!(" (snapshot {cur})") }), "sysmsg");
        true
    }

    pub fn advance_vm_state(&self, target: Option<&str>, snapshot: &str) -> bool {
        match self.pick_switch(target) {
            Some(p) => self.apply_switch(&p, snapshot),
            None => false,
        }
    }

    pub fn switch_backend(&self, name: &str, quiet: bool) {
        let name = if name.to_lowercase() == "vmware" { "vmware" } else { "virtualbox" };
        plog("BACKEND", format!("switching backend -> {name}"));
        let old = self.backend();
        self.st.lock().backend = name.into();
        self.cfg.write().set("backend", name);
        vbox::G.write().backend = name.into();
        self.save_settings();
        self.teardown_com_session();
        self.st.lock().vmrun_cache = None;
        crate::vbcom::reset_mouse_cache();
        if old == "vmware" && name != "vmware" {
            let vw = self.vmware.lock().clone();
            if let Some(v) = vw {
                v.disconnect();
            }
        }
        dbg("backend", &format!("switched to {name}"));
        self.log("[system]", &format!("backend is now {}.", name.to_uppercase()), "sysmsg");
        self.ui(UiEvent::Call("_backend_labels".into()));
        if name == "vmware" && !quiet {
            let v = self.vmware();
            spawn("vnc-connect-switch", move || {
                v.connect();
            });
        }
    }

    /// The VMS tab "use backend" buttons (Python set_backend).
    pub fn set_backend(&self, name: &str) -> Result<(), String> {
        let name = if name.to_lowercase() == "vmware" { "vmware" } else { "virtualbox" };
        if name == "vmware" && self.st.lock().vmx_path.is_empty() {
            return Err("status: pick a .vmx below first".into());
        }
        dbg("backend", &format!("switching to {name} (vmx={:?})", self.st.lock().vmx_path));
        self.st.lock().backend = name.into();
        vbox::G.write().backend = name.into();
        self.cfg.write().set("backend", name);
        self.save_settings();
        self.ui(UiEvent::Call("_backend_labels".into()));
        self.teardown_com_session();
        if name == "vmware" {
            let v = self.vmware();
            spawn("vnc-connect", move || {
                v.connect();
            });
        }
        self.log("[system]", &format!("backend switched to {name}."), "sysmsg");
        Ok(())
    }

    /// One command on the VMware backend (over VNC), then a settle pause.
    pub fn vmware_exec(&self, cmd: &str, arg: &str) -> Result<(), String> {
        let vm = self.vmware();
        dbg("vmware", &format!("exec {cmd} {:?}  (client={})", arg.chars().take(50).collect::<String>(), if vm.client().is_some() { "up" } else { "down" }));
        if !vm.need(false) {
            let mut st = self.st.lock();
            if now_f() - st.last_vnc_warn > 20.0 {
                st.last_vnc_warn = now_f();
                drop(st);
                self.log("[system]", &format!("[error] cannot send input to vmware: {}", vm.status()), "err");
            }
            return Ok(());
        }
        let mut base = cmd.strip_prefix('!').unwrap_or(cmd).to_lowercase();
        match base.as_str() {
            "type" | "send" => {
                vm.type_text(arg);
                if base == "send" {
                    vm.press_key("enter");
                }
            }
            "key" => vm.press_key(arg),
            "combo" => vm.key_combo(arg),
            "click" | "lclick" => vm.click(1, safe_int_or(arg, 1, Some(1), Some(20))),
            "rclick" => vm.click(3, safe_int_or(arg, 1, Some(1), Some(20))),
            "mclick" => vm.click(2, 1),
            "move" => {
                let p: Vec<&str> = arg.split_whitespace().collect();
                if p.len() == 2 {
                    let d = p[0].to_lowercase();
                    let amt = safe_int(p[1], Some(-5000), Some(5000));
                    let dir = matches!(d.as_str(), "left" | "right" | "up" | "down");
                    if dir {
                        if let Some(a) = amt {
                            let dx = match d.as_str() { "left" => -a, "right" => a, _ => 0 };
                            let dy = match d.as_str() { "up" => -a, "down" => a, _ => 0 };
                            vm.move_rel(dx, dy);
                        }
                    } else if let Some((x, y)) = parse_xy(arg, -5000, 5000) {
                        vm.move_rel(x, y);
                    }
                }
            }
            "abs" => {
                if let Some((x, y)) = parse_xy(arg, 0, 16384) {
                    vm.move_abs(x, y);
                }
            }
            "scroll" => vm.scroll(safe_int_or(arg, -1, Some(-20), Some(20))),
            "drag" => {
                if let Some((x, y)) = parse_xy(arg, -5000, 5000) {
                    vm.drag(x, y);
                }
            }
            "run" if arg.chars().count() > crate::executor::RUN_BOX_MAX => {
                plog("TYPE", format!("!run is {} chars - the Windows Run box stops at ~259, sending it through a cmd window instead", arg.chars().count()));
                vm.key_combo("win+r");
                sleep(0.7);
                vm.type_text("cmd");
                vm.press_key("enter");
                sleep(1.2);
                vm.type_text(arg);
                vm.press_key("enter");
                base = "cmd".into();
            }
            "run" => {
                vm.key_combo("win+r");
                sleep(0.7);
                vm.type_text(arg);
                vm.press_key("enter");
            }
            "cmd" => {
                vm.key_combo("win+r");
                sleep(0.7);
                vm.type_text("cmd");
                vm.press_key("enter");
                sleep(1.2);
                vm.type_text(arg);
                vm.press_key("enter");
            }
            _ => {
                dbg("vmware", &format!("command '{base}' is not mapped for the vmware backend"));
                return Ok(());
            }
        }
        let mult = match self.cfg.read().get("vmware_settle") {
            None => 1.0,
            Some(v) => v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(1.0),
        };
        let mut settle = match base.as_str() {
            "combo" => 0.85,
            "run" => 1.20,
            "cmd" => 1.50,
            "send" => 0.70,
            "key" => 0.30,
            "type" => 0.25,
            "click" | "lclick" | "rclick" | "mclick" | "drag" => 0.20,
            "scroll" => 0.08,
            "move" | "abs" => 0.05,
            _ => 0.15,
        };
        if base == "key" && ["enter", "return", "f5", "esc", "escape"].contains(&arg.trim().to_lowercase().as_str()) {
            settle = 0.60;
        }
        settle *= mult.clamp(0.0, 5.0);
        if settle > 0.0 {
            dbg("vmware", &format!("settle {settle:.2}s after '{base}'"));
            sleep(settle);
        }
        let st = vm.status();
        let low = st.to_lowercase();
        if low.contains("error") || low.contains("fail") || low.contains("not ") {
            let mut s = self.st.lock();
            if now_f() - s.last_vnc_warn > 20.0 {
                s.last_vnc_warn = now_f();
                drop(s);
                self.log("[system]", &format!("[warn] vmware input: {st}"), "err");
            }
        }
        Ok(())
    }

    /// VNC status line for the VMS tab: (text, colour).
    pub fn vnc_status_work(&self) -> (String, String) {
        let vm = self.vmware();
        let (host, port, last_ok) = vm.with(|s| (s.host.clone(), s.port, s.last_ok));
        let res = if vm.client().is_some() && now_f() - last_ok < 60.0 {
            (format!("VNC INPUT: CONNECTED  ({host}:{port})"), "#10B981".to_string())
        } else if VMwareController::port_open(&host, port, 0.4) {
            if !self.vm_is_running() {
                (format!("VNC INPUT: PORT {port} TAKEN BY ANOTHER VNC SERVER (TightVNC?) <- press 'Fix VNC port conflict'"), "#EF4444".into())
            } else {
                (format!("VNC INPUT: port open, not connected yet  ({host}:{port})"), "#F59E0B".into())
            }
        } else {
            (format!("VNC INPUT: NO SERVER on {host}:{port}  <- enable VNC in .vmx while VM is OFF"), "#EF4444".into())
        };
        self.st.lock().vnc_status = Some(res.clone());
        res
    }

    /// Screenshot of the VM as PNG: (path, "") or (None, why).
    pub fn capture_vm_png(&self, out: Option<&str>) -> (Option<String>, String) {
        let out = out.map(String::from).unwrap_or_else(|| {
            std::path::absolute(format!("_vm_shot_{}.png", std::process::id())).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| format!("_vm_shot_{}.png", std::process::id()))
        });
        let size_ok = |p: &str| std::fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false);
        if self.backend() == "vmware" {
            let vm = self.vmware();
            if !vm.need(false) {
                return (None, "VNC not connected".into());
            }
            let Some(c) = vm.client() else { return (None, "VNC capture unavailable".into()) };
            let r = vm.with(|_| c.capture_screen(&out));
            if let Err(e) = r {
                return (None, format!("Error: {}", e.chars().take(80).collect::<String>()));
            }
            if size_ok(&out) {
                return (Some(out), String::new());
            }
            return (None, "capture produced no image".into());
        }
        if !self.vm_is_running() {
            return (None, "VM is not running".into());
        }
        let r = run_vbox(&["controlvm", &self.vm(), "screenshotpng", &out], 12);
        if r.as_ref().map(|r| r.code == 0).unwrap_or(false) && size_ok(&out) {
            return (Some(out), String::new());
        }
        let detail = r.map(|r| format!("{}{}", r.stderr, r.stdout).trim().chars().take(80).collect::<String>()).unwrap_or_default();
        (None, if detail.is_empty() { "VBoxManage screenshotpng failed".into() } else { detail })
    }

    /// Restart the whole app when the UI thread has been frozen for 3 minutes.
    pub fn hard_watchdog_loop(&self) {
        while self.running() {
            let hb = self.st.lock().main_heartbeat;
            if now_f() - hb > 180.0 {
                plog("WATCHDOG", format!("UI frozen for {:.0}s - killing and relaunching", now_f() - hb));
                relaunch_self("main ui thread frozen >180s");
            }
            if let Err(e) = std::fs::write(crate::paths::heartbeat_file(), (now_f() as i64).to_string()) {
                trace("ChatPlaysApp.hard_watchdog_loop", &e);
            }
            sleep(5.0);
        }
    }
}

/// Start a fresh copy of the app and exit this one (keeps --multistream / --quiet / --console).
pub fn relaunch_self(reason: &str) {
    console_log("ERROR", &format!("self-relaunch triggered: {reason}"));
    crate::logging::dump_all_stacks(&format!("self-relaunch: {reason}"));
    let args: Vec<String> = std::env::args().collect();
    let mut keep: Vec<String> = args.iter().skip(1).filter(|a| a.starts_with("--multistream") || ["--no-install", "--quiet", "--console"].contains(&a.as_str())).cloned().collect();
    if !keep.iter().any(|a| a == "--relaunched") {
        keep.push("--relaunched".into());
    }
    match std::env::current_exe() {
        Ok(exe) => {
            let mut c = std::process::Command::new(&exe);
            c.args(&keep);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x00000010); // CREATE_NEW_CONSOLE
            }
            match c.spawn() {
                Ok(_) => plog("RELAUNCH", format!("new instance started: {:?}", std::iter::once(exe.to_string_lossy().to_string()).chain(keep).collect::<Vec<_>>())),
                Err(e) => trace("ChatPlaysApp._relaunch_self", &e),
            }
        }
        Err(e) => trace("ChatPlaysApp._relaunch_self", &e),
    }
    out_flush(Duration::from_secs(2));
    std::process::exit(1);
}

#[allow(unused)]
fn _unused() {
    let _ = dbg_err;
}
