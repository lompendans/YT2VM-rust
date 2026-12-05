//! Self-updater. Port of yt2vm.py's updater, pointed at the Rust fork's GitHub Releases.
//!
//! The Python app follows yt2vm.py on the main branch of reallyiron/YT2VM. A compiled build can't
//! replace itself with a source file, so this one follows the releases of lompendans/YT2VM-rust:
//! on start (and on the interval picked on the Updates page) it reads the release list, takes the
//! highest version that has a build for this platform (`*.exe` on Windows, `*linux*.tar.gz` on
//! Linux), and installs it when that version is the same or higher than the running one and the
//! file differs. A lower version on GitHub is never installed over a newer local copy.
//!
//! Installing keeps the running binary as `<exe>.bak-<old version>`, swaps the new one in and
//! restarts. If the new build dies three times before it is up, the backup is put back
//! (`guard_check`, same as `_update_guard_check`) and that version is skipped from then on.
//! `YT2VM_UPDATE_REPO` overrides the repository for testing.

use crate::app::App;
use crate::logging::{console_log, plog, trace};
use crate::paths::VERSION;
use crate::state::now_f;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const UPDATE_REPO: &str = "lompendans/YT2VM-rust";
const MAX_BYTES: u64 = 200 * 1024 * 1024;
const GUARD_FILE: &str = "update_guard.json";
const ROLLED_BACK_FILE: &str = "update_rolled_back.txt";

/// `_UPDATE_EVERY` / `_UPDATE_SECS`.
pub const EVERY: &[(&str, &str)] = &[("start", "Only when it starts"), ("1m", "Every minute"), ("5m", "Every 5 minutes"), ("1h", "Every hour"), ("1d", "Every day")];
pub const MODES: &[(&str, &str)] = &[("auto", "Update automatically"), ("ask", "Ask me first"), ("off", "Don't check")];

fn every_secs(v: &str) -> f64 {
    match v {
        "1m" => 60.0,
        "5m" => 300.0,
        "1h" => 3600.0,
        "1d" => 86400.0,
        _ => 0.0,
    }
}

pub fn repo() -> String {
    std::env::var("YT2VM_UPDATE_REPO").ok().filter(|s| s.contains('/')).unwrap_or_else(|| UPDATE_REPO.to_string())
}

/// One release that has a build for this platform.
#[derive(Clone, Debug)]
pub struct Info {
    pub tag: String,
    pub version: String,
    pub name: String,
    pub asset: String,
    pub url: String,
    pub size: u64,
    /// sha256 of the asset when GitHub reports it.
    pub digest: Option<String>,
    pub page: String,
    pub notes: String,
    pub prerelease: bool,
    pub same: bool,
    pub newer: bool,
    pub ahead: bool,
}

/// What the Updates page and the progress dialog show.
#[derive(Default)]
pub struct UpdState {
    pub status: (String, String),
    pub info: Option<Info>,
    pub last_check: f64,
    pub next_at: f64,
    pub running: bool,
    /// The "Updating To Version" dialog: (version, fraction, step text, failed).
    pub progress: Option<(String, f32, String, bool)>,
    /// "Ask me first": a found update waiting for a yes / no.
    pub prompt: Option<Info>,
    prompted_for: String,
    gen: u64,
}

pub static STATE: Lazy<Mutex<UpdState>> = Lazy::new(|| {
    Mutex::new(UpdState { status: ("Not checked yet.".into(), "faint".into()), ..Default::default() })
});

fn set_status(text: &str, role: &str) {
    STATE.lock().status = (text.to_string(), role.to_string());
    crate::ui::poke();
}

fn progress(ver: &str, f: f32, text: &str, fail: bool) {
    STATE.lock().progress = Some((ver.to_string(), f, text.to_string(), fail));
    crate::ui::poke();
}

/// `_version_tuple`: "v2.5.0-rust" -> [2, 5, 0].
pub fn version_tuple(v: &str) -> Vec<u64> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let end = v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len());
    v[..end].split('.').filter(|p| !p.is_empty()).map(|p| p.parse().unwrap_or(0)).collect()
}

fn cmp_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (version_tuple(a), version_tuple(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x.cmp(&y)
}

/// The asset of a release that fits this OS.
fn asset_fits(name: &str) -> bool {
    let n = name.to_lowercase();
    if cfg!(windows) {
        n.ends_with(".exe")
    } else if cfg!(target_os = "linux") {
        n.contains("linux") && (n.ends_with(".tar.gz") || n.ends_with(".tgz"))
    } else {
        false
    }
}

/// Where the program lives, read once at start: after the running file is renamed to its backup,
/// `current_exe()` reports the backup's name on both Windows and Linux.
static EXE: Lazy<Option<PathBuf>> = Lazy::new(|| {
    let p = std::env::current_exe().ok()?;
    // canonicalize resolves symlinks on Linux; on Windows it only adds the extended-length path prefix
    if cfg!(windows) { Some(p) } else { Some(std::fs::canonicalize(&p).unwrap_or(p)) }
});

fn exe_path() -> Result<PathBuf, String> {
    EXE.clone().ok_or_else(|| "can't find the running program".to_string())
}

/// `_restart_app`, but always starts the file at the program's original path (the new version).
fn restart_into(app: &App) {
    app.save_settings();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let Ok(target) = exe_path() else { return app.restart_app() };
    let args: Vec<String> = std::env::args().skip(1).filter(|a| a.starts_with("--multistream")).collect();
    match std::process::Command::new(&target).args(&args).spawn() {
        Ok(_) => {
            crate::logging::out_flush(std::time::Duration::from_millis(500));
            crate::crash::hard_exit(0);
        }
        Err(e) => app.log("[system]", &format!("[error] restart: {e}"), "err"),
    }
}

/// `update_supported`: (true, "") when this copy can replace itself, otherwise (false, why).
pub fn supported() -> (bool, String) {
    if !cfg!(windows) && !cfg!(target_os = "linux") {
        return (false, "there are no builds for this system on GitHub".into());
    }
    let Ok(exe) = exe_path() else { return (false, "can't find the running program".into()) };
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let probe = dir.join(format!(".yt2vm-update-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"x") {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            (true, String::new())
        }
        Err(_) => (false, format!("no permission to write {}", dir.display())),
    }
}

fn sha256_file(p: &Path) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(format!("{:x}", h.finalize()))
}

static AGENT: Lazy<ureq::Agent> = Lazy::new(|| ureq::AgentBuilder::new().try_proxy_from_env(true).timeout_connect(std::time::Duration::from_secs(20)).build());
static ETAG: Lazy<Mutex<Option<(String, Value)>>> = Lazy::new(|| Mutex::new(None));

fn releases_json() -> Result<Value, String> {
    let url = format!("https://api.github.com/repos/{}/releases?per_page=20", repo());
    let mut req = AGENT
        .get(&url)
        .timeout(std::time::Duration::from_secs(40))
        .set("User-Agent", &format!("YT2VM/{VERSION} updater"))
        .set("Accept", "application/vnd.github+json");
    let cached = ETAG.lock().clone();
    if let Some((tag, _)) = &cached {
        req = req.set("If-None-Match", tag);
    }
    match req.call() {
        Ok(r) if r.status() == 304 => cached.map(|c| c.1).ok_or_else(|| "empty answer from GitHub".into()),
        Ok(r) => {
            let etag = r.header("ETag").map(str::to_string);
            let v: Value = r.into_json().map_err(|e| e.to_string())?;
            if let Some(t) = etag {
                *ETAG.lock() = Some((t, v.clone()));
            }
            Ok(v)
        }
        Err(ureq::Error::Status(304, _)) => cached.map(|c| c.1).ok_or_else(|| "empty answer from GitHub".into()),
        Err(ureq::Error::Status(404, _)) => Err(format!("github.com/{} has no releases", repo())),
        Err(ureq::Error::Status(c, _)) => Err(format!("GitHub answered {c}")),
        Err(e) => Err(e.to_string()),
    }
}

/// `update_check`: compare this build with the newest release that has a build for this OS.
pub fn check(cfg_installed_digest: &str) -> Result<Option<Info>, String> {
    let v = releases_json()?;
    let mut best: Option<Info> = None;
    for r in v.as_array().cloned().unwrap_or_default() {
        if r["draft"].as_bool().unwrap_or(false) {
            continue;
        }
        let tag = r["tag_name"].as_str().unwrap_or("").to_string();
        if version_tuple(&tag).is_empty() {
            continue;
        }
        let Some(a) = r["assets"].as_array().and_then(|a| a.iter().find(|a| asset_fits(a["name"].as_str().unwrap_or("")))) else {
            continue;
        };
        let ver = tag.trim_start_matches(['v', 'V']).to_string();
        if best.as_ref().map(|b| cmp_versions(&ver, &b.version).is_gt()).unwrap_or(true) {
            best = Some(Info {
                tag: tag.clone(),
                version: ver,
                name: r["name"].as_str().unwrap_or(&tag).to_string(),
                asset: a["name"].as_str().unwrap_or("").to_string(),
                url: a["browser_download_url"].as_str().unwrap_or("").to_string(),
                size: a["size"].as_u64().unwrap_or(0),
                digest: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(|d| d.to_lowercase()),
                page: r["html_url"].as_str().unwrap_or("").to_string(),
                notes: r["body"].as_str().unwrap_or("").to_string(),
                prerelease: r["prerelease"].as_bool().unwrap_or(false),
                same: false,
                newer: false,
                ahead: false,
            });
        }
    }
    let Some(mut info) = best else { return Ok(None) };
    let ord = cmp_versions(&info.version, VERSION);
    // Same version: it is only "the same" when the file matches too (the Python updater compares
    // hashes the same way). Windows can hash the running exe; the Linux build ships in a tarball,
    // so there the digest of the last installed tarball is remembered instead.
    let same_file = match &info.digest {
        None => true,
        Some(d) => d == cfg_installed_digest || exe_path().ok().and_then(|p| sha256_file(&p)).as_deref() == Some(d.as_str()),
    };
    info.same = ord.is_eq() && same_file;
    info.newer = !info.same && !ord.is_lt();
    info.ahead = ord.is_lt();
    Ok(Some(info))
}

fn download(info: &Info, ver: &str) -> Result<Vec<u8>, String> {
    if info.url.is_empty() {
        return Err("the release has no download link".into());
    }
    let r = AGENT
        .get(&info.url)
        .timeout(std::time::Duration::from_secs(600))
        .set("User-Agent", &format!("YT2VM/{VERSION} updater"))
        .call()
        .map_err(|e| e.to_string())?;
    let total = info.size.max(r.header("Content-Length").and_then(|s| s.parse().ok()).unwrap_or(0));
    if total > MAX_BYTES {
        return Err("the download is too large".into());
    }
    let mut rd = r.into_reader().take(MAX_BYTES + 1);
    let mut data = Vec::with_capacity(total as usize);
    let mut buf = vec![0u8; 1 << 16];
    let mut last = 0.0;
    loop {
        let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        if total > 0 && now_f() - last > 0.15 {
            last = now_f();
            let f = data.len() as f32 / total as f32;
            progress(ver, 0.05 + 0.5 * f.min(1.0), &format!("Downloading {} ({} / {} MB)", info.asset, data.len() / 1_048_576, total / 1_048_576), false);
        }
    }
    if data.len() as u64 > MAX_BYTES {
        return Err("the download is too large".into());
    }
    Ok(data)
}

/// `update_download`'s checks: the right size, the published sha256, and a real program inside.
fn verify(info: &Info, data: Vec<u8>) -> Result<Vec<u8>, String> {
    if info.size > 0 && data.len() as u64 != info.size {
        return Err(format!("the download is {} bytes, GitHub says {}", data.len(), info.size));
    }
    if let Some(d) = &info.digest {
        let got = format!("{:x}", Sha256::digest(&data));
        if &got != d {
            return Err("the download doesn't match GitHub's checksum".into());
        }
    }
    let bin = if cfg!(windows) {
        data
    } else {
        // the Linux tarball holds yt2vm/yt2vm
        let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(&data[..]));
        let mut found = None;
        for e in ar.entries().map_err(|e| format!("bad archive: {e}"))? {
            let mut e = e.map_err(|e| format!("bad archive: {e}"))?;
            let path = e.path().map(|p| p.to_path_buf()).unwrap_or_default();
            if e.header().entry_type().is_file() && path.file_name().and_then(|n| n.to_str()) == Some("yt2vm") {
                let mut v = Vec::new();
                e.read_to_end(&mut v).map_err(|e| e.to_string())?;
                found = Some(v);
                break;
            }
        }
        found.ok_or("the archive has no yt2vm program in it")?
    };
    let magic_ok = if cfg!(windows) { bin.starts_with(b"MZ") } else { bin.starts_with(b"\x7fELF") };
    if !magic_ok || bin.len() < 1_000_000 {
        return Err("the downloaded file isn't a YT2VM build".into());
    }
    let needle = b"YT2VM";
    if !bin.windows(needle.len()).any(|w| w == needle) {
        return Err("the downloaded file isn't YT2VM".into());
    }
    Ok(bin)
}

fn safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect()
}

fn with_suffix(p: &Path, sfx: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(sfx);
    PathBuf::from(s)
}

/// Put `new` where the running program is. The running file can be renamed on both Windows and
/// Linux, so: rename the running one to `backup`, write the new one next to it, move it in place.
fn swap_in(target: &Path, new: &[u8], backup: &Path) -> Result<(), String> {
    let tmp = with_suffix(target, ".update");
    std::fs::write(&tmp, new).map_err(|e| format!("can't write the new version: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    let _ = std::fs::remove_file(backup);
    std::fs::rename(target, backup).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("can't move the current version aside: {e}")
    })?;
    if let Err(e) = std::fs::rename(&tmp, target) {
        let _ = std::fs::rename(backup, target);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("can't put the new version in place: {e}"));
    }
    Ok(())
}

/// `update_install`: swap the new build in, keep the old one as `<exe>.bak-<version>`, arm the guard.
fn install(bin: &[u8], new_ver: &str) -> Result<PathBuf, String> {
    let (ok, why) = supported();
    if !ok {
        return Err(why);
    }
    let target = exe_path()?;
    let backup = with_suffix(&target, &format!(".bak-{}", safe(VERSION)));
    swap_in(&target, bin, &backup)?;
    let _ = std::fs::write(GUARD_FILE, json!({"backup": backup.to_string_lossy(), "version": new_ver, "boots": 0}).to_string());
    Ok(backup)
}

/// `_update_guard_check`: after an update, go back to the backup if the new build keeps dying
/// before it is up. Runs first thing in main().
pub fn guard_check() {
    Lazy::force(&EXE);
    if crate::paths::is_multistream() || !Path::new(GUARD_FILE).exists() {
        return;
    }
    let r = (|| -> Result<(), String> {
        let mut g: Value = serde_json::from_str(&std::fs::read_to_string(GUARD_FILE).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let boots = g["boots"].as_i64().unwrap_or(0) + 1;
        g["boots"] = json!(boots);
        let backup = PathBuf::from(g["backup"].as_str().unwrap_or(""));
        let ver = g["version"].as_str().unwrap_or("new").to_string();
        if boots >= 3 && backup.is_file() {
            let target = exe_path()?;
            let failed = with_suffix(&target, &format!(".failed-{}", safe(&ver)));
            let _ = std::fs::remove_file(&failed);
            std::fs::rename(&target, &failed).map_err(|e| e.to_string())?;
            std::fs::copy(&backup, &target).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(GUARD_FILE);
            plog("UPDATE", format!("version {ver} failed to start {} times - restored {}", boots - 1, backup.display()));
            let _ = std::fs::write(ROLLED_BACK_FILE, &ver);
            let args: Vec<String> = std::env::args().skip(1).collect();
            let _ = std::process::Command::new(&target).args(args).spawn();
            crate::crash::hard_exit(0);
        }
        std::fs::write(GUARD_FILE, g.to_string()).map_err(|e| e.to_string())
    })();
    if let Err(e) = r {
        trace("update_guard_check", &e);
    }
}

fn mode(app: &App) -> String {
    let m = app.cfg.read().str("update_mode", "auto").to_lowercase();
    if ["ask", "auto", "off"].contains(&m.as_str()) { m } else { "auto".into() }
}

pub fn every(app: &App) -> String {
    let v = app.cfg.read().str("update_every", "1h");
    if EVERY.iter().any(|(k, _)| *k == v) { v } else { "1h".into() }
}

pub fn update_mode(app: &App) -> String {
    mode(app)
}

/// `_update_schedule(first=True)`: what's-new toast, rolled-back note, first check, guard clear, then
/// the repeating checks. Only the first instance checks.
pub fn start(app: &Arc<App>) {
    if crate::paths::is_multistream() {
        return;
    }
    let seen = app.cfg.read().str("last_seen_version", "");
    if seen != VERSION {
        app.cfg.write().set("last_seen_version", VERSION);
        app.save_settings();
        if !seen.is_empty() {
            let a = app.clone();
            crate::logging::spawn("whats-new", move || {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                a.toast(&format!("Updated to YT2VM {VERSION} - see the Updates page for what's new"), "ok");
            });
        }
    }
    if let Ok(rv) = std::fs::read_to_string(ROLLED_BACK_FILE) {
        let rv = rv.trim().to_string();
        let _ = std::fs::remove_file(ROLLED_BACK_FILE);
        app.cfg.write().set("update_skip_version", rv.clone());
        app.save_settings();
        let a = app.clone();
        crate::logging::spawn("update-rolled-back", move || {
            std::thread::sleep(std::time::Duration::from_millis(2600));
            a.toast(&format!("Version {rv} kept crashing on start, so YT2VM went back to {VERSION}. Updates skip it until a newer one is out."), "warn");
        });
    }
    {
        // _update_guard_clear: 20 s after start this version counts as working.
        crate::logging::spawn("update-guard-clear", move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            if Path::new(GUARD_FILE).exists() && std::fs::remove_file(GUARD_FILE).is_ok() {
                plog("UPDATE", format!("version {VERSION} started fine - update guard cleared"));
            }
        });
    }
    if mode(app) == "off" {
        set_status("Update checks are off.", "faint");
    } else {
        let a = app.clone();
        crate::logging::spawn("update-first", move || {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            check_work(&a, false, true);
        });
    }
    reschedule(app);
}

/// `_update_reschedule`: (re)arm the repeating check on the picked interval.
pub fn reschedule(app: &Arc<App>) {
    if crate::paths::is_multistream() {
        return;
    }
    let secs = every_secs(&every(app));
    let gen = {
        let mut s = STATE.lock();
        s.gen += 1;
        if mode(app) == "off" || secs <= 0.0 {
            s.next_at = 0.0;
            return;
        }
        s.next_at = now_f() + secs;
        s.gen
    };
    let a = app.clone();
    crate::logging::spawn("update-timer", move || loop {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let (g, due) = {
            let s = STATE.lock();
            (s.gen, s.next_at)
        };
        if g != gen || !a.running.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        if due > 0.0 && now_f() >= due {
            if mode(&a) != "off" && !STATE.lock().running {
                let b = a.clone();
                a.run_bg("update-check", move || check_work(&b, false, false));
            }
            STATE.lock().next_at = now_f() + secs;
        }
    });
}

pub fn check_now(app: &Arc<App>) {
    set_status("Checking for updates...", "muted");
    let a = app.clone();
    app.run_bg("update-check", move || check_work(&a, true, false));
}

/// `_update_check_work`.
pub fn check_work(app: &Arc<App>, manual: bool, startup: bool) {
    let loud = manual || startup;
    let (ok, why) = supported();
    if !ok {
        set_status(&format!("Updates unavailable: {why}."), "faint");
        if loud {
            app.toast(&format!("Checked for updates: can't update this copy ({why})"), "warn");
        }
        return;
    }
    set_status("Checking for updates...", "muted");
    let installed = app.cfg.read().str("update_installed_digest", "");
    let res = check(&installed);
    STATE.lock().last_check = now_f();
    let stamp = chrono::Local::now().format("%H:%M").to_string();
    let info = match res {
        Err(e) => {
            plog("UPDATE", format!("check failed: {e}"));
            set_status("Couldn't check for updates - try again later.", "bad");
            if loud {
                app.toast("Checked for updates: couldn't reach GitHub", "bad");
            }
            return;
        }
        Ok(None) => {
            STATE.lock().info = None;
            set_status(&format!("No build for this system on GitHub yet (v{VERSION}, checked {stamp})."), "faint");
            if loud {
                app.toast("Checked for updates: no build for this system on GitHub yet", "info");
            }
            return;
        }
        Ok(Some(i)) => i,
    };
    if info.same {
        STATE.lock().info = None;
        set_status(&format!("You're up to date (v{VERSION}, checked {stamp})."), "ok");
        if loud {
            app.toast("Checked for updates: you are up to date!", "ok");
        }
        return;
    }
    if info.ahead {
        STATE.lock().info = None;
        set_status(&format!("This copy (v{VERSION}) is newer than GitHub (v{}), checked {stamp}.", info.version), "info");
        if loud {
            app.toast(&format!("Checked for updates: you are ahead of GitHub (v{VERSION}, GitHub has v{})", info.version), "info");
        }
        return;
    }
    if app.cfg.read().str("update_skip_version", "") == info.version {
        set_status(&format!("Skipping v{} on GitHub - it crashed on start before (checked {stamp}).", info.version), "warn");
        if loud {
            app.toast(&format!("Checked for updates: skipping v{}, it crashed on start before", info.version), "warn");
        }
        return;
    }
    plog("UPDATE", format!("GitHub has v{} ({}), running v{VERSION}", info.version, info.asset));
    set_status(&format!("Version {} is on GitHub.", info.version), "warn");
    let m = mode(app);
    let mut s = STATE.lock();
    s.info = Some(info.clone());
    if m == "auto" || manual {
        drop(s);
        install_now(app);
    } else {
        let key = format!("{}{}", info.version, info.digest.clone().unwrap_or_default());
        if s.prompted_for != key {
            s.prompted_for = key;
            s.prompt = Some(info);
            drop(s);
            crate::ui::poke();
        }
    }
}

/// `update_install_now` / `_update_auto_run`: waits while the VM is reverting or switching (up to 5 min).
pub fn install_now(app: &Arc<App>) {
    let Some(info) = STATE.lock().info.clone() else { return };
    {
        let mut s = STATE.lock();
        if s.running {
            return;
        }
        s.running = true;
        s.prompt = None;
    }
    let a = app.clone();
    app.run_bg("update-install", move || {
        for _ in 0..30 {
            let busy = {
                let st = a.st.lock();
                st.vm_maintenance || st.switching_vm
            };
            if !busy {
                break;
            }
            progress(&info.version, 0.02, "Waiting for the VM to finish what it's doing...", false);
            std::thread::sleep(std::time::Duration::from_secs(10));
        }
        install_work(&a, &info);
    });
}

/// `_update_install_work`.
fn install_work(app: &Arc<App>, info: &Info) {
    let v = info.version.clone();
    progress(&v, 0.05, &format!("Downloading {}...", info.asset), false);
    let r = (|| -> Result<PathBuf, String> {
        let data = download(info, &v)?;
        progress(&v, 0.6, "Checking the new file...", false);
        let bin = verify(info, data)?;
        std::thread::sleep(std::time::Duration::from_millis(300));
        progress(&v, 0.75, "Backing up the current version...", false);
        let backup = install(&bin, &v)?;
        std::thread::sleep(std::time::Duration::from_millis(300));
        progress(&v, 0.9, "Installed. Saving settings...", false);
        {
            let mut c = app.cfg.write();
            c.set("last_seen_version", VERSION);
            c.set("update_installed_digest", info.digest.clone().unwrap_or_default());
        }
        app.save_settings();
        Ok(backup)
    })();
    match r {
        Err(e) => {
            plog("UPDATE", format!("update to v{v} failed: {e}"));
            console_log("ERROR", &format!("update to v{v} failed: {e}"));
            STATE.lock().running = false;
            set_status(&format!("Update failed: {e}"), "bad");
            progress(&v, 1.0, &format!("Update failed: {e}"), true);
        }
        Ok(backup) => {
            plog("UPDATE", format!("installed v{v} - old version kept as {}", backup.display()));
            STATE.lock().info = None;
            set_status(&format!("Version {v} installed, restarting..."), "ok");
            progress(&v, 1.0, "Restarting YT2VM...", false);
            std::thread::sleep(std::time::Duration::from_secs(1));
            restart_into(app);
        }
    }
}

/// Newest `<exe>.bak-*` next to the program.
pub fn newest_backup() -> Option<PathBuf> {
    let target = exe_path().ok()?;
    let dir = target.parent()?;
    let base = format!("{}.bak-", target.file_name()?.to_string_lossy());
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&base) && !e.file_name().to_string_lossy().ends_with("-undone"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

/// `_update_restore_backup` (after the user said yes): current build -> `.bak-undone`, backup in place, restart.
pub fn restore_backup(app: &Arc<App>) -> Result<(), String> {
    let bak = newest_backup().ok_or("There's no backup from an earlier update.")?;
    let target = exe_path()?;
    let data = std::fs::read(&bak).map_err(|e| format!("Restore failed: {e}"))?;
    swap_in(&target, &data, &with_suffix(&target, ".bak-undone")).map_err(|e| format!("Restore failed: {e}"))?;
    restart_into(app);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(version_tuple("v2.5.0-rust"), vec![2, 5, 0]);
        assert_eq!(version_tuple("2.10"), vec![2, 10]);
        assert!(cmp_versions("v2.5.1-rust", "2.5.0").is_gt());
        assert!(cmp_versions("2.5", "2.5.0").is_eq());
        assert!(cmp_versions("v2.4.9", "2.5.0").is_lt());
    }

    #[test]
    fn assets() {
        if cfg!(windows) {
            assert!(asset_fits("yt2vm.exe"));
            assert!(!asset_fits("yt2vm-linux-x86_64.tar.gz"));
        } else {
            assert!(asset_fits("yt2vm-linux-x86_64.tar.gz"));
            assert!(!asset_fits("yt2vm.exe"));
        }
    }
}
