//! File names and instance handling. Port of the module-level globals in yt2vm.py
//! (`instance_id`, `suffix`, `settings_file`, ... and `_appdir`).

use once_cell::sync::Lazy;
use std::path::PathBuf;

pub const VERSION: &str = "2.5.1";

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

/// Folder the executable lives in.
pub fn appdir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

/// Folder that holds settings, logs and data: `%APPDATA%\YT2VM` (or `$XDG_CONFIG_HOME/YT2VM`,
/// `~/.config/YT2VM`). A file named `portable` or `portable.txt` next to the exe keeps
/// everything next to the exe instead, like the Python version.
pub fn data_dir() -> PathBuf {
    static DIR: Lazy<PathBuf> = Lazy::new(|| {
        let exe = appdir();
        if exe.join("portable").exists() || exe.join("portable.txt").exists() {
            return exe;
        }
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        match base.map(|b| b.join("YT2VM")) {
            Some(d) if std::fs::create_dir_all(&d).is_ok() => d,
            _ => exe,
        }
    });
    DIR.clone()
}

/// One-time copy of an old exe-folder setup (settings, logs, stats, AI db ...) into the data
/// folder, so updating to this build keeps everything. Files are copied, never moved.
fn migrate_from_exe_dir(data: &std::path::Path) {
    let exe = appdir();
    if exe == data || data.join(settings_file()).exists() || !exe.join(settings_file()).exists() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(&exe) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
        if matches!(ext.as_str(), "exe" | "pdb" | "dll" | "py" | "pyc" | "zip") {
            continue;
        }
        let _ = std::fs::copy(&p, data.join(e.file_name()));
    }
}

/// Python does `os.chdir(_appdir())` on start; we chdir into the data folder so every
/// relative file name (settings.json, logs, stats ...) lands there.
pub fn enter_appdir() {
    let d = data_dir();
    migrate_from_exe_dir(&d);
    let _ = std::env::set_current_dir(&d);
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
