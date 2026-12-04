//! Crash handling, process helpers and startup guards. Port of the Logging/Startup/Main helpers:
//! platform_report, _warn_if_ui_thread, _disable_quickedit, _rss_mb, _ex_where, _crash_line,
//! _sys_excepthook/_thread_excepthook (one panic hook here), _hard_exit, _quick_save, _sigint_handler,
//! _install_console_close, _enable_faulthandler, _loaded_dlls, _relaunch_allowed, _hide_console,
//! _safe_signal, _should_respawn, _qt_excepthook.

use crate::logging::{console_log, log_crash, log_event, out_flush, plog, write_log};
use crate::paths;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::panic::Location;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn platform_report() -> String {
    let sysname = match std::env::consts::OS {
        "windows" => "Windows",
        "linux" => "Linux",
        "macos" => "Darwin",
        o => o,
    };
    let mut bits = vec![format!("platform: {sysname}")];
    let vbm = crate::vbox::vbox_manage_cmd();
    bits.push(if std::path::Path::new(&vbm).exists() || which::which("VBoxManage").is_ok() {
        "VBoxManage: found".into()
    } else {
        "VBoxManage: NOT FOUND".into()
    });
    let vr = crate::vbox::find_vmrun();
    bits.push(if std::path::Path::new(&vr).exists() { "vmrun: found".into() } else { "vmrun: not found".into() });
    bits.push(if cfg!(windows) { "input: native COM".into() } else { "input: vbox api / VBoxManage cli".into() });
    bits.join("  |  ")
}

/// Set once the window's event loop runs (Python _MAINLOOP_LIVE).
pub static MAINLOOP_LIVE: AtomicBool = AtomicBool::new(false);
static UI_THREAD: once_cell::sync::OnceCell<std::thread::ThreadId> = once_cell::sync::OnceCell::new();
static UI_BLOCK_SEEN: Lazy<Mutex<HashMap<String, u64>>> = Lazy::new(Default::default);

/// Call from the UI thread when its loop starts.
pub fn mark_ui_thread() {
    let _ = UI_THREAD.set(std::thread::current().id());
    MAINLOOP_LIVE.store(true, Ordering::Relaxed);
}

#[track_caller]
pub fn warn_if_ui_thread(what: &str) {
    if !MAINLOOP_LIVE.load(Ordering::Relaxed) || UI_THREAD.get() != Some(&std::thread::current().id()) {
        return;
    }
    let caller = ex_where();
    let key = format!("{what}@{caller}");
    let n = {
        let mut m = UI_BLOCK_SEEN.lock();
        let e = m.entry(key).or_insert(0);
        *e += 1;
        *e
    };
    if matches!(n, 1 | 10 | 100) || n % 1000 == 0 {
        plog("UI-BLOCK", format!("{what} ran on the UI thread from {caller} (x{n}) - the window cannot repaint while this runs"));
    }
}

/// Where the caller is ("file:line"), for trace() keys (Python _ex_where).
#[track_caller]
pub fn ex_where() -> String {
    let l = Location::caller();
    let f = l.file().rsplit(['/', '\\']).next().unwrap_or(l.file());
    format!("{f}:{}", l.line())
}

pub fn disable_quickedit() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, SetConsoleMode, STD_INPUT_HANDLE};
        // SAFETY: plain console API calls on our own std handle.
        unsafe {
            let h = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode = 0u32;
            if GetConsoleMode(h, &mut mode) == 0 {
                return "no console attached".into();
            }
            if mode & 0x0040 == 0 {
                return "already off".into();
            }
            if SetConsoleMode(h, (mode | 0x0080) & !0x0040) == 0 {
                return format!("could not change it: error {}", windows_sys::Win32::Foundation::GetLastError());
            }
            "turned off (clicking the console can no longer pause the app)".into()
        }
    }
    #[cfg(not(windows))]
    {
        "n/a (not windows)".into()
    }
}

/// Working-set size in MB, -1 when unknown.
pub fn rss_mb() -> f64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: pmc is a correctly sized out struct.
        unsafe {
            let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
                return pmc.WorkingSetSize as f64 / 1048576.0;
            }
            -1.0
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/proc/self/statm")
            .ok()
            .and_then(|s| s.split_whitespace().nth(1).and_then(|v| v.parse::<f64>().ok()))
            .map(|pages| pages * 4096.0 / 1048576.0)
            .unwrap_or(-1.0)
    }
}

/// "file:line in function()" for a panic location (Python _crash_line).
pub fn crash_line(loc: Option<&Location>) -> String {
    match loc {
        Some(l) => {
            let f = l.file().rsplit(['/', '\\']).next().unwrap_or(l.file());
            format!("{f}:{} col {}", l.line(), l.column())
        }
        None => "unknown line".into(),
    }
}

/// Port of _sys_excepthook + _thread_excepthook: a panic hook that writes the crash logs.
pub fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let w = crash_line(info.location());
        let tn = std::thread::current().name().unwrap_or("?").to_string();
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        let now = crate::logging::now_str();
        let bar = "=".repeat(70);
        let bt = std::backtrace::Backtrace::force_capture();
        let blob = format!("\n{bar}\n[{now}] SCRIPT CRASHED AT LINE: {w}  (thread {tn})\n{bar}\npanic: {msg}\n{bt}\n");
        log_event("CRASH", &format!("SCRIPT CRASHED AT LINE: {w} (thread {tn})"));
        write_log(&paths::crash_line_log(), &format!("[{now}] SCRIPT CRASHED AT LINE: {w}  (panic: {msg}) [thread {tn}]\n"));
        write_log(&paths::crash_log(), &blob);
        write_log(&paths::fault_log(), &blob);
        plog("CRASH", blob.trim());
        out_flush(Duration::from_millis(1500));
        prev(info);
    }));
}

pub fn hard_exit(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(code)
}

/// Save what matters, waiting at most `timeout` (Python _quick_save).
pub fn quick_save(timeout: Duration) {
    let (tx, rx) = crossbeam_channel::bounded::<()>(1);
    let _ = std::thread::Builder::new().name("quick-save".into()).spawn(move || {
        crate::logging::jlog_flush();
        if let Some(app) = crate::web::MAIN_APP.get() {
            app.save_settings();
        }
        crate::state::save_stats();
        out_flush(Duration::from_millis(500));
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(timeout);
}

pub fn sigint_handler(signum: i32) -> ! {
    log_event("SHUTDOWN", &format!("signal {signum} received - shutting down"));
    quick_save(Duration::from_secs(1));
    hard_exit(0);
}

#[cfg(windows)]
unsafe extern "system" fn console_ctrl(ev: u32) -> i32 {
    match ev {
        0 => {
            sigint_handler(2)
        }
        1 | 2 | 5 | 6 => {
            log_event("SHUTDOWN", &format!("console closed (event {ev}) - exiting"));
            quick_save(Duration::from_secs(1));
            hard_exit(0);
        }
        _ => 0,
    }
}

static CONSOLE_CTRL: AtomicBool = AtomicBool::new(false);

/// Port of _install_console_close and the SIGINT part of _safe_signal (Ctrl+C on Windows comes
/// through the same console handler).
pub fn install_console_close() {
    if CONSOLE_CTRL.swap(true, Ordering::SeqCst) {
        return;
    }
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(console_ctrl), 1);
    }
}

/// Port of _enable_faulthandler: write the header line; the panic hook appends to the same file.
pub fn enable_faulthandler() {
    write_log(
        &paths::fault_log(),
        &format!("\n[{}] yt2vm {} pid {} rust\n", crate::logging::now_str(), paths::VERSION, std::process::id()),
    );
    install_panic_hook();
}

pub fn loaded_dlls() -> Vec<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::HMODULE;
        use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
        use windows_sys::Win32::System::ProcessStatus::EnumProcessModules;
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut arr: Vec<HMODULE> = vec![std::ptr::null_mut(); 4096];
        let mut need = 0u32;
        // SAFETY: arr has room for 4096 handles; sizes passed in bytes.
        unsafe {
            if EnumProcessModules(GetCurrentProcess(), arr.as_mut_ptr(), (arr.len() * std::mem::size_of::<HMODULE>()) as u32, &mut need) == 0 {
                return vec![];
            }
            let n = (need as usize / std::mem::size_of::<HMODULE>()).min(4096);
            let mut buf = [0u16; 1024];
            let mut out = Vec::new();
            for m in &arr[..n] {
                if m.is_null() {
                    continue;
                }
                let len = GetModuleFileNameW(*m, buf.as_mut_ptr(), 1024);
                if len > 0 {
                    out.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
            }
            out
        }
    }
    #[cfg(not(windows))]
    {
        vec![]
    }
}

fn read_times(path: &str, json: bool) -> Vec<f64> {
    let s = std::fs::read_to_string(path).unwrap_or_default();
    if json {
        serde_json::from_str::<Vec<serde_json::Value>>(&s)
            .map(|v| v.iter().filter_map(|x| x.as_f64().or_else(|| x.as_str().and_then(|t| t.parse().ok()))).collect())
            .unwrap_or_default()
    } else {
        s.split_whitespace().filter_map(|x| x.parse().ok()).collect()
    }
}

/// At most `max_n` self-relaunches in `window` seconds.
pub fn relaunch_allowed(max_n: usize, window: f64) -> bool {
    let now = crate::state::now_f();
    let mut ts: Vec<f64> = read_times(&paths::relaunch_guard_file(), true).into_iter().filter(|t| now - t < window).collect();
    if ts.len() >= max_n {
        return false;
    }
    ts.push(now);
    let _ = std::fs::write(paths::relaunch_guard_file(), serde_json::to_string(&ts).unwrap_or_default());
    true
}

/// Main: crash-loop guard (at most 5 starts per minute).
pub fn should_respawn() -> bool {
    let now = crate::state::now_f();
    let mut times: Vec<f64> = read_times(&paths::crashguard_file(), false).into_iter().filter(|t| now - t < 60.0).collect();
    times.push(now);
    let _ = std::fs::write(paths::crashguard_file(), times.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(" "));
    times.len() <= 5
}

/// Hide the console window unless --console / YT2VM_CONSOLE=1.
pub fn hide_console() {
    #[cfg(windows)]
    {
        if std::env::args().any(|a| a == "--console") || std::env::var("YT2VM_CONSOLE").as_deref() == Ok("1") {
            return;
        }
        // SAFETY: GetConsoleWindow/ShowWindow on our own console.
        unsafe {
            let h = windows_sys::Win32::System::Console::GetConsoleWindow();
            if !h.is_null() {
                windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h, 0);
            }
        }
    }
}

/// A panic in a UI callback (Python _qt_excepthook): log it and keep the window running.
pub fn ui_callback_crashed(err: &str) {
    log_crash("ui callback", &err);
    console_log("ERROR", &format!("ui callback crashed: {err}"));
}

/// Run a UI callback, turning a panic into ui_callback_crashed.
pub fn guard_ui<R>(f: impl FnOnce() -> R) -> Option<R> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => Some(r),
        Err(e) => {
            let m = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_default();
            ui_callback_crashed(&m);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits() {
        assert!(platform_report().starts_with("platform: "));
        assert!(ex_where().starts_with("crash.rs:"));
        #[cfg(windows)]
        {
            assert!(rss_mb() > 0.0);
            assert!(loaded_dlls().iter().any(|d| d.to_lowercase().contains("kernel32")));
        }
        assert_eq!(guard_ui(|| 5), Some(5));
    }
}
