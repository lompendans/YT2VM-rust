//! Chat -> commands. Port of ChatPlaysApp._split_chain, parse_command, _ingest_chat,
//! _display_text, _enc_trusted, _is_owner_name, _enc_is_blocked, _enc_policy,
//! _guard_payload, _hide_payload, _offenders_file, _load_offenders, _save_offenders,
//! _security_gate and _command_power_ok.

use crate::app::{fmt_g, Action, App, UiEvent, AI_USER};
use crate::encfilter::{enc_scan, Offense, OffenderList, KNOWN_CMDS, TEXT_CMDS};
use crate::keyboard::{payload_is_dangerous, wait_seconds};
use crate::logging::{append_to_all_msgs_log, append_to_json_log, console_log, dbg, plog, trace};
use crate::paths;
use crate::state::{add_to_history, now_f, HISTORY, STATS};
use crate::vbox;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::Ordering;

/// Where a message came from: ("youtube" | "discord" | ..., message reference for Discord).
#[derive(Clone, Debug)]
pub struct Source {
    pub kind: String,
    pub reference: Option<String>,
}

impl Default for Source {
    fn default() -> Self {
        Self { kind: "youtube".into(), reference: None }
    }
}

const ALIASES: &[(&str, &str)] = &[
    ("!c", "!combo"), ("!k", "!key"), ("!t", "!type"), ("!m", "!move"), ("!d", "!drag"), ("!w", "!wait"),
    ("!kd", "!keydown"), ("!ku", "!keyup"), ("!lc", "!click"), ("!rc", "!rclick"), ("!s", "!screenshot"),
    ("!screen", "!screenshot"),
];
const POWER_CMDS: &[&str] = &[
    "!revert", "!startvm", "!shutdown", "!restartvm", "!switchsnapshot", "!swichsnapshot", "!makesnapshot",
    "!changevm", "!remake2", "!fixvm", "!forcefixvm", "!snapshotnow", "!revertnow", "!restartnow",
];
const MUSIC_VOTES: &[(&str, i64)] = &[
    ("!skipsong", 4), ("!pausesong", 3), ("!stopsong", 2), ("!resumesong", 3), ("!voteshuffle", 4),
    ("!votereplay", 3), ("!votedrop", 4), ("!voterandom", 3),
];
const VIEWER_CMDS: &[&str] = &[
    "!run", "!startvm", "!type", "!send", "!key", "!combo", "!keydown", "!keyup", "!move", "!abs", "!click", "!rclick",
    "!mclick", "!scroll", "!drag", "!wait", "!cmd", "!roll", "!coinflip",
];

fn split_first(s: &str) -> (String, String) {
    let t = s.trim();
    match t.find(char::is_whitespace) {
        Some(i) => (t[..i].to_string(), t[i..].trim().to_string()),
        None => (t.to_string(), String::new()),
    }
}

impl App {
    pub fn is_owner_name(&self, clean_user: &str, is_owner: bool) -> bool {
        is_owner
            || self.st.lock().owners.contains(clean_user)
            || clean_user == "reallyiron"
            || clean_user == "[console]"
            || clean_user == "[system]"
    }

    pub fn enc_trusted(&self, clean_user: &str, is_mod: bool, is_owner: bool) -> bool {
        is_mod || self.is_owner_name(clean_user, is_owner) || self.st.lock().admins.contains(clean_user)
    }

    pub fn display_text(&self, message: &str, trusted: bool) -> Option<String> {
        if trusted || !self.b64_filter_on() {
            return None;
        }
        let p = self.prefix();
        enc_scan(message, !message.starts_with(&p)).map(|_| "[blocked by the encoding filter]".to_string())
    }

    // ------------------------------------------------------------------ offenders
    pub fn offenders_file() -> String {
        let sf = paths::settings_file();
        let stem = sf.strip_suffix(".json").unwrap_or(&sf);
        format!("{stem}_blocked.json")
    }

    pub fn load_offenders(&self) -> OffenderList {
        let mut out = OffenderList::default();
        let Some(data) = std::fs::read_to_string(Self::offenders_file()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
            return out;
        };
        let now = now_f();
        let mins = self.cfg.read().i64("enc_ban_minutes", 60).max(0);
        match data {
            Value::Array(list) => {
                let m = if mins == 0 { 60 } else { mins };
                for u in &list {
                    let name = match u { Value::String(s) => s.to_lowercase(), o => o.to_string().to_lowercase() };
                    out.0.insert(name, Offense { t: now, until: now + (m * 60) as f64, why: "blocked by an older YT2VM version (no reason saved)".into(), msg: String::new() });
                }
                if !list.is_empty() {
                    plog("SECURITY", format!("{} sender(s) from the old permanent block list now run out in {m} min", list.len()));
                }
            }
            Value::Object(map) => {
                for (u, e) in map {
                    if let Value::Object(e) = e {
                        let f = |k: &str| e.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let t = if f("t") != 0.0 { f("t") } else { now };
                        let s = |k: &str| e.get(k).map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).unwrap_or_default();
                        out.0.insert(u.to_lowercase(), Offense { t, until: f("until"), why: s("why"), msg: s("msg") });
                    }
                }
            }
            _ => {}
        }
        out.expire();
        out
    }

    pub fn save_offenders(&self) {
        let data = serde_json::to_string_pretty(&*self.offenders.lock()).unwrap_or_else(|_| "{}".into());
        let f = Self::offenders_file();
        let tmp = format!("{f}.tmp");
        if let Err(e) = std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, &f)) {
            trace("save_offenders", &e);
        }
    }

    pub fn enc_is_blocked(&self, clean_user: &str) -> bool {
        let (was, on) = {
            let mut lst = self.offenders.lock();
            if lst.0.is_empty() {
                return false;
            }
            let was = lst.0.contains_key(clean_user);
            (was, lst.blocked(clean_user))
        };
        if was && !on {
            self.save_offenders();
            plog("SECURITY", format!("encoding filter block for {clean_user} ran out"));
            self.ui(UiEvent::SyncSecurityMarks);
        }
        on
    }

    /// (strikes before a block, block minutes; 0 = until a mod unblocks)
    pub fn enc_policy(&self) -> (usize, i64) {
        let c = self.cfg.read();
        let s = c.i64("enc_strikes", 3);
        let strikes = (if s == 0 { 3 } else { s.clamp(1, 20) }) as usize;
        (strikes, c.i64("enc_ban_minutes", 60).clamp(0, 10080))
    }

    /// True when the encoding filter stopped this command.
    pub fn guard_payload(&self, clean_user: &str, message: &str, is_owner: bool, src: &Source, is_mod: bool) -> bool {
        if !self.b64_filter_on() {
            return false;
        }
        let Some(why) = enc_scan(message, false) else { return false };
        let source = &src.kind;
        if self.enc_trusted(clean_user, is_mod, is_owner) {
            plog("SECURITY", format!("encoding filter: {source}:{clean_user} is console/owner/admin/mod - allowed ({why})"));
            return false;
        }
        let now = now_f();
        let (strikes, mins) = self.enc_policy();
        let short: String = message.chars().take(300).collect();
        let (n, banned) = {
            let mut st = self.st.lock();
            let mut hist: Vec<f64> = st.enc_strikes.get(clean_user).cloned().unwrap_or_default().into_iter().filter(|t| now - t < 600.0).collect();
            hist.push(now);
            let n = hist.len();
            let banned = n >= strikes;
            st.enc_strikes.insert(clean_user.to_string(), hist);
            st.enc_hits.push_back(json!({"t": now, "user": clean_user, "src": source, "why": why, "msg": short, "banned": banned}));
            if st.enc_hits.len() > 60 {
                st.enc_hits.pop_front();
            }
            if banned {
                st.enc_strikes.remove(clean_user);
            }
            (n, banned)
        };
        plog("SECURITY", format!("encoding filter blocked {source}:{clean_user} ({n}/{strikes}) - {why} | {:?}", message.chars().take(200).collect::<String>()));
        let note;
        if banned {
            self.offenders.lock().add(clean_user, &why, message, mins as f64);
            self.save_offenders();
            let span = if mins != 0 { format!("for {mins} min") } else { "until a mod unblocks them".into() };
            note = format!("Blocked from commands {span} after {n} encoded commands. A mod can !unblock {clean_user}.");
            self.log("[system]", &format!("[error] encoding filter: {clean_user} sent {n} encoded commands and is blocked from commands {span} ({why}). a mod can !unblock {clean_user}."), "err");
        } else {
            let left = strikes - n;
            note = format!(
                "that command looked like encoded text ({why}) so it was not run. Encoded commands aren't allowed here{}",
                if left > 0 { format!(" - {left} more and you're blocked from commands for a while.") } else { ".".into() }
            );
            self.log("[system]", &format!("[warn] blocked a command from {clean_user}: {note}"), "sysmsg");
        }
        if source == "discord" {
            self.discord_on_blocked(clean_user, &why, src.reference.as_deref(), banned, &note);
        }
        self.ui(UiEvent::SyncSecurityMarks);
        true
    }

    pub fn hide_payload(&self, clean_user: &str, message: &str, src: &Source) {
        let why = enc_scan(message, true).unwrap_or_else(|| "encoded text".into());
        plog("SECURITY", format!("encoding filter hid a chat message from {}:{clean_user} - {why}", src.kind));
        self.log("[system]", &format!("[warn] blocked (hidden) a chat message from {clean_user} - encoding filter ({why})."), "sysmsg");
        if src.kind == "discord" {
            self.discord_on_blocked(clean_user, &why, src.reference.as_deref(), false, "");
        }
    }

    // ------------------------------------------------------------------ chat in
    /// Returns None (chat off), "blocked", "cmd" or "msg".
    pub fn ingest_chat(&self, user: &str, message: &str, is_mod: bool, is_owner: bool, src: Source, display: Option<&str>, avatar: &str) -> Option<&'static str> {
        if !self.st.lock().listening_to_chat {
            return None;
        }
        let shown = display.unwrap_or(user).to_string();
        let clean_user = user.replace('@', "").to_lowercase().trim().to_string();
        let trusted = self.enc_trusted(&clean_user, is_mod, is_owner);
        let hidden_text = self.display_text(message, trusted);
        let text = hidden_text.clone().unwrap_or_else(|| message.to_string());
        add_to_history(&shown, &text, "user", is_mod, is_owner, &src.kind, avatar);
        if !shown.starts_with('[') {
            self.chat_pane_msg(&shown, &text, is_mod, is_owner, &src.kind);
        }
        {
            let mut st = self.st.lock();
            st.replay_buffer.push_back(json!({"t": now_f(), "u": shown, "src": src.kind, "m": text, "mod": is_mod, "owner": is_owner}));
            if st.replay_buffer.len() > 4000 {
                st.replay_buffer.pop_front();
            }
        }
        let role = if is_owner { " (owner)" } else if is_mod { " (mod)" } else { "" };
        console_log("CHAT", &format!("[{}] [{shown}]{role}: {text}", src.kind));
        append_to_all_msgs_log(&format!("[{}] {shown}", src.kind), &text);
        let p = self.prefix();
        if message.starts_with(&p) {
            if self.guard_payload(&clean_user, message, is_owner, &src, is_mod) {
                return Some("blocked");
            }
        } else if hidden_text.is_some() {
            self.hide_payload(&clean_user, message, &src);
            return Some("blocked");
        }
        self.ai_chat_feed(&shown, &text, &src.kind);
        if message.starts_with(&p) {
            self.parse_command(message, user, is_mod, is_owner, &src);
            return Some("cmd");
        }
        Some("msg")
    }

    // ------------------------------------------------------------------ chains
    /// Split one chat message into command segments: `!a x | !b y` or `!a x !b y`.
    /// Text commands (`!say` ...) swallow following commands unless a `|` separates them.
    /// Macros (custom commands) expand up to 4 levels deep. Returns (segment, trusted).
    pub fn split_chain(&self, msg: &str, depth: usize, trusted: bool) -> Vec<(String, bool)> {
        let p = self.prefix();
        let mut known: HashSet<String> = KNOWN_CMDS.iter().map(|s| s.to_string()).collect();
        let style = self.osvote_style();
        if style != "direct" {
            known.insert(self.osvote_cmd_name());
        }
        if style != "cmd" {
            known.extend(self.osvote_direct_aliases().into_keys());
        }
        let macros = self.st.lock().custom_commands.clone();
        for k in macros.keys() {
            if let Some(rest) = k.strip_prefix(&p) {
                known.insert(rest.to_lowercase());
            }
        }
        let pat = fancy_regex::Regex::new(&format!(r"(?:^|(?<=[\s|])){}([A-Za-z][A-Za-z0-9_]*)(?=\s|\||$)", fancy_regex::escape(&p))).unwrap();
        let mut msg = msg.to_string();
        if trusted && !msg.trim_start().starts_with(&p) {
            let fixed: Vec<String> = msg
                .split('|')
                .map(|piece| {
                    let w = piece.split_whitespace().next().unwrap_or("");
                    if !w.is_empty() && !w.starts_with(&p) && known.contains(&w.to_lowercase()) {
                        let body = piece.trim_start();
                        let lead = &piece[..piece.len() - body.len()];
                        format!("{lead}{p}{body}")
                    } else {
                        piece.to_string()
                    }
                })
                .collect();
            msg = fixed.join("|");
        }
        let mut starts: Vec<usize> = Vec::new();
        let mut text_open = false;
        for cap in pat.captures_iter(&msg).flatten() {
            let m0 = cap.get(0).unwrap();
            let name = cap.get(1).unwrap().as_str().to_lowercase();
            if !known.contains(&name) {
                continue;
            }
            if let Some(&last) = starts.last() {
                if text_open && !msg[last..m0.start()].contains('|') {
                    continue;
                }
            }
            starts.push(m0.start());
            text_open = TEXT_CMDS.contains(name.as_str());
        }
        let mut segs = Vec::new();
        for (i, &st) in starts.iter().enumerate() {
            let en = starts.get(i + 1).copied().unwrap_or(msg.len());
            let mut seg = msg[st..en].to_string();
            if i + 1 < starts.len() {
                seg = seg.trim_end().to_string();
                if let Some(s) = seg.strip_suffix('|') {
                    seg = s.trim_end().to_string();
                }
            }
            segs.push(seg);
        }
        let mut out = Vec::new();
        for seg in segs {
            let first = seg.split_whitespace().next().unwrap_or("").to_lowercase();
            match macros.get(&first) {
                Some(mc) if depth < 4 => {
                    let body = match mc {
                        Value::Object(o) => o.get("value").cloned().unwrap_or(json!("")),
                        v => v.clone(),
                    };
                    let body = match body {
                        Value::Array(a) => a.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join(" | "),
                        Value::String(s) => s,
                        o => o.to_string(),
                    };
                    let inner = self.split_chain(&body, depth + 1, true);
                    plog("CHAIN", format!("macro {first} expanded to {} step(s)", inner.len()));
                    out.extend(inner.into_iter().map(|(s, _)| (s, true)));
                }
                Some(_) => plog("CHAIN", format!("macro {first} nested too deep - skipped")),
                None => out.push((seg, trusted)),
            }
        }
        out
    }

    /// Commands Power tab: (ok, reason). level everyone / admins / disabled, optional per-user countdown.
    pub fn command_power_ok(&self, cmd: &str, user: &str, is_admin: bool) -> (bool, String) {
        let cp = self.st.lock().command_power.get(&cmd.to_lowercase()).cloned();
        let Some(cp) = cp.filter(|v| v.as_object().map(|o| !o.is_empty()).unwrap_or(false)) else { return (true, String::new()) };
        let level = cp.get("level").and_then(|v| v.as_str()).unwrap_or("everyone").to_lowercase();
        let clean = user.replace('@', "").to_lowercase().trim().to_string();
        if level == "disabled" {
            if self.is_owner_name(&clean, false) {
                return (true, String::new());
            }
            return (false, "command is disabled".into());
        }
        if level.starts_with("admin") && !is_admin {
            return (false, "admins only".into());
        }
        let cd = cp.get("countdown").and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0.0);
        if cd > 0.0 {
            let key = (cmd.to_lowercase(), clean);
            let now = now_f();
            let mut st = self.st.lock();
            let last = st.cmd_power_last_use.get(&key).copied().unwrap_or(0.0);
            if now - last < cd {
                return (false, format!("countdown {}s remaining", (cd - (now - last)) as i64));
            }
            st.cmd_power_last_use.insert(key, now);
        }
        (true, String::new())
    }

    /// Viewer checks: cooldown, rate limit, Protect VM terms, length. (allowed, reason)
    pub fn security_gate(&self, clean_user: &str, cmd: &str, arg: &str, chain_step: bool, trusted: bool) -> (bool, String) {
        let now = now_f();
        let ok = (true, String::new());
        if trusted && chain_step {
            return ok;
        }
        let (protect, max_len, allow_shell, cd, rate_on, lim) = {
            let c = self.cfg.read();
            (
                c.bool("protect_vm", false),
                c.i64("max_type_len", 200) as usize,
                c.bool("allow_viewer_shell", false),
                c.f64("viewer_cooldown", 1.5),
                c.bool("rate_limit_enabled", true),
                { let l = c.i64("viewer_rate_limit", 7); (if l == 0 { 7 } else { l }) as usize },
            )
        };
        let alen = arg.chars().count();
        let typing = matches!(cmd, "!type" | "!send" | "!cmd" | "!run" | "!key");
        if chain_step {
            if protect && typing {
                if let Some(hit) = payload_is_dangerous(&format!("{cmd} {arg}")) {
                    return (false, format!("blocked term '{hit}'"));
                }
                if alen > max_len {
                    return (false, "message too long".into());
                }
            }
            if alen > 4000 {
                return (false, "command too long (max 4000 chars)".into());
            }
            return ok;
        }
        let unlocked = !protect;
        if matches!(cmd, "!cmd" | "!run") && !unlocked && !trusted && !allow_shell {
            return (false, "shell commands are mod-only".into());
        }
        let is_ai = clean_user == AI_USER;
        let mut st = self.st.lock();
        if cd > 0.0 && !is_ai && now - st.user_last_cmd.get(clean_user).copied().unwrap_or(0.0) < cd {
            return (false, "cooldown".into());
        }
        st.user_last_cmd.insert(clean_user.into(), now);
        if rate_on && !is_ai {
            let mut hits: Vec<f64> = st.user_cmd_hits.get(clean_user).cloned().unwrap_or_default().into_iter().filter(|t| now - t < 10.0).collect();
            hits.push(now);
            let over = hits.len() > lim;
            st.user_cmd_hits.insert(clean_user.into(), hits);
            if over {
                let n = st.user_strikes.get(clean_user).copied().unwrap_or(0) + 1;
                st.user_strikes.insert(clean_user.into(), n);
                if n >= 3 {
                    st.user_strikes.insert(clean_user.into(), 0);
                    st.timed_bans.insert(clean_user.into(), now + 300.0);
                    drop(st);
                    self.log("[system]", &format!("[ban] {clean_user} auto timed out 5m (spam)"), "sysmsg");
                    return (false, "spam - auto timeout".into());
                }
                return (false, "spam".into());
            }
        }
        if !unlocked && !trusted && typing {
            if let Some(hit) = payload_is_dangerous(&format!("{cmd} {arg}")) {
                *st.user_strikes.entry(clean_user.into()).or_insert(0) += 1;
                return (false, format!("blocked term '{hit}'"));
            }
            if cmd == "!key" && arg.trim().chars().count() == 1 {
                let (mut buf, bts) = st.typed_buf.get(clean_user).cloned().unwrap_or((String::new(), 0.0));
                if now - bts > 8.0 {
                    buf.clear();
                }
                buf.push_str(arg.trim());
                let keep: String = buf.chars().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect();
                if let Some(hit) = payload_is_dangerous(&keep) {
                    st.typed_buf.insert(clean_user.into(), (String::new(), now));
                    return (false, format!("blocked spelled term '{hit}'"));
                }
                st.typed_buf.insert(clean_user.into(), (keep, now));
            }
        }
        if !unlocked && !trusted && alen > max_len {
            return (false, "message too long".into());
        }
        if alen > 4000 {
            return (false, "command too long (max 4000 chars)".into());
        }
        ok
    }

    // ------------------------------------------------------------------ parse_command
    pub fn parse_command(&self, msg: &str, user: &str, is_mod: bool, mut is_owner: bool, src: &Source) {
        let p = self.prefix();
        self.st.lock().last_command_time = now_f();
        if !msg.starts_with(&p) {
            return;
        }
        let clean_user = user.replace('@', "").to_lowercase().trim().to_string();
        if self.st.lock().blacklisted_users.contains(&clean_user) {
            return;
        }
        if self.enc_is_blocked(&clean_user) && !self.enc_trusted(&clean_user, is_mod, is_owner) {
            plog("SECURITY", format!("ignored command from encoding-filter-blocked user {clean_user}"));
            return;
        }
        {
            let mut st = self.st.lock();
            if let Some(&until) = st.timed_bans.get(&clean_user) {
                if now_f() < until {
                    return;
                }
                st.timed_bans.remove(&clean_user);
            }
        }
        if src.kind != "discord" && self.guard_payload(&clean_user, msg, is_owner, src, is_mod) {
            return;
        }
        let low = msg.to_lowercase();
        let terms = self.st.lock().blocked_terms.clone();
        if let Some(t) = terms.iter().find(|t| low.contains(t.as_str())) {
            plog("CHAIN", format!("{clean_user}: message dropped by blocked term {t:?}"));
            return;
        }
        let steps = self.split_chain(msg, 0, false);
        if steps.is_empty() {
            return;
        }
        if steps.len() > 1 || steps[0].1 {
            let list: Vec<String> = steps.iter().map(|(s, _)| s.chars().take(70).collect()).collect();
            plog("CHAIN", format!("{clean_user}: {} step(s): {}", steps.len(), list.join(" || ")));
        }
        let mut gated_once = false;
        let mut chain: Vec<Action> = Vec::new();
        let mut is_admin = false;
        let style = self.osvote_style();
        let os_cmd = format!("!{}", self.osvote_cmd_name());
        for (c, step_trusted) in &steps {
            let (raw, rest) = split_first(c);
            if raw.is_empty() {
                continue;
            }
            let raw_cmd = raw.to_lowercase();
            let Some(name) = raw_cmd.strip_prefix(&p) else { continue };
            let mut cmd = format!("!{name}");
            if let Some((_, full)) = ALIASES.iter().find(|(a, _)| *a == cmd) {
                cmd = full.to_string();
            }
            let mut os_direct = String::new();
            if style != "direct" && cmd == os_cmd {
                cmd = "!changevm".into();
            } else if style != "cmd" && cmd != "!changevm" && self.osvote_direct_aliases().contains_key(&cmd[1..]) {
                os_direct = cmd[1..].to_string();
                cmd = "!changevm".into();
            }
            let arg = if os_direct.is_empty() { rest } else { os_direct.clone() };
            STATS.executed.fetch_add(1, Ordering::Relaxed);
            let (owners_has, admins_has) = { let st = self.st.lock(); (st.owners.contains(&clean_user), st.admins.contains(&clean_user)) };
            if owners_has {
                is_owner = true;
            }
            is_admin = is_owner || is_mod || user == "[console]" || user == "[CONSOLE]" || admins_has;
            if POWER_CMDS.contains(&cmd.as_str()) {
                let (ok, why) = self.command_power_ok(&cmd, user, is_admin);
                if !ok {
                    plog("CHAIN", format!("{clean_user}: {cmd} blocked ({why})"));
                    continue;
                }
            }
            if is_admin && os_direct.is_empty() && self.handle_mod_command(&cmd, &arg, user, is_owner) {
                continue;
            }
            if let Some((_, need)) = MUSIC_VOTES.iter().find(|(c, _)| *c == cmd) {
                self.process_vote(user, &cmd, *need, is_admin);
                continue;
            }
            if cmd == "!music" && !arg.is_empty() {
                let parts: Vec<&str> = arg.split_whitespace().collect();
                let bypass = parts.len() > 1 && parts.last().unwrap().to_lowercase() == "true" && is_mod;
                self.queue_music(parts[0], user, is_owner, is_mod, bypass);
                continue;
            }
            if cmd == "!testanticopyright" && is_owner && !arg.is_empty() {
                let (safe, res) = self.check_copyright(arg.split_whitespace().next().unwrap());
                self.log("[system]", &format!("Test Result: Safe={}, Msg={res}", if safe { "True" } else { "False" }), "sysmsg");
                continue;
            }
            if cmd == "!volumeup" || cmd == "!volumedown" {
                if is_mod && !arg.is_empty() && arg.chars().all(|c| c.is_ascii_digit()) {
                    self.trigger_command(Action::new(cmd.clone(), arg.clone(), user));
                }
                continue;
            }
            if cmd == "!pausechat" {
                if is_owner {
                    self.st.lock().chat_paused = true;
                    self.log("[system]", "chat has been paused by owner. only owners can send commands.", "sysmsg");
                }
                continue;
            }
            if cmd == "!enablechat" {
                if is_owner {
                    self.st.lock().chat_paused = false;
                    self.log("[system]", "chat has been unpaused. everyone can send commands again.", "sysmsg");
                }
                continue;
            }
            if self.st.lock().chat_paused && !is_admin {
                continue;
            }
            let line = format!("{cmd} {arg}").trim().to_string();
            append_to_json_log(&paths::logs_file(), user, &line);
            if is_admin {
                append_to_json_log(&paths::modlogs_file(), user, &line);
            }
            match cmd.as_str() {
                "!help" => {
                    self.send_help(user, is_mod, is_admin, is_owner, &src.kind);
                    continue;
                }
                "!screenshot" => {
                    self.cmd_screenshot(user);
                    continue;
                }
                "!teach" | "!ai" | "!aitask" | "!aistart" | "!aistop" => {
                    if clean_user != AI_USER {
                        self.ai_chat_cmd(&cmd, &arg, user, is_admin);
                    }
                    continue;
                }
                "!ping" => {
                    self.log("[system]", "pong! chat control is active.", "sysmsg");
                    continue;
                }
                "!uptime" => {
                    let up = (now_f() - STATS.start_time) as i64;
                    let (m, s) = (up / 60, up % 60);
                    let (h, m) = (m / 60, m % 60);
                    self.log("[system]", &format!("bot uptime: {h}h {m}m {s}s"), "sysmsg");
                    continue;
                }
                "!enablecv" => {
                    if is_owner {
                        self.st.lock().changevm_enabled = true;
                    }
                    continue;
                }
                _ => {}
            }
            if self.st.lock().disabled_commands.contains(&cmd) && !is_admin {
                plog("CHAIN", format!("{clean_user}: {cmd} is disabled - step skipped"));
                continue;
            }
            if !is_admin {
                let (allow, why) = self.security_gate(&clean_user, &cmd, &arg, gated_once, *step_trusted);
                gated_once = true;
                if !allow {
                    plog("CHAIN", format!("{clean_user}: {cmd} blocked ({why})"));
                    dbg("security", &format!("blocked {clean_user}: {cmd} -> {why}"));
                    self.ai_capture_note(&clean_user, &format!("{cmd} blocked: {why}"));
                    if !why.is_empty() && !why.starts_with("cooldown") {
                        let key = (clean_user.clone(), why.split(' ').next().unwrap_or("").to_string());
                        let now = now_f();
                        let show = {
                            let mut st = self.st.lock();
                            if st.warn_seen.len() > 5000 {
                                st.warn_seen.clear();
                            }
                            if now - st.warn_seen.get(&key).copied().unwrap_or(0.0) > 30.0 {
                                st.warn_seen.insert(key, now);
                                true
                            } else {
                                false
                            }
                        };
                        if show {
                            self.log("[system]", &format!("[warn] blocked {clean_user}: {why}"), "sysmsg");
                        }
                    }
                    if why.starts_with("cooldown") || why.starts_with("spam") {
                        break;
                    }
                    continue;
                }
            }
            if cmd == "!changevm" && !os_direct.is_empty() && is_admin {
                self.mod_changevm(user, &os_direct, is_owner);
                continue;
            }
            if cmd == "!changevm" && !is_admin {
                self.os_vote(user, &arg, !os_direct.is_empty());
                continue;
            }
            const STAFF: &[&str] = &["!votestop", "!clear", "!changevm", "!switchsnapshot", "!swichsnapshot", "!say", "!fixvm", "!forcefixvm", "!shutdown", "!remake2", "!makesnapshot", "!fixscript"];
            if STAFF.contains(&cmd.as_str()) {
                if cmd == "!say" && !self.st.lock().say_admin_only {
                    // banned_words is always empty in yt2vm.py 2.5.0
                    self.log("[announcement]", &arg, "sysmsg");
                    continue;
                }
                if is_admin {
                    match cmd.as_str() {
                        "!votestop" => self.clear_votes(),
                        "!clear" => HISTORY.lock().web_chat.clear(),
                        "!changevm" => self.mod_changevm(user, &arg, is_owner),
                        "!switchsnapshot" | "!swichsnapshot" => self.switch_snapshot(),
                        "!makesnapshot" => chain.push(Action::new("makesnapshot", arg.clone(), user)),
                        "!say" => self.log("[announcement]", &arg, "sysmsg"),
                        "!fixvm" => chain.push(Action::new("fixvm", "", user)),
                        "!shutdown" => chain.push(Action::new("shutdown", "", user)),
                        "!remake2" => chain.push(Action::new("remake2", "", user)),
                        "!forcefixvm" => chain.push(Action::new("forcefixvm", "", user)),
                        "!fixscript" => self.fixscript(),
                        _ => {}
                    }
                } else if cmd == "!forcefixvm" {
                    self.process_vote(user, &format!("{p}forcefixvm"), self.vote_need("restart"), false);
                }
                continue;
            }
            match cmd.as_str() {
                "!restartvm" => {
                    if is_admin {
                        chain.push(Action::new("restartvm", "", user));
                    } else {
                        self.process_vote(user, &format!("{p}restartvm"), self.vote_need("restart"), false);
                    }
                    continue;
                }
                "!flash" => {
                    if is_admin && !arg.is_empty() {
                        self.send_flash(&arg, "info", 6);
                    }
                    continue;
                }
                "!replay" => {
                    if is_owner {
                        self.start_replay();
                    }
                    continue;
                }
                "!revert" => {
                    if self.st.lock().revert_disabled {
                        self.log("[system]", "[warn] !revert is temporarily disabled while the system recovers.", "sysmsg");
                        continue;
                    }
                    if is_admin {
                        chain.push(Action::new("revert", "", user));
                    } else {
                        self.process_vote(user, &format!("{p}revert"), self.vote_need("revert"), false);
                    }
                    continue;
                }
                // plugins are left out of the Rust port for now
                "!plugins" | "!plugin" => continue,
                _ => {}
            }
            if VIEWER_CMDS.contains(&cmd.as_str()) {
                chain.push(Action::new(cmd.clone(), arg.clone(), user));
            }
        }
        if !chain.is_empty() && !is_admin {
            let (max_wait, max_steps) = { let c = self.cfg.read(); (c.f64("viewer_chain_max_wait", 10.0), c.i64("viewer_chain_max_steps", 12).max(0) as usize) };
            let (mut kept, mut waited, mut cut) = (Vec::new(), 0.0f64, 0);
            for st in chain {
                if kept.len() >= max_steps {
                    cut += 1;
                    continue;
                }
                let base = st.cmd.to_lowercase();
                let base = base.trim_start_matches('!');
                if base == "wait" || base == "w" {
                    let w = wait_seconds(&st.arg, 0.5, 30.0).min((max_wait - waited).max(0.0));
                    waited += w;
                    if w <= 0.0 {
                        cut += 1;
                        continue;
                    }
                    kept.push(Action::new(st.cmd, fmt_g(w), st.user));
                    continue;
                }
                kept.push(st);
            }
            if cut > 0 || waited >= max_wait {
                plog("CHAIN", format!("{clean_user}: chain trimmed to {} step(s), {}s of waits (viewer limits {max_steps} steps / {}s)", kept.len(), fmt_g(waited), fmt_g(max_wait)));
            }
            chain = kept;
        }
        if !chain.is_empty() {
            self.trigger_command_chain(chain, is_admin);
        }
    }

    /// `!switchsnapshot`: step to the next snapshot of the current VM.
    fn switch_snapshot(&self) {
        let snaps = vbox::get_vbox_snapshots(&vbox::vbox_manage_cmd(), &vbox::vm_name());
        if snaps.len() > 1 {
            let next = {
                let mut st = self.st.lock();
                st.current_snapshot = match snaps.iter().position(|s| *s == st.current_snapshot) {
                    Some(i) => snaps[(i + 1) % snaps.len()].clone(),
                    None => snaps.last().unwrap().clone(),
                };
                st.current_snapshot.clone()
            };
            self.log("[system]", &format!("switched to snapshot: {next}"), "sysmsg");
            if let Err(e) = std::fs::write(paths::snap_file(), &next) {
                trace("switch_snapshot", &e);
            }
        }
    }

    /// `!fixscript`: save, start a fresh copy of the app (keeping --multistream), exit.
    fn fixscript(&self) {
        self.save_settings();
        std::thread::sleep(std::time::Duration::from_secs(1));
        if let Ok(exe) = std::env::current_exe() {
            let args: Vec<String> = std::env::args().skip(1).filter(|a| a.starts_with("--multistream")).collect();
            let _ = std::process::Command::new(exe).args(args).spawn();
        }
        crate::logging::out_flush(std::time::Duration::from_millis(500));
        std::process::exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{default_config, Config};

    fn app() -> App {
        let a = App::new(Config(default_config("TestVM", "VBoxManage")));
        // no real VMs in tests
        a.st.lock().vm_cache = (now_f() + 1e9, vec!["TestVM".into()]);
        a
    }

    #[test]
    fn split_chain_forms() {
        let a = app();
        let s = |m: &str| a.split_chain(m, 0, false).into_iter().map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(s("!combo win+r | !send mspaint | !key enter"), vec!["!combo win+r", "!send mspaint", "!key enter"]);
        assert_eq!(s("!type hi !key enter"), vec!["!type hi", "!key enter"]);
        // text commands keep "!key" as text unless a | separates them
        assert_eq!(s("!say hello !key enter"), vec!["!say hello !key enter"]);
        assert_eq!(s("!say hello | !key enter"), vec!["!say hello", "!key enter"]);
        // unknown commands are not split points
        assert_eq!(s("!type a!b !nope x"), vec!["!type a!b !nope x"]);
    }

    #[test]
    fn macros_expand() {
        let a = app();
        a.st.lock().custom_commands.insert("!paint".into(), json!({"value": "combo win+r | send mspaint | key enter"}));
        let out = a.split_chain("!paint", 0, false);
        assert_eq!(out, vec![("!combo win+r".to_string(), true), ("!send mspaint".to_string(), true), ("!key enter".to_string(), true)]);
    }

    #[test]
    fn viewer_chain_is_queued_and_trimmed() {
        let a = app();
        a.cfg.write().set("viewer_cooldown", 0);
        a.parse_command("!type hi | !wait 8 | !wait 8 | !key enter", "viewer1", false, false, &Source::default());
        let mut got = Vec::new();
        while let Some(x) = a.cmd_queue.get_nowait() {
            got.push((x.cmd, x.arg));
        }
        assert_eq!(got, vec![
            ("!type".into(), "hi".into()),
            ("__wait__".into(), "8.0".into()),
            ("__wait__".into(), "2.0".into()),
            ("!key".into(), "enter".into()),
        ]);
    }

    #[test]
    fn security_gate_rules() {
        let a = app();
        a.cfg.write().set("protect_vm", true);
        assert_eq!(a.security_gate("v", "!type", "shutdown /s /t 0", false, false).1, "blocked term 'shutdown'");
        let a = app();
        assert_eq!(a.security_gate("v", "!type", "x", false, false).0, true);
        assert_eq!(a.security_gate("v", "!type", "x", false, false).1, "cooldown");
    }

    #[test]
    fn command_power() {
        let a = app();
        a.st.lock().command_power.insert("!revert".into(), json!({"level": "disabled"}));
        assert_eq!(a.command_power_ok("!revert", "bob", true), (false, "command is disabled".into()));
        assert_eq!(a.command_power_ok("!revert", "reallyiron", false).0, true);
    }
}
