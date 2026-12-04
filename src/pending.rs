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
    /// yt2vm.py ChatPlaysApp._handle_mod_command. Returns true when it handled the command.
    pub fn handle_mod_command(&self, _cmd: &str, _arg: &str, _user: &str, _is_owner: bool) -> bool {
        not_ported("_handle_mod_command");
        false
    }
    pub fn process_vote(&self, _user: &str, _vote_type: &str, _target: i64, _force: bool) {
        not_ported("process_vote");
    }
    pub fn clear_votes(&self) {
        not_ported("active_votes / !votestop");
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
    pub fn send_flash(&self, _text: &str) {
        not_ported("send_flash");
    }
    pub fn start_replay(&self) {
        not_ported("start_replay");
    }
    pub fn discord_on_blocked(&self, _user: &str, _why: &str, _reference: Option<&str>, _listed: bool, _note: &str) {
        not_ported("DiscordBridge.on_blocked");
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
