//! Discord bridge. Port of DiscordBridge and the Discord helpers. The Python used discord.py;
//! this talks to the Discord gateway (websocket, API v10) and REST API directly on plain threads.

use crate::app::App;
use crate::commands::Source;
use crate::config::Config;
use crate::logging::{log_crash, plog, trace};
use crate::secrets::{clean_token, fmt_bytes, safe_guest_filename};
use crate::state::now_f;
use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use once_cell::sync::{Lazy, OnceCell};
use parking_lot::{Condvar, Mutex, RwLock};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const API: &str = "https://discord.com/api/v10";
const GATEWAY: &str = "wss://gateway.discord.gg/?v=10&encoding=json";
const UA: &str = concat!("DiscordBot (https://github.com/reallyiron/YT2VM, ", env!("CARGO_PKG_VERSION"), ")");
/// GUILDS | GUILD_MESSAGES | MESSAGE_CONTENT
const INTENTS: u64 = 1 | (1 << 9) | (1 << 15);

const P_ADMIN: u64 = 1 << 3;
const P_MANAGE_GUILD: u64 = 1 << 5;
const P_VIEW: u64 = 1 << 10;
const P_SEND: u64 = 1 << 11;
const P_MANAGE_MESSAGES: u64 = 1 << 13;
const P_HISTORY: u64 = 1 << 16;
const P_ALL: u64 = u64::MAX;

static DC_NAME_BAD: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9_.]").unwrap());

/// Chat name for a Discord user (Python _dc_name): "dc_" + lowercase username.
pub fn dc_name(username: &str, id: &str) -> String {
    let base = DC_NAME_BAD.replace_all(&username.to_lowercase(), "").into_owned();
    format!("dc_{}", if base.is_empty() { if id.is_empty() { "user" } else { id } } else { &base })
}

fn sid(v: &Value) -> u64 {
    match v {
        Value::String(s) => s.parse().unwrap_or(0),
        Value::Number(n) => n.as_u64().unwrap_or(0),
        _ => 0,
    }
}

fn perm_bits(v: &Value) -> u64 {
    sid(v)
}

#[derive(Default, Clone)]
struct GuildCache {
    name: String,
    owner_id: u64,
    roles: HashMap<u64, (u64, i64)>, // id -> (permissions, position)
    channels: HashMap<u64, Value>,
    me_roles: Vec<u64>,
}

impl GuildCache {
    fn base_perms(&self, gid: u64, user: u64, roles: &[u64]) -> u64 {
        if user == self.owner_id {
            return P_ALL;
        }
        let mut p = self.roles.get(&gid).map(|r| r.0).unwrap_or(0);
        for r in roles {
            p |= self.roles.get(r).map(|r| r.0).unwrap_or(0);
        }
        if p & P_ADMIN != 0 { P_ALL } else { p }
    }

    fn channel_perms(&self, gid: u64, ch: &Value, user: u64, roles: &[u64]) -> u64 {
        let mut p = self.base_perms(gid, user, roles);
        if p == P_ALL {
            return P_ALL;
        }
        let ows = ch["permission_overwrites"].as_array().cloned().unwrap_or_default();
        let get = |id: u64, ty: i64| {
            ows.iter()
                .find(|o| sid(&o["id"]) == id && o["type"].as_i64().unwrap_or(-1) == ty)
                .map(|o| (perm_bits(&o["allow"]), perm_bits(&o["deny"])))
        };
        if let Some((a, d)) = get(gid, 0) {
            p = (p & !d) | a;
        }
        let (mut ra, mut rd) = (0, 0);
        for r in roles {
            if let Some((a, d)) = get(*r, 0) {
                ra |= a;
                rd |= d;
            }
        }
        p = (p & !rd) | ra;
        if let Some((a, d)) = get(user, 1) {
            p = (p & !d) | a;
        }
        p
    }
}

/// Channel type -> "text" / "voice" / "stage" ("" for categories, threads, forums).
fn kind_of(t: i64) -> &'static str {
    match t {
        0 | 5 => "text",
        2 => "voice",
        13 => "stage",
        _ => "",
    }
}

/// discord.py Guild.by_category() order, keeping only text/voice/stage channels.
fn guild_chats(g: &GuildCache) -> Vec<(Value, &'static str)> {
    let mut cats: Vec<&Value> = g.channels.values().filter(|c| c["type"].as_i64() == Some(4)).collect();
    cats.sort_by_key(|c| (c["position"].as_i64().unwrap_or(0), sid(&c["id"])));
    let bucket = |c: &Value| if matches!(c["type"].as_i64(), Some(2) | Some(13)) { 2 } else { 0 };
    let mut groups: Vec<Option<u64>> = vec![None];
    groups.extend(cats.iter().map(|c| Some(sid(&c["id"]))));
    let mut out = Vec::new();
    for grp in groups {
        let mut chans: Vec<&Value> = g
            .channels
            .values()
            .filter(|c| c["type"].as_i64() != Some(4))
            .filter(|c| {
                let parent = c.get("parent_id").map(sid).filter(|p| *p != 0);
                parent == grp || (grp.is_none() && parent.map(|p| !g.channels.contains_key(&p)).unwrap_or(false))
            })
            .collect();
        chans.sort_by_key(|c| (bucket(c), c["position"].as_i64().unwrap_or(0), sid(&c["id"])));
        for c in chans {
            let k = kind_of(c["type"].as_i64().unwrap_or(-1));
            if !k.is_empty() {
                out.push((c.clone(), k));
            }
        }
    }
    out
}

pub type GuildList = Vec<(u64, String, Vec<(u64, String, bool)>)>;

#[derive(Default)]
struct Inner {
    state: String,
    detail: String,
    mode: String,
    user_tag: String,
    guilds: GuildList,
    chan_kind: HashMap<u64, &'static str>,
    file_wait: HashMap<u64, f64>,
    file_denied: HashMap<u64, f64>,
    pressed: VecDeque<String>,
    announce: VecDeque<String>,
    logq: VecDeque<String>,
    msgs: VecDeque<(u64, u64, String)>, // message id, channel id, author chat name
    first_press: f64,
    last_press: f64,
    last_shot: f64,
    last_log: f64,
    warned: HashMap<String, f64>,
    empty_seen: u32,
    stats: Map<String, Value>,
    events: VecDeque<(String, String)>,
    dirty: bool,
    guilds_dirty: bool,
    want: bool,
    // session cache
    token: String,
    bot_id: u64,
    cache: HashMap<u64, GuildCache>,
}

pub type InboxItem = (String, String, bool, bool, u64, String, String);

pub struct DiscordBridge {
    cfg: Arc<RwLock<Config>>,
    app: OnceCell<Weak<App>>,
    inner: Mutex<Inner>,
    stop: AtomicBool,
    stop_cv: (Mutex<()>, Condvar),
    gen: AtomicU64,
    alive: AtomicBool,
    ingest_alive: AtomicBool,
    inbox_tx: Sender<InboxItem>,
    inbox_rx: Receiver<InboxItem>,
    file_lock: Mutex<()>,
}

pub const SETTLE: f64 = 0.9;
pub const MAX_BATCH_WAIT: f64 = 4.0;
pub const SHOT_GAP: f64 = 2.5;
pub const LOG_GAP: f64 = 2.0;

fn verb(base: &str) -> &'static str {
    match base {
        "type" => "typed",
        "send" => "sent",
        "key" => "pressed",
        "combo" => "pressed combo",
        "keydown" => "held",
        "keyup" => "released",
        "click" => "clicked",
        "rclick" => "right-clicked",
        "mclick" => "middle-clicked",
        "move" | "abs" => "moved the mouse",
        "scroll" => "scrolled",
        "drag" => "dragged the mouse",
        "run" => "ran",
        "cmd" => "ran in CMD",
        "roll" => "rolled the dice",
        "coinflip" => "flipped a coin",
        "startvm" => "started the VM",
        _ => "ran",
    }
}
const NOARG: [&str; 9] = ["click", "rclick", "mclick", "roll", "coinflip", "scroll", "move", "abs", "drag"];

enum End {
    Stopped,
    Fatal(String),
    Retry(String),
    Reconnect,
}

enum RestErr {
    Status(u16, String),
    Net(String),
}

impl RestErr {
    fn name(&self) -> String {
        match self {
            RestErr::Status(403, _) => "Forbidden".into(),
            RestErr::Status(404, _) => "NotFound".into(),
            RestErr::Status(401, _) => "LoginFailure".into(),
            RestErr::Status(c, _) if *c >= 500 => "DiscordServerError".into(),
            RestErr::Status(..) => "HTTPException".into(),
            RestErr::Net(_) => "ClientConnectorError".into(),
        }
    }
    fn text(&self) -> String {
        match self {
            RestErr::Status(c, t) => format!("{c} {t}"),
            RestErr::Net(t) => t.clone(),
        }
    }
}

impl DiscordBridge {
    pub fn new(cfg: Arc<RwLock<Config>>) -> Arc<Self> {
        let (tx, rx) = bounded(2000);
        let mut inner = Inner { state: "stopped".into(), mode: "crossplay".into(), dirty: true, guilds_dirty: true, ..Default::default() };
        for k in ["in", "cmds", "sent", "shots", "blocked", "errors"] {
            inner.stats.insert(k.into(), json!(0));
        }
        Arc::new(DiscordBridge {
            cfg,
            app: OnceCell::new(),
            inner: Mutex::new(inner),
            stop: AtomicBool::new(false),
            stop_cv: (Mutex::new(()), Condvar::new()),
            gen: AtomicU64::new(0),
            alive: AtomicBool::new(false),
            ingest_alive: AtomicBool::new(false),
            inbox_tx: tx,
            inbox_rx: rx,
            file_lock: Mutex::new(()),
        })
    }

    pub fn attach(&self, app: &Arc<App>) {
        let _ = self.app.set(Arc::downgrade(app));
    }

    fn app(&self) -> Option<Arc<App>> {
        self.app.get().and_then(|w| w.upgrade())
    }

    // ------------------------------------------------------------ state
    pub fn running(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
    pub fn online(&self) -> bool {
        self.running() && self.inner.lock().state == "online"
    }
    pub fn state(&self) -> (String, String) {
        let i = self.inner.lock();
        (i.state.clone(), i.detail.clone())
    }
    pub fn mode(&self) -> String {
        self.inner.lock().mode.clone()
    }
    pub fn set_mode(&self, mode: &str) {
        self.inner.lock().mode = mode.into();
    }
    pub fn user_tag(&self) -> String {
        self.inner.lock().user_tag.clone()
    }
    pub fn guilds(&self) -> GuildList {
        self.inner.lock().guilds.clone()
    }
    pub fn stats(&self) -> Map<String, Value> {
        self.inner.lock().stats.clone()
    }
    pub fn events(&self) -> Vec<(String, String)> {
        self.inner.lock().events.iter().cloned().collect()
    }
    /// Read and clear the dirty flag (the page refreshes when it was set).
    pub fn take_dirty(&self) -> bool {
        std::mem::take(&mut self.inner.lock().dirty)
    }
    pub fn take_guilds_dirty(&self) -> bool {
        std::mem::take(&mut self.inner.lock().guilds_dirty)
    }

    fn cfg_bool(&self, k: &str, d: bool) -> bool {
        self.cfg.read().bool(k, d)
    }

    fn id(&self, key: &str) -> u64 {
        self.cfg.read().str(key, "").trim().parse::<u64>().unwrap_or(0)
    }

    fn stat_add(&self, k: &str) {
        let mut i = self.inner.lock();
        let v = i.stats.get(k).and_then(|v| v.as_i64()).unwrap_or(0) + 1;
        i.stats.insert(k.into(), json!(v));
    }

    pub fn event(&self, text: &str) {
        let mut i = self.inner.lock();
        i.events.push_back((chrono::Local::now().format("%H:%M:%S").to_string(), text.to_string()));
        if i.events.len() > 200 {
            i.events.pop_front();
        }
        i.dirty = true;
    }

    fn set_state(&self, state: &str, detail: &str) {
        let changed = {
            let mut i = self.inner.lock();
            let changed = (state, detail) != (i.state.as_str(), i.detail.as_str());
            i.state = state.into();
            i.detail = detail.into();
            i.dirty = true;
            changed
        };
        if changed {
            let s = if detail.is_empty() { state.to_string() } else { format!("{state} - {detail}") };
            plog("DISCORD", &s);
            self.event(&if detail.is_empty() { state.to_string() } else { format!("{state}: {detail}") });
        }
    }

    fn warn_once(&self, key: &str, text: &str, every: f64) {
        let now = now_f();
        {
            let mut i = self.inner.lock();
            if now - i.warned.get(key).copied().unwrap_or(0.0) < every {
                return;
            }
            i.warned.insert(key.into(), now);
        }
        self.event(text);
        plog("DISCORD", text);
    }

    pub fn mode_label(&self) -> &'static str {
        if self.mode() == "crossplay" { "Discord + YouTube crossplay" } else { "Discord only" }
    }

    fn wait_stop(&self, secs: f64) {
        let mut g = self.stop_cv.0.lock();
        if !self.stop.load(Ordering::SeqCst) {
            self.stop_cv.1.wait_for(&mut g, Duration::from_secs_f64(secs));
        }
    }

    // ------------------------------------------------------------ start / stop
    pub fn start(self: &Arc<Self>, token: &str, mode: &str) {
        {
            let mut i = self.inner.lock();
            i.mode = if mode == "crossplay" || mode == "discord" { mode.into() } else { "crossplay".into() };
            i.dirty = true;
            i.want = true;
        }
        if self.running() {
            if self.stop.load(Ordering::SeqCst) {
                let me = self.clone();
                let (token, mode) = (token.to_string(), mode.to_string());
                let _ = std::thread::Builder::new().name("discord-restart".into()).spawn(move || {
                    let t0 = Instant::now();
                    while me.running() && t0.elapsed() < Duration::from_secs(20) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if me.inner.lock().want && !me.running() {
                        me.start(&token, &mode);
                    }
                });
                self.event("restarting - waiting for the old connection to close");
                return;
            }
            self.event(&format!("mode set to {}", self.mode_label()));
            return;
        }
        let token = clean_token(token);
        if token.is_empty() {
            self.set_state("error", "paste the bot token first");
            return;
        }
        self.stop.store(false, Ordering::SeqCst);
        let gen = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.alive.store(true, Ordering::SeqCst);
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("discord-bot".into()).spawn(move || {
            me.thread_main(&token, gen);
            me.alive.store(false, Ordering::SeqCst);
        });
        if spawned.is_err() {
            self.alive.store(false, Ordering::SeqCst);
        }
        if !self.ingest_alive.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            let _ = std::thread::Builder::new().name("discord-ingest".into()).spawn(move || {
                me.ingest_loop();
                me.ingest_alive.store(false, Ordering::SeqCst);
            });
        }
    }

    pub fn stop(&self) {
        self.inner.lock().want = false;
        self.stop.store(true, Ordering::SeqCst);
        self.gen.fetch_add(1, Ordering::SeqCst);
        let _g = self.stop_cv.0.lock();
        self.stop_cv.1.notify_all();
        self.inner.lock().dirty = true;
    }

    fn live(&self, gen: u64) -> bool {
        !self.stop.load(Ordering::SeqCst) && gen == self.gen.load(Ordering::SeqCst)
    }

    fn thread_main(self: &Arc<Self>, token: &str, gen: u64) {
        self.inner.lock().token = token.to_string();
        let mut delay = 5.0;
        while self.live(gen) {
            self.set_state("connecting", "logging in");
            let end = self.run_session(token, gen);
            match end {
                End::Fatal(msg) => {
                    self.set_state("error", &msg);
                    return;
                }
                End::Stopped => break,
                End::Reconnect => continue,
                End::Retry(err) => {
                    if !self.live(gen) {
                        break;
                    }
                    self.set_state("error", &format!("disconnected ({err}) - retrying in {delay}s"));
                    self.wait_stop(delay);
                    delay = f64::min(delay * 2.0, 120.0);
                }
            }
        }
        if gen == self.gen.load(Ordering::SeqCst) || self.stop.load(Ordering::SeqCst) {
            self.set_state("stopped", "");
        }
    }

    fn run_session(self: &Arc<Self>, token: &str, gen: u64) -> End {
        use tungstenite::stream::MaybeTlsStream;
        use tungstenite::Message;
        let (mut ws, _) = match tungstenite::connect(GATEWAY) {
            Ok(x) => x,
            Err(e) => {
                self.stat_add("errors");
                return End::Retry(format!("ClientConnectorError: {}", e.to_string().chars().take(140).collect::<String>()));
            }
        };
        let to = Some(Duration::from_millis(250));
        match ws.get_mut() {
            MaybeTlsStream::Plain(s) => {
                let _ = s.set_read_timeout(to);
            }
            MaybeTlsStream::Rustls(s) => {
                let _ = s.get_mut().set_read_timeout(to);
            }
            _ => {}
        }
        let mut seq: Value = Value::Null;
        let mut interval = 41.25;
        let mut next_hb = f64::MAX;
        let mut acked = true;
        let session_live = Arc::new(AtomicBool::new(true));
        let _guard = scopeguard(session_live.clone());
        let end = loop {
            if !self.live(gen) {
                let _ = ws.close(None);
                let _ = ws.flush();
                break End::Stopped;
            }
            let now = now_f();
            if now >= next_hb {
                if !acked {
                    break End::Retry("heartbeat not acknowledged".into());
                }
                acked = false;
                let _ = ws.send(Message::Text(json!({"op": 1, "d": seq}).to_string()));
                next_hb = now + interval;
            }
            let msg = match ws.read() {
                Ok(m) => m,
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                Err(tungstenite::Error::ConnectionClosed) | Err(tungstenite::Error::AlreadyClosed) => break End::Retry("connection closed".into()),
                Err(e) => {
                    self.stat_add("errors");
                    break End::Retry(format!("{}", e.to_string().chars().take(140).collect::<String>()));
                }
            };
            let text = match msg {
                Message::Text(t) => t,
                Message::Close(f) => {
                    let code: u16 = f.as_ref().map(|f| u16::from(f.code)).unwrap_or(1000);
                    break match code {
                        4004 => End::Fatal("Discord rejected the token. Copy a fresh one from the Developer Portal (Bot > Reset Token).".into()),
                        4014 => End::Fatal("Turn on MESSAGE CONTENT INTENT in the Developer Portal (Bot > Privileged Gateway Intents), then press Enable again.".into()),
                        _ => End::Retry(format!("connection closed (code {code})")),
                    };
                }
                _ => continue,
            };
            let Ok(p) = serde_json::from_str::<Value>(&text) else { continue };
            if !p["s"].is_null() {
                seq = p["s"].clone();
            }
            match p["op"].as_i64().unwrap_or(-1) {
                10 => {
                    interval = p["d"]["heartbeat_interval"].as_f64().unwrap_or(41250.0) / 1000.0;
                    next_hb = now_f() + interval * rand::random::<f64>();
                    let os = std::env::consts::OS;
                    let ident = json!({"op": 2, "d": {"token": token, "intents": INTENTS,
                        "properties": {"os": os, "browser": "yt2vm", "device": "yt2vm"}}});
                    if ws.send(Message::Text(ident.to_string())).is_err() {
                        break End::Retry("identify failed".into());
                    }
                }
                11 => acked = true,
                1 => {
                    let _ = ws.send(Message::Text(json!({"op": 1, "d": seq}).to_string()));
                }
                7 => break End::Reconnect,
                9 => {
                    self.wait_stop(1.0 + rand::random::<f64>() * 4.0);
                    break End::Reconnect;
                }
                0 => {
                    let t = p["t"].as_str().unwrap_or("");
                    if t == "READY" {
                        self.on_ready(&p["d"]);
                        let me = self.clone();
                        let live = session_live.clone();
                        let _ = std::thread::Builder::new().name("discord-flush".into()).spawn(move || me.flush_loop(live));
                    }
                    if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dispatch(t, &p["d"]))) {
                        self.stat_add("errors");
                        trace("discord dispatch", &format!("{t}: {:?}", e.downcast_ref::<String>()));
                    }
                }
                _ => {}
            }
        };
        end
    }

    // ------------------------------------------------------------ gateway events
    fn on_ready(&self, d: &Value) {
        let u = &d["user"];
        let name = u["username"].as_str().unwrap_or("");
        let disc = u["discriminator"].as_str().unwrap_or("0");
        let tag = if disc == "0" || disc.is_empty() { name.to_string() } else { format!("{name}#{disc}") };
        {
            let mut i = self.inner.lock();
            i.user_tag = tag.clone();
            i.bot_id = sid(&u["id"]);
            i.cache.clear();
        }
        self.scan();
        self.set_state("online", &format!("logged in as {tag}"));
    }

    fn dispatch(self: &Arc<Self>, t: &str, d: &Value) {
        match t {
            "GUILD_CREATE" | "GUILD_UPDATE" => {
                let gid = sid(&d["id"]);
                if d["unavailable"].as_bool() == Some(true) {
                    return;
                }
                let bot = self.inner.lock().bot_id;
                let mut g = self.inner.lock().cache.get(&gid).cloned().unwrap_or_default();
                g.name = d["name"].as_str().unwrap_or("").to_string();
                g.owner_id = sid(&d["owner_id"]);
                if let Some(roles) = d["roles"].as_array() {
                    g.roles = roles.iter().map(|r| (sid(&r["id"]), (perm_bits(&r["permissions"]), r["position"].as_i64().unwrap_or(0)))).collect();
                }
                if let Some(chans) = d["channels"].as_array() {
                    g.channels = chans.iter().map(|c| (sid(&c["id"]), c.clone())).collect();
                }
                if let Some(me) = d["members"].as_array().and_then(|m| m.iter().find(|m| sid(&m["user"]["id"]) == bot)) {
                    g.me_roles = me["roles"].as_array().map(|r| r.iter().map(sid).collect()).unwrap_or_default();
                } else if t == "GUILD_CREATE" {
                    if let Ok(me) = self.rest("GET", &format!("/guilds/{gid}/members/{bot}"), None) {
                        g.me_roles = me["roles"].as_array().map(|r| r.iter().map(sid).collect()).unwrap_or_default();
                    }
                }
                self.inner.lock().cache.insert(gid, g);
                self.scan();
            }
            "GUILD_DELETE" => {
                self.inner.lock().cache.remove(&sid(&d["id"]));
                self.scan();
            }
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" | "CHANNEL_DELETE" => {
                let gid = sid(&d["guild_id"]);
                if gid == 0 {
                    return;
                }
                {
                    let mut i = self.inner.lock();
                    let Some(g) = i.cache.get_mut(&gid) else { return };
                    if t == "CHANNEL_DELETE" {
                        g.channels.remove(&sid(&d["id"]));
                    } else {
                        g.channels.insert(sid(&d["id"]), d.clone());
                    }
                }
                self.scan();
            }
            "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
                let mut i = self.inner.lock();
                if let Some(g) = i.cache.get_mut(&sid(&d["guild_id"])) {
                    let r = &d["role"];
                    g.roles.insert(sid(&r["id"]), (perm_bits(&r["permissions"]), r["position"].as_i64().unwrap_or(0)));
                }
            }
            "GUILD_ROLE_DELETE" => {
                let mut i = self.inner.lock();
                if let Some(g) = i.cache.get_mut(&sid(&d["guild_id"])) {
                    g.roles.remove(&sid(&d["role_id"]));
                }
            }
            "MESSAGE_CREATE" => self.on_message(d),
            _ => {}
        }
    }

    fn scan(&self) {
        let mut i = self.inner.lock();
        let bot = i.bot_id;
        let mut gs: Vec<(&u64, &GuildCache)> = i.cache.iter().collect();
        gs.sort_by_key(|(_, g)| g.name.to_lowercase());
        let mut out = Vec::new();
        let mut kinds = HashMap::new();
        for (gid, g) in gs {
            let mut chans = Vec::new();
            for (c, kind) in guild_chats(g) {
                let p = g.channel_perms(*gid, &c, bot, &g.me_roles);
                let mut ok = p & P_VIEW != 0 && p & P_SEND != 0;
                if kind != "text" {
                    ok = ok && p & P_HISTORY != 0;
                }
                let cid = sid(&c["id"]);
                kinds.insert(cid, kind);
                chans.push((cid, c["name"].as_str().unwrap_or("").to_string(), ok));
            }
            out.push((*gid, g.name.clone(), chans));
        }
        i.chan_kind = kinds;
        i.guilds = out;
        i.guilds_dirty = true;
        i.dirty = true;
    }

    /// Ask for a fresh channel list (Python _noop_rescan).
    pub fn rescan(&self) {
        self.scan();
    }

    pub fn chan_label(&self, cid: u64, name: &str) -> String {
        match self.inner.lock().chan_kind.get(&cid).copied().unwrap_or("text") {
            "voice" => format!("VC: {name}"),
            "stage" => format!("Stage: {name}"),
            _ => format!("#{name}"),
        }
    }

    pub fn channel_name(&self, cid: u64) -> String {
        let gs = self.guilds();
        for (_gid, gname, chans) in gs {
            for (c, n, _ok) in chans {
                if c == cid {
                    return format!("{gname} / {}", self.chan_label(c, &n));
                }
            }
        }
        String::new()
    }

    /// (is_owner, is_admin, is_mod) for a message author.
    fn roles(&self, author: &Value, member: &Value, guild_id: u64) -> (bool, bool, bool) {
        let uid = sid(&author["id"]);
        let owner_ids: Vec<u64> = Regex::new(r"[\s,;]+")
            .unwrap()
            .split(&self.cfg.read().str("discord_owner_ids", ""))
            .filter_map(|t| t.trim().parse().ok())
            .collect();
        let (perms, guild_owner) = {
            let i = self.inner.lock();
            match i.cache.get(&guild_id) {
                Some(g) if member.is_object() => {
                    let roles: Vec<u64> = member["roles"].as_array().map(|r| r.iter().map(sid).collect()).unwrap_or_default();
                    (Some(g.base_perms(guild_id, uid, &roles)), g.owner_id)
                }
                Some(g) => (None, g.owner_id),
                None => (None, 0),
            }
        };
        let is_owner = owner_ids.contains(&uid) || (guild_id != 0 && guild_owner == uid);
        let mut is_admin = is_owner || perms.map(|p| p & (P_ADMIN | P_MANAGE_GUILD) != 0).unwrap_or(false);
        let is_mod = is_admin || perms.map(|p| p & P_MANAGE_MESSAGES != 0).unwrap_or(false);
        if !is_admin {
            if let Some(app) = self.app() {
                let nm = dc_name(author["username"].as_str().unwrap_or(""), &uid.to_string());
                is_admin = app.st.lock().admins.contains(&nm) || app.is_owner_name(&nm, false);
            }
        }
        (is_owner, is_admin, is_mod)
    }

    fn say(self: &Arc<Self>, cid: u64, text: String) {
        let me = self.clone();
        std::thread::spawn(move || {
            me.send(cid, Some(&text), None);
        });
    }

    fn file_drop(self: &Arc<Self>, d: &Value) -> bool {
        let pre = self.app().map(|a| a.prefix()).unwrap_or_default();
        let pre = if pre.is_empty() { "!".to_string() } else { pre.to_lowercase() };
        let content = d["content"].as_str().unwrap_or("").trim().to_string();
        let first = content.split_whitespace().next().unwrap_or("").to_lowercase();
        let is_cmd = first == format!("{pre}sendfile") || first == "!sendfile";
        let atts: Vec<Value> = d["attachments"].as_array().cloned().unwrap_or_default();
        let author = &d["author"];
        let uid = sid(&author["id"]);
        let now = now_f();
        let armed = {
            let mut i = self.inner.lock();
            i.file_wait.retain(|_, v| *v >= now);
            i.file_wait.contains_key(&uid)
        };
        if !is_cmd && !(armed && !atts.is_empty()) {
            return false;
        }
        let ch = sid(&d["channel_id"]);
        let who = display_name(author, &d["member"]);
        let (_own, is_admin, _m) = self.roles(author, &d["member"], sid(&d["guild_id"]));
        if !is_admin {
            let deny = {
                let mut i = self.inner.lock();
                if now - i.file_denied.get(&uid).copied().unwrap_or(0.0) > 15.0 {
                    i.file_denied.insert(uid, now);
                    true
                } else {
                    false
                }
            };
            if deny {
                self.say(ch, format!("{who}: only admins and the owner can send files to the VM."));
            }
            self.log_line(&format!("{who} tried !sendfile without admin rights"));
            return true;
        }
        if !self.cfg_bool("sendfile_enabled", true) {
            self.say(ch, "Sending files to the VM is turned off on the Discord page.".into());
            return true;
        }
        if atts.is_empty() {
            self.inner.lock().file_wait.insert(uid, now + 120.0);
            self.say(ch, format!("{who}: upload the file in the next 2 minutes and I'll put it on the VM desktop."));
            return true;
        }
        self.inner.lock().file_wait.remove(&uid);
        self.log_line(&format!("{who} sent {} file(s) with !sendfile", atts.len()));
        let me = self.clone();
        std::thread::spawn(move || me.sendfile(ch, atts, &who));
        true
    }

    fn sendfile(self: &Arc<Self>, ch: u64, mut atts: Vec<Value>, who: &str) {
        let cap_mb = self.cfg.read().i64("sendfile_max_mb", 50).clamp(1, 500);
        let cap = (cap_mb * 1024 * 1024) as usize;
        if atts.len() > 5 {
            self.send(ch, Some(&format!("Only the first 5 of {} files are sent.", atts.len())), None);
            atts.truncate(5);
        }
        let _g = self.file_lock.lock();
        for att in atts {
            let name = safe_guest_filename(att["filename"].as_str().unwrap_or("file"));
            let size = att["size"].as_u64().unwrap_or(0) as usize;
            if size > cap {
                self.send(ch, Some(&format!("`{name}` is {}, over the {cap_mb} MB limit. Not sent.", fmt_bytes(size as f64))), None);
                continue;
            }
            let data = match download(att["url"].as_str().unwrap_or(""), cap + 1) {
                Ok(d) => d,
                Err(e) => {
                    self.send(ch, Some(&format!("Couldn't download `{name}` from Discord: {e}.")), None);
                    continue;
                }
            };
            if data.len() > cap {
                self.send(ch, Some(&format!("`{name}` is over the {cap_mb} MB limit. Not sent.")), None);
                continue;
            }
            let (ok, msg) = match self.app() {
                Some(app) => app.send_file_to_vm(&data, &name, who),
                None => (false, "app not running".into()),
            };
            if ok {
                self.stat_add("files");
                self.send(ch, Some(&format!("Put `{name}` ({}) on the VM desktop for {who}.", fmt_bytes(data.len() as f64))), None);
            } else {
                self.stat_add("errors");
                self.send(ch, Some(&format!("Couldn't send `{name}` to the VM: {msg}")), None);
            }
        }
    }

    fn on_message(self: &Arc<Self>, d: &Value) {
        let author = &d["author"];
        let bot_id = self.inner.lock().bot_id;
        if author["bot"].as_bool().unwrap_or(false) || sid(&author["id"]) == bot_id {
            return;
        }
        let play = self.id("discord_channel_id");
        if play == 0 || sid(&d["channel_id"]) != play {
            return;
        }
        if self.file_drop(d) {
            return;
        }
        let mut content = d["content"].as_str().unwrap_or("").to_string();
        for m in d["mentions"].as_array().cloned().unwrap_or_default() {
            let id = sid(&m["id"]);
            if let Ok(re) = Regex::new(&format!("<@!?{id}>")) {
                content = re.replace_all(&content, dc_name(m["username"].as_str().unwrap_or(""), &id.to_string()).as_str()).into_owned();
            }
        }
        if content.trim().is_empty() {
            let no_att = d["attachments"].as_array().map(|a| a.is_empty()).unwrap_or(true);
            let no_emb = d["embeds"].as_array().map(|a| a.is_empty()).unwrap_or(true);
            if no_att && no_emb {
                let n = {
                    let mut i = self.inner.lock();
                    i.empty_seen += 1;
                    i.empty_seen
                };
                if n >= 3 {
                    self.warn_once("intent", "messages arrive empty - turn on MESSAGE CONTENT INTENT for the bot in the Developer Portal", 300.0);
                }
            }
            return;
        }
        let uid = sid(&author["id"]);
        let name = dc_name(author["username"].as_str().unwrap_or(""), &uid.to_string());
        let display = display_name(author, &d["member"]);
        let (is_owner, _adm, is_mod) = self.roles(author, &d["member"], sid(&d["guild_id"]));
        self.stat_add("in");
        {
            let mut i = self.inner.lock();
            i.empty_seen = 0;
            i.msgs.push_back((sid(&d["id"]), sid(&d["channel_id"]), name.clone()));
            while i.msgs.len() > 300 {
                i.msgs.pop_front();
            }
        }
        let prefix = self.app().map(|a| a.prefix()).unwrap_or_else(|| "!".into());
        let prefix = if prefix.is_empty() { "!".to_string() } else { prefix };
        let mut shown = content.clone();
        if self.cfg_bool("b64_filter", true) && !is_mod && crate::encfilter::enc_scan(&content, !content.starts_with(&prefix)).is_some() {
            shown = format!("[blocked by the encoding filter - {} chars hidden]", content.chars().count());
        }
        let badge = if is_owner { " [owner]" } else if is_mod { " [mod]" } else { "" };
        self.log_line(&format!("{display} ({name}){badge}: {shown}"));
        let av = avatar_url(author, &d["member"], sid(&d["guild_id"]));
        match self.inbox_tx.try_send((name, content, is_mod, is_owner, sid(&d["id"]), display, av)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.warn_once("inbox", "too many Discord messages at once - some were dropped", 30.0)
            }
        }
    }

    fn ingest_loop(&self) {
        loop {
            let item = match self.inbox_rx.recv_timeout(Duration::from_secs(1)) {
                Ok(i) => i,
                Err(_) => {
                    if self.stop.load(Ordering::SeqCst) && !self.running() && self.inbox_rx.is_empty() {
                        return;
                    }
                    continue;
                }
            };
            let (name, content, is_mod, is_owner, mid, display, av) = item;
            let Some(app) = self.app() else { continue };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                app.ingest_chat(&name, &content, is_mod, is_owner, Source { kind: "discord".into(), reference: Some(mid.to_string()) }, Some(&display), &av)
            }));
            match r {
                Ok(Some("cmd")) => self.stat_add("cmds"),
                Ok(_) => {}
                Err(e) => {
                    self.stat_add("errors");
                    log_crash("discord ingest", &e.downcast_ref::<String>().cloned().unwrap_or_else(|| "panic".into()));
                }
            }
        }
    }

    // ------------------------------------------------------------ outgoing
    pub fn pressed(&self, cmd: &str, arg: &str, user: &str) {
        let now = now_f();
        let who = user.strip_prefix("dc_").unwrap_or(user);
        let base = cmd.to_lowercase().trim_start_matches('!').to_string();
        let v = verb(&base);
        let a = arg.replace('`', "'").replace('\n', " ").trim().to_string();
        let line = if NOARG.contains(&base.as_str()) || a.is_empty() {
            format!("{who} {v}")
        } else if a.chars().count() > 120 {
            format!("{who} {v}: `!{base}` (too long for Discord to show here, but your command will be run)")
        } else {
            format!("{who} {v} `{a}`")
        };
        {
            let mut i = self.inner.lock();
            if i.pressed.is_empty() {
                i.first_press = now;
            }
            i.last_press = now;
            i.pressed.push_back(line);
            if i.pressed.len() > 300 {
                i.pressed.pop_front();
            }
        }
        self.log_line(&format!("executed !{base} {a} for {user}"));
    }

    pub fn screenshot_now(self: &Arc<Self>, requester: &str) {
        if !self.online() {
            return;
        }
        let me = self.clone();
        let r = requester.to_string();
        std::thread::spawn(move || me.do_screenshot(&r));
    }

    fn capture(&self) -> (Option<String>, String) {
        match self.app() {
            Some(a) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| a.capture_vm_png(None))).unwrap_or((None, "panic".into())),
            None => (None, "app not running".into()),
        }
    }

    fn do_screenshot(&self, requester: &str) {
        let Some(ch) = self.chan("discord_channel_id") else { return };
        let who = requester.strip_prefix("dc_").unwrap_or(requester);
        for _attempt in 0..2 {
            let (path, why) = self.capture();
            let Some(path) = path else {
                if ["VM is not running", "VNC not connected", "VNC capture unavailable"].contains(&why.as_str()) {
                    self.send(ch, Some(&format!("Can't take a screenshot: {why}.")), None);
                    return;
                }
                std::thread::sleep(Duration::from_millis(600));
                continue;
            };
            let ok = self.send(ch, Some(&format!("Screenshot (asked by {who})")), Some(&path));
            let _ = std::fs::remove_file(&path);
            if ok {
                self.stat_add("shots");
                return;
            }
            std::thread::sleep(Duration::from_millis(600));
        }
        self.send(ch, Some("Uploading image didnt work tried 2 times Still not working"), None);
    }

    pub fn announce(&self, text: &str) {
        let mut i = self.inner.lock();
        i.announce.push_back(text.to_string());
        if i.announce.len() > 60 {
            i.announce.pop_front();
        }
    }

    pub fn maint_announce(self: &Arc<Self>, text: &str, shot: bool) {
        if !shot || !self.online() {
            self.announce(text);
            return;
        }
        let me = self.clone();
        let t = text.to_string();
        std::thread::spawn(move || me.announce_shot(t));
    }

    fn announce_shot(&self, mut text: String) {
        let Some(ch) = self.chan("discord_channel_id") else { return };
        let (mut path, mut why) = (None, String::new());
        if self.cfg_bool("discord_screens", true) {
            (path, why) = self.capture();
        }
        if path.is_none() && !why.is_empty() {
            text += &format!("\n_(no screenshot: {why})_");
        }
        let t: String = text.chars().take(1990).collect();
        self.send(ch, Some(&t), path.as_deref());
        if let Some(p) = path {
            let _ = std::fs::remove_file(p);
        }
    }

    pub fn log_line(&self, text: &str) {
        if !self.cfg_bool("discord_log_all", true) && !text.starts_with("[!]") {
            return;
        }
        let mut i = self.inner.lock();
        i.logq.push_back(format!("[{}] {text}", chrono::Local::now().format("%H:%M:%S")));
        if i.logq.len() > 3000 {
            i.logq.pop_front();
        }
    }

    pub fn delete_message(self: &Arc<Self>, mid: u64) {
        let hit = self.inner.lock().msgs.iter().find(|m| m.0 == mid).cloned();
        let Some((mid, cid, author)) = hit else { return };
        if !self.online() {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || match me.rest("DELETE", &format!("/channels/{cid}/messages/{mid}"), None) {
            Ok(_) => me.event(&format!("deleted the blocked message from {author}")),
            Err(e) => me.warn_once("delete", &format!("could not delete the blocked message ({}) - give the bot Manage Messages", e.name()), 120.0),
        });
    }

    pub fn on_blocked(self: &Arc<Self>, user: &str, why: &str, reference: Option<&str>, listed: bool, note: &str) {
        self.stat_add("blocked");
        if listed {
            let n = if note.is_empty() { "That account cannot send commands for now." } else { note };
            self.announce(&format!("Blocked {user}: encoding filter ({why}). {n}"));
        } else if !note.is_empty() {
            self.announce(&format!("{user}: {note}"));
        }
        self.log_line(&format!("[!] encoding filter blocked {user}: {why}"));
        self.event(&format!("encoding filter blocked {user} ({why})"));
        if let Some(r) = reference.and_then(|r| r.parse::<u64>().ok()).filter(|r| *r != 0) {
            self.delete_message(r);
        }
    }

    fn flush_loop(self: Arc<Self>, live: Arc<AtomicBool>) {
        while live.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(400));
            if !live.load(Ordering::SeqCst) {
                break;
            }
            if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.flush_once())) {
                self.stat_add("errors");
                self.warn_once("flush", &format!("send failed: {:?}", e.downcast_ref::<String>()), 30.0);
            }
        }
    }

    fn chan(&self, key: &str) -> Option<u64> {
        let cid = self.id(key);
        if cid == 0 {
            return None;
        }
        let known = self.inner.lock().cache.values().any(|g| g.channels.contains_key(&cid));
        if !known {
            self.warn_once(&format!("chan{key}"), &format!("channel {cid} not found - pick it again on the Discord page"), 120.0);
            return None;
        }
        Some(cid)
    }

    fn chan_raw_name(&self, cid: u64) -> String {
        let i = self.inner.lock();
        i.cache.values().find_map(|g| g.channels.get(&cid)).and_then(|c| c["name"].as_str()).unwrap_or("?").to_string()
    }

    /// Post a message (and optionally a PNG as vm.png). Mentions are never pinged.
    fn send(&self, cid: u64, content: Option<&str>, path: Option<&str>) -> bool {
        let mut payload = json!({"allowed_mentions": {"parse": []}});
        if let Some(c) = content {
            payload["content"] = json!(c);
        }
        let r = match path.and_then(|p| std::fs::read(p).ok()) {
            Some(png) => {
                payload["attachments"] = json!([{"id": 0, "filename": "vm.png"}]);
                self.rest_multipart(&format!("/channels/{cid}/messages"), &payload, "vm.png", &png)
            }
            None => self.rest("POST", &format!("/channels/{cid}/messages"), Some(&payload)),
        };
        match r {
            Ok(_) => {
                self.stat_add("sent");
                true
            }
            Err(e) => {
                let nm = e.name();
                if nm == "Forbidden" {
                    self.warn_once(&format!("forbid{cid}"), &format!("no permission to post in #{} - give the bot Send Messages and Attach Files", self.chan_raw_name(cid)), 120.0);
                } else {
                    let t: String = e.text().chars().take(120).collect();
                    self.warn_once(&format!("send{nm}"), &format!("send failed: {nm}: {t}"), 30.0);
                }
                self.stat_add("errors");
                false
            }
        }
    }

    pub fn chunks(lines: &[String], limit: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        for ln in lines {
            let ln: String = if ln.chars().count() <= limit { ln.clone() } else { ln.chars().take(limit - 3).collect::<String>() + "..." };
            if !cur.is_empty() && cur.chars().count() + 1 + ln.chars().count() > limit {
                out.push(std::mem::take(&mut cur));
                cur = ln;
            } else if cur.is_empty() {
                cur = ln;
            } else {
                cur = cur + "\n" + &ln;
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }

    fn flush_once(&self) {
        let now = now_f();
        let ann: Vec<String> = self.inner.lock().announce.drain(..).collect();
        if !ann.is_empty() {
            if let Some(ch) = self.chan("discord_channel_id") {
                for part in Self::chunks(&ann, 1900) {
                    self.send(ch, Some(&part), None);
                }
            }
        }
        let take = {
            let i = self.inner.lock();
            !i.pressed.is_empty() && now - i.last_shot >= SHOT_GAP && (now - i.last_press >= SETTLE || now - i.first_press >= MAX_BATCH_WAIT)
        };
        if take {
            let ch = self.chan("discord_channel_id");
            let lines: Vec<String> = {
                let mut i = self.inner.lock();
                i.last_shot = now_f();
                i.pressed.drain(..).collect()
            };
            if let Some(ch) = ch {
                let (mut shown, mut used, budget) = (Vec::new(), 0usize, 1850usize);
                for ln in &lines {
                    let n = ln.chars().count();
                    if used + n + 1 > budget {
                        break;
                    }
                    shown.push(ln.clone());
                    used += n + 1;
                }
                let mut text = shown.join("\n");
                let hidden = lines.len() - shown.len();
                if hidden > 0 {
                    text += &format!("\n+{hidden} more");
                }
                let mut path = None;
                if self.cfg_bool("discord_screens", true) {
                    let (p, why) = self.capture();
                    if p.is_some() {
                        self.stat_add("shots");
                    } else if !why.is_empty() {
                        text += &format!("\n_(no screenshot: {why})_");
                    }
                    path = p;
                }
                let t: String = text.chars().take(1990).collect();
                self.send(ch, Some(&t), path.as_deref());
                if let Some(p) = path {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        let do_log = {
            let mut i = self.inner.lock();
            let go = !i.logq.is_empty() && now - i.last_log >= LOG_GAP;
            if go {
                i.last_log = now;
            }
            go
        };
        if do_log {
            let Some(ch) = self.chan("discord_log_channel_id") else {
                if self.id("discord_log_channel_id") == 0 {
                    self.inner.lock().logq.clear();
                }
                return;
            };
            let lines: Vec<String> = {
                let mut i = self.inner.lock();
                let n = i.logq.len().min(60);
                i.logq.drain(..n).collect()
            };
            let parts = Self::chunks(&lines, 1900);
            for part in parts.iter().take(2) {
                self.send(ch, Some(part), None);
            }
            let mut i = self.inner.lock();
            for part in parts.iter().skip(2).rev() {
                for ln in part.split('\n').rev() {
                    i.logq.push_front(ln.to_string());
                }
            }
        }
    }

    // ------------------------------------------------------------ REST
    fn rest(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, RestErr> {
        let token = self.inner.lock().token.clone();
        for _ in 0..3 {
            let req = ureq::request(method, &format!("{API}{path}"))
                .set("Authorization", &format!("Bot {token}"))
                .set("User-Agent", UA)
                .timeout(Duration::from_secs(30));
            let r = match body {
                Some(b) => req.send_json(b.clone()),
                None => req.call(),
            };
            match r {
                Ok(resp) => {
                    let s = resp.into_string().unwrap_or_default();
                    return Ok(serde_json::from_str(&s).unwrap_or(Value::Null));
                }
                Err(ureq::Error::Status(429, resp)) => {
                    let v: Value = resp.into_json().unwrap_or(Value::Null);
                    std::thread::sleep(Duration::from_secs_f64(v["retry_after"].as_f64().unwrap_or(1.0).clamp(0.1, 30.0)));
                }
                Err(ureq::Error::Status(c, resp)) => {
                    let v: Value = resp.into_json().unwrap_or(Value::Null);
                    return Err(RestErr::Status(c, v["message"].as_str().unwrap_or("").to_string()));
                }
                Err(e) => return Err(RestErr::Net(e.to_string())),
            }
        }
        Err(RestErr::Status(429, "rate limited".into()))
    }

    fn rest_multipart(&self, path: &str, payload: &Value, filename: &str, data: &[u8]) -> Result<Value, RestErr> {
        let token = self.inner.lock().token.clone();
        let boundary = format!("yt2vm{:016x}", rand::random::<u64>());
        let mut body = Vec::new();
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{payload}\r\n").as_bytes());
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"{filename}\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
        body.extend(data);
        body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
        for _ in 0..3 {
            let r = ureq::post(&format!("{API}{path}"))
                .set("Authorization", &format!("Bot {token}"))
                .set("User-Agent", UA)
                .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
                .timeout(Duration::from_secs(60))
                .send_bytes(&body);
            match r {
                Ok(resp) => return Ok(resp.into_json().unwrap_or(Value::Null)),
                Err(ureq::Error::Status(429, resp)) => {
                    let v: Value = resp.into_json().unwrap_or(Value::Null);
                    std::thread::sleep(Duration::from_secs_f64(v["retry_after"].as_f64().unwrap_or(1.0).clamp(0.1, 30.0)));
                }
                Err(ureq::Error::Status(c, resp)) => {
                    let v: Value = resp.into_json().unwrap_or(Value::Null);
                    return Err(RestErr::Status(c, v["message"].as_str().unwrap_or("").to_string()));
                }
                Err(e) => return Err(RestErr::Net(e.to_string())),
            }
        }
        Err(RestErr::Status(429, "rate limited".into()))
    }
}

/// Marks the session dead when run_session returns (stops its flush thread).
struct SessionGuard(Arc<AtomicBool>);
impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}
fn scopeguard(b: Arc<AtomicBool>) -> SessionGuard {
    SessionGuard(b)
}

/// discord.py Member.display_name: server nick, then global name, then username.
fn display_name(author: &Value, member: &Value) -> String {
    for v in [&member["nick"], &author["global_name"], &author["username"]] {
        if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
            return s.to_string();
        }
    }
    String::new()
}

/// discord.py display_avatar.with_size(128).url
fn avatar_url(author: &Value, member: &Value, guild_id: u64) -> String {
    let uid = sid(&author["id"]);
    let ext = |h: &str| if h.starts_with("a_") { "gif" } else { "png" };
    if let Some(h) = member["avatar"].as_str().filter(|_| guild_id != 0) {
        return format!("https://cdn.discordapp.com/guilds/{guild_id}/users/{uid}/avatars/{h}.{}?size=128", ext(h));
    }
    if let Some(h) = author["avatar"].as_str() {
        return format!("https://cdn.discordapp.com/avatars/{uid}/{h}.{}?size=128", ext(h));
    }
    let disc: u64 = author["discriminator"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0);
    let idx = if disc == 0 { (uid >> 22) % 6 } else { disc % 5 };
    format!("https://cdn.discordapp.com/embed/avatars/{idx}.png?size=128")
}

fn download(url: &str, cap: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let resp = ureq::get(url).timeout(Duration::from_secs(120)).call().map_err(|e| match e {
        ureq::Error::Status(c, _) => format!("HTTPException {c}"),
        e => format!("ClientError {e}"),
    })?;
    let mut buf = Vec::new();
    resp.into_reader().take(cap as u64).read_to_end(&mut buf).map_err(|e| format!("ClientPayloadError {e}"))?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(dc_name("Some.User_1!", "5"), "dc_some.user_1");
        assert_eq!(dc_name("!!!", "42"), "dc_42");
        assert_eq!(display_name(&json!({"username": "u", "global_name": "G"}), &json!({"nick": null})), "G");
        assert!(avatar_url(&json!({"id": "4194304", "discriminator": "0"}), &Value::Null, 0).ends_with("/embed/avatars/1.png?size=128"));
        assert!(avatar_url(&json!({"id": "7", "avatar": "a_x"}), &Value::Null, 0).ends_with("/avatars/7/a_x.gif?size=128"));
    }

    #[test]
    fn chunking() {
        let lines: Vec<String> = vec!["a".repeat(10), "b".repeat(10), "c".repeat(25)];
        assert_eq!(DiscordBridge::chunks(&lines, 21), vec![format!("{}\n{}", "a".repeat(10), "b".repeat(10)), format!("{}...", "c".repeat(18))]);
    }

    #[test]
    fn perms_and_order() {
        let mut g = GuildCache { name: "G".into(), owner_id: 1, ..Default::default() };
        g.roles.insert(100, (P_VIEW | P_SEND, 0)); // @everyone
        g.roles.insert(7, (P_MANAGE_MESSAGES, 1));
        let ch = json!({"id": "5", "type": 0, "position": 0, "permission_overwrites": [{"id": "100", "type": 0, "allow": "0", "deny": (P_SEND).to_string()}]});
        assert_eq!(g.channel_perms(100, &ch, 9, &[]) & P_SEND, 0);
        assert_eq!(g.channel_perms(100, &ch, 1, &[]), P_ALL);
        assert_ne!(g.base_perms(100, 9, &[7]) & P_MANAGE_MESSAGES, 0);
        g.channels.insert(5, ch);
        g.channels.insert(6, json!({"id": "6", "type": 4, "position": 0, "name": "cat"}));
        g.channels.insert(8, json!({"id": "8", "type": 2, "position": 0, "name": "vc", "parent_id": "6"}));
        g.channels.insert(9, json!({"id": "9", "type": 0, "position": 1, "name": "t2", "parent_id": "6"}));
        let order: Vec<u64> = guild_chats(&g).iter().map(|(c, _)| sid(&c["id"])).collect();
        assert_eq!(order, vec![5, 9, 8]);
    }

    #[test]
    fn pressed_lines() {
        let b = DiscordBridge::new(Arc::new(RwLock::new(Config::default())));
        b.pressed("!type", "hello", "dc_bob");
        b.pressed("!click", "10 10", "dc_bob");
        let p: Vec<String> = b.inner.lock().pressed.iter().cloned().collect();
        assert_eq!(p, vec!["bob typed `hello`", "bob clicked"]);
    }
}

// ---------------------------------------------------------------- ChatPlaysApp side
impl App {
    pub fn discord_exclusive(&self) -> bool {
        self.discord.running() && self.discord.mode() == "discord"
    }

    pub fn discord_press(&self, cmd: &str, arg: &str, user: &str) {
        if self.discord.running() && user.starts_with("dc_") {
            self.discord.pressed(cmd, arg, user);
        }
    }

    pub fn discord_announce(&self, text: &str) {
        if self.discord.running() {
            self.discord.announce(text);
        }
    }

    pub fn discord_maint(&self, text: &str, shot: bool) {
        if self.discord.running() {
            self.discord.maint_announce(text, shot);
        }
    }

    pub fn discord_on_blocked(&self, user: &str, why: &str, reference: Option<&str>, listed: bool, note: &str) {
        if self.discord.running() {
            self.discord.on_blocked(user, why, reference, listed, note);
        }
    }

    pub fn cmd_screenshot(&self, user: &str) {
        let now = now_f();
        {
            let mut st = self.st.lock();
            if now - st.last_shot_req < 3.0 {
                return;
            }
            st.last_shot_req = now;
        }
        if self.discord.running() {
            self.discord.screenshot_now(user);
        } else {
            self.log("[system]", "screenshot requested, but the Discord bot is offline.", "sysmsg");
        }
    }

    pub fn discord_token_mask() -> String {
        "\u{2022}".repeat(24)
    }

    fn discord_hint(&self, text: &str, kind: &str) {
        self.ui(crate::app::UiEvent::DiscordHint { text: text.into(), kind: kind.into() });
    }

    fn refresh_discord_page(&self) {
        self.ui(crate::app::UiEvent::Call("_refresh_discord_page".into()));
    }

    /// toggle_crossplay: `token_entry` is what the token box holds, `mode` the mode picker.
    pub fn toggle_crossplay(self: &Arc<Self>, token_entry: &str, mode: &str) {
        self.discord.attach(self);
        if self.discord.running() {
            self.discord.stop();
            self.cfg.write().set("discord_enabled", false);
            self.save_settings();
            self.toast("Discord bot stopped.", "ok");
            self.refresh_discord_page();
            return;
        }
        let mut token = token_entry.trim().to_string();
        if !token.is_empty() && token != Self::discord_token_mask() {
            let enc = crate::secrets::discord_token_save(&token);
            self.st.lock().discord_token_cache = token.clone();
            plog("DISCORD", format!("token saved{}", if enc { " (encrypted with DPAPI)" } else { " (plaintext - not on Windows)" }));
        } else {
            let cached = self.st.lock().discord_token_cache.clone();
            token = if cached.is_empty() { crate::secrets::discord_token_load() } else { cached };
        }
        if token.is_empty() {
            self.toast("Paste your bot token first.", "bad");
            self.discord_hint("Paste the bot token from the Developer Portal, then press the button again.", "bad");
            return;
        }
        let mode = if mode.is_empty() { "crossplay" } else { mode };
        {
            let mut c = self.cfg.write();
            c.set("discord_enabled", true);
            c.set("discord_mode", mode);
        }
        self.save_settings();
        self.discord.start(&token, mode);
        if mode == "crossplay" {
            let url = self.cfg.read().str("youtube_url", "").trim().to_string();
            let (listening, active) = {
                let st = self.st.lock();
                (st.listening_to_chat, !st.active_url.is_empty())
            };
            if !url.is_empty() && !(listening && active) {
                self.go_live();
                plog("DISCORD", "crossplay - also connecting YouTube chat");
            }
        }
        self.toast(&format!("Starting Discord bot ({}).", self.discord.mode_label()), "ok");
        self.refresh_discord_page();
    }

    pub fn save_discord_token(&self, token_entry: &str) {
        let token = token_entry.trim();
        if token == Self::discord_token_mask() {
            return;
        }
        if token.is_empty() {
            crate::secrets::discord_token_save("");
            self.st.lock().discord_token_cache.clear();
            self.discord_hint("Saved token removed.", "ok");
            self.toast("Bot token removed.", "ok");
            return;
        }
        let enc = crate::secrets::discord_token_save(token);
        self.st.lock().discord_token_cache = token.to_string();
        self.discord_hint(
            &format!("Token saved{}", if enc { " and encrypted with Windows DPAPI." } else { " (stored in plain text - Windows encrypts it automatically)." }),
            "ok",
        );
        self.toast("Bot token saved.", "ok");
    }

    pub fn on_discord_mode(&self, mode: &str) {
        self.cfg.write().set("discord_mode", mode);
        self.save_settings();
        self.discord.set_mode(mode);
        if self.discord.running() {
            self.discord.event(&format!("mode set to {}", self.discord.mode_label()));
        }
        self.refresh_discord_page();
    }

    pub fn save_discord_owners(&self, ids: &str) {
        self.cfg.write().set("discord_owner_ids", ids.trim());
        self.save_settings();
    }

    pub fn save_discord_toggle(&self, key: &str, on: bool) {
        self.cfg.write().set(key, on);
        self.save_settings();
    }

    /// _discord_rescan: false means "start the bot first".
    pub fn discord_rescan(&self) -> bool {
        if !self.discord.online() {
            self.discord_hint("Start the bot first, then press Refresh.", "warn");
            return false;
        }
        self.discord.rescan();
        true
    }

    pub fn discord_set_guild(&self, gid: u64) {
        let new = if gid != 0 { gid.to_string() } else { String::new() };
        if new == self.cfg.read().str("discord_guild_id", "") {
            return;
        }
        {
            let mut c = self.cfg.write();
            c.set("discord_guild_id", new);
            c.set("discord_channel_id", "");
            c.set("discord_log_channel_id", "");
        }
        self.save_settings();
    }

    /// _on_discord_pick for the channel pickers: key "channel" or "log"; None = "(none)".
    pub fn discord_pick_channel(&self, key: &str, cid: Option<u64>) {
        let cfgkey = if key == "channel" { "discord_channel_id" } else { "discord_log_channel_id" };
        match cid {
            None if key == "log" => self.cfg.write().set(cfgkey, ""),
            None | Some(0) => return,
            Some(c) => self.cfg.write().set(cfgkey, c.to_string()),
        }
        self.save_settings();
        self.refresh_discord_page();
    }

    pub fn did(&self, key: &str) -> u64 {
        self.cfg.read().str(key, "").trim().parse().unwrap_or(0)
    }

    pub fn sendfile_dest(&self) -> String {
        let c = self.cfg.read();
        let user = c.str("guest_user", "").trim().to_string();
        let mut d = c.str("sendfile_dir", "").trim().to_string();
        if d.is_empty() {
            d = "C:\\Users\\{user}\\Desktop".into();
        }
        let d = d.replace("{user}", &user).trim_end_matches(['\\', '/']).to_string();
        if d.is_empty() { "C:\\".into() } else { d }
    }

    pub fn send_file_to_vm(&self, data: &[u8], name: &str, who: &str) -> (bool, String) {
        let name = safe_guest_filename(name);
        let user = self.cfg.read().str("guest_user", "").trim().to_string();
        let pw = crate::secrets::guest_password_load();
        if user.is_empty() {
            return (false, "no VM login saved - set the VM username and password under File drop on the Discord page".into());
        }
        let dest = self.sendfile_dest();
        let (ok, err) = {
            let _g = self.sendfile_lock.lock();
            let tmpdir = std::env::temp_dir().join(format!("yt2vm_drop_{:x}", rand::random::<u64>()));
            let r = (|| {
                std::fs::create_dir_all(&tmpdir).map_err(|e| e.to_string())?;
                let src = tmpdir.join(&name);
                std::fs::write(&src, data).map_err(|e| e.to_string())?;
                if cfg!(windows) {
                    let _ = std::fs::write(format!("{}:Zone.Identifier", src.display()), "[ZoneTransfer]\nZoneId=3\n");
                }
                Ok::<_, String>(self.copy_to_guest(&src.to_string_lossy(), &dest, &name, &user, &pw, data.len()))
            })();
            let _ = std::fs::remove_dir_all(&tmpdir);
            match r {
                Ok(x) => x,
                Err(e) => (false, e),
            }
        };
        if ok {
            plog("SENDFILE", format!("{name} ({}) from {who} -> {dest}", fmt_bytes(data.len() as f64)));
            self.log("[system]", &format!("file sent to the VM desktop: {name} ({}) from {who}", fmt_bytes(data.len() as f64)), "sysmsg");
            return (true, String::new());
        }
        let msg = crate::secrets::guest_copy_error(&err, &dest);
        let raw: String = err.chars().take(200).collect();
        plog("SENDFILE", format!("{name} from {who} failed: {msg} | raw: {raw:?}"));
        crate::logging::console_log("ERROR", &format!("!sendfile {name}: {msg}"));
        (false, msg)
    }

    pub fn copy_to_guest(&self, src: &str, dest: &str, name: &str, user: &str, pw: &str, size: usize) -> (bool, String) {
        let timeout = f64::min(900.0, 90.0 + size as f64 / (1024.0 * 1024.0) * 3.0) as u64;
        if self.cfg.read().str("backend", "virtualbox").to_lowercase() == "vmware" {
            let vm = self.vmware();
            if !vm.available() {
                return (false, "vmrun not found".into());
            }
            let vmx = vm.get(|s| s.vmx.clone());
            if vmx.is_empty() {
                return (false, "no .vmx picked on the VM Config page".into());
            }
            let target = format!("{dest}\\{name}");
            let r = vm.vmrun(&["-gu", user, "-gp", pw, "CopyFileFromHostToGuest", &vmx, src, &target], timeout);
            return match r {
                None => (false, "vmrun timed out".into()),
                Some(r) => (r.code == 0, format!("{}\n{}", r.stdout, r.stderr).trim().to_string()),
            };
        }
        let (exe, how) = crate::vbox::resolve_vbox_path(&crate::vbox::vbox_manage_cmd());
        if how == "not found" {
            return (false, "VBoxManage not found".into());
        }
        let mut vm = crate::vbox::vm_name();
        if vm.is_empty() {
            vm = self.cfg.read().str("vm_name", "");
        }
        if vm.is_empty() {
            return (false, "no VM picked on the VM Config page".into());
        }
        let pwf = std::env::temp_dir().join(format!("yt2vm_gp_{:x}", rand::random::<u64>()));
        if let Err(e) = std::fs::write(&pwf, pw) {
            return (false, format!("OSError: {e}"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&pwf, std::fs::Permissions::from_mode(0o600));
        }
        let pwf_s = pwf.to_string_lossy().to_string();
        let mut args: Vec<String> = vec![exe, "guestcontrol".into(), vm.clone(), "copyto".into(), "--username".into(), user.into()];
        if pw.is_empty() {
            args.extend(["--password".into(), String::new()]);
        } else {
            args.extend(["--passwordfile".into(), pwf_s]);
        }
        args.extend(["--target-directory".into(), dest.into(), src.into()]);
        plog("SENDFILE", format!("VBoxManage guestcontrol {vm} copyto --username {user} --target-directory {dest} {name}"));
        let r = crate::logging::run_capture(&args, Duration::from_secs(timeout));
        let _ = std::fs::remove_file(&pwf);
        match r {
            None => (false, format!("timed out after {timeout}s")),
            Some(r) => (r.code == 0, format!("{}\n{}", r.stdout, r.stderr).trim().to_string()),
        }
    }

    /// _save_sendfile_settings: returns true when a new password was stored (the UI clears the box).
    pub fn save_sendfile_settings(&self, user: &str, dir: &str, pw: &str) -> bool {
        {
            let mut c = self.cfg.write();
            c.set("guest_user", user.trim());
            c.set("sendfile_dir", dir.trim());
        }
        self.save_settings();
        let saved = !pw.is_empty();
        if saved {
            crate::secrets::guest_password_save(pw);
        }
        self.toast("File drop settings saved", "ok");
        saved
    }

    pub fn test_sendfile(self: &Arc<Self>, user: &str, dir: &str, pw: &str) {
        self.save_sendfile_settings(user, dir, pw);
        self.toast("Sending a test file to the VM...", "info");
        let me = self.clone();
        crate::logging::spawn("sendfile test", move || {
            let body = format!("YT2VM file drop test\r\nSent {}\r\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
            let (ok, msg) = me.send_file_to_vm(body.as_bytes(), "yt2vm_test.txt", "console");
            if ok {
                me.toast("Test file is on the VM desktop", "ok");
            } else {
                me.toast(&format!("Test failed: {msg}"), "bad");
            }
        });
    }
}
