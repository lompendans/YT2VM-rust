//! Keyboard tables and small input helpers. Port of the `_dkd` scancode table
//! (+ keycodes.json load/refresh), is_dead_key, _wait_seconds, get_typed_codes,
//! payload_is_dangerous, clean_text, parse_xy, safe_int, escape_html.

use crate::encfilter::normalize_payload;
use crate::paths::SCANCODES_FILE;
use once_cell::sync::Lazy;
use serde_json::Value;
use std::collections::HashMap;

pub type Codes = Vec<u32>;

const DEFAULT_KEYCODES: &str = include_str!("../assets/keycodes.json");

pub struct KeyTables {
    pub raw: HashMap<String, Codes>,
    /// layout -> level ("noshift" / "shift" / "altgr") -> char -> codes
    pub layouts: HashMap<String, HashMap<String, HashMap<String, Codes>>>,
}

fn parse_tables(v: &Value) -> Option<KeyTables> {
    let codes = |o: &Value| -> HashMap<String, Codes> {
        o.as_object()
            .map(|m| {
                m.iter()
                    .map(|(k, v)| (k.clone(), v.as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as u32)).collect()).unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let raw = codes(v.get("RAW")?);
    let mut layouts = HashMap::new();
    for (name, lv) in v.get("LAYOUTS")?.as_object()? {
        let mut levels = HashMap::new();
        for lvl in ["noshift", "shift", "altgr"] {
            levels.insert(lvl.to_string(), lv.get(lvl).map(codes).unwrap_or_default());
        }
        layouts.insert(name.clone(), levels);
    }
    Some(KeyTables { raw, layouts })
}

/// Loads keycodes.json next to the app, rewriting it when missing or outdated (VERSION 5).
pub static TABLES: Lazy<KeyTables> = Lazy::new(|| {
    let default: Value = serde_json::from_str(DEFAULT_KEYCODES).expect("bundled keycodes.json");
    let loaded = std::fs::read_to_string(SCANCODES_FILE)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|d| d.get("LAYOUTS").is_some() && d.get("RAW").is_some() && d.get("VERSION") == default.get("VERSION"));
    let data = match loaded {
        Some(d) => d,
        None => {
            let _ = std::fs::write(SCANCODES_FILE, DEFAULT_KEYCODES);
            default.clone()
        }
    };
    parse_tables(&data).or_else(|| parse_tables(&default)).unwrap()
});

pub fn scancode(name: &str) -> Option<&'static Codes> {
    TABLES.raw.get(name)
}

fn dead_keys(layout: &str) -> &'static str {
    match layout {
        "DANISH" | "NORWEGIAN" | "SWEDISH" => "\u{b4}`\u{a8}^~",
        "GERMAN" => "^\u{b4}`",
        "FRENCH" => "\u{a8}~`",
        "TURKISH" => "^\u{a8}~`\u{b4}",
        _ => "",
    }
}

pub fn is_dead_key(ch: char, layout: &str) -> bool {
    let l = layout.to_uppercase();
    if !dead_keys(&l).contains(ch) {
        return false;
    }
    if l == "FRENCH" && ch == '^' {
        return false;
    }
    let Some(t) = TABLES.layouts.get(&l) else { return false };
    let s = ch.to_string();
    ["noshift", "shift", "altgr"].iter().any(|lv| t.get(*lv).map(|m| m.contains_key(&s)).unwrap_or(false))
}

/// `!wait` argument: `2`, `2s`, `500ms`, `1.5 sec`, `2m` ... capped.
pub fn wait_seconds(arg: &str, default: f64, cap: f64) -> f64 {
    let s = arg.trim().to_lowercase().replace(' ', "");
    if s.is_empty() {
        return default;
    }
    let num = |x: &str| x.parse::<f64>().ok();
    let v = if let Some(x) = s.strip_suffix("ms") {
        num(x).map(|v| v / 1000.0)
    } else if let Some(x) = s.strip_suffix("sec") {
        num(x)
    } else if let Some(x) = s.strip_suffix("secs") {
        num(x)
    } else if let Some(x) = s.strip_suffix('s') {
        num(x)
    } else if let Some(x) = s.strip_suffix('m') {
        num(x).map(|v| v * 60.0)
    } else if let Some(x) = s.strip_suffix("min") {
        num(x).map(|v| v * 60.0)
    } else {
        num(&s)
    };
    match v {
        Some(v) if !v.is_nan() => v.min(cap).max(0.0),
        _ => default,
    }
}

pub const SHIFT: &[u32] = &[0x2A];
pub const ALTGR: &[u32] = &[0xE0, 0x38];

/// (modifier press sequences, key codes) for typing `ch` on `layout`.
pub fn get_typed_codes(ch: char, layout: &str) -> (Vec<Vec<u32>>, Codes) {
    let shift = || vec![SHIFT.to_vec()];
    let altgr = || vec![ALTGR.to_vec()];
    let us = &TABLES.layouts["US"];
    let target = TABLES.layouts.get(layout).unwrap_or(us);
    let (no, sh, al) = (&target["noshift"], &target["shift"], &target["altgr"]);
    let c = ch.to_string();
    let lower: String = ch.to_lowercase().collect();
    if let Some(v) = sh.get(&c) { return (shift(), v.clone()); }
    if let Some(v) = al.get(&c) { return (altgr(), v.clone()); }
    if let Some(v) = no.get(&c) { return (vec![], v.clone()); }
    if ch.is_uppercase() { if let Some(v) = no.get(&lower) { return (shift(), v.clone()); } }
    if lower != c { if let Some(v) = no.get(&lower) { return (shift(), v.clone()); } }
    if let Some(v) = no.get(&lower) { return (vec![], v.clone()); }
    if let Some(v) = us["shift"].get(&c) { return (shift(), v.clone()); }
    if let Some(v) = us["noshift"].get(&c) { return (vec![], v.clone()); }
    if ch.is_uppercase() { if let Some(v) = us["noshift"].get(&lower) { return (shift(), v.clone()); } }
    if let Some(v) = us["noshift"].get(&lower) { return (vec![], v.clone()); }
    (vec![], vec![0])
}

const DANGEROUS: &[&str] = &[
    "shutdown", "logoff", "poweroff", "slidetoshutdown", "format ", "diskpart", "bcdedit", "vssadmin", "cipher /w",
    "del /f", "del /q", "rd /s", "rmdir /s", "reg delete", "regdelete", "rundll32", "taskkill", "net user",
    "net localgroup", "wmic ", "powershell -e", "-encodedcommand", "invoke-expression", "iex(", "downloadstring",
    "certutil -urlcache", "bitsadmin /transfer", "mshta ", "attrib +h", "icacls", "takeown", "sc delete",
    "schtasks /create", "wscript", "cscript", "vssadmin delete", "cipher", "fsutil",
];
const IP_GRABBERS: &[&str] = &[
    "iplogger", "grabify", "ipgrabber", "ipinfo", "ifconfig.me", "icanhazip", "whatismyip", "whatismyipaddress",
    "ipify", "ip-api", "ipapi", "freegeoip", "geoip", "iplocation", "iptracker", "ip-tracker", "blasze", "yip.su",
    "2no.co", "ipstack", "ipdata", "showmyip", "myipaddress", "ip-lookup", "iplocator",
];

/// yt2vm.py `_dpl`: the built-in list plus words mods add with !blockword (until restart).
pub static DPL: once_cell::sync::Lazy<parking_lot::RwLock<Vec<String>>> =
    once_cell::sync::Lazy::new(|| parking_lot::RwLock::new(DANGEROUS.iter().map(|s| s.to_string()).collect()));

/// Which dangerous fragment `text` contains (also through leetspeak), if any.
pub fn payload_is_dangerous(text: &str) -> Option<String> {
    let raw = text.to_lowercase();
    let dpl = DPL.read();
    if let Some(f) = dpl.iter().find(|f| raw.contains(f.as_str())) {
        return Some(f.clone());
    }
    let norm = normalize_payload(text);
    dpl.iter().map(|s| s.as_str()).chain(IP_GRABBERS.iter().copied()).find(|frag| {
        let nf = normalize_payload(frag);
        nf.chars().count() >= 4 && norm.contains(&nf)
    }).map(|s| s.to_string())
}

/// Drop characters outside the BMP.
pub fn clean_text(text: &str) -> String {
    text.chars().filter(|c| (*c as u32) <= 0xFFFF).collect()
}

pub fn safe_int(val: &str, lo: Option<i64>, hi: Option<i64>) -> Option<i64> {
    let s = val.trim();
    let mut n = s.parse::<i64>().ok().or_else(|| s.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.trunc() as i64))?;
    if let Some(lo) = lo { if n < lo { n = lo; } }
    if let Some(hi) = hi { if n > hi { n = hi; } }
    Some(n)
}

pub fn safe_int_or(val: &str, default: i64, lo: Option<i64>, hi: Option<i64>) -> i64 {
    safe_int(val, lo, hi).unwrap_or(default)
}

pub fn parse_xy(arg: &str, lo: i64, hi: i64) -> Option<(i64, i64)> {
    let s = arg.replace(',', " ");
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() != 2 {
        return None;
    }
    Some((safe_int(p[0], Some(lo), Some(hi))?, safe_int(p[1], Some(lo), Some(hi))?))
}

pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(wait_seconds("500ms", 0.5, 30.0), 0.5);
        assert_eq!(wait_seconds("2m", 0.5, 30.0), 30.0);
        assert_eq!(wait_seconds("1.5 sec", 0.5, 30.0), 1.5);
        assert_eq!(wait_seconds("abc", 0.5, 30.0), 0.5);
        assert_eq!(get_typed_codes('A', "US"), (vec![vec![0x2A]], vec![30]));
        assert_eq!(get_typed_codes('@', "GERMAN"), (vec![vec![0xE0, 0x38]], vec![16]));
        assert!(is_dead_key('^', "GERMAN"));
        assert!(!is_dead_key('^', "FRENCH"));
        assert_eq!(payload_is_dangerous("open sh0utd0wn now"), None);
        assert_eq!(payload_is_dangerous("shutdown /s"), Some("shutdown".to_string()));
        assert_eq!(payload_is_dangerous("go to gr4bify dot link"), Some("grabify".to_string()));
        assert_eq!(parse_xy("10,20", 0, 16384), Some((10, 20)));
        assert_eq!(parse_xy("10", 0, 16384), None);
        assert_eq!(safe_int("3.9", None, None), Some(3));
    }
}
