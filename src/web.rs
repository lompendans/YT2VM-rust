//! Overlay web server. Port of the Flask app (obs_web_overlay_app), its routes and start_flask.
//! The pages are extracted byte-for-byte from yt2vm.py by tools/extract_web.py.

use crate::app::App;
use crate::logging::{plog, trace};
use crate::paths::VERSION;
use crate::state::{now_f, overlay_icon_svg, vm_status_view, HISTORY, LIVE, STATS};
use once_cell::sync::OnceCell;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use tiny_http::{Header, Request, Response, Server};

pub const HTML_INDEX: &str = include_str!("../assets/web/index.html");
pub const HTML_TEMPLATE: &str = include_str!("../assets/web/template.html");
pub const HTML_TEMPLATE_2: &str = include_str!("../assets/web/template_2.html");
pub const HTML_TEMPLATE_NEW: &str = include_str!("../assets/web/template_new.html");
pub const HTML_TEMPLATE_OLDNEW: &str = include_str!("../assets/web/template_oldnew.html");
pub const HTML_DEBUGCHAT: &str = include_str!("../assets/web/debugchat.html");
pub const HTML_ULTRADEBUG: &str = include_str!("../assets/web/ultradebug.html");
pub const HTML_STATS: &str = include_str!("../assets/web/stats.html");
pub const HTML_CLOCK: &str = include_str!("../assets/web/clock.html");
pub const HTML_OGCHAT: &str = include_str!("../assets/web/ogchat.html");
pub const HTML_PULSE: &str = include_str!("../assets/web/pulse.html");

/// Port of app_icon_bytes(): the same .ico the Python decodes from _APP_ICON_B64.
pub fn app_icon_bytes() -> &'static [u8] {
    include_bytes!("../assets/yt2vm.ico")
}

/// The port the server ended up on (Python global flask_port).
pub static FLASK_PORT: AtomicU16 = AtomicU16::new(0);

pub fn flask_port() -> u16 {
    match FLASK_PORT.load(Ordering::Relaxed) {
        0 => crate::paths::flask_port(),
        p => p,
    }
}

/// The running app (Python: globals()["main_gui_application"]).
pub static MAIN_APP: OnceCell<Arc<App>> = OnceCell::new();

fn current_vote_info() -> Value {
    let l = LIVE.lock();
    if l.vote_active {
        json!({"active": true, "text": l.vote_text, "items": l.vote_items})
    } else {
        json!({"active": false, "text": l.vote_text})
    }
}

fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

type Resp = Response<std::io::Cursor<Vec<u8>>>;

fn body(data: Vec<u8>, mime: &str, cache: Option<&str>) -> Resp {
    let mut r = Response::from_data(data).with_header(header("Content-Type", mime));
    if let Some(c) = cache {
        r = r.with_header(header("Cache-Control", c));
    }
    r
}

fn html(s: &str) -> Resp {
    body(s.as_bytes().to_vec(), "text/html; charset=utf-8", None)
}

fn html_nocache(s: &str) -> Resp {
    body(s.as_bytes().to_vec(), "text/html; charset=utf-8", Some("no-cache"))
}

fn json_resp(v: &Value) -> Resp {
    body(serde_json::to_vec(v).unwrap_or_default(), "application/json", None)
}

fn not_found() -> Resp {
    body(b"<!doctype html>\n<html lang=en>\n<title>404 Not Found</title>\n<h1>Not Found</h1>\n<p>The requested URL was not found on the server. If you entered the URL manually please check your spelling and try again.</p>\n".to_vec(), "text/html; charset=utf-8", None)
        .with_status_code(404)
}

/// Minimal query-string reader (Flask request.args.get).
pub fn query_arg(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (url_decode(k) == key).then(|| url_decode(v))
    })
}

fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn pulse_feed(after: i64) -> Value {
    let (items, last) = {
        let h = HISTORY.lock();
        let items: Vec<Value> = h
            .web_chat
            .iter()
            .filter(|m| m.id as i64 > after)
            .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
            .collect();
        (items, h.last_id)
    };
    let (mut running, mut queued, mut prefix) = (String::new(), 0usize, "!".to_string());
    if let Some(a) = MAIN_APP.get() {
        running = a.st.lock().exec_current.chars().take(120).collect();
        queued = a.cmd_queue.qsize();
        let p = a.prefix();
        prefix = if p.is_empty() { "!".into() } else { p };
    }
    let tail = &items[items.len().saturating_sub(60)..];
    let l = LIVE.lock().clone();
    json!({"items": tail, "last": last, "vote": current_vote_info(), "viewers": l.viewers,
           "likes": l.likes, "chat_visible": l.overlay_chat_visible, "status": l.status,
           "running": running, "queue": queued, "prefix": prefix, "vmstat": vm_status_view()})
}

pub fn stats_data() -> Value {
    let up = (now_f() - STATS.start_time) as i64;
    let (d, r) = (up.div_euclid(86400), up.rem_euclid(86400));
    let (h, r) = (r / 3600, r % 3600);
    let (m, s) = (r / 60, r % 60);
    let uptime = if d > 0 { format!("{d}d {h}h {m}m {s}s") } else { format!("{h}h {m}m {s}s") };
    let l = LIVE.lock();
    json!({"uptime": uptime, "commands": STATS.executed.load(Ordering::Relaxed),
           "failed": STATS.failed.load(Ordering::Relaxed), "viewers": l.viewers, "likes": l.likes})
}

pub fn debug_data() -> Value {
    let (mut qsize, mut comstate, mut rebuild) = (0usize, "FALSE", 0i64);
    if let Some(a) = MAIN_APP.get() {
        qsize = a.cmd_queue.qsize();
        if crate::vbcom::has_keyboard() {
            comstate = "TRUE";
        }
        let t = a.st.lock().last_com_rebuild_time;
        rebuild = if t > 0.0 { (now_f() - t) as i64 } else { 0 };
    }
    json!({"qsize": qsize, "comstate": comstate, "threads": crate::logging::thread_count(),
           "rebuild": format!("{rebuild}s ago"), "failed": STATS.failed.load(Ordering::Relaxed)})
}

pub fn status_update() -> Value {
    let l = LIVE.lock().clone();
    json!({"status": l.status, "vote": current_vote_info(), "viewers": l.viewers, "likes": l.likes,
           "chat_visible": l.overlay_chat_visible, "split_mode": l.split_overlay_mode})
}

/// Routes one request. Returns the response (without the CORS header).
pub fn route(path: &str, query: &str) -> Resp {
    match path {
        "/" => html(HTML_INDEX),
        "/pulse" | "/vmstatus" => html_nocache(HTML_PULSE),
        "/pulse_feed" => {
            let after = query_arg(query, "after").unwrap_or_else(|| "-1".into()).trim().parse::<i64>().unwrap_or(-1);
            json_resp(&pulse_feed(after))
        }
        "/vmstatus.json" => json_resp(&vm_status_view()),
        "/clock" => html_nocache(HTML_CLOCK),
        "/ogchat" => html_nocache(HTML_OGCHAT),
        "/favicon.ico" => body(app_icon_bytes().to_vec(), "image/x-icon", Some("max-age=86400")),
        "/obs" => html(HTML_TEMPLATE),
        "/obs2" => html(HTML_TEMPLATE_2),
        "/obsnew" => html(HTML_TEMPLATE_NEW),
        "/oldobsnew" => html(HTML_TEMPLATE_OLDNEW),
        "/debugchat" => html(HTML_DEBUGCHAT),
        "/ultradebug" => html(HTML_ULTRADEBUG),
        "/stats" => html(&render_stats()),
        "/stats_data" => json_resp(&stats_data()),
        "/updates" => {
            let data: Vec<Value> = {
                let mut h = HISTORY.lock();
                h.buffer.drain(..).map(|m| serde_json::to_value(m).unwrap_or(Value::Null)).collect()
            };
            json_resp(&Value::Array(data))
        }
        "/debug_data" => json_resp(&debug_data()),
        "/history" => {
            let v: Vec<Value> = HISTORY.lock().web_chat.iter().map(|m| serde_json::to_value(m).unwrap_or(Value::Null)).collect();
            json_resp(&Value::Array(v))
        }
        "/overlay_cfg" => json_resp(&json!({"scale": LIVE.lock().overlay_scale})),
        "/status_update" => json_resp(&status_update()),
        "/flash.json" => json_resp(&crate::modcmds::APP_FLASH.lock().clone()),
        p => {
            if let Some(name) = p.strip_prefix("/icons/").and_then(|n| n.strip_suffix(".svg")) {
                if !name.is_empty() && !name.contains('/') {
                    let c = query_arg(query, "c");
                    if let Some(svg) = overlay_icon_svg(&url_decode(name), c.as_deref()) {
                        return body(svg.into_bytes(), "image/svg+xml; charset=utf-8", Some("max-age=3600"));
                    }
                }
            }
            not_found()
        }
    }
}

/// render_template_string(html_stats, version=version): the page's only Jinja is {{ version }}.
fn render_stats() -> String {
    let re = regex::Regex::new(r"\{\{\s*version\s*\}\}").unwrap();
    re.replace_all(HTML_STATS, html_escape::encode_safe(VERSION).as_ref()).into_owned()
}

fn handle(req: Request) {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let resp = if *req.method() == tiny_http::Method::Get || *req.method() == tiny_http::Method::Head {
        route(path, query)
    } else {
        body(b"Method Not Allowed".to_vec(), "text/html; charset=utf-8", None).with_status_code(405)
    };
    let _ = req.respond(resp.with_header(header("Access-Control-Allow-Origin", "*")));
}

#[cfg(windows)]
fn free_port_from_old_instance(port: u16) {
    use crate::logging::run_capture;
    use std::time::Duration;
    let sv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let Some(out) = run_capture(&sv(&["netstat", "-ano"]), Duration::from_secs(15)) else { return };
    for line in out.stdout.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if line.contains("LISTENING") && cols.len() >= 2 && cols[1].ends_with(&format!(":{port}")) {
            let pid = cols[cols.len() - 1];
            let Ok(n) = pid.parse::<u32>() else { continue };
            if n == 0 || n == std::process::id() {
                continue;
            }
            let q = format!("(Get-CimInstance Win32_Process -Filter 'ProcessId={n}').CommandLine");
            let cmdline = run_capture(&sv(&["powershell", "-NoProfile", "-Command", &q]), Duration::from_secs(10))
                .map(|r| r.stdout)
                .unwrap_or_default()
                .to_lowercase();
            if cmdline.contains("yt2vm") && !cmdline.contains("--multistream") {
                plog("FLASK", format!("port {port} is held by an old YT2VM (pid {pid}) - closing it"));
                let _ = run_capture(&sv(&["taskkill", "/F", "/PID", pid]), Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(500));
            } else {
                plog("FLASK", format!("port {port} is used by another program (pid {pid}) - using the next free port"));
            }
        }
    }
}

/// Port of start_flask(). Blocks while the server runs (the Python ran it on its own thread).
pub fn start_flask() {
    let base = crate::paths::flask_port();
    #[cfg(windows)]
    free_port_from_old_instance(base);
    let bind = if std::env::var("YT2VM_LAN").as_deref() == Ok("1") { "0.0.0.0" } else { "127.0.0.1" };
    for port in base..base + 10 {
        FLASK_PORT.store(port, Ordering::Relaxed);
        match Server::http((bind, port)) {
            Ok(server) => {
                let server = Arc::new(server);
                plog("FLASK", format!("overlay server on http://{bind}:{port}"));
                for req in server.incoming_requests() {
                    std::thread::spawn(move || handle(req));
                }
                return;
            }
            Err(e) => {
                if port + 1 == base + 10 {
                    trace("start_flask", &e);
                }
                continue;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query() {
        assert_eq!(query_arg("after=12&c=%23fff", "c").as_deref(), Some("#fff"));
        assert_eq!(query_arg("after=12", "after").as_deref(), Some("12"));
        assert_eq!(query_arg("a=1+2", "a").as_deref(), Some("1 2"));
        assert_eq!(query_arg("x=%zz", "x").as_deref(), Some("%zz"));
    }

    #[test]
    fn routes() {
        assert_eq!(route("/nope", "").status_code().0, 404);
        assert_eq!(route("/", "").status_code().0, 200);
        assert!(render_stats().contains(VERSION));
        assert!(!render_stats().contains("{{"));
        let f = pulse_feed(-1);
        assert_eq!(f["prefix"], "!");
        assert!(f["items"].is_array());
        assert_eq!(app_icon_bytes().len(), 53156);
    }
}
