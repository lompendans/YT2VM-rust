//! Logging: port of write_log, plog (+ background pump), plog_throttled, _trace,
//! log_event, log_crash, dbg, dbg_run, safe_json_dump, the batched JSON logs
//! (_jlog_*), append_to_all_msgs_log, log_vote_action, log_music_action, console_log.

use crate::paths;
use chrono::Local;
use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

static LOG_LOCK: Mutex<()> = Mutex::new(());
/// Python's `log_lock` (separate from `_log_lock`).
pub static DATA_LOG_LOCK: Mutex<()> = Mutex::new(());

const OUT_MAX: u64 = 8 * 1024 * 1024;

fn has_arg(a: &str) -> bool {
    std::env::args().any(|x| x == a)
}

pub static OUT_VERBOSE: Lazy<bool> = Lazy::new(|| {
    has_arg("--debug") || has_arg("--verbose") || std::env::var("YT2VM_VERBOSE").ok().as_deref() == Some("1")
});
static OUT_PRINT: Lazy<bool> =
    Lazy::new(|| !has_arg("--no-print") && std::env::var("YT2VM_PRINT").ok().as_deref() != Some("0"));
pub static DEBUG_ON: Lazy<bool> =
    Lazy::new(|| !has_arg("--quiet") && std::env::var("YT2VM_DEBUG").ok().as_deref() != Some("0"));
static TRACE_ON: Lazy<bool> =
    Lazy::new(|| has_arg("--trace") || std::env::var("YT2VM_TRACE").ok().as_deref() == Some("1"));

struct OutPump {
    tx: Sender<String>,
    dropped: AtomicU64,
    busy: AtomicBool,
}

static OUT: Lazy<OutPump> = Lazy::new(|| {
    let (tx, rx) = bounded::<String>(50_000);
    std::thread::Builder::new()
        .name("log-pump".into())
        .spawn(move || out_pump(rx))
        .ok();
    OutPump { tx, dropped: AtomicU64::new(0), busy: AtomicBool::new(false) }
});

pub fn write_log(path: &str, text: &str) {
    let _g = LOG_LOCK.lock();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(text.as_bytes());
    }
}

fn thread_name() -> String {
    std::thread::current().name().unwrap_or("?").to_string()
}

fn stamp_ms() -> String {
    Local::now().format("%H:%M:%S%.3f").to_string()
}

pub fn now_str() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

fn trunc_pad(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    format!("{t:<n$}")
}

pub fn plog_v(tag: &str, msg: &str, verbose: bool) {
    if verbose && !*OUT_VERBOSE {
        return;
    }
    let head = format!("[{}] [{}] [{}] ", stamp_ms(), trunc_pad(&thread_name(), 18), trunc_pad(tag, 10));
    let pad = format!("\n{}", " ".repeat(head.chars().count()));
    let mut lines = msg.lines();
    let first = lines.next().unwrap_or("");
    let mut out = head + first;
    for ln in lines {
        out.push_str(&pad);
        out.push_str(ln);
    }
    match OUT.tx.try_send(out) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            OUT.dropped.fetch_add(1, Ordering::Relaxed);
        }
        Err(_) => {}
    }
}

pub fn plog(tag: &str, msg: impl AsRef<str>) {
    plog_v(tag, msg.as_ref(), false)
}

pub fn plog_verbose(tag: &str, msg: impl AsRef<str>) {
    plog_v(tag, msg.as_ref(), true)
}

fn out_write(blob: &str) {
    if *OUT_PRINT {
        let mut so = std::io::stdout().lock();
        let _ = so.write_all(blob.as_bytes());
        let _ = so.flush();
    }
    let path = paths::out_log();
    if let Ok(md) = fs::metadata(&path) {
        if md.len() > OUT_MAX {
            let old = format!("{}.old.txt", &path[..path.len() - 4]);
            let _ = fs::remove_file(&old);
            let _ = fs::rename(&path, &old);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(blob.as_bytes());
    }
}

fn out_pump(rx: Receiver<String>) {
    while let Ok(first) = rx.recv() {
        OUT.busy.store(true, Ordering::SeqCst);
        let mut batch = vec![first];
        while batch.len() < 1000 {
            match rx.try_recv() {
                Ok(s) => batch.push(s),
                Err(_) => break,
            }
        }
        let d = OUT.dropped.swap(0, Ordering::Relaxed);
        if d > 0 {
            batch.push(format!("[log] {d} log lines were dropped because the log queue was full"));
        }
        out_write(&(batch.join("\n") + "\n"));
        OUT.busy.store(false, Ordering::SeqCst);
    }
}

pub fn out_flush(timeout: Duration) -> bool {
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if OUT.tx.is_empty() && !OUT.busy.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

static PLOG_LAST: Lazy<Mutex<HashMap<String, (Instant, String)>>> = Lazy::new(Default::default);

pub fn plog_throttled(key: &str, tag: &str, msg: &str, every: f64, on_change: bool) {
    let now = Instant::now();
    let mut m = PLOG_LAST.lock();
    if let Some((t, prev)) = m.get(key) {
        if now.duration_since(*t).as_secs_f64() < every && (prev == msg || !on_change) {
            return;
        }
    }
    m.insert(key.to_string(), (now, msg.to_string()));
    drop(m);
    plog(tag, msg);
}

static TRACE_COUNTS: Lazy<Mutex<HashMap<String, u64>>> = Lazy::new(Default::default);

/// Started with --trace.
pub fn trace_on() -> bool {
    *TRACE_ON
}

/// (where, count) of every swallowed error so far (Python `_trace_counts`).
pub fn trace_counts() -> Vec<(String, u64)> {
    TRACE_COUNTS.lock().iter().map(|(k, v)| (k.clone(), *v)).collect()
}

/// Record a swallowed error (Python `_trace`).
pub fn trace(where_: &str, err: &dyn std::fmt::Display) {
    let key = where_.to_string();
    let n = {
        let mut m = TRACE_COUNTS.lock();
        let e = m.entry(key.clone()).or_insert(0);
        *e += 1;
        *e
    };
    let es: String = err.to_string().chars().take(200).collect();
    if matches!(n, 1 | 10 | 100 | 1000) || n % 10000 == 0 || *OUT_VERBOSE {
        plog("SWALLOWED", format!("{key} (x{n}): {es}"));
    }
    if *TRACE_ON {
        write_log(&paths::trace_log(), &format!("[{}] {where_}  {err}\n", hms()));
    }
}

pub fn log_event(tag: &str, msg: &str) {
    write_log(&paths::session_log(), &format!("[{}] [{tag}] {msg}\n", now_str()));
    plog(tag, msg);
}

pub fn log_crash(context: &str, err: &dyn std::fmt::Display) {
    let where_ = context;
    let bar = "=".repeat(70);
    let blob = format!(
        "\n{bar}\n[{}] SCRIPT CRASHED AT LINE: {where_}\n   context : {context}\n   error   : {err}\n{bar}\n{err}\n\n",
        now_str()
    );
    write_log(&paths::crash_log(), &blob);
    write_log(
        &paths::crash_line_log(),
        &format!("[{}] SCRIPT CRASHED AT LINE: {where_}  ({err}) [{context}]\n", now_str()),
    );
    log_event("CRASH", &format!("SCRIPT CRASHED AT LINE: {where_}  ({context}: {err})"));
    plog("CRASH", blob.trim());
}

// ---------------------------------------------------------------- debug log
static DBG_RING: Lazy<Mutex<VecDeque<String>>> = Lazy::new(|| Mutex::new(VecDeque::with_capacity(800)));
/// Sink for categories shown in the app console (Python `_ds`).
pub static DBG_SINK: Lazy<Mutex<Option<Box<dyn Fn(String) + Send>>>> = Lazy::new(|| Mutex::new(None));
const DBG_VISIBLE: [&str; 5] = ["vnc", "vmware", "backend", "vmfinder", "recovery"];

pub fn dbg(category: &str, msg: &str) {
    dbg_err(category, msg, None)
}

pub fn dbg_err(category: &str, msg: &str, err: Option<&dyn std::fmt::Display>) {
    if DBG_VISIBLE.contains(&category) {
        if let Some(sink) = DBG_SINK.lock().as_ref() {
            let extra = err.map(|e| format!(" ({e})")).unwrap_or_default();
            sink(format!("[{category}] {msg}{extra}"));
        }
    }
    if !*DEBUG_ON {
        return;
    }
    let mut line = format!("[{}] [{}] [{}] {msg}", hms(), trunc_pad(&thread_name(), 14), trunc_pad(category, 12));
    if let Some(e) = err {
        line.push_str(&format!("\n    -> {e}"));
    }
    {
        let mut r = DBG_RING.lock();
        if r.len() >= 800 {
            r.pop_front();
        }
        r.push_back(line.clone());
    }
    let short: String = category.chars().take(10).collect();
    plog(&short, format!("{msg}{}", err.map(|e| format!("  -> {e}")).unwrap_or_default()));
    write_log(&paths::debug_log(), &(line + "\n"));
}

pub fn dbg_ring() -> Vec<String> {
    DBG_RING.lock().iter().cloned().collect()
}

pub struct RunResult {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Run a process with a timeout, capturing output (Python `subprocess.run(..., timeout=)`).
pub fn run_capture(cmd: &[String], timeout: Duration) -> Option<RunResult> {
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..]);
    no_window(&mut c);
    c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = c.spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => return None,
        }
    }
    let out = child.wait_with_output().ok()?;
    Some(RunResult {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

/// Hide the console window of child processes on Windows.
pub fn no_window(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = c;
}

pub fn dbg_run(category: &str, cmd: &[String], timeout: Duration) -> Option<RunResult> {
    dbg(category, &format!("RUN {}", cmd.join(" ")));
    let t0 = Instant::now();
    match run_capture(cmd, timeout) {
        Some(r) => {
            dbg(category, &format!("  rc={} in {:.0}ms", r.code, t0.elapsed().as_secs_f64() * 1000.0));
            for ln in r.stdout.trim().lines().take(12) {
                dbg(category, &format!("  out| {ln}"));
            }
            for ln in r.stderr.trim().lines().take(12) {
                dbg(category, &format!("  err| {ln}"));
            }
            Some(r)
        }
        None => {
            dbg(category, &format!("  TIMEOUT after {}s", timeout.as_secs()));
            None
        }
    }
}

// ---------------------------------------------------------------- JSON logs
pub fn safe_json_dump(filename: &str, data: &Value) {
    let text = serde_json::to_string_pretty(data).unwrap_or_default();
    let tmp = format!("{filename}.tmp");
    if fs::write(&tmp, &text).and_then(|_| fs::rename(&tmp, filename)).is_err() {
        if let Err(e) = fs::write(filename, &text) {
            trace("safe_json_dump", &e);
        }
    }
}

static JLOG_PENDING: Lazy<Mutex<HashMap<String, Vec<Value>>>> = Lazy::new(Default::default);
static JLOG_STARTED: AtomicBool = AtomicBool::new(false);

pub fn jlog_flush() {
    let work: HashMap<String, Vec<Value>> = std::mem::take(&mut *JLOG_PENDING.lock());
    for (fname, entries) in work {
        let _g = DATA_LOG_LOCK.lock();
        let mut logs: Vec<Value> = fs::read_to_string(&fname)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        logs.extend(entries);
        if logs.len() > 1000 {
            logs.drain(..logs.len() - 1000);
        }
        safe_json_dump(&fname, &Value::Array(logs));
    }
}

fn jlog_add(filename: &str, entry: Value) {
    {
        let mut p = JLOG_PENDING.lock();
        let lst = p.entry(filename.to_string()).or_default();
        lst.push(entry);
        if lst.len() > 2000 {
            let cut = lst.len() - 1000;
            lst.drain(..cut);
        }
    }
    if !JLOG_STARTED.swap(true, Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("json-log-writer".into()).spawn(|| loop {
            std::thread::sleep(Duration::from_secs(2));
            jlog_flush();
        });
    }
}

pub fn append_to_json_log(filename: &str, user: &str, command: &str) {
    jlog_add(filename, json!({"time": now_str(), "username": user, "command": command}));
}

pub fn append_to_all_msgs_log(user: &str, msg: &str) {
    let _g = DATA_LOG_LOCK.lock();
    let entry = json!({"time": now_str(), "username": user, "message": msg});
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(paths::allmsglogs_file()) {
        let _ = writeln!(f, "{entry}");
    }
}

pub fn log_vote_action(action: &str, user: &str, vote_type: &str, target: i64, current_votes: i64) {
    let progress = if current_votes != 0 { format!("{current_votes}/{target}") } else { target.to_string() };
    jlog_add(
        &paths::voteslogs_file(),
        json!({"time": now_str(), "action": action.to_lowercase(), "user": user, "vote": vote_type, "progress": progress}),
    );
}

pub fn log_music_action(action: &str, user: &str, title: &str, url: &str) {
    jlog_add(
        paths::MUSICLOGS_FILE,
        json!({"time": now_str(), "action": action, "user": user, "title": title, "url": url}),
    );
}

/// Lines for the GUI console (Python `gui_log_queue`, maxsize 300).
pub static GUI_LOG: Lazy<(Sender<(String, String)>, Receiver<(String, String)>)> = Lazy::new(|| bounded(300));

pub fn console_log(level: &str, msg: &str) {
    let ts = hms();
    let date = Local::now().format("%Y-%m-%d").to_string();
    let line = format!("[{ts}] [{}] {}", level.to_lowercase(), msg.to_lowercase());
    log_event(&level.to_uppercase(), msg);
    let _ = GUI_LOG.0.try_send((level.to_string(), line));
    let _g = DATA_LOG_LOCK.lock();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(paths::log_file()) {
        let _ = writeln!(f, "[{date} {ts}] [{}] {}", level.to_lowercase(), msg.to_lowercase());
    }
}

// ---------------------------------------------------------------- threads
/// Threads started with `spawn` (name, started at). Rust can't read other threads' stacks,
/// so the stack dump lists these plus the calling thread's backtrace.
pub static THREADS: Lazy<Mutex<Vec<(String, std::thread::ThreadId, f64)>>> = Lazy::new(Default::default);

/// Port of `_spawn`: a named background thread that logs when it starts and when it dies.
pub fn spawn<F: FnOnce() + Send + 'static>(name: &str, f: F) -> Option<std::thread::JoinHandle<()>> {
    let nm = name.to_string();
    std::thread::Builder::new()
        .name(nm.clone())
        .spawn(move || {
            let id = std::thread::current().id();
            THREADS.lock().push((nm.clone(), id, crate::state::now_f()));
            plog_verbose("THREAD", format!("started '{nm}'"));
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            THREADS.lock().retain(|t| t.1 != id);
            if let Err(e) = r {
                let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                plog("THREAD", format!("'{nm}' died: panic: {m}\n{}", std::backtrace::Backtrace::force_capture()));
            }
        })
        .ok()
}

/// Port of `_dump_all_stacks`.
pub fn dump_all_stacks(reason: &str) -> String {
    let bar = "=".repeat(70);
    let mut lines = vec![bar.clone(), format!("[{}] STACK DUMP - {reason}", now_str()), bar];
    for (name, id, t) in THREADS.lock().iter() {
        lines.push(format!("--- thread '{name}' ({id:?}, running {:.0}s) ---", crate::state::now_f() - t));
    }
    let cur = std::thread::current();
    lines.push(format!("--- thread '{}' (current) ---", cur.name().unwrap_or("?")));
    for l in std::backtrace::Backtrace::force_capture().to_string().lines().take(60) {
        lines.push(format!("    {l}"));
    }
    let blob = lines.join("\n");
    write_log(&paths::crash_log(), &format!("\n{blob}\n\n"));
    plog("STACKS", &blob);
    blob
}

/// threading.active_count(): named threads plus the main thread.
pub fn thread_count() -> usize {
    THREADS.lock().len() + 1
}
