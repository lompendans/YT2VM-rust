//! Settings pages, toggles, custom commands, backups. Python read the widgets directly;
//! here the window passes what the boxes hold, so the egui pages stay thin.

use crate::app::{App, UiEvent};
use crate::logging::{console_log, plog, trace};
use crate::state::LIVE;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const AVAILABLE_LAYOUTS: [&str; 8] = ["US", "UK", "DANISH", "GERMAN", "FRENCH", "TURKISH", "NORWEGIAN", "SWEDISH"];

/// What the General settings page holds (save_general_settings).
#[derive(Clone, Debug, Default)]
pub struct GeneralForm {
    pub auto_start: bool,
    pub enable_chat: bool,
    pub keyboard_layout: String,
    pub prefix: String,
    pub starting_scene: bool,
    pub strict_live: bool,
    pub app_name: String,
    pub ultra_speed: bool,
    pub stats_interval: String,
    pub typing_speed: String,
    pub key_delay: String,
    pub mouse_delay: String,
    /// Chat-load boxes: key -> (text, default).
    pub load: BTreeMap<String, (String, f64)>,
}

/// What the VMware settings page holds (_save_vmware_settings).
#[derive(Clone, Debug, Default)]
pub struct VmwareForm {
    pub vmrun_path: String,
    pub vnc_port: String,
    pub vnc_password: String,
    pub vnc_keymap: String,
    pub vnc_host: String,
    pub settle: String,
}

fn num(text: &str, dflt: f64, lo: f64, hi: f64) -> f64 {
    match text.trim().parse::<f64>() {
        Ok(v) if !v.is_nan() => v.clamp(lo, hi),
        _ => dflt,
    }
}

impl App {
    fn window_title(&self) {
        let name = self.st.lock().app_name.clone();
        self.ui(UiEvent::Title(format!("{name} {}: {}", crate::paths::VERSION, crate::vbox::vm_name())));
    }

    // ------------------------------------------------------------------ custom commands
    /// Lines for the custom-command list ("!name -> actions").
    pub fn macro_list(&self) -> Vec<String> {
        self.st
            .lock()
            .custom_commands
            .iter()
            .filter_map(|(k, v)| match v {
                Value::Object(o) if o.contains_key("value") => Some(format!("{k} -> {}", o["value"].as_str().map(String::from).unwrap_or_else(|| o["value"].to_string()))),
                Value::String(s) => Some(format!("{k} -> {s}")),
                _ => None,
            })
            .collect()
    }

    pub fn refresh_macro_list(&self) {
        self.ui(UiEvent::Call("refresh_macro_list".into()));
    }

    fn save_custom_commands(&self) {
        let cc: serde_json::Map<String, Value> = self.st.lock().custom_commands.clone().into_iter().collect();
        self.cfg.write().set("custom_commands", Value::Object(cc));
        self.save_settings();
        self.refresh_macro_list();
    }

    pub fn save_custom_cmd(&self, name: &str, actions: &str) -> bool {
        let mut name = name.trim().to_lowercase();
        let actions = actions.trim();
        if name.is_empty() || actions.is_empty() {
            return false;
        }
        let pre = self.st.lock().command_prefix.clone();
        if !name.starts_with(&pre) {
            name = format!("{pre}{name}");
        }
        self.st.lock().custom_commands.insert(name.clone(), json!({"type": "chain", "value": actions}));
        self.save_custom_commands();
        console_log("SYSTEM", &format!("saved custom command: {name}"));
        true
    }

    /// `line` is the selected list entry ("!name -> actions").
    pub fn delete_custom_cmd(&self, line: &str) {
        let name = line.split(" -> ").next().unwrap_or("").trim().to_string();
        if self.st.lock().custom_commands.remove(&name).is_some() {
            self.save_custom_commands();
            console_log("SYSTEM", &format!("deleted custom command: {name}"));
        }
    }

    pub fn update_say_admin(&self, on: bool) {
        self.st.lock().say_admin_only = on;
    }

    // ------------------------------------------------------------------ settings pages
    /// save_vbox_settings. `vmx_map` is the VMware page's name -> .vmx list.
    pub fn save_vbox_settings(&self, chosen: &str, vbox_path: &str, snapshot: &str, vmx_map: &BTreeMap<String, String>) {
        if self.st.lock().backend == "vmware" {
            if let Some(vmx) = vmx_map.get(chosen) {
                self.st.lock().vmx_path = vmx.clone();
                self.cfg.write().set("vmx_path", json!(vmx));
                let snap = snapshot.trim();
                if !snap.is_empty() {
                    self.cfg.write().set("snapshot", json!(snap));
                    self.st.lock().current_snapshot = snap.into();
                }
                self.save_settings();
                self.log("[system]", &format!("vmware vm saved: {chosen}"), "sysmsg");
                return;
            }
        }
        let chosen = chosen.trim();
        if chosen.is_empty() || chosen.starts_with('(') {
            self.toast("Pick a VM from the list first - none is selected", "warn");
            return;
        }
        {
            let mut c = self.cfg.write();
            c.set("vm_name", json!(chosen));
            c.set("vbox_path", json!(vbox_path));
        }
        self.st.lock().current_snapshot = snapshot.into();
        if let Err(e) = std::fs::write(crate::paths::snap_file(), snapshot) {
            trace("ChatPlaysApp.save_vbox_settings", &e);
        }
        self.save_settings();
        {
            let mut g = crate::vbox::G.write();
            g.vm_name = chosen.into();
            g.vbox_manage_cmd = vbox_path.into();
        }
        self.window_title();
        self.ui(UiEvent::Call("_update_vm_label".into()));
        console_log("SYSTEM", "vm settings saved!");
    }

    pub fn save_general_settings(&self, f: &GeneralForm) {
        let mut pfx = f.prefix.trim().to_string();
        if pfx.is_empty() || pfx.chars().any(char::is_whitespace) || pfx.chars().count() > 3 {
            let keep = self.cfg.read().str("command_prefix", "!");
            self.toast(&format!("The command prefix must be 1-3 characters with no spaces - kept '{keep}'"), "warn");
            pfx = if keep.is_empty() { "!".into() } else { keep };
            self.ui(UiEvent::Call("_set_prefix_box".into()));
        }
        {
            let mut c = self.cfg.write();
            c.set("auto_start", json!(f.auto_start));
            c.set("enable_chat", json!(f.enable_chat));
            c.set("keyboard_layout", json!(f.keyboard_layout));
            c.set("command_prefix", json!(pfx));
            c.set("enable_starting_scene", json!(f.starting_scene));
            c.set("strict_live_check", json!(f.strict_live));
            c.set("app_name", json!(f.app_name));
            c.set("ultra_speed", json!(f.ultra_speed));
            c.set("stats_interval", json!(num(&f.stats_interval, 15.0, 1.0, 3600.0)));
            c.set("typing_speed", json!(num(&f.typing_speed, 0.015, 0.0, 2.0)));
            c.set("key_delay", json!(num(&f.key_delay, 0.015, 0.0, 2.0)));
            c.set("mouse_delay", json!(num(&f.mouse_delay, 0.005, 0.0, 2.0)));
            for (k, (text, dflt)) in &f.load {
                let v = match text.trim().parse::<f64>() {
                    Ok(v) if k == "queue_per_user" || k == "music_queue_max" => json!(v.max(1.0) as i64),
                    Ok(v) if v >= 0.0 => json!(v),
                    _ => json!(dflt),
                };
                c.set(k, v);
            }
        }
        {
            let c = self.cfg.read();
            let show = ["viewer_cooldown", "queue_per_user", "queue_max_age", "music_queue_max"]
                .iter()
                .map(|k| format!("{k}={}", c.get(k).map(|v| v.to_string()).unwrap_or_else(|| "None".into())))
                .collect::<Vec<_>>()
                .join(", ");
            plog("SETTINGS", format!("chat load: {show}"));
        }
        self.save_settings();
        crate::vbox::G.write().keyboard_layout = f.keyboard_layout.clone();
        {
            let mut st = self.st.lock();
            st.command_prefix = pfx;
            st.listening_to_chat = f.enable_chat;
            st.twenty_four_seven_mode = f.auto_start;
            st.app_name = f.app_name.clone();
            st.ultra_speed = f.ultra_speed;
        }
        self.ui(UiEvent::Call("_brand_name".into()));
        self.window_title();
        console_log("SYSTEM", "general settings & timings saved!");
    }

    pub fn save_vmware_settings(&self, f: &VmwareForm) {
        let port: u16 = if f.vnc_port.trim().is_empty() { 5900 } else { f.vnc_port.trim().parse().unwrap_or(5900) };
        let keymap = if f.vnc_keymap.is_empty() { "us".to_string() } else { f.vnc_keymap.clone() };
        let host = if f.vnc_host.trim().is_empty() { "127.0.0.1".to_string() } else { f.vnc_host.trim().to_string() };
        let settle = if f.settle.trim().is_empty() { 1.0 } else { f.settle.trim().parse::<f64>().map(|v| v.clamp(0.0, 5.0)).unwrap_or(1.0) };
        {
            let mut st = self.st.lock();
            st.vmrun_path = f.vmrun_path.trim().into();
            st.vnc_port = port;
            st.vnc_password = f.vnc_password.clone();
            st.vnc_keymap = keymap.clone();
        }
        {
            let mut c = self.cfg.write();
            c.set("vmrun_path", json!(f.vmrun_path.trim()));
            c.set("vnc_host", json!(host));
            c.set("vmware_settle", json!(settle));
            c.set("vnc_port", json!(port));
            c.set("vnc_password", json!(f.vnc_password));
            c.set("vnc_keymap", json!(keymap));
        }
        self.save_settings();
        self.ui(UiEvent::Call("_vmw_status_saved".into()));
    }

    /// Scan for .vmx files in the background; the window gets "_render_vms" with the result in `vmx_found`.
    pub fn scan_vms(&self, root: &str) {
        let Some(me) = self.shared() else { return };
        let root = root.to_string();
        let ok = self.run_bg("scan-vmx", move || {
            let t0 = crate::state::now_f();
            let found = crate::app::find_vmx_files(if root.is_empty() { None } else { Some(std::path::Path::new(&root)) }, 3);
            plog(
                "VMWARE",
                format!(
                    "scanned for .vmx files in {}: {} found in {:.0}ms",
                    if root.is_empty() { "default locations" } else { &root },
                    found.len(),
                    (crate::state::now_f() - t0) * 1000.0
                ),
            );
            *me.vmx_found.lock() = Some((root, found));
            me.ui(UiEvent::Call("_render_vms".into()));
        });
        if !ok {
            plog("VMWARE", "vmx scan already running");
        }
    }

    pub fn save_obs(&self, host: &str, port: &str, password: &str) {
        let r: Result<(), String> = (|| {
            let port: u16 = port.trim().parse().map_err(|e| format!("invalid literal for int(): {e}"))?;
            {
                let mut o = crate::obs::OBS.write();
                o.host = host.trim().into();
                o.port = port;
                o.password = password.into();
            }
            {
                let mut c = self.cfg.write();
                c.set("obs_host", json!(host.trim()));
                c.set("obs_port", json!(port));
            }
            self.save_settings();
            Ok(())
        })();
        match r {
            Ok(()) => self.log("[system]", "obs settings saved.", "sysmsg"),
            Err(e) => self.log("[system]", &format!("[error] obs save: {e}"), "err"),
        }
    }

    // ------------------------------------------------------------------ toggles
    pub fn toggle_overlay_chat(&self) {
        let mut l = LIVE.lock();
        l.overlay_chat_visible = !l.overlay_chat_visible;
    }

    pub fn set_overlay_scale(&self, v: &str) {
        let Ok(v) = v.trim().parse::<f64>() else { return };
        if v.is_nan() {
            return;
        }
        let v = v.clamp(0.5, 4.0);
        LIVE.lock().overlay_scale = v;
        self.cfg.write().set("overlay_scale", json!(v));
        self.save_settings();
        self.toast(&format!("Overlay chat size {}%", (v * 100.0).round() as i64), "ok");
    }

    pub fn toggle_split_overlay(&self) {
        let mut l = LIVE.lock();
        l.split_overlay_mode = !l.split_overlay_mode;
    }

    pub fn toggle_247(&self) {
        let on = {
            let mut st = self.st.lock();
            st.twenty_four_seven_mode = !st.twenty_four_seven_mode;
            st.twenty_four_seven_mode
        };
        self.cfg.write().set("auto_start", json!(on));
        self.save_settings();
    }

    pub fn toggle_chat(&self) {
        let on = {
            let mut st = self.st.lock();
            st.listening_to_chat = !st.listening_to_chat;
            st.listening_to_chat
        };
        self.cfg.write().set("enable_chat", json!(on));
        self.save_settings();
    }

    pub fn cycle_layout(&self) {
        let mut g = crate::vbox::G.write();
        let next = AVAILABLE_LAYOUTS.iter().position(|l| *l == g.keyboard_layout).map(|i| (i + 1) % AVAILABLE_LAYOUTS.len()).unwrap_or(0);
        g.keyboard_layout = AVAILABLE_LAYOUTS[next].into();
    }

    pub fn toggle_pause_chat(&self) {
        let p = {
            let mut st = self.st.lock();
            st.chat_paused = !st.chat_paused;
            st.chat_paused
        };
        self.log("[system]", &format!("chat {}.", if p { "paused" } else { "unpaused" }), "sysmsg");
    }

    pub fn cycle_vm(&self) {
        plog("VM", "cycle vm button pressed");
        let Some(me) = self.shared() else { return };
        self.run_bg("cycle-vm", move || {
            me.advance_vm_state(None, "");
            me.ui(UiEvent::Call("_update_vm_label".into()));
        });
    }

    pub fn skip_song(&self) {
        crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP");
        self.music.st.lock().current = None;
        self.log("[system]", "song skipped.", "sysmsg");
    }

    /// send_flash_ui: true when the flash box should be cleared.
    pub fn send_flash_ui(&self, text: &str) -> bool {
        let t = text.trim();
        if t.is_empty() {
            return false;
        }
        self.send_flash(t, "info", 6);
        true
    }

    // ------------------------------------------------------------------ relay
    /// Start relay_plus / relay_local next to the exe (those are Python helper scripts).
    pub fn launch_relay(&self) {
        let base = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let Some(target) = ["relay_plus.py", "relay_local.py"].iter().map(|c| base.join(c)).find(|p| p.exists()) else {
            self.log("[system]", "[warn] relay_plus.py / relay_local.py not found next to this script.", "err");
            return;
        };
        let mut c = std::process::Command::new(if cfg!(windows) { "python" } else { "python3" });
        c.arg(&target);
        let vid = self.st.lock().active_url.clone();
        if !vid.is_empty() {
            c.arg(vid);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x00000010);
        }
        match c.spawn() {
            Ok(child) => {
                *self.relay_proc.lock() = Some(child);
                self.log("[system]", &format!("relay launched ({}).", target.file_name().unwrap_or_default().to_string_lossy()), "sysmsg");
            }
            Err(e) => self.log("[system]", &format!("[error] launch relay: {e}"), "err"),
        }
    }

    pub fn open_relay(&self, path: &str) {
        let (host, port) = {
            let c = self.cfg.read();
            (c.str("relay_host", "127.0.0.1"), c.i64("relay_port", 8080))
        };
        if let Err(e) = open::that(format!("http://{host}:{port}{path}")) {
            trace("ChatPlaysApp._open_relay", &e);
        }
    }

    // ------------------------------------------------------------------ backups / maintenance page
    /// Returns the status line the backup page shows.
    pub fn backup_config(&self) -> String {
        let name = format!("settings_backup_{}.json", chrono::Local::now().format("%Y%m%d_%H%M%S"));
        let data = serde_json::to_string_pretty(&Value::Object(self.cfg.read().0.clone())).unwrap_or_default();
        match std::fs::write(&name, data) {
            Ok(()) => format!("saved {name}"),
            Err(e) => format!("error: {e}"),
        }
    }

    pub fn save_snaplist(&self) {
        let cur = crate::vbox::vm_name();
        let Some(me) = self.shared() else { return };
        self.run_bg("save-snaplist", move || {
            let snaps = crate::vbox::get_vbox_snapshots(&crate::vbox::vbox_manage_cmd(), &cur);
            let name = format!("snapshots_{}.txt", crate::secrets::safe_guest_filename(if cur.is_empty() { "vm" } else { &cur }));
            let msg = match std::fs::write(&name, snaps.join("\n")) {
                Ok(()) => format!("saved {name} ({} snapshots)", snaps.len()),
                Err(e) => format!("error: {e}"),
            };
            me.ui(UiEvent::Status(msg));
        });
    }

    pub fn clear_server_log(&self) -> String {
        match std::fs::write(crate::paths::log_file(), "") {
            Ok(()) => "server log cleared".into(),
            Err(e) => format!("error: {e}"),
        }
    }

    pub fn reload_settings(&self) -> String {
        let r = crate::config::load_settings(&crate::vbox::vm_name(), &crate::vbox::vbox_manage_cmd());
        *self.cfg.write() = r.config;
        "settings reloaded (restart for full effect)".into()
    }

    pub fn quick_save_settings(&self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.save_settings()));
    }

    /// _restart_app: save, start a fresh copy (keeping --multistream), exit. The window hides itself first.
    pub fn restart_app(&self) {
        self.save_settings();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let args: Vec<String> = std::env::args().skip(1).filter(|a| a.starts_with("--multistream")).collect();
        match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(&args).spawn()) {
            Ok(_) => {
                crate::logging::out_flush(std::time::Duration::from_millis(500));
                crate::crash::hard_exit(0);
            }
            Err(e) => self.log("[system]", &format!("[error] restart: {e}"), "err"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nums() {
        assert_eq!(num("abc", 15.0, 1.0, 3600.0), 15.0);
        assert_eq!(num("0", 15.0, 1.0, 3600.0), 1.0);
        assert_eq!(num("nan", 1.0, 0.0, 2.0), 1.0);
        assert_eq!(num("5", 0.015, 0.0, 2.0), 2.0);
    }
}
