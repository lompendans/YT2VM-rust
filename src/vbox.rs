//! VirtualBox / vmrun discovery and VBoxManage helpers.
//! Port of find_vmrun, run_vbox, is_vbox_lock_error, _active_backend,
//! resolve_vbox_path, get_all_vbox_vms, get_vbox_snapshots.

use crate::logging::{console_log, dbg, dbg_run, plog, plog_verbose, run_capture, RunResult, DEBUG_ON};
use crate::paths;
use once_cell::sync::Lazy;
use parking_lot::{Mutex, RwLock};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const VBOX_PATHS: &[&str] = &[
    r"C:\Program Files\Oracle\VirtualBox\VBoxManage.exe",
    r"C:\Program Files (x86)\Oracle\VirtualBox\VBoxManage.exe",
    r"D:\Program Files\Oracle\VirtualBox\VBoxManage.exe",
    r"E:\Program Files\Oracle\VirtualBox\VBoxManage.exe",
    "/Applications/VirtualBox.app/Contents/MacOS/VBoxManage",
    "/usr/bin/VBoxManage",
    "/usr/local/bin/VBoxManage",
    "/opt/VirtualBox/VBoxManage",
    "VBoxManage",
];

const VMRUN_PATHS: &[&str] = &[
    r"C:\Program Files (x86)\VMware\VMware Workstation\vmrun.exe",
    r"C:\Program Files\VMware\VMware Workstation\vmrun.exe",
    r"D:\Program Files (x86)\VMware\VMware Workstation\vmrun.exe",
    r"E:\Program Files (x86)\VMware\VMware Workstation\vmrun.exe",
    "/Applications/VMware Fusion.app/Contents/Library/vmrun",
    "/usr/bin/vmrun",
    "/usr/local/bin/vmrun",
    "/opt/vmware/bin/vmrun",
];

/// Mutable globals from the Python module.
pub struct Globals {
    pub vm_name: String,
    pub keyboard_layout: String,
    pub vbox_manage_cmd: String,
    pub vbox_how: String,
    /// Python `_rb`: the running backend ("" until the app sets it).
    pub backend: String,
}

pub static G: Lazy<RwLock<Globals>> = Lazy::new(|| {
    let (cmd, how) = initial_vbox();
    RwLock::new(Globals {
        vm_name: String::new(),
        keyboard_layout: "US".into(),
        vbox_manage_cmd: cmd,
        vbox_how: how,
        backend: String::new(),
    })
});

pub fn vm_name() -> String { G.read().vm_name.clone() }
pub fn keyboard_layout() -> String { G.read().keyboard_layout.clone() }
pub fn vbox_manage_cmd() -> String { G.read().vbox_manage_cmd.clone() }

fn which(name: &str) -> Option<String> {
    which::which(name).ok().map(|p| p.to_string_lossy().into_owned())
}

fn initial_vbox() -> (String, String) {
    if let Some(w) = which("VBoxManage").or_else(|| which("vboxmanage")) {
        return (w, "PATH".into());
    }
    for p in VBOX_PATHS {
        if Path::new(p).exists() {
            return (p.to_string(), "known location".into());
        }
    }
    ("VBoxManage".into(), "not found".into())
}

pub fn find_vmrun() -> String {
    for p in VMRUN_PATHS {
        if Path::new(p).exists() {
            return p.to_string();
        }
    }
    which("vmrun").unwrap_or_else(|| VMRUN_PATHS[0].to_string())
}

pub fn active_backend() -> String {
    let rb = G.read().backend.clone();
    if !rb.is_empty() {
        return rb;
    }
    if let Ok(s) = std::fs::read_to_string(paths::settings_file()) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
            return v.get("backend").and_then(|b| b.as_str()).unwrap_or("virtualbox").to_lowercase();
        }
    }
    "virtualbox".into()
}

pub fn resolve_vbox_path(preferred: &str) -> (String, &'static str) {
    if !preferred.is_empty() && (Path::new(preferred).exists() || which(preferred).is_some()) {
        return (preferred.to_string(), "configured");
    }
    if let Some(w) = which("VBoxManage").or_else(|| which("vboxmanage")) {
        return (w, "PATH");
    }
    for p in VBOX_PATHS {
        if Path::new(p).exists() {
            return (p.to_string(), "known location");
        }
    }
    ("VBoxManage".into(), "not found")
}

pub fn is_vbox_lock_error(txt: &str) -> bool {
    let t = txt.to_lowercase();
    [
        "is already locked", "already locked by a session", "vbox_e_invalid_object_state", "0x80bb0007",
        "locked for a session", "session is locked", "the machine is not mutable", "vbox_e_object_in_use",
        "0x80bb000c", "a session for the machine", "cannot lock", "e_accessdenied while ", "already has a lock",
    ]
    .iter()
    .any(|m| t.contains(m))
}

static VMW_WARNED: AtomicBool = AtomicBool::new(false);
/// Python `_vlk`: the last VBoxManage call failed with a session lock error.
pub static LAST_LOCK_ERR: AtomicBool = AtomicBool::new(false);
/// Python `_vle`: the last VM listing error.
pub static LAST_LIST_ERR: Lazy<Mutex<String>> = Lazy::new(Default::default);
static SNAP_WARNED: Lazy<Mutex<HashSet<String>>> = Lazy::new(Default::default);

pub fn run_vbox(args: &[&str], timeout_s: u64) -> Option<RunResult> {
    if active_backend() == "vmware" {
        return None;
    }
    let cmd = vbox_manage_cmd();
    if resolve_vbox_path(&cmd).1 == "not found" {
        if !VMW_WARNED.swap(true, Ordering::SeqCst) {
            dbg("vbox", "VBoxManage not installed - VirtualBox commands are disabled");
        }
        return None;
    }
    let desc: String = args.join(" ").chars().take(140).collect();
    let mut full = vec![cmd];
    full.extend(args.iter().map(|s| s.to_string()));
    let t0 = Instant::now();
    let to = Duration::from_secs(timeout_s);
    let r = if *DEBUG_ON { dbg_run("vbox", &full, to) } else { run_capture(&full, to) };
    let el = t0.elapsed().as_secs_f64();
    match &r {
        None => plog("VBOX", format!("VBoxManage {desc} gave no result after {el:.1}s (timeout {timeout_s}s or not runnable)")),
        Some(r) if el > 5.0 => plog("VBOX", format!("SLOW VBoxManage {desc} took {el:.1}s rc={}", r.code)),
        Some(r) if r.code != 0 => {
            let e: String = r.stderr.trim().chars().take(160).collect();
            plog("VBOX", format!("VBoxManage {desc} rc={} {:.0}ms err={e:?}", r.code, el * 1000.0))
        }
        Some(_) => plog_verbose("VBOX", format!("VBoxManage {desc} ok {:.0}ms", el * 1000.0)),
    }
    if let Some(r) = &r {
        LAST_LOCK_ERR.store(is_vbox_lock_error(&r.stderr) || is_vbox_lock_error(&r.stdout), Ordering::SeqCst);
    }
    r
}

pub fn get_all_vbox_vms(vbox_path: &str, quiet: bool) -> Vec<String> {
    let mut vms = Vec::new();
    if active_backend() == "vmware" {
        LAST_LIST_ERR.lock().clear();
        return vms;
    }
    let (path, how) = resolve_vbox_path(vbox_path);
    dbg("vmfinder", &format!("listing vms using {path:?} (found via {how})"));
    let set_err = |e: String| {
        dbg("vmfinder", &e);
        *LAST_LIST_ERR.lock() = e;
    };
    if how == "not found" {
        let e = "VBoxManage not found. Install VirtualBox, or set the path on the VM Config page.".to_string();
        set_err(e.clone());
        if !quiet {
            console_log("ERROR", &e);
        }
        return vms;
    }
    match run_capture(&[path.clone(), "list".into(), "vms".into()], Duration::from_secs(20)) {
        None => {
            let e = "VBoxManage timed out (VBoxSVC may be starting or hung).".to_string();
            set_err(e.clone());
            if !quiet {
                console_log("ERROR", &e);
            }
        }
        Some(res) => {
            dbg("vmfinder", &format!("rc={} stdout={}b stderr={}", res.code, res.stdout.len(),
                res.stderr.trim().chars().take(120).collect::<String>()));
            if res.code != 0 {
                let e = if res.stderr.trim().is_empty() { format!("VBoxManage exited {}", res.code) } else { res.stderr.trim().to_string() };
                if !quiet {
                    console_log("ERROR", &format!("vm list failed: {}", e.chars().take(160).collect::<String>()));
                }
                *LAST_LIST_ERR.lock() = e;
                return vms;
            }
            for line in res.stdout.lines() {
                if let Some(name) = line.split('"').nth(1) {
                    if !name.is_empty() {
                        vms.push(name.to_string());
                    }
                }
            }
            *LAST_LIST_ERR.lock() = if vms.is_empty() { "VirtualBox reported no VMs on this machine.".into() } else { String::new() };
            dbg("vmfinder", &format!("found {} vm(s): {vms:?}", vms.len()));
            if vms.is_empty() && !quiet {
                console_log("SYSTEM", "no virtualbox vms found - create one in VirtualBox first.");
            }
        }
    }
    vms
}

pub fn get_vbox_snapshots(vbox_path: &str, vm: &str) -> Vec<String> {
    let mut snaps = Vec::new();
    if vm.is_empty() || active_backend() == "vmware" {
        return snaps;
    }
    let (path, how) = resolve_vbox_path(vbox_path);
    let warn_once = |key: String, msg: String| {
        if SNAP_WARNED.lock().insert(key) {
            dbg("snapshots", &msg);
        }
    };
    if how == "not found" {
        warn_once("nopath".into(), "VBoxManage not installed - skipping snapshot lookups".into());
        return snaps;
    }
    let Some(res) = run_capture(&[path, "snapshot".into(), vm.into(), "list".into()], Duration::from_secs(20)) else {
        warn_once(format!("to:{vm}"), format!("timeout listing snapshots for {vm}"));
        return snaps;
    };
    if res.code != 0 {
        let err = res.stderr.trim().to_string();
        if !err.to_lowercase().contains("does not have any snapshots") {
            warn_once(format!("rc:{vm}"), format!("list failed for {vm}: {}", err.chars().take(140).collect::<String>()));
        }
        return snaps;
    }
    for line in res.stdout.lines() {
        if line.contains("Name:") && line.contains("(UUID:") {
            let part = line.splitn(2, "Name:").nth(1).unwrap_or("").split("(UUID:").next().unwrap_or("").trim();
            if !part.is_empty() {
                snaps.push(part.to_string());
            }
        }
    }
    SNAP_WARNED.lock().remove(&format!("err:{vm}"));
    dbg("snapshots", &format!("{vm}: {} snapshot(s) {snaps:?}", snaps.len()));
    snaps
}

/// Module start-up: pick the default VM like the Python globals do.
pub fn init_default_vm() -> Vec<String> {
    let startup_backend = std::fs::read_to_string(paths::settings_file())
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("backend").and_then(|b| b.as_str()).map(|s| s.to_lowercase()))
        .unwrap_or_else(|| "virtualbox".into());
    let vms = if startup_backend != "vmware" { get_all_vbox_vms(&vbox_manage_cmd(), true) } else { vec![] };
    let id = *paths::INSTANCE_ID as usize;
    let name = if vms.is_empty() {
        "Windows10ChatVm".to_string()
    } else if vms.len() >= id {
        vms[id - 1].clone()
    } else {
        vms[0].clone()
    };
    G.write().vm_name = name;
    vms
}
