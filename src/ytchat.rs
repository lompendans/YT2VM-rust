//! YouTube live chat. Port of chat_listener_loop, go_live, resolve_live_video_id,
//! is_video_currently_live, start_stats_thread and stats_loop. The Python used pytchat;
//! `LiveChat` here polls YouTube's own live-chat endpoint (youtubei/v1/live_chat/get_live_chat).

use crate::app::{Action, App};
use crate::commands::Source;
use crate::logging::{append_to_all_msgs_log, console_log, dbg, plog, plog_verbose, trace};
use crate::state::{add_to_history, now_f, LIVE};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";
/// The live_chat page refuses short user agents ("older version of your browser").
const CHAT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

fn sleep(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s.max(0.0)));
}

fn get_html(url: &str) -> Result<String, String> {
    get_html_ua(url, UA)
}

fn get_html_ua(url: &str, ua: &str) -> Result<String, String> {
    use std::io::Read;
    let r = ureq::get(url)
        .set("User-Agent", ua)
        .set("Accept-Language", "en-US,en;q=0.9")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| e.to_string())?;
    let mut s = String::new();
    r.into_reader().take(8 << 20).read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

/// One chat message, the fields chat_listener_loop reads from a pytchat item.
#[derive(Clone, Debug, Default)]
pub struct ChatItem {
    pub id: String,
    pub message: String,
    pub name: String,
    pub image_url: String,
    pub is_owner: bool,
    pub is_moderator: bool,
}

static RE_KEY: Lazy<Regex> = Lazy::new(|| Regex::new(r#""INNERTUBE_API_KEY"\s*:\s*"([^"]+)""#).unwrap());
static RE_VER: Lazy<Regex> = Lazy::new(|| Regex::new(r#""INNERTUBE_CLIENT_VERSION"\s*:\s*"([^"]+)""#).unwrap());
static RE_VER2: Lazy<Regex> = Lazy::new(|| Regex::new(r#""clientVersion"\s*:\s*"([^"]+)""#).unwrap());
static RE_CONT: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#""(?:invalidationContinuationData|timedContinuationData|reloadContinuationData)"\s*:\s*\{[^{}]*?"continuation"\s*:\s*"([^"]+)""#).unwrap()
});

/// Live chat reader (stands in for pytchat.create(video_id=...)).
pub struct LiveChat {
    pub video_id: String,
    key: String,
    version: String,
    cont: Option<String>,
    next_poll: f64,
    alive: bool,
}

fn runs_text(v: &Value) -> String {
    let mut out = String::new();
    if let Some(s) = v["simpleText"].as_str() {
        return s.to_string();
    }
    for r in v["runs"].as_array().cloned().unwrap_or_default() {
        if r.get("emoji").is_some() {
            out += r["emoji"]["shortcuts"][0].as_str().unwrap_or("");
        } else {
            out += r["text"].as_str().unwrap_or("");
        }
    }
    out
}

/// Turn one addChatItemAction item into a ChatItem (text, Super Chat, sticker, membership).
pub fn parse_item(item: &Value) -> Option<ChatItem> {
    let (_k, r) = ["liveChatTextMessageRenderer", "liveChatPaidMessageRenderer", "liveChatPaidStickerRenderer", "liveChatMembershipItemRenderer"]
        .iter()
        .find_map(|k| item.get(*k).map(|r| (*k, r)))?;
    let id = r["id"].as_str()?.to_string();
    let message = if r.get("message").is_some() { runs_text(&r["message"]) } else { runs_text(&r["headerSubtext"]) };
    let thumbs = r["authorPhoto"]["thumbnails"].as_array().cloned().unwrap_or_default();
    let image_url = thumbs.get(1).or(thumbs.last()).and_then(|t| t["url"].as_str()).unwrap_or("").to_string();
    let (mut is_owner, mut is_moderator) = (false, false);
    for b in r["authorBadges"].as_array().cloned().unwrap_or_default() {
        match b["liveChatAuthorBadgeRenderer"]["icon"]["iconType"].as_str().unwrap_or("") {
            "OWNER" => is_owner = true,
            "MODERATOR" => is_moderator = true,
            _ => {}
        }
    }
    Some(ChatItem { id, message, name: runs_text(&r["authorName"]), image_url, is_owner, is_moderator })
}

/// The JSON object that follows `marker` in a page (e.g. ytInitialData).
pub fn embedded_json(html: &str, marker: &str) -> Option<Value> {
    let at = html.find(marker)?;
    let start = at + html[at..].find('{')?;
    let mut de = serde_json::Deserializer::from_str(&html[start..]).into_iter::<Value>();
    de.next()?.ok()
}

/// First chat continuation token of a live_chat page.
pub fn initial_continuation(html: &str) -> Option<String> {
    if let Some(data) = embedded_json(html, "ytInitialData") {
        let c0 = &data["contents"]["liveChatRenderer"]["continuations"][0];
        for k in ["invalidationContinuationData", "timedContinuationData", "reloadContinuationData"] {
            if let Some(t) = c0[k]["continuation"].as_str() {
                return Some(t.to_string());
            }
        }
    }
    RE_CONT.captures(html).map(|c| c[1].to_string())
}

impl LiveChat {
    pub fn create(video_id: &str) -> Result<LiveChat, String> {
        let html = get_html_ua(&format!("https://www.youtube.com/live_chat?is_popout=1&v={video_id}"), CHAT_UA)?;
        let key = RE_KEY.captures(&html).map(|c| c[1].to_string()).unwrap_or_default();
        let version = RE_VER
            .captures(&html)
            .or_else(|| RE_VER2.captures(&html))
            .map(|c| c[1].to_string())
            .unwrap_or_else(|| "2.20240101.00.00".into());
        let cont = initial_continuation(&html);
        let alive = cont.is_some();
        Ok(LiveChat { video_id: video_id.into(), key, version, cont, next_poll: 0.0, alive })
    }

    pub fn is_alive(&self) -> bool {
        self.alive
    }

    pub fn terminate(&mut self) {
        self.alive = false;
    }

    /// Like pytchat's chat.get(): None when it isn't time to poll yet, else the new items.
    pub fn get(&mut self) -> Result<Option<Vec<ChatItem>>, String> {
        if !self.alive || now_f() < self.next_poll {
            return Ok(None);
        }
        let Some(cont) = self.cont.clone() else {
            self.alive = false;
            return Ok(None);
        };
        let mut url = "https://www.youtube.com/youtubei/v1/live_chat/get_live_chat?prettyPrint=false".to_string();
        if !self.key.is_empty() {
            url += &format!("&key={}", self.key);
        }
        let body = json!({"context": {"client": {"clientName": "WEB", "clientVersion": self.version, "hl": "en"}}, "continuation": cont});
        let resp = ureq::post(&url).set("User-Agent", CHAT_UA).timeout(Duration::from_secs(10)).send_json(body);
        let v: Value = match resp {
            Ok(r) => r.into_json().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(c, _)) => {
                self.next_poll = now_f() + 5.0;
                if c == 404 || c == 403 {
                    self.alive = false;
                }
                return Err(format!("http {c}"));
            }
            Err(e) => {
                self.next_poll = now_f() + 3.0;
                return Err(e.to_string());
            }
        };
        let lcc = &v["continuationContents"]["liveChatContinuation"];
        let c0 = &lcc["continuations"][0];
        let cd = ["invalidationContinuationData", "timedContinuationData", "reloadContinuationData"]
            .iter()
            .find_map(|k| c0.get(*k));
        match cd {
            Some(cd) => {
                self.cont = cd["continuation"].as_str().map(String::from);
                let ms = cd["timeoutMs"].as_f64().unwrap_or(5000.0).clamp(1000.0, 10000.0);
                self.next_poll = now_f() + ms / 1000.0;
            }
            None => {
                self.cont = None;
                self.alive = false;
            }
        }
        let items = lcc["actions"]
            .as_array()
            .map(|a| a.iter().filter_map(|act| parse_item(&act["addChatItemAction"]["item"])).collect())
            .unwrap_or_default();
        Ok(Some(items))
    }
}

enum Chat {
    Debug,
    Live(LiveChat),
}

static RE_CANON: Lazy<Regex> = Lazy::new(|| Regex::new(r#"rel="canonical" href="https://www.youtube.com/watch\?v=([^"]+)""#).unwrap());
static RE_VIDEOID: Lazy<Regex> = Lazy::new(|| Regex::new(r#""videoid":"([a-zA-Z0-9_-]{11})""#).unwrap());
static RE_WATCH: Lazy<Regex> = Lazy::new(|| Regex::new(r"watch\?v=([a-zA-Z0-9_-]{11})").unwrap());
static RE_SIZE: Lazy<Regex> = Lazy::new(|| Regex::new(r"=s\d+-").unwrap());

fn transient(err: &str) -> bool {
    let low = err.to_lowercase();
    [
        "timed out", "timeout", "readtimeout", "connecttimeout", "writetimeout", "read operation", "connection", "temporarily",
        "remotedisconnected", "remote_disconnected", "goaway", "reset by peer", "econnreset", "429", "500", "502", "503", "504",
        "handshake", "eof occurred",
    ]
    .iter()
    .any(|k| low.contains(k))
}

impl App {
    /// go_live: connect to the URL in the stream-URL box.
    pub fn go_live(&self) {
        let url = self.st.lock().url_entry.trim().to_string();
        plog("CHAT", format!("go live pressed: url={url:?}"));
        if !url.is_empty() {
            {
                let mut st = self.st.lock();
                if st.active_url != url {
                    st.yt_bot_chat_id = None;
                }
                st.active_url = url.clone();
                st.force_connect = true;
            }
            self.cfg.write().set("youtube_url", url);
            self.save_settings();
        }
    }

    pub fn resolve_live_video_id(&self, url: &str) -> String {
        if let Some(v) = self.st.lock().resolved_id_cache.get(url) {
            return v.clone();
        }
        let remember = |vid: String| {
            self.st.lock().resolved_id_cache.insert(url.to_string(), vid.clone());
            vid
        };
        if let Some((_, rest)) = url.split_once("v=") {
            return remember(rest.split('&').next().unwrap_or("").to_string());
        }
        if let Some((_, rest)) = url.split_once("youtu.be/") {
            return remember(rest.split('?').next().unwrap_or("").to_string());
        }
        if url.contains('@') || url.contains("channel/") || url.contains("c/") {
            let mut check = url.to_string();
            if !check.starts_with("http") {
                check = format!("https://www.youtube.com/{}", check.trim_start_matches('/'));
            }
            let host = check.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
            let host = host.rsplit('@').next().unwrap_or(&host).split(':').next().unwrap_or("").to_string();
            if !(host.ends_with("youtube.com") || host.ends_with("youtu.be")) {
                return url.to_string();
            }
            if !check.ends_with("live") {
                check = format!("{}/live", check.trim_end_matches('/'));
            }
            match get_html(&check) {
                Ok(html) => {
                    let html = html.to_lowercase();
                    if html.contains("consent.youtube.com") || html.contains("captcha") {
                        return url.to_string();
                    }
                    let m = RE_CANON.captures(&html).or_else(|| RE_VIDEOID.captures(&html)).or_else(|| RE_WATCH.captures(&html));
                    if let Some(c) = m {
                        let vid = c[1].to_string();
                        if vid.chars().count() == 11 {
                            return remember(vid);
                        }
                    }
                }
                Err(e) => self.log("[system]", &format!("[error] resolve live video error: {e}"), "err"),
            }
        }
        url.to_string()
    }

    pub fn is_video_currently_live(&self, vid: &str) -> bool {
        match get_html(&format!("https://www.youtube.com/watch?v={vid}")) {
            Ok(html) => !html.to_lowercase().contains("live_stream_offline"),
            Err(_) => true,
        }
    }

    pub fn start_stats_thread(self: &Arc<Self>) {
        {
            let mut st = self.st.lock();
            if st.stats_thread_started {
                return;
            }
            st.stats_thread_started = true;
        }
        let me = self.clone();
        std::thread::spawn(move || me.stats_loop());
    }

    pub fn stats_loop(&self) {
        static VIEWS: Lazy<[Regex; 3]> = Lazy::new(|| {
            [
                Regex::new(r#""originalViewCount":"(\d+)""#).unwrap(),
                Regex::new(r#"\{"viewCount":\{"runs":\[\{"text":"([\d,\.]+)""#).unwrap(),
                Regex::new(r#""viewCount":"(\d+)""#).unwrap(),
            ]
        });
        static LIKES: Lazy<[Regex; 2]> = Lazy::new(|| {
            [
                Regex::new(r#""likeCount":"(\d+)""#).unwrap(),
                Regex::new(r#""defaultText":\{"accessibility":\{"accessibilityData":\{"label":"([\d,\.]+) likes"#).unwrap(),
            ]
        });
        while self.running() {
            let interval = self.cfg.read().f64("stats_interval", 15.0);
            let url = self.st.lock().active_url.clone();
            if !url.is_empty() && url != "[DEBUG_MODE]" {
                let vid = self.resolve_live_video_id(&url);
                if vid.chars().count() == 11 {
                    if let Ok(html) = get_html(&format!("https://www.youtube.com/watch?v={vid}")) {
                        if let Some(c) = VIEWS.iter().find_map(|r| r.captures(&html)) {
                            LIVE.lock().viewers = c[1].replace(',', "");
                        }
                        if let Some(c) = LIKES.iter().find_map(|r| r.captures(&html)) {
                            LIVE.lock().likes = c[1].replace(',', "");
                        }
                    }
                }
            }
            sleep(interval.max(5.0));
        }
    }

    fn listener_live(&self, thread_id: u64) -> bool {
        self.running() && self.st.lock().listener_id == thread_id
    }

    pub fn chat_listener_loop(self: &Arc<Self>, thread_id: u64) {
        let mut chat: Option<Chat> = None;
        let mut connected_url: Option<String> = None;
        let mut retry_delay = 2.0f64;
        let mut error_count = 0;
        let mut chat_start_time = now_f();
        self.st.lock().last_msg_time = now_f();
        let mut is_first_fetch = true;
        let mut is_connected = false;
        let mut first_connect = true;
        while self.listener_live(thread_id) {
            self.st.lock().listener_tick = now_f();
            let (target_url, force) = {
                let st = self.st.lock();
                (st.active_url.clone(), st.force_connect)
            };
            if !target_url.is_empty() && (Some(&target_url) != connected_url.as_ref() || force) {
                self.st.lock().force_connect = false;
                if target_url == "[DEBUG_MODE]" {
                    chat = Some(Chat::Debug);
                    connected_url = Some(target_url.clone());
                    retry_delay = 2.0;
                } else {
                    dbg("chat", &format!("resolving {target_url:?}"));
                    let vid = self.resolve_live_video_id(&target_url);
                    if vid.chars().count() == 11 {
                        if self.cfg.read().bool("strict_live_check", true) && !self.is_video_currently_live(&vid) {
                            let warn = {
                                let mut st = self.st.lock();
                                let w = st.notlive_vid != vid || now_f() - st.notlive_t > 120.0;
                                if w {
                                    st.notlive_vid = vid.clone();
                                    st.notlive_t = now_f();
                                }
                                w
                            };
                            if warn {
                                self.log("[system]", &format!("[warn] video {vid} isn't live yet - retrying every 15s until it is."), "err");
                            }
                            for _ in 0..15 {
                                if !self.running() || self.st.lock().active_url != target_url {
                                    break;
                                }
                                sleep(1.0);
                            }
                            continue;
                        }
                        if let Some(Chat::Live(c)) = chat.as_mut() {
                            c.terminate();
                        }
                        plog("CHAT", format!("connecting live chat to video {vid}"));
                        match LiveChat::create(&vid) {
                            Ok(c) => {
                                plog("CHAT", format!("live chat alive={} for {vid}", c.is_alive()));
                                let alive = c.is_alive();
                                chat = Some(Chat::Live(c));
                                if alive {
                                    connected_url = Some(target_url.clone());
                                    retry_delay = 2.0;
                                    chat_start_time = now_f();
                                    self.st.lock().last_msg_time = now_f();
                                    is_first_fetch = true;
                                    self.start_stats_thread();
                                    if !is_connected {
                                        is_connected = true;
                                        if first_connect {
                                            self.log("[system]", "connected to yt chat", "sysmsg");
                                            first_connect = false;
                                        } else {
                                            self.log("[system]", "successfully connected to yt chat", "sysmsg");
                                        }
                                    }
                                } else {
                                    sleep(retry_delay);
                                    retry_delay = f64::min(retry_delay * 2.0, 60.0);
                                    if is_connected {
                                        self.log("[system]", "disconnected from yt connecting to stream", "sysmsg");
                                        is_connected = false;
                                    }
                                }
                            }
                            Err(err) => {
                                if transient(&err) {
                                    let warn = {
                                        let mut st = self.st.lock();
                                        let w = st.last_chat_warn != retry_delay as i64 || now_f() - st.last_chat_warn_t > 15.0;
                                        if w {
                                            st.last_chat_warn = retry_delay as i64;
                                            st.last_chat_warn_t = now_f();
                                        }
                                        w
                                    };
                                    if warn {
                                        self.log("[system]", &format!("[warn] youtube chat unreachable (timeout). retrying in {}s...", retry_delay as i64), "sysmsg");
                                    }
                                } else {
                                    console_log("ERROR", &format!("chat init error: {err}"));
                                    self.log("[system]", &format!("[error] chat init error: {err}"), "err");
                                }
                                chat = None;
                                sleep(retry_delay);
                                retry_delay = f64::min(retry_delay * 2.0, 60.0);
                                if is_connected {
                                    self.log("[system]", "disconnected from yt connecting to stream", "sysmsg");
                                    is_connected = false;
                                }
                            }
                        }
                    }
                }
            }
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> bool {
                match chat.as_mut() {
                    Some(Chat::Debug) | None => {}
                    Some(Chat::Live(c)) if c.is_alive() => {
                        if retry_delay > 2.0 {
                            retry_delay = 2.0;
                        }
                        if now_f() - chat_start_time > 21600.0 {
                            self.st.lock().resolved_id_cache.clear();
                            c.terminate();
                            chat = None;
                            connected_url = None;
                            chat_start_time = now_f();
                            self.st.lock().last_msg_time = now_f();
                            return true;
                        }
                        let data = match c.get() {
                            Ok(d) => d,
                            Err(e) => {
                                trace("chat get", &e);
                                sleep(1.0);
                                None
                            }
                        };
                        if let Some(items) = data {
                            error_count = 0;
                            plog_verbose("CHAT", format!("fetched {} item(s)", items.len()));
                            if is_first_fetch {
                                plog("CHAT", format!("first fetch: skipping {} backlog message(s)", items.len()));
                                is_first_fetch = false;
                                let mut ids = self.processed_msg_ids.lock();
                                for it in &items {
                                    ids.add(&it.id);
                                }
                                return true;
                            }
                            let new_items: Vec<ChatItem> = {
                                let ids = self.processed_msg_ids.lock();
                                items.into_iter().filter(|c| !ids.contains(&c.id)).collect()
                            };
                            for it in new_items {
                                self.yt_item(it);
                            }
                        }
                    }
                    Some(Chat::Live(c)) => {
                        if is_connected {
                            self.log("[system]", "disconnected from yt connecting to stream", "sysmsg");
                            is_connected = false;
                        }
                        c.terminate();
                        chat = None;
                        connected_url = None;
                        sleep(retry_delay);
                        retry_delay = f64::min(retry_delay * 2.0, 60.0);
                    }
                }
                false
            }));
            match r {
                Ok(true) => continue,
                Ok(false) => {}
                Err(e) => {
                    error_count += 1;
                    let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                    console_log("ERROR", &format!("chat loop error #{error_count}: {m}"));
                    if error_count > 10 {
                        chat = None;
                        connected_url = None;
                        error_count = 0;
                    }
                    sleep(1.0);
                }
            }
            sleep(0.5);
        }
    }

    /// One new YouTube chat message (the body of the for-loop in chat_listener_loop).
    fn yt_item(&self, mut c: ChatItem) {
        self.st.lock().last_msg_time = now_f();
        self.processed_msg_ids.lock().add(&c.id);
        if !self.st.lock().listening_to_chat {
            return;
        }
        let msg_lower = c.message.to_lowercase().trim().to_string();
        let mut clean_name = c.name.replace('@', "").to_lowercase().trim().to_string();
        if clean_name == "nightbot" {
            return;
        }
        let yt_staff = c.is_owner || c.is_moderator;
        let (is_owner, is_mod);
        if (clean_name == "reallybotyt" || clean_name == "system") && yt_staff {
            c.name = "[system]".into();
            is_owner = true;
            is_mod = true;
        } else {
            let bare = c.name.trim_start_matches('@');
            if bare.starts_with('[') {
                c.name = format!("_{}", bare.trim_matches(|ch| ch == '[' || ch == ']'));
                clean_name = c.name.to_lowercase().trim().to_string();
            }
            let (owners_has, admins_has) = {
                let st = self.st.lock();
                (st.owners.contains(&clean_name), st.admins.contains(&clean_name))
            };
            is_owner = c.is_owner || owners_has;
            is_mod = is_owner || c.is_moderator || admins_has;
        }
        let yt_cmds_off = self.discord_exclusive();
        let hidden = self.display_text(&c.message, self.enc_trusted(&clean_name, is_mod, is_owner));
        let hid = hidden.is_some();
        let shown = hidden.unwrap_or_else(|| c.message.clone());
        let yt_src = if c.name.starts_with('[') { "" } else { "youtube" };
        let av = if yt_src.is_empty() { String::new() } else { RE_SIZE.replace_all(&c.image_url, "=s128-").into_owned() };
        add_to_history(&c.name, &shown, "user", is_mod, is_owner, yt_src, &av);
        if !yt_src.is_empty() {
            self.chat_pane_msg(&c.name, &shown, is_mod, is_owner, yt_src);
        }
        {
            let mut st = self.st.lock();
            let src = if yt_src.is_empty() { Value::Null } else { json!(yt_src) };
            st.replay_buffer.push_back(json!({"t": now_f(), "u": c.name, "src": src, "m": shown, "mod": is_mod, "owner": is_owner}));
            if st.replay_buffer.len() > 4000 {
                st.replay_buffer.pop_front();
            }
        }
        let role = if is_owner { " (owner)" } else if is_mod { " (mod)" } else { "" };
        console_log("CHAT", &format!("[youtube] [{}]{role}: {shown}", c.name));
        append_to_all_msgs_log(&c.name, &shown);
        let p = self.prefix();
        if msg_lower.starts_with(&format!("{p}forcefixvm")) && !yt_cmds_off {
            let fcn = c.name.replace('@', "").to_lowercase().trim().to_string();
            if is_mod || is_owner || self.st.lock().admins.contains(&fcn) || self.is_owner_name(&fcn, false) {
                if cfg!(windows) {
                    let vm = crate::vbox::vm_name();
                    let args: Vec<String> = ["taskkill", "/F", "/FI", &format!("WINDOWTITLE eq *{vm}*"), "/IM", "VirtualBoxVM.exe", "/T"]
                        .iter()
                        .map(|s| s.to_string())
                        .collect();
                    let _ = crate::logging::run_capture(&args, Duration::from_secs(30));
                }
                self.clear_commands();
                self.trigger_command(Action::new("!startvm", "", &c.name));
            } else {
                self.process_vote(&c.name, &format!("{p}forcefixvm"), self.vote_need("restart"), false);
            }
            return;
        }
        let src = Source { kind: "youtube".into(), reference: None };
        if hid && !c.message.starts_with(&p) {
            self.hide_payload(&clean_name, &c.message, &src);
            return;
        }
        if !hid {
            self.ai_chat_feed(&c.name, &shown, "youtube");
        }
        if self.st.lock().listening_to_chat && !yt_cmds_off {
            self.parse_command(&c.message, &c.name, is_mod, is_owner, &src);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items() {
        let v = json!({"liveChatTextMessageRenderer": {"id": "X1", "message": {"runs": [{"text": "!type hi "}, {"emoji": {"shortcuts": [":wave:"]}}]},
            "authorName": {"simpleText": "@Bob"}, "authorPhoto": {"thumbnails": [{"url": "a=s32-c"}, {"url": "b=s64-c"}]},
            "authorBadges": [{"liveChatAuthorBadgeRenderer": {"icon": {"iconType": "MODERATOR"}}}]}});
        let it = parse_item(&v).unwrap();
        assert_eq!((it.id.as_str(), it.message.as_str(), it.name.as_str(), it.image_url.as_str()), ("X1", "!type hi :wave:", "@Bob", "b=s64-c"));
        assert!(it.is_moderator && !it.is_owner);
        assert!(parse_item(&json!({"liveChatViewerEngagementMessageRenderer": {}})).is_none());
        let page = r#"x "INNERTUBE_API_KEY":"K1" "INNERTUBE_CLIENT_VERSION":"2.1" window["ytInitialData"] = {"contents":{"liveChatRenderer":{"continuations":[{"invalidationContinuationData":{"invalidationId":{"a":1},"timeoutMs":10000,"continuation":"C0"}}]}}};</script>"#;
        assert_eq!(initial_continuation(page).as_deref(), Some("C0"));
        assert_eq!(&RE_KEY.captures(page).unwrap()[1], "K1");
        assert_eq!(&RE_VER.captures(page).unwrap()[1], "2.1");
        assert_eq!(&RE_CONT.captures(r#""timedContinuationData":{"timeoutMs":5,"continuation":"C9"}"#).unwrap()[1], "C9");
    }

    #[test]
    fn resolve_ids() {
        let a = App::new(crate::config::Config(crate::config::default_config("T", "")));
        assert_eq!(a.resolve_live_video_id("https://www.youtube.com/watch?v=abcdefghijk&t=1"), "abcdefghijk");
        assert_eq!(a.resolve_live_video_id("https://youtu.be/abcdefghijk?si=x"), "abcdefghijk");
        assert_eq!(a.resolve_live_video_id("https://evil.example/@x"), "https://evil.example/@x");
        assert!(transient("Connection reset") && !transient("bad thing"));
    }
}

#[cfg(test)]
mod net_tests {
    use super::*;

    /// Talks to YouTube; run with `cargo test live_chat_online -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_chat_online() {
        let mut c = LiveChat::create(&std::env::var("YT_TEST_VID").unwrap_or_else(|_| "4t4AQ15yj1M".into())).expect("page");
        println!("alive={} key={} ver={}", c.is_alive(), !c.key.is_empty(), c.version);
        assert!(c.is_alive());
        let mut total = 0;
        for _ in 0..3 {
            if let Some(items) = c.get().expect("poll") {
                total += items.len();
                for it in items.iter().take(3) {
                    println!("{:?}", it);
                }
            }
            std::thread::sleep(Duration::from_secs(6));
        }
        println!("items: {total}");
        assert!(c.is_alive());
    }
}
