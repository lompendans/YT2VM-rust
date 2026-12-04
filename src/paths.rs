//! File names and instance handling. Port of the module-level globals in yt2vm.py
//! (`instance_id`, `suffix`, `settings_file`, ... and `_appdir`).

use once_cell::sync::Lazy;
use std::path::PathBuf;

pub const VERSION: &str = "2.5.0";

/// `--multistream` -> 2, `--multistreamN` -> N+1, otherwise 1.
pub static INSTANCE_ID: Lazy<u32> = Lazy::new(|| {
    let mut id = 1;
    for arg in std::env::args() {
        if arg == "--multistream" {
            id = 2;
        } else if let Some(rest) = arg.strip_prefix("--multistream") {
            if let Ok(n) = rest.parse::<u32>() {
                id = n + 1;
            }
        }
    }
    id
});

pub fn is_multistream() -> bool {
    *INSTANCE_ID > 1
}

pub fn flask_port() -> u16 {
    5000 + (*INSTANCE_ID as u16) - 1
}

pub static SUFFIX: Lazy<String> = Lazy::new(|| {
    let id = *INSTANCE_ID;
    if id > 2 {
        format!("_multi{}", id - 1)
    } else if id == 2 {
        "_multi".into()
    } else {
        String::new()
    }
});

/// Directory that holds settings, logs and data (next to the executable).
pub fn appdir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// Python does `os.chdir(_appdir())` on start; we do the same so relative names work.
pub fn enter_appdir() {
    let _ = std::env::set_current_dir(appdir());
}

fn sfx(base: &str, ext: &str) -> String {
    format!("{base}{}{ext}", *SUFFIX)
}

pub fn settings_file() -> String { sfx("settings", ".json") }
pub fn stats_file() -> String { sfx("stats", ".json") }
pub fn log_file() -> String { sfx("server_log", ".txt") }
pub fn snap_file() -> String { sfx("snapshot", ".txt") }
pub fn session_file() -> String { sfx("session", ".txt") }
pub fn logs_file() -> String { sfx("logs", ".json") }
pub fn modlogs_file() -> String { sfx("modlogsandownerlogs", ".json") }
pub fn allmsglogs_file() -> String { sfx("allmsglogs", ".json") }
pub fn voteslogs_file() -> String { sfx("voteslogs", ".json") }
pub const SCANCODES_FILE: &str = "keycodes.json";
pub const MUSICLOGS_FILE: &str = "musiclog.json";
pub fn heartbeat_file() -> String { sfx("heartbeat", ".txt") }
pub fn crashguard_file() -> String { sfx("crashguard", ".txt") }
pub fn relaunch_guard_file() -> String { sfx("relaunch_guard", ".json") }
pub fn fault_log() -> String { sfx("fault_log", ".txt") }
pub fn crash_log() -> String { sfx("crash_log", ".txt") }
pub fn session_log() -> String { sfx("session_log", ".txt") }
pub fn crash_line_log() -> String { sfx("crashed_at_line", ".txt") }
pub fn out_log() -> String { sfx("output_log", ".txt") }
pub fn trace_log() -> String { sfx("trace_log", ".txt") }
pub fn debug_log() -> String { sfx("debug_log", ".txt") }
