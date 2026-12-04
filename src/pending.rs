//! Methods that ported code already calls but that are NOT ported yet.
//! Each one only logs "not ported yet" (once per name) so the rest of the app runs.
//! When one is ported, move it to its real module and delete it here.
//! None of these count as ported on the status page.

use crate::app::{App, UiEvent};
use crate::logging::plog;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashSet;

static SEEN: Lazy<Mutex<HashSet<&'static str>>> = Lazy::new(Default::default);

fn not_ported(name: &'static str) {
    if SEEN.lock().insert(name) {
        plog("PORT", format!("{name} is not ported to Rust yet - skipped"));
    }
}

impl App {
    pub fn discord_announce(&self, _text: &str) {
        // Discord bridge not ported yet
    }
    pub fn obs_media_action(&self, _action: &str) {
        not_ported("obs_media_action");
    }
    pub fn obs_media_action_later(&self, _action: &str, _delay: f64) {
        not_ported("obs_media_action");
    }
    pub fn clear_current_song(&self) {
        not_ported("music player");
    }
    pub fn shuffle_music_queue(&self) {
        not_ported("music player");
    }
    pub fn queue_music(&self, _url: &str, _user: &str, _is_owner: bool, _is_mod: bool, _bypass: bool) {
        not_ported("queue_music");
    }
    pub fn check_copyright(&self, _url: &str) -> (bool, String) {
        not_ported("check_copyright");
        (false, "not ported yet".into())
    }
    pub fn send_help(&self, _user: &str, _is_mod: bool, _is_admin: bool, _is_owner: bool, _src: &str) {
        not_ported("_send_help");
    }
    pub fn cmd_screenshot(&self, _user: &str) {
        not_ported("_cmd_screenshot");
    }
    pub fn ai_chat_cmd(&self, _cmd: &str, _arg: &str, _user: &str, _is_admin: bool) {
        not_ported("_ai_chat_cmd");
    }
    pub fn ai_chat_feed(&self, _user: &str, _text: &str, _src: &str) {
        // the AI player is not ported yet; nothing to feed
    }
    pub fn ai_capture_note(&self, _clean_user: &str, _note: &str) {
        // only used while the AI player runs a step
    }
    pub fn mod_changevm(&self, _user: &str, _arg: &str, _is_owner: bool) {
        not_ported("_mod_changevm");
    }
    pub fn os_vote(&self, _user: &str, _arg: &str, _direct: bool) {
        not_ported("os_vote");
    }
    pub fn set_obs_scene(&self, _scene: &str) {
        not_ported("set_obs_scene");
    }
    /// (current song title, songs queued)
    pub fn music_now(&self) -> (String, usize) {
        not_ported("music player");
        ("nothing".into(), 0)
    }
    pub fn kill_vnc_squatters(&self, _why: &str) -> Vec<String> {
        not_ported("kill_vnc_squatters");
        Vec::new()
    }
    pub fn trace_report(&self, _n: usize) -> String {
        not_ported("_trace_report");
        "trace report is not ported yet".into()
    }
    /// Python runs this on a thread; the port must do the same.
    pub fn switch_to_vm(&self, _name: &str) {
        not_ported("switch_to_vm");
    }
    pub fn kill_vbox_global(&self) {
        not_ported("_kill_vbox_global");
    }
    pub fn dismiss_crash_dialogs(&self) {
        not_ported("_dismiss_crash_dialogs");
    }
    pub fn kill_vbox_tasks(&self) {
        not_ported("_kill_vbox_tasks");
    }
    pub fn start_replay(&self) {
        not_ported("start_replay");
    }
    pub fn discord_on_blocked(&self, _user: &str, _why: &str, _reference: Option<&str>, _listed: bool, _note: &str) {
        not_ported("DiscordBridge.on_blocked");
    }
    pub fn do_vm_maintenance(&self, _action: &str, _arg: &str, _user: &str) -> bool {
        not_ported("_do_vm_maintenance");
        false
    }
    pub fn discord_maint(&self, _text: &str, _ok: bool) {
        not_ported("_discord_maint");
    }
    pub fn discord_press(&self, _cmd: &str, _arg: &str, _user: &str) {
        // Discord bridge not ported yet
    }
    pub fn ai_on_exec(&self, _cmd: &str, _arg: &str, _user: &str) {
        // the AI player is not ported yet
    }
    pub fn flag_com_error(&self, _err: &str) {
        // COM session not ported yet (CLI input only)
    }
    pub fn ensure_com_session(&self) -> bool {
        not_ported("_ensure_session (COM)");
        false
    }
    pub fn mouse_click(&self, _button: i64, _times: i64) -> Result<(), String> {
        not_ported("mouse (COM IMouse)");
        Ok(())
    }
    pub fn mouse_event(&self, _dx: i64, _dy: i64, _dz: i64, _buttons: i64) -> Result<(), String> {
        not_ported("mouse (COM IMouse)");
        Ok(())
    }
    pub fn mouse_abs(&self, _x: i64, _y: i64, _buttons: i64) -> Result<(), String> {
        not_ported("mouse (COM IMouse)");
        Ok(())
    }
    pub fn mouse_drag(&self, _dx: i64, _dy: i64) -> Result<(), String> {
        not_ported("mouse (COM IMouse)");
        Ok(())
    }
    pub fn vmware_exec(&self, _cmd: &str, _arg: &str) -> Result<(), String> {
        not_ported("VMwareController");
        Ok(())
    }
    pub fn vmware_is_running(&self) -> Result<bool, String> {
        not_ported("VMwareController");
        Ok(false)
    }
    pub fn vmware_disconnect(&self) {
        not_ported("VMwareController");
    }
    pub fn pico_connected(&self) -> bool {
        false
    }
    pub fn pico_dispatch(&self, _cmd: &str, _arg: &str) -> Result<(), String> {
        not_ported("PicoController");
        Ok(())
    }
    /// Ported: yt2vm.py _chat_pane_msg (lives here until the window module exists).
    pub fn chat_pane_msg(&self, user: &str, text: &str, is_mod: bool, is_owner: bool, src: &str) {
        let label = crate::state::source_label(src);
        let user = if label.is_empty() {
            user.to_string()
        } else {
            let n = user.trim_start_matches('@').trim();
            format!("{label} -> {}", if n.is_empty() { user } else { n })
        };
        self.ui(UiEvent::ChatPane {
            user,
            text: text.into(),
            kind: if text.trim().starts_with(&self.prefix()) { "cmd".into() } else { "usr".into() },
            badge: if is_owner { "OWNER".into() } else if is_mod { "MOD".into() } else { String::new() },
            is_mod,
            is_owner,
            src: src.into(),
        });
    }
}
