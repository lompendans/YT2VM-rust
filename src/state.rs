//! Shared runtime state used by the chat, overlays and stats.
//! Port of the module globals around yt2vm.py 8070-8293: chat history and message
//! buffer, command stats (save_stats), overlay switches, source_label,
//! overlay_icon_svg, safe_avatar_url, remember_avatar, set_vm_status,
//! vm_status_view, add_to_history.

use crate::keyboard::escape_html;
use crate::logging::{now_str, trace};
use crate::paths::{self, appdir};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_f() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

// ------------------------------------------------------------------ chat history
#[derive(Clone, Debug, Serialize)]
pub struct ChatMsg {
    pub u: String,
    pub m: String,
    pub t: String,
    pub is_admin: bool,
    pub is_owner: bool,
    pub src: String,
    pub name: String,
    pub ts: f64,
    pub av: String,
    pub id: u64,
}

pub struct History {
    pub web_chat: VecDeque<ChatMsg>, // maxlen 50
    pub buffer: VecDeque<ChatMsg>,   // maxlen 200
    pub last_id: u64,
}

pub static HISTORY: Lazy<Mutex<History>> =
    Lazy::new(|| Mutex::new(History { web_chat: VecDeque::new(), buffer: VecDeque::new(), last_id: 0 }));

pub fn source_label(src: &str) -> &'static str {
    match src.trim().to_lowercase().as_str() {
        "discord" => "Discord",
        "youtube" => "YouTube",
        _ => "",
    }
}

/// When this process started (Python script_start_time).
pub static SCRIPT_START: once_cell::sync::Lazy<f64> = once_cell::sync::Lazy::new(now_f);

pub fn add_to_history(user: &str, msg: &str, tag: &str, is_mod: bool, is_owner: bool, src: &str, avatar: &str) {
    let label = source_label(src);
    let mut name = user.to_string();
    let shown = if !label.is_empty() {
        let n = name.trim_start_matches('@').trim().to_string();
        if !n.is_empty() {
            name = n;
        }
        format!("{label} -> {name}")
    } else {
        name.clone()
    };
    let av = if label.is_empty() { String::new() } else { remember_avatar(label, &name, avatar) };
    let mut h = HISTORY.lock();
    h.last_id += 1;
    let m = ChatMsg {
        u: escape_html(&shown),
        m: escape_html(msg),
        t: tag.to_string(),
        is_admin: is_mod,
        is_owner,
        src: label.to_string(),
        name: escape_html(&name),
        ts: (now_f() * 10.0).round() / 10.0,
        av,
        id: h.last_id,
    };
    h.web_chat.push_back(m.clone());
    if h.web_chat.len() > 50 {
        h.web_chat.pop_front();
    }
    h.buffer.push_back(m);
    if h.buffer.len() > 200 {
        h.buffer.pop_front();
    }
}

// ------------------------------------------------------------------ avatars
const AVATAR_HOSTS: &[&str] = &["ggpht.com", "googleusercontent.com", "ytimg.com", "discordapp.com", "discordapp.net", "discord.com"];
static AVATAR_BAD: Lazy<Regex> = Lazy::new(|| Regex::new(r#"[\s"'<>\\`]"#).unwrap());

/// Only https picture links from YouTube/Google and Discord hosts.
pub fn safe_avatar_url(url: &str) -> String {
    let mut u = url.trim().to_string();
    if u.starts_with("//") {
        u = format!("https:{u}");
    }
    if !u.starts_with("https://") || u.chars().count() > 700 || AVATAR_BAD.is_match(&u) {
        return String::new();
    }
    let rest = &u["https://".len()..];
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = hostport.rsplit('@').next().unwrap_or("");
    let host = if hostport.starts_with('[') {
        hostport.split(']').next().unwrap_or("").trim_start_matches('[').to_string()
    } else {
        hostport.split(':').next().unwrap_or("").to_string()
    }
    .to_lowercase();
    if !AVATAR_HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) {
        return String::new();
    }
    u
}

struct AvatarCache {
    map: HashMap<(String, String), String>,
    order: VecDeque<(String, String)>,
}
static AVATARS: Lazy<Mutex<AvatarCache>> = Lazy::new(|| Mutex::new(AvatarCache { map: HashMap::new(), order: VecDeque::new() }));

pub fn remember_avatar(src: &str, name: &str, url: &str) -> String {
    let u = safe_avatar_url(url);
    let key = (src.to_lowercase(), name.trim_start_matches('@').trim().to_lowercase());
    if key.1.is_empty() {
        return String::new();
    }
    let mut c = AVATARS.lock();
    if u.is_empty() {
        return c.map.get(&key).cloned().unwrap_or_default();
    }
    c.order.retain(|k| *k != key);
    c.order.push_back(key.clone());
    c.map.insert(key, u.clone());
    while c.order.len() > 5000 {
        if let Some(old) = c.order.pop_front() {
            c.map.remove(&old);
        }
    }
    u
}

// ------------------------------------------------------------------ overlay icons
fn builtin_icon(name: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match name {
        "youtube" => (include_str!("../assets/icons/youtube.svg"), None),
        "discord" => (include_str!("../assets/icons/discord.svg"), None),
        "mod" => (include_str!("../assets/icons/mod.svg"), Some("#5E84F1")),
        "owner" => (include_str!("../assets/icons/owner.svg"), Some("#FFD700")),
        "eye" => (include_str!("../assets/icons/eye.svg"), Some("#1E90FF")),
        "likes" => (include_str!("../assets/icons/likes.svg"), Some("#2FD12F")),
        _ => return None,
    })
}

static SVG_TAG: Lazy<Regex> = Lazy::new(|| Regex::new(r"<svg\b[^>]*>").unwrap());
static FILL_ATTR: Lazy<Regex> = Lazy::new(|| Regex::new(r#"\sfill="[^"]*""#).unwrap());
static HEX_COL: Lazy<Regex> = Lazy::new(|| Regex::new(r"^#?[0-9A-Fa-f]{3,8}$").unwrap());

/// SVG for an overlay icon; a user file in assets/icons or icons next to the app wins.
pub fn overlay_icon_svg(name: &str, color: Option<&str>) -> Option<String> {
    let name = name.trim().to_lowercase();
    let (builtin, default) = builtin_icon(&name)?;
    let mut svg = builtin.to_string();
    for folder in [crate::paths::data_dir().join("icons"), appdir().join("assets").join("icons"), appdir().join("icons")] {
        let fp = folder.join(format!("{name}.svg"));
        if let Ok(md) = std::fs::metadata(&fp) {
            if md.is_file() && md.len() < 200_000 {
                match std::fs::read_to_string(&fp) {
                    Ok(s) => {
                        svg = s;
                        break;
                    }
                    Err(e) => trace("overlay_icon_svg", &e),
                }
            }
        }
    }
    if let Some(col) = color.or(default) {
        if HEX_COL.is_match(col) {
            let col = if col.starts_with('#') { col.to_string() } else { format!("#{col}") };
            if let Some(m) = SVG_TAG.find(&svg) {
                let tag = FILL_ATTR.replace_all(m.as_str(), "").replacen("<svg", &format!("<svg fill=\"{col}\""), 1);
                svg = format!("{}{}{}", &svg[..m.start()], tag, &svg[m.end()..]);
            }
        }
    }
    Some(svg)
}

pub const OV_ICON_CSS: &str = ".pi{height:1.15em;width:auto;vertical-align:-0.2em;margin-right:6px}\
.ri{height:0.95em;width:0.95em;vertical-align:-0.12em;margin-left:5px;filter:drop-shadow(0 0 1px #000)}";
pub const OV_ICON_JS: &str = concat!(
    "function PI(i){if(!i||!i.src)return '';var k=i.src==='Discord'?'discord':'youtube';",
    "return '<img class=\"pi\" src=\"/icons/'+k+'.svg\" alt=\"'+i.src+'\">';}",
    "function RI(i){if(!i)return '';if(i.is_owner)return '<img class=\"ri\" src=\"/icons/owner.svg\" alt=\"owner\">';",
    "if(i.is_admin)return '<img class=\"ri\" src=\"/icons/mod.svg\" alt=\"mod\">';return '';}",
    "(function(){var q=new URLSearchParams(location.search),fixed=parseFloat(q.get('scale')||q.get('zoom')||''),cur=0;",
    "function ap(v){v=parseFloat(v);if(!(v>=0.5&&v<=4)||v===cur)return;cur=v;document.documentElement.style.zoom=v;}",
    "if(fixed>0){ap(fixed);return;}",
    "function pull(){fetch('/overlay_cfg?t='+Date.now()).then(function(r){return r.json();}).then(function(d){if(d&&d.scale)ap(d.scale);}).catch(function(){});}",
    "pull();setInterval(pull,2000);})();"
);

// ------------------------------------------------------------------ VM status banner
#[derive(Clone, Debug, Default)]
struct VmStatus {
    n: u64,
    text: String,
    kind: String,
    sub: String,
    act: String,
    t0: f64,
    t: f64,
}
static VM_STATUS: Lazy<Mutex<VmStatus>> = Lazy::new(Default::default);

/// kind: "busy", "ok" or "err".
pub fn set_vm_status(text: &str, kind: &str, sub: &str, act: &str) {
    let now = now_f();
    let mut s = VM_STATUS.lock();
    if kind == "busy" || s.kind != "busy" || s.act != act {
        s.t0 = now;
    }
    s.n += 1;
    s.text = text.into();
    s.kind = kind.into();
    s.sub = sub.into();
    s.act = act.into();
    s.t = now;
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

pub fn vm_status_view() -> Value {
    let now = now_f();
    let s = VM_STATUS.lock().clone();
    json!({
        "n": s.n, "text": s.text, "kind": s.kind, "sub": s.sub, "act": s.act, "t0": s.t0, "t": s.t,
        "age": r1(now - s.t),
        "elapsed": if s.kind == "busy" { json!(r1(now - s.t0)) } else { Value::Null },
        "took": if s.kind == "ok" || s.kind == "err" { json!(r1(s.t - s.t0)) } else { Value::Null },
    })
}

// ------------------------------------------------------------------ stats + overlay globals
pub struct Stats {
    pub start_time: f64,
    pub executed: AtomicU64,
    pub failed: AtomicU64,
}

pub static STATS: Lazy<Stats> = Lazy::new(|| {
    let saved: Value = std::fs::read_to_string(paths::stats_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    Stats {
        start_time: now_f() - saved.get("uptime").and_then(|v| v.as_f64()).unwrap_or(0.0),
        executed: AtomicU64::new(saved.get("commands").and_then(|v| v.as_u64()).unwrap_or(0)),
        failed: AtomicU64::new(saved.get("failed").and_then(|v| v.as_u64()).unwrap_or(0)),
    }
});

static STATS_LOCK: Mutex<()> = Mutex::new(());

pub fn save_stats() {
    let _g = STATS_LOCK.lock();
    let data = json!({
        "uptime": (now_f() - STATS.start_time) as i64,
        "commands": STATS.executed.load(Ordering::Relaxed),
        "failed": STATS.failed.load(Ordering::Relaxed),
        "last_updated": now_str(),
    });
    let f = paths::stats_file();
    let tmp = format!("{f}.tmp");
    if let Err(e) = std::fs::write(&tmp, data.to_string()).and_then(|_| std::fs::rename(&tmp, &f)) {
        trace("save_stats", &e);
    }
}

/// Live values shown on the overlays (Python globals current_status, current_vote_info, ...).
#[derive(Clone, Debug)]
pub struct Live {
    pub status: String,
    pub vote_active: bool,
    pub vote_text: String,
    pub vote_items: Vec<serde_json::Value>,
    pub viewers: String,
    pub likes: String,
    pub overlay_chat_visible: bool,
    pub overlay_scale: f64,
    pub split_overlay_mode: bool,
}

pub static LIVE: Lazy<Mutex<Live>> = Lazy::new(|| {
    Mutex::new(Live {
        status: "initializing...".into(),
        vote_active: false,
        vote_text: String::new(),
        vote_items: Vec::new(),
        viewers: "0".into(),
        likes: "0".into(),
        overlay_chat_visible: true,
        overlay_scale: 1.4,
        split_overlay_mode: false,
    })
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatars_only_from_known_hosts() {
        assert_eq!(safe_avatar_url("//yt3.ggpht.com/abc=s64"), "https://yt3.ggpht.com/abc=s64");
        assert_eq!(safe_avatar_url("https://cdn.discordapp.com/avatars/1/2.png"), "https://cdn.discordapp.com/avatars/1/2.png");
        assert_eq!(safe_avatar_url("https://evil.com/x.png"), "");
        assert_eq!(safe_avatar_url("https://evilggpht.com/x.png"), "");
        assert_eq!(safe_avatar_url("http://yt3.ggpht.com/x"), "");
        assert_eq!(safe_avatar_url("https://yt3.ggpht.com/x\"onerror"), "");
    }

    #[test]
    fn history_and_icons() {
        add_to_history("@Bob", "<hi>", "chat", false, false, "youtube", "https://yt3.ggpht.com/a");
        let h = HISTORY.lock();
        let m = h.web_chat.back().unwrap();
        assert_eq!(m.u, "YouTube -&gt; Bob");
        assert_eq!(m.m, "&lt;hi&gt;");
        assert_eq!(m.av, "https://yt3.ggpht.com/a");
        drop(h);
        let svg = overlay_icon_svg("owner", None).unwrap();
        assert!(svg.contains("<svg fill=\"#FFD700\""));
        assert!(overlay_icon_svg("nope", None).is_none());
    }
}
