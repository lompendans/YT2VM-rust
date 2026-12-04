//! Diagnostics, the Tools / Mod / Snapshots / Security pages and the console box.
//! The window passes what its boxes hold; results come back as return values or UiEvents.

use crate::app::{Action, App, UiEvent};
use crate::logging::{dbg, trace, DEBUG_ON};
use crate::state::{HISTORY, STATS};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

/// Open a file or folder with the system's default program.
pub fn open_path(path: &str) -> Result<(), String> {
    open::that(path).map_err(|e| e.to_string())
}

impl App {
    // ------------------------------------------------------------------ diagnostics
    pub fn run_diagnostics(&self) -> String {
        let mut l: Vec<String> = Vec::new();
        let add = |l: &mut Vec<String>, ok: Option<bool>, label: &str, detail: &str| {
            let mark = match ok {
                Some(true) => "OK  ",
                None => "WARN",
                Some(false) => "FAIL",
            };
            l.push(format!("[{mark}] {label}{}", if detail.is_empty() { String::new() } else { format!("  -  {detail}") }));
        };
        let (app_name, backend) = {
            let st = self.st.lock();
            (st.app_name.clone(), st.backend.clone())
        };
        add(&mut l, Some(true), "platform", &format!("{} {}  rust build", std::env::consts::OS, std::env::consts::ARCH));
        add(&mut l, Some(true), "app", &format!("{app_name} {}  instance {}  backend {backend}", crate::paths::VERSION, *crate::paths::INSTANCE_ID));
        l.push(String::new());
        l.push("--- discord ---".into());
        let br = &self.discord;
        let (state, _) = br.state();
        let tag = br.user_tag();
        add(&mut l, if br.running() { Some(br.online()) } else { None }, "bot", &format!("{state}{}", if tag.is_empty() { String::new() } else { format!(" ({tag})") }));
        let (enabled, mode) = {
            let c = self.cfg.read();
            (c.bool("discord_enabled", false), c.str("discord_mode", "crossplay"))
        };
        add(&mut l, if enabled { Some(true) } else { None }, "enabled", &if enabled { format!("yes, mode={mode}") } else { "no".into() });
        let cid = self.did("discord_channel_id");
        add(&mut l, Some(cid != 0), "command channel", &if cid != 0 {
            let n = br.channel_name(cid);
            if n.is_empty() { cid.to_string() } else { n }
        } else {
            "not picked".into()
        });
        let tok = !crate::secrets::discord_token_load().is_empty();
        add(&mut l, Some(tok), "saved token", if tok { "present" } else { "none - paste it on the Discord page" });
        let b64 = self.b64_filter_on();
        let nb = self.offenders.lock().0.len();
        add(&mut l, Some(b64), "encoding filter", &if b64 { format!("on{}", if nb > 0 { format!(", {nb} blocked") } else { String::new() }) } else { "OFF".into() });
        l.push(String::new());
        l.push("--- virtualbox ---".into());
        let (path, how) = crate::vbox::resolve_vbox_path(&self.cfg.read().str("vbox_path", ""));
        add(&mut l, Some(how != "not found"), "VBoxManage", &format!("{path}  (via {how})"));
        let vms = crate::vbox::get_all_vbox_vms(&path, true);
        if !vms.is_empty() {
            add(&mut l, Some(true), "VMs found", &format!("{}: {}{}", vms.len(), vms.iter().take(6).cloned().collect::<Vec<_>>().join(", "), if vms.len() > 6 { " ..." } else { "" }));
        } else {
            let e = crate::vbox::LAST_LIST_ERR.lock().clone();
            add(&mut l, Some(false), "VMs found", if e.is_empty() { "none" } else { &e });
        }
        let vm = crate::vbox::vm_name();
        add(&mut l, Some(!vm.is_empty()), "target VM", if vm.is_empty() { "(none selected)" } else { &vm });
        add(&mut l, Some(true), "VM state", &self.vm_state());
        add(&mut l, Some(true), "input mode", if crate::vbcom::cli_input() { "cli" } else { "api" });
        l.push(String::new());
        l.push("--- vmware ---".into());
        let vr = crate::vbox::find_vmrun();
        let vr_ok = std::path::Path::new(&vr).exists();
        add(&mut l, Some(vr_ok), "vmrun", if vr_ok { &vr } else { "not found - set it on the VMS page" });
        let vmx = self.st.lock().vmx_path.clone();
        add(&mut l, Some(!vmx.is_empty()), "selected .vmx", if vmx.is_empty() { "(none)" } else { &vmx });
        let lip = crate::vmware::get_local_ipv4("", false);
        add(&mut l, Some(lip.is_some()), "this pc's ip", lip.as_deref().unwrap_or("not detected"));
        let vp = self.st.lock().vnc_port;
        let host = self.cfg.read().str("vnc_host", "127.0.0.1");
        if crate::vmware::vnc_port_conflict(vp, &host) && !self.vmware().is_running() {
            add(&mut l, Some(false), "VNC port", &format!("{vp} is used by ANOTHER vnc server (TightVNC?) - press 'Fix VNC port conflict'"));
        } else {
            add(&mut l, Some(true), "VNC port", &vp.to_string());
        }
        let found = crate::app::find_vmx_files(None, 3);
        add(&mut l, if found.is_empty() { None } else { Some(true) }, "auto-discovered VMs", &if found.is_empty() { "none in default folders".into() } else { format!("{} found", found.len()) });
        l.push(String::new());
        l.push("--- stream ---".into());
        let (url, listening, lvl, efail) = {
            let st = self.st.lock();
            (st.active_url.clone(), st.listening_to_chat, st.watchdog_action_level, st.efail_count)
        };
        add(&mut l, Some(!url.is_empty()), "stream url", if url.is_empty() { "(not set)" } else { &url });
        add(&mut l, Some(true), "chat listener", if listening { "on" } else { "off" });
        let flask = self.threads.started.lock().contains("flask");
        add(&mut l, Some(true), "overlay server", &if flask { format!("port {}", crate::web::FLASK_PORT.load(Ordering::Relaxed)) } else { "not started".into() });
        add(&mut l, Some(true), "queue depth", &self.cmd_queue.qsize().to_string());
        add(&mut l, Some(true), "commands", &format!("{} run / {} failed", STATS.executed.load(Ordering::Relaxed), STATS.failed.load(Ordering::Relaxed)));
        l.push(String::new());
        l.push("--- recovery ---".into());
        add(&mut l, Some(true), "auto recover", if self.cfg.read().bool("auto_recover", true) { "on" } else { "off" });
        add(&mut l, Some(true), "escalation level", &lvl.to_string());
        add(&mut l, Some(true), "E_FAIL count", &efail.to_string());
        add(&mut l, Some(true), "debug logging", &if *DEBUG_ON { format!("ON -> {}", crate::paths::debug_log()) } else { "off (run with --debug)".into() });
        add(&mut l, Some(true), "trace logging", if crate::logging::trace_on() { "ON" } else { "off (run with --trace)" });
        l.push(String::new());
        l.push(self.trace_report(15));
        l.join("\n")
    }

    /// _refresh_diag: build the report on a thread; the window shows it from `diag_report` on "_show_diag".
    pub fn refresh_diag(&self) {
        if self.threads.started.lock().contains("diag-busy") {
            return;
        }
        let Some(me) = self.shared() else { return };
        self.threads.started.lock().insert("diag-busy");
        let _ = std::thread::Builder::new().name("diagnostics".into()).spawn(move || {
            let report = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.run_diagnostics())) {
                Ok(r) => r,
                Err(_) => "diagnostics failed: panic".into(),
            };
            *me.diag_report.lock() = report;
            me.ui(UiEvent::Call("_show_diag".into()));
            me.threads.started.lock().remove("diag-busy");
        });
    }

    /// _show_diag: (line, tag) pairs; tag is ok / fail / warn / hdr / "".
    pub fn diag_lines(report: &str) -> Vec<(String, &'static str)> {
        report
            .lines()
            .map(|line| {
                let tag = if line.starts_with("[OK") {
                    "ok"
                } else if line.starts_with("[FAIL") {
                    "fail"
                } else if line.starts_with("[WARN") {
                    "warn"
                } else if line.starts_with("---") {
                    "hdr"
                } else {
                    ""
                };
                (line.to_string(), tag)
            })
            .collect()
    }

    pub fn open_file(&self, path: &str) {
        if !std::path::Path::new(path).exists() {
            self.log("[system]", &format!("[warn] {path} does not exist yet."), "sysmsg");
            return;
        }
        if let Err(e) = open_path(path) {
            self.log("[system]", &format!("[error] open {path}: {e}"), "err");
        }
    }

    pub fn open_debug_log(&self) {
        let p = crate::paths::debug_log();
        if !std::path::Path::new(&p).exists() {
            self.log("[system]", "[warn] no debug log yet - run with --debug.", "sysmsg");
            return;
        }
        if let Err(e) = open_path(&p) {
            self.log("[system]", &format!("[error] open debug log: {e}"), "err");
        }
    }

    pub fn open_local(&self, path: &str) {
        if let Err(e) = open_path(&format!("http://localhost:{}{path}", crate::web::FLASK_PORT.load(Ordering::Relaxed))) {
            trace("ChatPlaysApp._open_local", &e);
        }
    }

    /// _open_folder: the folder the exe is in. Returns an error line for the backup page.
    pub fn open_folder(&self) -> Option<String> {
        let folder = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_string_lossy().into_owned())).unwrap_or_else(|| ".".into());
        open_path(&folder).err().map(|e| format!("error: {e}"))
    }

    // ------------------------------------------------------------------ console page
    pub fn vm_action(&self, action: &str, arg: &str) {
        let be = self.st.lock().backend.clone();
        dbg("vm", &format!("console requested '{action}' (backend={be})"));
        self.log("[system]", &format!("{action} requested ({be})..."), "sysmsg");
        if be == "vmware" {
            if !self.vmware().available() {
                self.log("[system]", "[error] vmrun.exe not found - set its path on the VMS tab.", "err");
                return;
            }
            if self.st.lock().vmx_path.is_empty() {
                self.log("[system]", "[error] no .vmx selected - pick one on the VMS or VM Config tab.", "err");
                return;
            }
        }
        let Some(me) = self.shared() else { return };
        let (a, g) = (action.to_string(), arg.to_string());
        std::thread::spawn(move || {
            me.do_vm_maintenance(&a, &g, "[console]");
        });
    }

    pub fn send_cmd(&self, cmd: &str, arg: &str) {
        self.trigger_command(Action::new(cmd, arg, "[console]"));
    }

    pub fn send_chain(&self, chain: &[(&str, &str)]) {
        self.trigger_command_chain(chain.iter().map(|(c, a)| Action::new(*c, *a, "[console]")).collect(), false);
    }

    /// on_manual_cmd: true when the box should be cleared.
    pub fn on_manual_cmd(&self, text: &str) -> bool {
        let mut cmd = text.trim().to_string();
        if cmd.is_empty() {
            return false;
        }
        let pre = self.st.lock().command_prefix.clone();
        if !cmd.starts_with(&pre) && !cmd.starts_with('!') {
            cmd = format!("{pre}{cmd}");
        } else if cmd.starts_with('!') && !cmd.starts_with(&pre) {
            cmd = format!("{pre}{}", &cmd[1..]);
        }
        self.log_full("[console]", &cmd, "user", true, true);
        self.manual_cmd(&cmd);
        let mut h = self.cmd_hist.lock();
        if h.0.last() != Some(&cmd) {
            h.0.push(cmd);
        }
        let n = h.0.len();
        if n > 50 {
            h.0.drain(..n - 50);
        }
        h.1 = h.0.len();
        true
    }

    /// _cmd_history: up (-1) / down (+1). Returns the text for the box, None when there's no history.
    pub fn cmd_history(&self, d: i64) -> Option<String> {
        let mut h = self.cmd_hist.lock();
        if h.0.is_empty() {
            return None;
        }
        let i = (h.1 as i64 + d).clamp(0, h.0.len() as i64) as usize;
        h.1 = i;
        Some(h.0.get(i).cloned().unwrap_or_default())
    }

    pub fn inject_test(&self, text: &str) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        self.log_full("[console]", t, "user", true, true);
        self.parse_command(t, "[console]", true, true, &Default::default());
    }

    pub fn clear_chat_history(&self) {
        HISTORY.lock().web_chat.clear();
        self.log("[system]", "chat history cleared.", "sysmsg");
    }

    // ------------------------------------------------------------------ mod page
    /// _mod_blacklist: returns the status line.
    pub fn mod_blacklist(&self, user: &str, add: bool) -> Option<String> {
        let u = user.replace('@', "").to_lowercase().trim().to_string();
        if u.is_empty() {
            return None;
        }
        {
            let mut st = self.st.lock();
            if add {
                st.blacklisted_users.insert(u.clone());
            } else {
                st.blacklisted_users.remove(&u);
            }
        }
        self.ui(UiEvent::Call("_refresh_mod_list".into()));
        Some(format!("{} {u}", if add { "blacklisted" } else { "un-blacklisted" }))
    }

    pub fn mod_clear_votes(&self) -> String {
        self.votes.lock().clear();
        "all votes cleared".into()
    }

    // ------------------------------------------------------------------ snapshots page
    pub fn refresh_snaps_tab(&self) {
        let target = crate::vbox::vm_name();
        let Some(me) = self.shared() else { return };
        self.run_bg("snaps-tab", move || {
            let snaps = crate::vbox::get_vbox_snapshots(&crate::vbox::vbox_manage_cmd(), &target);
            *me.snaps_tab.lock() = snaps;
            me.ui(UiEvent::Call("_apply_snaps_tab".into()));
        });
    }

    /// _apply_snaps_tab: (list, which one to select).
    pub fn apply_snaps_tab(&self) -> (Vec<String>, String) {
        let snaps = self.snaps_tab.lock().clone();
        let cur = self.st.lock().current_snapshot.clone();
        let pick = if snaps.contains(&cur) { cur } else { snaps.last().cloned().unwrap_or_default() };
        (if snaps.is_empty() { vec![String::new()] } else { snaps }, pick)
    }

    pub fn snap_set_target(&self, s: &str) {
        let s = s.trim();
        if s.is_empty() {
            return;
        }
        self.st.lock().current_snapshot = s.into();
        if let Err(e) = std::fs::write(crate::paths::snap_file(), s) {
            trace("ChatPlaysApp._snap_set_target", &e);
        }
        self.save_settings();
        self.log("[system]", &format!("target snapshot set to {s}."), "sysmsg");
    }

    pub fn snap_restore(&self, s: &str) {
        let s = s.trim();
        if s.is_empty() {
            return;
        }
        self.st.lock().current_snapshot = s.into();
        self.send_cmd("revert", "");
    }

    pub fn snap_delete(&self, s: &str) {
        let s = s.trim().to_string();
        if s.is_empty() {
            return;
        }
        let vm = crate::vbox::vm_name();
        let me = self.shared();
        self.log("[system]", &format!("deleting snapshot {s}..."), "sysmsg");
        std::thread::spawn(move || {
            crate::vbox::run_vbox(&["snapshot", &vm, "delete", &s], 45);
        });
        if let Some(me) = me {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                me.refresh_snaps_tab();
            });
        }
    }

    // ------------------------------------------------------------------ security page
    pub fn set_b64_filter(&self, on: bool) {
        self.cfg.write().set("b64_filter", json!(on));
        self.save_settings();
        self.ui(UiEvent::SyncSecurityMarks);
        self.toast(&format!("Encoding filter {}", if on { "on." } else { "off." }), if on { "ok" } else { "warn" });
    }

    pub fn palette_toggle_b64(&self) {
        self.set_b64_filter(!self.b64_filter_on());
    }

    pub fn enc_unblock(&self, user: Option<&str>) {
        let Some(u) = user else {
            self.toast("Select a blocked sender first", "info");
            return;
        };
        self.offenders.lock().discard(u);
        self.st.lock().enc_strikes.remove(u);
        self.save_offenders();
        self.log("[system]", &format!("{u} removed from the encoding filter block list."), "sysmsg");
        self.ui(UiEvent::SyncSecurityMarks);
        self.toast(&format!("{u} can send commands again"), "ok");
    }

    /// _enc_test_run: (label text, role "bad"/"ok"/"").
    pub fn enc_test_run(&self, text: &str) -> (String, &'static str) {
        if text.trim().is_empty() {
            return (String::new(), "");
        }
        let cmd = text.starts_with(&self.prefix());
        match crate::encfilter::enc_scan(text, !cmd) {
            Some(why) => (format!("{}{why}", if cmd { "Blocked: " } else { "Hidden from chat: " }), "bad"),
            None => ("Allowed - the filter lets this through.".into(), "ok"),
        }
    }

    pub fn clear_offenders(&self) {
        let n = {
            let mut o = self.offenders.lock();
            let n = o.0.len();
            o.0.clear();
            n
        };
        self.save_offenders();
        self.ui(UiEvent::SyncSecurityMarks);
        self.toast(&format!("Cleared {n} blocked sender{}.", if n != 1 { "s" } else { "" }), "ok");
    }

    // ------------------------------------------------------------------ tools page
    pub fn media_add(&self, url: &str) -> bool {
        let u = url.trim();
        if u.is_empty() {
            return false;
        }
        self.queue_music(u, "[console]", true, true, true);
        true
    }

    /// Quick-type box: each line typed, Enter between lines (and at the end with `enter`).
    pub fn qtype_send(&self, text: &str, enter: bool) {
        let txt = text.trim_end_matches('\n');
        if txt.is_empty() {
            return;
        }
        let lines: Vec<&str> = txt.split('\n').collect();
        let mut chain: Vec<(&str, &str)> = Vec::new();
        for (i, ln) in lines.iter().enumerate() {
            if !ln.is_empty() {
                chain.push(("!type", ln));
            }
            if i + 1 < lines.len() {
                chain.push(("!key", "enter"));
            }
        }
        if enter {
            chain.push(("!key", "enter"));
        }
        self.send_chain(&chain);
    }

    pub fn snippets(&self) -> Vec<String> {
        self.cfg.read().str_list("snippets")
    }

    pub fn snip_add(&self, v: &str) -> bool {
        let v = v.trim();
        if v.is_empty() {
            return false;
        }
        let mut s = self.snippets();
        s.push(v.into());
        self.cfg.write().set("snippets", json!(s));
        self.save_settings();
        self.ui(UiEvent::Call("_refresh_snippets".into()));
        true
    }

    pub fn snip_del(&self, idx: usize) {
        let mut s = self.snippets();
        if idx < s.len() {
            s.remove(idx);
            self.cfg.write().set("snippets", Value::from(s));
            self.save_settings();
            self.ui(UiEvent::Call("_refresh_snippets".into()));
        }
    }

    pub fn launch_app(&self, cmd: &str) {
        self.send_chain(&[("!combo", "win+r"), ("!wait", "0.6"), ("!send", cmd)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diag_tags() {
        let l = App::diag_lines("[OK  ] a\n[FAIL] b\n--- c ---\nx");
        assert_eq!(l.iter().map(|x| x.1).collect::<Vec<_>>(), vec!["ok", "fail", "hdr", ""]);
    }
}
