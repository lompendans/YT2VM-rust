//! The app core: what `ChatPlaysApp` holds and its non-UI plumbing.
//! Ported here: log, set_status, trigger_command, trigger_command_chain,
//! clear_commands, _vm_programs, _vm_paths, _vm_program, _vm_list, _vm_list_fetch,
//! osvote_cmd_name, _cfg_int, _vm_slug, _default_alias, _osvote_style,
//! _builtin_cmd_names, _osvote_direct_aliases, votable_vms, _os_word, resolve_vm,
//! _osvote_options_text, _vote_need, _b64_filter_on, _discord_exclusive helpers,
//! and the module function find_vmx_files.

use crate::config::Config;
use crate::encfilter::{OffenderList, RecentIds, KNOWN_CMDS};
use crate::keyboard::wait_seconds;
use crate::logging::{plog, trace, GUI_LOG};
use crate::queue::FairCommandQueue;
use crate::state::{add_to_history, now_f};
use crate::vbox::{self, get_all_vbox_vms};
use crossbeam_channel::{unbounded, Receiver, Sender};
use once_cell::sync::Lazy;
use parking_lot::{Mutex, RwLock};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

pub const AI_USER: &str = "[ai]";

/// One queued step: (command, argument, user). Python uses a 3-tuple.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub cmd: String,
    pub arg: String,
    pub user: String,
}

impl Action {
    pub fn new(cmd: impl Into<String>, arg: impl Into<String>, user: impl Into<String>) -> Self {
        Self { cmd: cmd.into(), arg: arg.into(), user: user.into() }
    }
}

/// What the core asks the window to do (Python calls self.ui(...) / self.toast(...)).
#[derive(Clone, Debug)]
pub enum UiEvent {
    Toast { text: String, kind: String },
    ChatPane { user: String, text: String, kind: String, badge: String, is_mod: bool, is_owner: bool, src: String },
    Status(String),
    SyncSecurityMarks,
    VmListChanged,
    /// Window title suffix (!title)
    Title(String),
    /// low_power changed: re-apply animation level
    ApplyMotionLevel,
    /// Ask the window to run one of its refresh routines (Python self.ui(self._xxx)), by name.
    Call(String),
    /// Hint line under the Discord token box
    DiscordHint { text: String, kind: String },
}

#[derive(Default)]
pub struct AppState {
    pub listener_id: u64,
    pub listener_tick: f64,
    pub force_connect: bool,
    pub yt_bot_chat_id: Option<String>,
    pub last_msg_time: f64,
    /// What the stream-URL box holds (Python self.entry_url)
    pub url_entry: String,
    pub resolved_id_cache: HashMap<String, String>,
    pub notlive_vid: String,
    pub notlive_t: f64,
    pub last_chat_warn: i64,
    pub last_chat_warn_t: f64,
    pub stats_thread_started: bool,
    pub last_shot_req: f64,
    pub discord_token_cache: String,
    pub command_prefix: String,
    pub custom_commands: BTreeMap<String, Value>,
    pub changevm_whitelist: Vec<String>,
    pub changevm_snapshots: BTreeMap<String, Value>,
    pub command_power: BTreeMap<String, Value>,
    pub cmd_power_last_use: HashMap<(String, String), f64>,
    pub blacklisted_users: HashSet<String>,
    pub timed_bans: HashMap<String, f64>,
    pub user_last_cmd: HashMap<String, f64>,
    pub user_cmd_hits: HashMap<String, Vec<f64>>,
    pub user_strikes: HashMap<String, u32>,
    pub typed_buf: HashMap<String, (String, f64)>,
    pub enc_strikes: HashMap<String, Vec<f64>>,
    pub enc_hits: VecDeque<Value>,
    pub warn_seen: HashMap<(String, String), f64>,
    pub disabled_commands: HashSet<String>,
    pub blocked_terms: Vec<String>,
    pub say_admin_only: bool,
    pub chat_paused: bool,
    pub changevm_enabled: bool,
    pub revert_disabled: bool,
    pub listening_to_chat: bool,
    pub current_snapshot: String,
    pub last_command_time: f64,
    pub force_session_refresh: bool,
    pub backend: String,
    pub vmx_path: String,
    pub vm_cache: (f64, Vec<String>),
    pub vm_kinds: HashMap<String, String>,
    pub recent_bot_messages: VecDeque<String>,
    pub replay_buffer: VecDeque<Value>,
    pub ai_last_chain: f64,
    pub ai_cmd_t: HashMap<(String, String), f64>,
    pub automations: Vec<Value>,
    pub executor_tick: f64,
    pub admins: HashSet<String>,
    pub owners: HashSet<String>,
    // executor
    pub vmrun_cache: Option<(f64, bool)>,
    pub last_cmd_ok_t: f64,
    pub last_cmd_err_t: f64,
    pub last_vmw_err_t: f64,
    pub efail_count: u32,
    pub consecutive_failures: u32,
    pub watchdog_action_level: u32,
    pub exec_err_streak: u32,
    pub ultra_speed: bool,
    pub pico_enabled: bool,
    pub pico_target: String,
    pub vm_maintenance: bool,
    pub switching_vm: bool,
    pub executor_id: u64,
    pub exec_user: Option<String>,
    pub exec_current: String,
    pub exec_started: f64,
    pub exec_done: Option<(String, String, String)>,
    // vm control
    pub vnc_port: u16,
    pub vnc_password: String,
    pub vnc_keymap: String,
    pub vmrun_path: String,
    pub active_url: String,
    pub twenty_four_seven_mode: bool,
    pub osvoting_enabled: bool,
    pub maint_start_t: f64,
    pub maintenance_gen: u64,
    pub last_success_time: f64,
    pub last_escalation_t: f64,
    pub last_efail_t: f64,
    pub vm_start_time: f64,
    pub os_last_switch: f64,
    pub last_vnc_warn: f64,
    pub last_com_rebuild_time: f64,
    pub main_heartbeat: f64,
    pub vnc_status: Option<(String, String)>,
    pub app_name: String,
    pub relay_host: String,
    pub relay_port: i64,
    pub song_paused: bool,
}

pub struct App {
    pub cfg: std::sync::Arc<RwLock<Config>>,
    pub st: Mutex<AppState>,
    pub offenders: Mutex<OffenderList>,
    pub processed_msg_ids: Mutex<RecentIds>,
    pub cmd_queue: FairCommandQueue<Action>,
    pub ui_tx: Sender<UiEvent>,
    pub ui_rx: Receiver<UiEvent>,
    pub running: std::sync::atomic::AtomicBool,
    pub votes: crate::votes::VoteTable,
    pub vmware: Mutex<Option<std::sync::Arc<crate::vmware::VMwareController>>>,
    pub maintenance_lock: Mutex<()>,
    pub pico: Mutex<Option<crate::pico::PicoController>>,
    pub discord: std::sync::Arc<crate::discord::DiscordBridge>,
    pub sendfile_lock: Mutex<()>,
    pub music: crate::music::Music,
    pub ai: std::sync::Arc<crate::ai::AIAgent>,
    pub ai_capture: Mutex<Option<Vec<String>>>,
    pub ai_probe_res: Mutex<Option<Value>>,
    pub threads: crate::chatplays::Threads,
    /// Last .vmx scan (root, files) for the VMware page.
    pub vmx_found: Mutex<Option<(String, Vec<String>)>>,
    pub relay_proc: Mutex<Option<std::process::Child>>,
    pub diag_report: Mutex<String>,
    pub snaps_tab: Mutex<Vec<String>>,
    /// Console box history and cursor (Python _cmd_hist / _cmd_hist_i).
    pub cmd_hist: Mutex<(Vec<String>, usize)>,
    me: once_cell::sync::OnceCell<std::sync::Weak<App>>,
}

impl App {
    pub fn new(cfg: Config) -> Self {
        let (ui_tx, ui_rx) = unbounded();
        let st = AppState {
            command_prefix: cfg.str("command_prefix", "!"),
            custom_commands: cfg.obj("custom_commands").into_iter().collect(),
            changevm_whitelist: cfg.str_list("changevm_whitelist"),
            changevm_snapshots: cfg.obj("changevm_snapshots").into_iter().collect(),
            command_power: cfg.obj("command_power").into_iter().collect(),
            say_admin_only: true,
            changevm_enabled: !crate::paths::is_multistream(),
            listening_to_chat: cfg.bool("enable_chat", true),
            backend: {
                let b = cfg.str("backend", "virtualbox").to_lowercase();
                if b == "vmware" { b } else { "virtualbox".into() }
            },
            vmx_path: cfg.str("vmx_path", ""),
            last_command_time: now_f(),
            ultra_speed: cfg.bool("ultra_speed", false),
            pico_target: cfg.str("pico_target", "vm"),
            vnc_port: match cfg.get("vnc_port") {
                Some(Value::Number(n)) => n.as_u64().unwrap_or(5900) as u16,
                Some(Value::String(s)) => s.trim().parse().unwrap_or(5900),
                _ => 5900,
            },
            vnc_password: cfg.str("vnc_password", "1234"),
            vnc_keymap: cfg.str("vnc_keymap", "us"),
            vmrun_path: { let p = cfg.str("vmrun_path", ""); if p.is_empty() { vbox::find_vmrun() } else { p } },
            active_url: cfg.str("youtube_url", ""),
            url_entry: cfg.str("youtube_url", ""),
            twenty_four_seven_mode: cfg.bool("auto_start", false),
            osvoting_enabled: cfg.bool("osvoting_enabled", false),
            maint_start_t: now_f(),
            last_success_time: now_f(),
            last_cmd_ok_t: now_f(),
            main_heartbeat: now_f(),
            app_name: cfg.str("app_name", "YT2VM"),
            relay_host: cfg.str("relay_host", "127.0.0.1"),
            relay_port: cfg.i64("relay_port", 8080),
            automations: match cfg.get("automations") { Some(Value::Array(a)) => a.clone(), _ => vec![] },
            ..Default::default()
        };
        vbox::G.write().backend = st.backend.clone();
        crate::votes::set_vote_timeout(match cfg.get("vote_time") {
            Some(Value::Number(n)) => n.as_f64().map(|v| (v as i64).clamp(15, 900)).unwrap_or(60),
            Some(Value::String(s)) => s.trim().parse::<i64>().map(|v| v.clamp(15, 900)).unwrap_or(60),
            Some(Value::Bool(b)) => (*b as i64).clamp(15, 900),
            None => 60,
            _ => 60,
        });
        let cfg = std::sync::Arc::new(RwLock::new(cfg));
        let qcfg = cfg.clone();
        let dcfg = cfg.clone();
        let acfg = cfg.clone();
        Self {
            cfg,
            st: Mutex::new(st),
            offenders: Mutex::new(OffenderList::default()),
            processed_msg_ids: Mutex::new(RecentIds::new(20000)),
            // The queue reads its limits from the config (queue_per_user, queue_max_jobs, queue_max_age).
            cmd_queue: FairCommandQueue::new(Box::new(move |k, d| qcfg.read().f64(k, d))),
            ui_tx,
            ui_rx,
            running: std::sync::atomic::AtomicBool::new(true),
            votes: Default::default(),
            vmware: Mutex::new(None),
            maintenance_lock: Mutex::new(()),
            pico: Mutex::new(None),
            discord: crate::discord::DiscordBridge::new(dcfg),
            sendfile_lock: Mutex::new(()),
            music: Default::default(),
            ai: crate::ai::AIAgent::new(acfg),
            ai_capture: Mutex::new(None),
            ai_probe_res: Mutex::new(None),
            threads: Default::default(),
            vmx_found: Mutex::new(None),
            relay_proc: Mutex::new(None),
            diag_report: Mutex::new(String::new()),
            snaps_tab: Mutex::new(Vec::new()),
            cmd_hist: Mutex::new((Vec::new(), 0)),
            me: once_cell::sync::OnceCell::new(),
        }
    }

    /// Wrap in an Arc that methods holding only `&self` can get back with `shared()`.
    pub fn new_arc(cfg: Config) -> std::sync::Arc<Self> {
        let a = std::sync::Arc::new(Self::new(cfg));
        let _ = a.me.set(std::sync::Arc::downgrade(&a));
        a.ai.attach(&a);
        a
    }

    /// The Arc this app lives in (None for a bare App::new in tests).
    pub fn shared(&self) -> Option<std::sync::Arc<Self>> {
        self.me.get().and_then(|w| w.upgrade())
    }

    pub fn ui(&self, ev: UiEvent) {
        let _ = self.ui_tx.send(ev);
        crate::ui::poke();
    }

    pub fn toast(&self, text: &str, kind: &str) {
        self.ui(UiEvent::Toast { text: text.into(), kind: kind.into() });
    }

    pub fn prefix(&self) -> String {
        let p = self.st.lock().command_prefix.clone();
        if p.is_empty() { "!".into() } else { p }
    }

    pub fn b64_filter_on(&self) -> bool {
        self.cfg.read().bool("b64_filter", true)
    }

    // ------------------------------------------------------------------ log
    /// Port of `log`: console line, toast for system warnings/errors, chat history, chat pane.
    pub fn log(&self, user: &str, message: &str, tag: &str) {
        self.log_full(user, message, tag, false, false)
    }

    pub fn log_full(&self, user: &str, message: &str, tag: &str, mut is_mod: bool, mut is_owner: bool) {
        static TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\[(error|warn|vote|alert|success|started)\]\s*").unwrap());
        if self.ai_capture_log(user, message) {
            return;
        }
        let mut user = user.to_string();
        if user == "[system]" || user.to_lowercase() == "system" || user == "[SYSTEM]" {
            user = "[system]".into();
            is_mod = true;
            is_owner = true;
            let mut st = self.st.lock();
            st.recent_bot_messages.push_back(message.to_string());
            if st.recent_bot_messages.len() > 50 {
                st.recent_bot_messages.pop_front();
            }
        }
        if user == "[debug]" {
            let _ = GUI_LOG.0.try_send(("CHAT".into(), format!("[{}] [debug] {}", crate::logging::hms(), message.to_lowercase())));
            return;
        }
        if user == "[system]" {
            plog("SYS", message);
            let low = message.to_lowercase();
            let kind = if low.contains("[warn] blocked") || low.contains("[ban]") || low.contains("[music]") {
                None
            } else if low.contains("[error") {
                Some("bad")
            } else if low.contains("[warn") {
                Some("warn")
            } else if low.contains("passed") || low.contains("connected to yt chat") {
                Some("ok")
            } else {
                None
            };
            if let Some(k) = kind {
                let clean = TAG_RE.replace_all(message, "").trim().to_string();
                let mut c = clean.chars();
                let cap = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
                self.toast(&cap, k);
            }
        } else {
            plog("LOG", format!("{user}: {message}"));
        }
        add_to_history(&user, message, tag, is_mod, is_owner, "", "");
        let pane = |u: &str, kind: &str, badge: &str| UiEvent::ChatPane {
            user: u.into(), text: message.into(), kind: kind.into(), badge: badge.into(), is_mod, is_owner, src: String::new(),
        };
        if user == "[console]" {
            let t = if message.trim().starts_with(&self.prefix()) { "cmd" } else { "usr" };
            self.ui(pane("Console", t, "OWNER"));
        } else if user == "[announcement]" {
            self.ui(pane("Announcement", "sys", "INFO"));
        } else if !user.starts_with('[') {
            self.ui(pane(&user, "usr", ""));
        }
    }

    pub fn set_status(&self, text: &str) {
        self.ui(UiEvent::Status(text.to_lowercase()));
    }

    // ------------------------------------------------------------------ queue
    pub fn trigger_command(&self, a: Action) {
        if self.cmd_queue.qsize() > 5000 {
            plog("QUEUE", format!("DROPPED {a:?} - queue over 5000"));
            self.log("[system]", "[warn] command dropped: system overloaded", "err");
            self.st.lock().force_session_refresh = true;
            return;
        }
        let desc = format!("+ {} {:?} from {}", a.cmd, a.arg.chars().take(60).collect::<String>(), a.user);
        let user = a.user.clone();
        self.cmd_queue.put(a, &user);
        plog("QUEUE", format!("{desc}  (queue={})", self.cmd_queue.qsize()));
    }

    pub fn trigger_command_chain(&self, chain: Vec<Action>, priority: bool) {
        if self.cmd_queue.qsize() > 5000 {
            self.log("[system]", "[warn] macro dropped: system overloaded", "err");
            self.st.lock().force_session_refresh = true;
            return;
        }
        let p = self.prefix();
        let mut owner: Option<String> = None;
        let mut items = Vec::new();
        for a in &chain {
            owner.get_or_insert_with(|| a.user.clone());
            let mut base = a.cmd.to_lowercase();
            if let Some(b) = base.strip_prefix(&p) {
                base = b.to_string();
            }
            let base = base.trim_start_matches('!');
            if base == "wait" || base == "w" {
                let w = wait_seconds(&a.arg, 0.5, 30.0);
                items.push(Action::new("__wait__", py_float_str(w), a.user.clone()));
            } else {
                items.push(a.clone());
            }
        }
        let n = items.len();
        if n == 0 {
            return;
        }
        let owner = owner.unwrap_or_default();
        self.cmd_queue.put_job(items, &owner, priority);
        if owner == AI_USER {
            self.st.lock().ai_last_chain = now_f();
        }
        if n > 1 {
            plog("QUEUE", format!("chain queued: {n} step(s) in order from {owner}{}  (queue={})",
                if priority { " (priority)" } else { "" }, self.cmd_queue.qsize()));
        } else {
            let a = &chain[0];
            plog("QUEUE", format!("+ {} {:?} from {}  (queue={})", a.cmd, a.arg.chars().take(60).collect::<String>(), a.user, self.cmd_queue.qsize()));
        }
    }

    pub fn clear_commands(&self) {
        let n = self.cmd_queue.clear();
        plog("QUEUE", format!("command queue cleared ({n} dropped)"));
    }

    // ------------------------------------------------------------------ VM list
    pub fn vm_programs(&self) -> serde_json::Map<String, Value> {
        let mut c = self.cfg.write();
        if !c.get("vm_programs").map(|v| v.is_object()).unwrap_or(false) {
            c.set("vm_programs", json!({}));
        }
        c.obj("vm_programs")
    }

    pub fn vm_paths(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (n, e) in self.vm_programs() {
            if e.get("program").and_then(|p| p.as_str()) == Some("vmware") {
                if let Some(vmx) = e.get("vmx").and_then(|p| p.as_str()).filter(|s| !s.is_empty()) {
                    out.insert(n, vmx.to_string());
                }
            }
        }
        let norm = |p: &str| std::fs::canonicalize(p).map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_else(|_| p.to_lowercase());
        let taken: HashSet<String> = out.values().map(|p| norm(p)).collect();
        let mut cands: Vec<String> = find_vmx_files(None, 3);
        cands.push(self.st.lock().vmx_path.clone());
        cands.extend(self.cfg.read().obj("changevm_vmx").values().filter_map(|v| v.as_str().map(String::from)));
        for path in cands {
            if !path.is_empty() && Path::new(&path).is_file() && !taken.contains(&norm(&path)) {
                let stem = Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                out.entry(stem).or_insert(path);
            }
        }
        out
    }

    pub fn vm_program(&self, name: &str) -> String {
        if let Some(p) = self.vm_programs().get(name).and_then(|e| e.get("program")).and_then(|p| p.as_str()) {
            if p == "vmware" || p == "virtualbox" {
                return p.into();
            }
        }
        if let Some(k) = self.st.lock().vm_kinds.get(name) {
            return k.clone();
        }
        if name == vbox::vm_name() {
            return self.st.lock().backend.clone();
        }
        if self.vm_paths().contains_key(name) { "vmware".into() } else { "virtualbox".into() }
    }

    /// Cached for 20 s. Python refreshes in the background when called on the UI thread;
    /// the Rust core never runs on the UI thread, so it fetches directly.
    pub fn vm_list(&self, fresh: bool) -> Vec<String> {
        let (ts, names) = self.st.lock().vm_cache.clone();
        if !fresh && !names.is_empty() && now_f() - ts < 20.0 {
            return names;
        }
        self.vm_list_fetch()
    }

    pub fn vm_list_fetch(&self) -> Vec<String> {
        let mut kinds: HashMap<String, String> = HashMap::new();
        let vbp = { let c = self.cfg.read(); c.str("vbox_path", &vbox::vbox_manage_cmd()) };
        let vbp = if vbp.is_empty() { vbox::vbox_manage_cmd() } else { vbp };
        let vb = get_all_vbox_vms(&vbp, true);
        for n in &vb {
            kinds.insert(n.clone(), "virtualbox".into());
        }
        let paths = self.vm_paths();
        for n in paths.keys() {
            kinds.entry(n.clone()).or_insert_with(|| "vmware".into());
        }
        for (n, e) in self.vm_programs() {
            if let Some(p) = e.get("program").and_then(|p| p.as_str()).filter(|p| *p == "vmware" || *p == "virtualbox") {
                kinds.insert(n, p.into());
            }
        }
        let cur = vbox::vm_name();
        let backend = self.st.lock().backend.clone();
        if !cur.is_empty() && !kinds.contains_key(&cur) && (!vb.is_empty() || !paths.is_empty()) {
            kinds.insert(cur, backend);
        }
        let mut names: Vec<String> = kinds.keys().cloned().collect();
        names.sort_by_key(|n| n.to_lowercase());
        let mut st = self.st.lock();
        st.vm_kinds = kinds;
        st.vm_cache = (now_f(), names.clone());
        drop(st);
        self.ui(UiEvent::VmListChanged);
        names
    }

    // ------------------------------------------------------------------ OS voting helpers
    pub fn osvote_cmd_name(&self) -> String {
        static NON: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9_]").unwrap());
        let raw = self.cfg.read().str("osvote_cmd", "changevm").to_lowercase();
        let n = NON.replace_all(raw.trim_start_matches('!'), "").into_owned();
        if n.is_empty() { "changevm".into() } else { n }
    }

    pub fn cfg_int(&self, key: &str, default: i64, lo: i64, hi: i64) -> i64 {
        let c = self.cfg.read();
        match c.get(key) {
            None => default.clamp(lo, hi),
            Some(Value::Number(n)) => n.as_f64().map(|f| (f as i64).clamp(lo, hi)).unwrap_or(default),
            Some(Value::String(s)) => s.trim().parse::<f64>().map(|f| (f as i64).clamp(lo, hi)).unwrap_or(default),
            Some(Value::Bool(b)) => (*b as i64).clamp(lo, hi),
            _ => default,
        }
    }

    pub fn vm_slug(name: &str) -> String {
        name.to_lowercase().chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit()).collect()
    }

    pub fn default_alias(name: &str) -> String {
        static WIN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(?:microsoft)?windows").unwrap());
        let slug = Self::vm_slug(name);
        let a = WIN.replace(&slug, "win").into_owned();
        if a.is_empty() { slug } else { a }
    }

    pub fn osvote_style(&self) -> String {
        let st = self.cfg.read().str("osvote_style", "cmd").to_lowercase();
        if matches!(st.as_str(), "cmd" | "direct" | "both") { st } else { "cmd".into() }
    }

    pub fn builtin_cmd_names(&self) -> HashSet<String> {
        let mut names: HashSet<String> = KNOWN_CMDS.iter().map(|s| s.to_string()).collect();
        for a in ["c", "k", "t", "m", "d", "w", "kd", "ku", "lc", "rc", "s", "screen", "changevm"] {
            names.insert(a.into());
        }
        names.insert(self.osvote_cmd_name());
        let p = self.prefix();
        for k in self.st.lock().custom_commands.keys() {
            if let Some(rest) = k.strip_prefix(&p) {
                names.insert(rest.to_lowercase());
            }
        }
        names
    }

    /// alias -> VM name, for aliases that don't clash with a built-in command.
    pub fn osvote_direct_aliases(&self) -> BTreeMap<String, String> {
        let taken = self.builtin_cmd_names();
        self.votable_vms().into_iter().filter(|(_, a)| !a.is_empty() && !taken.contains(a)).map(|(n, a)| (a, n)).collect()
    }

    /// (VM name, alias) for every whitelisted VM.
    pub fn votable_vms(&self) -> Vec<(String, String)> {
        let wl = self.st.lock().changevm_whitelist.clone();
        if wl.is_empty() {
            return vec![];
        }
        let names = self.vm_list(false);
        let aliases = self.cfg.read().obj("changevm_aliases");
        wl.into_iter()
            .filter(|n| names.contains(n) || names.is_empty())
            .map(|n| {
                let a = Self::vm_slug(aliases.get(&n).and_then(|v| v.as_str()).unwrap_or(""));
                let a = if a.is_empty() { Self::default_alias(&n) } else { a };
                (n, a)
            })
            .collect()
    }

    pub fn os_word(&self, alias: &str) -> String {
        let p = self.prefix();
        if self.osvote_style() != "cmd" && self.osvote_direct_aliases().contains_key(alias) {
            return format!("{p}{alias}");
        }
        format!("{p}{} {alias}", self.osvote_cmd_name())
    }

    pub fn resolve_vm(text: &str, opts: &[(String, String)]) -> Option<(String, String)> {
        let q = Self::vm_slug(text);
        if q.is_empty() {
            return None;
        }
        for (n, a) in opts {
            if q == *a || q == Self::vm_slug(n) {
                return Some((n.clone(), a.clone()));
            }
        }
        let hits: Vec<_> = opts.iter().filter(|(n, a)| a.starts_with(&q) || Self::vm_slug(n).starts_with(&q)).collect();
        if hits.len() == 1 {
            return Some(hits[0].clone());
        }
        let hits: Vec<_> = opts.iter().filter(|(n, a)| a.contains(&q) || Self::vm_slug(n).contains(&q)).collect();
        if hits.len() == 1 { Some(hits[0].clone()) } else { None }
    }

    pub fn osvote_options_text(&self, opts: &[(String, String)]) -> String {
        let cur = vbox::vm_name();
        opts.iter().filter(|(n, _)| *n != cur).map(|(_, a)| self.os_word(a)).collect::<Vec<_>>().join(", ")
    }

    pub fn vote_need(&self, kind: &str) -> i64 {
        let key = match kind {
            "revert" => "vote_needed_revert",
            "restart" => "vote_needed_restart",
            _ => "",
        };
        let c = self.cfg.read();
        match c.get(key) {
            Some(Value::Number(n)) => n.as_f64().map(|f| (f as i64).clamp(1, 100)).unwrap_or(2),
            Some(Value::String(s)) => s.trim().parse::<i64>().map(|v| v.clamp(1, 100)).unwrap_or(2),
            None => 2,
            _ => 2,
        }
    }

    pub fn save_settings(&self) {
        let snapshot = {
            let st = self.st.lock();
            let mut c = self.cfg.write();
            c.set("changevm_whitelist", json!(st.changevm_whitelist));
            c.set("changevm_snapshots", Value::Object(st.changevm_snapshots.clone().into_iter().collect()));
            c.set("command_power", Value::Object(st.command_power.clone().into_iter().collect()));
            c.set("custom_commands", Value::Object(st.custom_commands.clone().into_iter().collect()));
            c.clone()
        };
        crate::config::save_settings(&snapshot);
    }
}

/// Python's `str(float)` for wait values: 2.0 -> "2.0", 0.5 -> "0.5".
pub fn py_float_str(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e16 { format!("{v:.1}") } else { format!("{v}") }
}

/// Python's `f"{w:g}"`.
pub fn fmt_g(v: f64) -> String {
    let s = format!("{v}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// .vmx files in the usual VMware folders (max_depth levels deep).
pub fn find_vmx_files(root: Option<&Path>, max_depth: usize) -> Vec<String> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(r) = root {
        roots.push(r.to_path_buf());
    } else if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) {
        let mut cands = vec![
            home.join("Documents").join("Virtual Machines"),
            home.join("Documents").join("Virtual Machines.localized"),
            home.join("vmware"),
            home.join("Virtual Machines"),
            home.join("VMware"),
            home.join(".vmware"),
        ];
        if cfg!(target_os = "linux") {
            cands.extend([home.join("vmware"), PathBuf::from("/var/lib/vmware"), home.join("Documents").join("vmware")]);
        } else if cfg!(target_os = "macos") {
            cands.push(home.join("Virtual Machines.localized"));
        }
        roots.extend(cands.into_iter().filter(|c| c.is_dir()));
    }
    let mut found = std::collections::BTreeSet::new();
    fn walk(dir: &Path, depth: usize, max: usize, found: &mut std::collections::BTreeSet<String>) {
        if depth >= max {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, depth + 1, max, found);
            } else if p.extension().map(|x| x.eq_ignore_ascii_case("vmx")).unwrap_or(false) {
                found.insert(p.to_string_lossy().into_owned());
            }
        }
    }
    for r in roots {
        walk(&r, 0, max_depth, &mut found);
    }
    found.into_iter().collect()
}

#[allow(unused)]
fn _assert_send_sync() {
    fn f<T: Send + Sync>() {}
    f::<App>();
    let _ = trace;
}
