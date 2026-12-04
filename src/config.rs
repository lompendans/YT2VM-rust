//! Settings: port of ChatPlaysApp.load_settings / save_settings and _sanitize_config.
//! The config stays a JSON object (like the Python dict) so existing settings.json
//! files load unchanged; typed getters replace `self.config.get(k, d)`.

use crate::logging::{plog, trace};
use crate::paths;
use chrono::Local;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;
use std::time::Instant;

pub type Obj = Map<String, Value>;

#[derive(Clone, Debug, Default)]
pub struct Config(pub Obj);

impl Config {
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.0.get(k)
    }
    pub fn set(&mut self, k: &str, v: impl Into<Value>) {
        self.0.insert(k.to_string(), v.into());
    }
    pub fn bool(&self, k: &str, d: bool) -> bool {
        match self.0.get(k) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(d),
            Some(Value::String(s)) => !s.is_empty(),
            Some(Value::Null) => false,
            Some(_) => true,
            None => d,
        }
    }
    pub fn f64(&self, k: &str, d: f64) -> f64 {
        match self.0.get(k) {
            Some(Value::Number(n)) => n.as_f64().unwrap_or(d),
            Some(Value::String(s)) => s.trim().parse().unwrap_or(d),
            Some(Value::Bool(b)) => *b as i64 as f64,
            _ => d,
        }
    }
    pub fn i64(&self, k: &str, d: i64) -> i64 {
        match self.0.get(k) {
            Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(d),
            Some(Value::String(s)) => s.trim().parse::<f64>().map(|f| f as i64).unwrap_or(d),
            Some(Value::Bool(b)) => *b as i64,
            _ => d,
        }
    }
    pub fn str(&self, k: &str, d: &str) -> String {
        match self.0.get(k) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => d.to_string(),
            Some(v) => v.to_string(),
        }
    }
    pub fn obj(&self, k: &str) -> Obj {
        self.0.get(k).and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }
    pub fn list(&self, k: &str) -> Vec<Value> {
        self.0.get(k).and_then(|v| v.as_array().cloned()).unwrap_or_default()
    }
    pub fn str_list(&self, k: &str) -> Vec<String> {
        self.list(k).into_iter().filter_map(|v| v.as_str().map(String::from)).collect()
    }
}

/// The default settings, exactly as in yt2vm.py `load_settings`.
pub fn default_config(default_vm: &str, vbox_path: &str) -> Obj {
    let v = json!({
        "youtube_url": "", "vm_name": default_vm, "vbox_path": vbox_path, "auto_start": false,
        "enable_chat": true, "strict_live_check": true, "keyboard_layout": "US", "command_prefix": "!",
        "stats_interval": 15, "typing_speed": 0.015, "key_delay": 0.015, "mouse_delay": 0.005,
        "enable_starting_scene": true, "app_name": "YT2VM", "ultra_speed": false, "osvoting_enabled": false,
        "ui_theme": "original", "auto_recover": true, "low_power": false, "snippets": [], "sound_sources": [],
        "backend": "virtualbox", "allow_viewer_shell": false, "protect_vm": false, "rate_limit_enabled": true,
        "use_customtkinter": false, "use_ttkbootstrap": true, "viewer_cooldown": 1.5, "viewer_rate_limit": 7,
        "max_type_len": 200, "flask_bind_lan": false, "vmx_path": "", "vnc_keymap": "us", "vmware_settle": 1.0,
        "vnc_host": "127.0.0.1", "auto_kill_vnc": true, "altgr_mode": "alt_r",
        "custom_commands": {},
        "b64_filter": true, "discord_enabled": false, "discord_mode": "crossplay",
        "discord_guild_id": "", "discord_channel_id": "", "discord_log_channel_id": "",
        "discord_owner_ids": "", "discord_screens": true, "discord_log_all": true,
        "plugins_enabled": {}, "plugin_settings": {}, "plugin_market_autoload": true, "plugin_owner_keys": {},
        "update_mode": "auto", "update_every": "1h",
        "changevm_whitelist": [], "changevm_snapshots": {}, "command_power": {},
        "sendfile_enabled": true, "guest_user": "", "sendfile_dir": "", "sendfile_max_mb": 50,
        "osvote_cmd": "changevm", "osvote_style": "cmd", "osvote_needed": 3, "osvote_time": 90,
        "osvote_cooldown": 300, "changevm_aliases": {},
        "vote_needed_revert": 2, "vote_needed_restart": 2, "vote_time": 60,
        "ui_text_size": 0, "music_queue_max": 8, "relay_port": 8080, "relay_host": "127.0.0.1", "overlay_scale": 1.4,
        "viewer_chain_max_wait": 10, "viewer_chain_max_steps": 12,
        "ai_enabled": false, "ai": {}, "ai_profiles": {}, "obs_scene_guard": true, "vm_programs": {},
        "enc_strikes": 3, "enc_ban_minutes": 60
    });
    v.as_object().cloned().unwrap()
}

fn py_float(v: &Value) -> Option<f64> {
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => return n.as_f64(),
        _ => v.to_string(),
    };
    let f: f64 = s.parse().ok()?;
    if f.is_finite() { Some(f) } else { None }
}

/// Repair values whose type doesn't match the default. Returns the repaired keys.
pub fn sanitize_config(cfg: &mut Obj, base: &Obj) -> Vec<String> {
    let mut fixed = Vec::new();
    for (k, dv) in base {
        let Some(v) = cfg.get(k).cloned() else { continue };
        let repl: Option<Value> = match dv {
            Value::Bool(_) => match &v {
                Value::Bool(_) => None,
                Value::Number(_) | Value::String(_) => {
                    let s = match &v { Value::String(s) => s.clone(), o => o.to_string() };
                    let s = s.trim().to_lowercase();
                    // Python: str(1.0) == "1.0" is not in the list -> False
                    Some(Value::Bool(matches!(s.as_str(), "1" | "true" | "yes" | "on")))
                }
                _ => Some(dv.clone()),
            },
            Value::Number(dn) => {
                let ok = matches!(&v, Value::Number(n) if n.as_f64().map(|f| !f.is_nan()).unwrap_or(false));
                if ok {
                    None
                } else {
                    Some(match py_float(&v).filter(|_| !v.is_boolean()) {
                        Some(f) if dn.is_i64() || dn.is_u64() => json!(f.trunc() as i64),
                        Some(f) => json!(f),
                        None => dv.clone(),
                    })
                }
            }
            Value::String(_) => match &v {
                Value::String(_) => None,
                Value::Null | Value::Object(_) | Value::Array(_) => Some(dv.clone()),
                Value::Bool(b) => Some(Value::String(if *b { "True".into() } else { "False".into() })),
                o => Some(Value::String(o.to_string())),
            },
            Value::Array(_) => if v.is_array() { None } else { Some(dv.clone()) },
            Value::Object(_) => if v.is_object() { None } else { Some(dv.clone()) },
            Value::Null => None,
        };
        // Python treats a bool value for a numeric default as wrong too.
        let repl = match (dv, &v, repl) {
            (Value::Number(_), Value::Bool(_), _) => Some(dv.clone()),
            (_, _, r) => r,
        };
        if let Some(r) = repl {
            cfg.insert(k.clone(), r);
            fixed.push(k.clone());
        }
    }
    if !fixed.is_empty() {
        plog("SETTINGS", format!("repaired settings with the wrong type: {}", fixed.join(", ")));
    }
    fixed
}

pub struct LoadResult {
    pub config: Config,
    /// Message shown as a toast after start (Python `self._settings_note`).
    pub note: Option<String>,
}

pub fn load_settings(default_vm: &str, vbox_path: &str) -> LoadResult {
    let sf = paths::settings_file();
    let mut cfg = default_config(default_vm, vbox_path);
    let base = cfg.clone();
    let mut note = None;
    if Path::new(&sf).exists() {
        let mut loaded: Option<Obj> = None;
        for path in [sf.clone(), format!("{sf}.bak")] {
            if !Path::new(&path).exists() {
                continue;
            }
            let res: Result<Obj, String> = fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| format!("JSONDecodeError: {e}")))
                .and_then(|v| v.as_object().cloned().ok_or_else(|| "ValueError: settings file doesn't hold a JSON object".into()));
            match res {
                Ok(d) => {
                    if path != sf {
                        plog("SETTINGS", format!("{sf} was damaged - loaded the backup {path}"));
                        note = Some("Your settings file was damaged, so the last good copy was loaded.".into());
                    }
                    loaded = Some(d);
                    break;
                }
                Err(e) => {
                    plog("SETTINGS", format!("couldn't read {path}: {e}"));
                    if path == sf {
                        let keep = format!("{sf}.damaged-{}", Local::now().format("%Y%m%d-%H%M%S"));
                        match fs::copy(&sf, &keep) {
                            Ok(_) => plog("SETTINGS", format!("kept the damaged file as {keep}")),
                            Err(e2) => trace("load_settings.keep", &e2),
                        }
                    }
                }
            }
        }
        match loaded {
            Some(d) => {
                for (k, v) in d {
                    cfg.insert(k, v);
                }
                sanitize_config(&mut cfg, &base);
                let pfx = match cfg.get("command_prefix") { Some(Value::String(s)) => s.clone(), _ => String::new() };
                if pfx.trim().is_empty() || pfx.chars().any(char::is_whitespace) || pfx.chars().count() > 3 {
                    cfg.insert("command_prefix".into(), json!("!"));
                }
            }
            None => {
                note = Some("Your settings file couldn't be read, so YT2VM started with default settings. The old file was kept next to it.".into());
            }
        }
    }
    LoadResult { config: Config(cfg), note }
}

static SAVE_LOCK: Mutex<Option<Instant>> = Mutex::new(None);

pub fn save_settings(cfg: &Config) {
    let mut last_bak = SAVE_LOCK.lock();
    let sf = paths::settings_file();
    let text = match serde_json::to_string_pretty(&Value::Object(cfg.0.clone())) {
        Ok(t) => t,
        Err(e) => {
            plog("SETTINGS", format!("saving settings failed: {e}"));
            return;
        }
    };
    // Python's json.dumps(indent=4)
    let text = reindent4(&text);
    let tmp = format!("{sf}.tmp");
    let r = (|| -> std::io::Result<()> {
        {
            use std::io::Write;
            let mut f = fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            let _ = f.sync_all();
        }
        if Path::new(&sf).exists() && last_bak.map(|t| t.elapsed().as_secs() > 60).unwrap_or(true) {
            match fs::copy(&sf, format!("{sf}.bak")) {
                Ok(_) => *last_bak = Some(Instant::now()),
                Err(e) => trace("save_settings.bak", &e),
            }
        }
        fs::rename(&tmp, &sf)
    })();
    if let Err(e) = r {
        plog("SETTINGS", format!("saving settings failed: {e}"));
    }
}

/// serde_json pretty-prints with 2 spaces; Python writes 4.
pub fn reindent4(s: &str) -> String {
    s.lines()
        .map(|l| {
            let n = l.len() - l.trim_start_matches(' ').len();
            format!("{}{}", " ".repeat(n * 2), &l[n..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_repairs_types() {
        let base = default_config("vm", "VBoxManage");
        let mut cfg = base.clone();
        cfg.insert("auto_start".into(), json!("yes"));
        cfg.insert("stats_interval".into(), json!("20"));
        cfg.insert("typing_speed".into(), json!("abc"));
        cfg.insert("app_name".into(), json!(5));
        cfg.insert("snippets".into(), json!("x"));
        cfg.insert("viewer_rate_limit".into(), json!(true));
        let fixed = sanitize_config(&mut cfg, &base);
        assert_eq!(cfg["auto_start"], json!(true));
        assert_eq!(cfg["stats_interval"], json!(20));
        assert_eq!(cfg["typing_speed"], json!(0.015));
        assert_eq!(cfg["app_name"], json!("5"));
        assert_eq!(cfg["snippets"], json!([]));
        assert_eq!(cfg["viewer_rate_limit"], json!(7));
        assert_eq!(fixed.len(), 6);
    }
}
