//! VMware backend: vmrun for power/snapshots, VNC for input. Port of VMwareController,
//! parse_combo_keys, _vkm, the VNC password file, get_local_ipv4, kill_vnc_squatters,
//! pick_free_vnc_port, build_vnc_translation and vnc_char_for.

use crate::keyboard::{is_dead_key, TABLES};
use crate::logging::{console_log, dbg, dbg_err, plog, plog_verbose, run_capture, trace, RunResult};
use crate::rfb::RfbClient;
use crate::state::now_f;
use once_cell::sync::Lazy;
use parking_lot::{Mutex, ReentrantMutex, RwLock};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// yt2vm.py `_vkm`: key name -> keysym character.
pub static VKM: Lazy<HashMap<String, String>> = Lazy::new(|| {
    let c = |n: u32| char::from_u32(n).unwrap().to_string();
    let mut m: HashMap<String, String> = [
        ("esc", 0xff1b), ("escape", 0xff1b), ("tab", 0xff09), ("enter", 0xff0d), ("return", 0xff0d),
        ("space", 0x20), ("backspace", 0xff08), ("delete", 0xffff), ("del", 0xffff), ("insert", 0xff63),
        ("ins", 0xff63), ("home", 0xff50), ("end", 0xff57), ("pageup", 0xff55), ("pgup", 0xff55),
        ("pagedown", 0xff56), ("pgdn", 0xff56), ("ctrl", 0xffe3), ("control", 0xffe3), ("lctrl", 0xffe3),
        ("rctrl", 0xffe4), ("alt", 0xffe9), ("lalt", 0xffe9), ("ralt", 0xffea), ("shift", 0xffe1),
        ("lshift", 0xffe1), ("rshift", 0xffe2), ("capslock", 0xffe5), ("win", 0xffeb), ("super", 0xffeb),
        ("windows", 0xffeb), ("lwin", 0xffeb), ("rwin", 0xffec), ("cmd", 0xffeb), ("menu", 0xff67),
        ("up", 0xff52), ("down", 0xff54), ("left", 0xff51), ("right", 0xff53), ("printscreen", 0xff61),
        ("pause", 0xff13),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), c(*v)))
    .collect();
    for i in 1..=12u32 {
        m.insert(format!("f{i}"), c(0xffbd + i));
    }
    for ch in "abcdefghijklmnopqrstuvwxyz0123456789".chars() {
        m.insert(ch.to_string(), ch.to_string());
    }
    m
});

pub fn vkm(name: &str) -> String {
    VKM.get(name).cloned().unwrap_or_else(|| name.to_string())
}

pub fn parse_combo_keys(args: &str) -> Vec<String> {
    let text = args.trim().to_lowercase();
    if text.is_empty() {
        return vec![];
    }
    if text.contains(' ') || text.contains('+') {
        return text.replace('+', " ").split_whitespace().map(String::from).collect();
    }
    let mut known: Vec<&String> = VKM.keys().collect();
    // Python: sorted(keys, key=len, reverse=True) is stable over dict order; ties don't
    // matter here because two different keys of one length can't both prefix-match.
    known.sort_by_key(|k| std::cmp::Reverse(k.chars().count()));
    let chars: Vec<char> = text.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    'outer: while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        for k in &known {
            if rest.starts_with(k.as_str()) {
                out.push((*k).clone());
                i += k.chars().count();
                continue 'outer;
            }
        }
        out.push(rest);
        break;
    }
    out
}

pub const VNC_PASS_FILE: &str = "vncpass.txt";

pub fn load_saved_vnc_pass() -> Vec<String> {
    let mut out: Vec<String> = vec![];
    if let Ok(s) = std::fs::read_to_string(VNC_PASS_FILE) {
        for ln in s.split('\n') {
            let ln = ln.trim_end_matches('\n');
            // Python reads lines with their \r (text mode strips \r\n on Windows)
            let ln = ln.strip_suffix('\r').unwrap_or(ln);
            if !ln.is_empty() && !out.iter().any(|o| o == ln) {
                out.push(ln.to_string());
            }
        }
    }
    out
}

pub fn save_vnc_pass(pw: &str) {
    let mut existing = load_saved_vnc_pass();
    existing.retain(|e| e != pw);
    existing.insert(0, pw.to_string());
    existing.truncate(10);
    match std::fs::write(VNC_PASS_FILE, existing.join("\n") + "\n") {
        Ok(()) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(VNC_PASS_FILE, std::fs::Permissions::from_mode(0o600));
            }
            dbg("vnc", &format!("saved working vnc password to {VNC_PASS_FILE} (owner-only)"));
        }
        Err(e) => dbg_err("vnc", "could not save vnc password", Some(&e)),
    }
}

static LOCAL_IP: Lazy<Mutex<(Option<String>, f64)>> = Lazy::new(|| Mutex::new((None, 0.0)));

fn ipv4_in(line: &str) -> Option<String> {
    static RE: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})").unwrap());
    RE.captures(line.rsplit(':').next().unwrap_or("")).map(|c| c[1].to_string())
}

pub fn get_local_ipv4(prefer_adapter: &str, force: bool) -> Option<String> {
    {
        let c = LOCAL_IP.lock();
        if !force && c.0.is_some() && now_f() - c.1 < 120.0 {
            return c.0.clone();
        }
    }
    let mut ip: Option<String> = None;
    if cfg!(windows) {
        if let Some(r) = run_capture(&["ipconfig".to_string()], Duration::from_secs(12)) {
            let mut sections: Vec<(String, Vec<String>)> = vec![];
            for line in r.stdout.lines() {
                if !line.trim().is_empty() && !line.starts_with(' ') {
                    sections.push((line.trim().trim_end_matches(':').to_string(), vec![]));
                } else if let Some(s) = sections.last_mut() {
                    s.1.push(line.to_string());
                }
            }
            let ipv4_of = |lines: &[String]| {
                lines.iter().find_map(|ln| {
                    let low = ln.to_lowercase();
                    if !low.contains("ipv4") || (!low.contains("address") && !low.contains("adresse")) {
                        return None;
                    }
                    ipv4_in(ln)
                })
            };
            let is_virtual = |name: &str| {
                let n = name.to_lowercase();
                ["vmnet", "vmware", "virtualbox", "hyper-v", "loopback", "bluetooth", "vethernet", "docker", "tap-", "tailscale", "zerotier", "wsl"]
                    .iter()
                    .any(|v| n.contains(v))
            };
            let target = format!("ethernet adapter {prefer_adapter}").to_lowercase();
            for (name, lines) in &sections {
                if name.to_lowercase() == target && !is_virtual(name) {
                    if let Some(c) = ipv4_of(lines) {
                        dbg("net", &format!("local ip {c} from '{name}'"));
                        ip = Some(c);
                        break;
                    }
                }
            }
            if ip.is_none() {
                for (name, lines) in &sections {
                    if name.to_lowercase().starts_with("ethernet adapter") && !is_virtual(name) {
                        if let Some(c) = ipv4_of(lines).filter(|c| !c.starts_with("169.254")) {
                            dbg("net", &format!("local ip {c} from '{name}'"));
                            ip = Some(c);
                            break;
                        }
                    }
                }
            }
            if ip.is_none() {
                for (name, lines) in &sections {
                    if is_virtual(name) {
                        continue;
                    }
                    if let Some(c) = ipv4_of(lines).filter(|c| !c.starts_with("169.254") && c != "127.0.0.1") {
                        dbg("net", &format!("local ip {c} from '{name}'"));
                        ip = Some(c);
                        break;
                    }
                }
            }
        } else {
            dbg("net", "ipconfig parse failed");
        }
    }
    if ip.is_none() {
        ip = std::net::UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| {
                s.connect("8.8.8.8:80")?;
                s.local_addr()
            })
            .ok()
            .map(|a| a.ip().to_string());
        if let Some(i) = &ip {
            dbg("net", &format!("local ip {i} via socket fallback"));
        }
    }
    *LOCAL_IP.lock() = (ip.clone(), now_f());
    ip
}

pub fn tcp_listening(host: &str, port: u16, timeout: f64) -> bool {
    use std::net::ToSocketAddrs;
    match (host, port).to_socket_addrs() {
        Ok(addrs) => addrs.take(2).any(|a| std::net::TcpStream::connect_timeout(&a, Duration::from_secs_f64(timeout)).is_ok()),
        Err(_) => false,
    }
}

const VNC_SQUAT_PROCS: &[&str] = &["tvnserver.exe", "tvnviewer.exe", "winvnc.exe", "winvnc4.exe", "vncserver.exe", "vncserverui.exe", "vncviewer.exe", "x11vnc", "tigervncserver", "Xtightvnc"];
const VNC_SQUAT_SVCS: &[&str] = &["tvnserver", "uvnc_service", "vncserver", "RealVNC Server"];

fn run(args: &[&str], secs: u64) -> Option<RunResult> {
    run_capture(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Duration::from_secs(secs))
}

/// Stop host VNC servers (TightVNC & co) that hold the port VMware wants.
pub fn kill_vnc_squatters(reason: &str) -> Vec<String> {
    let mut killed = vec![];
    if cfg!(windows) {
        for svc in VNC_SQUAT_SVCS {
            if run(&["sc", "stop", svc], 12).map(|r| r.code == 0).unwrap_or(false) {
                killed.push(format!("service:{svc}"));
                dbg("vnc", &format!("stopped service {svc}"));
            }
        }
        for p in VNC_SQUAT_PROCS.iter().filter(|p| p.to_lowercase().ends_with(".exe")) {
            if run(&["taskkill", "/F", "/T", "/IM", p], 12).map(|r| r.code == 0).unwrap_or(false) {
                killed.push(p.to_string());
                dbg("vnc", &format!("killed {p}"));
            }
        }
    } else {
        for p in VNC_SQUAT_PROCS {
            let name = if p.to_lowercase().ends_with(".exe") { &p[..p.len() - 4] } else { p };
            if run(&["pkill", "-f", name], 10).map(|r| r.code == 0).unwrap_or(false) {
                killed.push(name.to_string());
                dbg("vnc", &format!("killed {name}"));
            }
        }
    }
    if !killed.is_empty() {
        console_log("SYSTEM", &format!("stopped host VNC server(s): {}{}", killed.join(", "), if reason.is_empty() { String::new() } else { format!(" ({reason})") }));
        std::thread::sleep(Duration::from_secs_f64(1.2));
    }
    killed
}

pub fn pick_free_vnc_port(start: u16, end: u16, host: &str) -> u16 {
    (start..=end).find(|p| !tcp_listening(host, *p, 0.4)).unwrap_or(start)
}

pub fn vnc_port_conflict(port: u16, host: &str) -> bool {
    tcp_listening(host, port, 0.4)
}

/// (US base character, needs shift, needs altgr); base None = no key for it on a US keyboard.
pub type VncKey = (Option<String>, bool, bool);

static VNC_TRANS: Lazy<Mutex<HashMap<String, Arc<HashMap<String, VncKey>>>>> = Lazy::new(Default::default);

pub fn build_vnc_translation(layout: &str) -> Arc<HashMap<String, VncKey>> {
    let layout = if layout.is_empty() { "US".to_string() } else { layout.to_uppercase() };
    if let Some(t) = VNC_TRANS.lock().get(&layout) {
        return t.clone();
    }
    let mut table = HashMap::new();
    if let (Some(tgt), Some(us)) = (TABLES.layouts.get(&layout), TABLES.layouts.get("US")) {
        let us_base: HashMap<&Vec<u32>, &String> = us.get("noshift").map(|m| m.iter().map(|(ch, c)| (c, ch)).collect()).unwrap_or_default();
        for (level, shift, altgr) in [("noshift", false, false), ("shift", true, false), ("altgr", false, true)] {
            if let Some(m) = tgt.get(level) {
                for (ch, codes) in m {
                    let v = match us_base.get(codes) {
                        Some(b) => (Some((*b).clone()), shift, altgr),
                        None => (None, false, false),
                    };
                    table.insert(ch.clone(), v);
                }
            }
        }
    }
    let t = Arc::new(table);
    VNC_TRANS.lock().insert(layout, t.clone());
    t
}

fn layout_can_type(ch: &str, layout: &str) -> bool {
    static CACHE: Lazy<Mutex<HashMap<String, HashSet<String>>>> = Lazy::new(Default::default);
    let key = layout.to_uppercase();
    let mut c = CACHE.lock();
    let set = c.entry(key.clone()).or_insert_with(|| {
        TABLES.layouts.get(&key).map(|t| ["noshift", "shift", "altgr"].iter().flat_map(|l| t.get(*l).into_iter().flat_map(|m| m.keys().cloned())).collect()).unwrap_or_default()
    });
    set.contains(ch)
}

/// Which US key (plus shift / altgr) types `ch` on a guest that uses `layout`.
pub fn vnc_char_for(ch: char, layout: &str) -> VncKey {
    let layout = if layout.is_empty() { "US".to_string() } else { layout.to_uppercase() };
    if layout == "TURKISH" {
        let pair = match ch {
            'I' => Some('\u{131}'),
            '\u{130}' => Some('i'),
            _ => None,
        };
        if let Some(p) = pair {
            let (base, _s, altgr) = vnc_char_for(p, &layout);
            return if base.is_some() { (base, true, altgr) } else { (None, false, false) };
        }
    }
    let lower: String = ch.to_lowercase().collect();
    if ch.is_alphabetic() && ch.is_uppercase() && lower != ch.to_string() {
        let mut lc = lower.chars();
        if let (Some(l), None) = (lc.next(), lc.next()) {
            let (base, _s, altgr) = vnc_char_for(l, &layout);
            return if base.is_some() { (base, true, altgr) } else { (None, false, false) };
        }
        return (None, false, false);
    }
    let s = ch.to_string();
    let t = build_vnc_translation(&layout);
    if let Some(v) = t.get(&s) {
        return v.clone();
    }
    if layout == "US" {
        return (Some(s), false, false);
    }
    if !layout_can_type(&s, &layout) {
        return (None, false, false);
    }
    (Some(s), false, false)
}

/// Asks the user for the VNC password (the window sets this; Python used simpledialog).
pub static VNC_PW_PROMPT: Lazy<RwLock<Option<Box<dyn Fn(&str, u16) -> Option<String> + Send + Sync>>>> = Lazy::new(|| RwLock::new(None));

pub struct VmwState {
    pub vmrun_path: String,
    pub vmx: String,
    pub host: String,
    pub port: u16,
    pub password: String,
    pub keymap: String,
    pub guest_layout: String,
    pub cfg: serde_json::Map<String, Value>,
    pub host_type: String,
    pub auto_kill_squatters: bool,
    pub client: Option<Arc<RfbClient>>,
    pub status: String,
    pub mx: i64,
    pub my: i64,
    pub pos_known: bool,
    pub fb: Option<(i64, i64)>,
    pub last_ok: f64,
    asking_pw: bool,
}

/// Python VMwareController. `lock` is the RLock that serializes VNC traffic; the state
/// lives in a RefCell behind it so nested calls (type_text -> _need -> connect) work.
pub struct VMwareController {
    lock: ReentrantMutex<RefCell<VmwState>>,
}

pub const MAX_TYPE: usize = 4000;

fn sleep(s: f64) {
    std::thread::sleep(Duration::from_secs_f64(s.max(0.0)));
}

fn normcase_abs(p: &str) -> String {
    let abs = std::path::absolute(p).map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|_| p.to_string());
    if cfg!(windows) { abs.replace('/', "\\").to_lowercase() } else { abs }
}

impl VMwareController {
    pub fn new(vmrun_path: &str, vmx: &str, host: &str, port: u16, password: &str, keymap: &str) -> Self {
        let vmrun = if vmrun_path.is_empty() { crate::vbox::find_vmrun() } else { vmrun_path.to_string() };
        VMwareController {
            lock: ReentrantMutex::new(RefCell::new(VmwState {
                vmrun_path: vmrun,
                vmx: vmx.into(),
                host: if host.is_empty() { "127.0.0.1".into() } else { host.into() },
                port: if port == 0 { 5900 } else { port },
                password: password.into(),
                keymap: if keymap == "us" || keymap == "dk" { keymap.into() } else { "us".into() },
                guest_layout: "US".into(),
                cfg: Default::default(),
                host_type: String::new(),
                auto_kill_squatters: true,
                client: None,
                status: "not connected".into(),
                mx: 0,
                my: 0,
                pos_known: false,
                fb: None,
                last_ok: 0.0,
                asking_pw: false,
            })),
        }
    }

    /// Run `f` with the state (holds the controller lock).
    pub fn with<R>(&self, f: impl FnOnce(&mut VmwState) -> R) -> R {
        let g = self.lock.lock();
        let mut s = g.borrow_mut();
        f(&mut s)
    }
    pub fn get<R>(&self, f: impl FnOnce(&VmwState) -> R) -> R {
        let g = self.lock.lock();
        let s = g.borrow();
        f(&s)
    }

    pub fn status(&self) -> String {
        self.get(|s| s.status.clone())
    }
    pub fn client(&self) -> Option<Arc<RfbClient>> {
        self.get(|s| s.client.clone())
    }
    fn set_status(&self, st: String) {
        self.with(|s| s.status = st);
    }
    fn touch(&self) {
        self.with(|s| s.last_ok = now_f());
    }

    fn host_type(&self) -> String {
        self.get(|s| {
            if !s.host_type.is_empty() {
                return s.host_type.clone();
            }
            if cfg!(target_os = "macos") {
                return "fusion".into();
            }
            if s.vmrun_path.to_lowercase().contains("player") { "player".into() } else { "ws".into() }
        })
    }

    pub fn vmrun(&self, args: &[&str], timeout: u64) -> Option<RunResult> {
        let mut desc = args.first().map(|s| s.to_string()).unwrap_or_default();
        if let Some(a) = args.get(1) {
            desc.push(' ');
            desc.push_str(&Path::new(a).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
        }
        let mut cmd = vec![self.get(|s| s.vmrun_path.clone()), "-T".into(), self.host_type()];
        cmd.extend(args.iter().map(|s| s.to_string()));
        let t0 = now_f();
        let r = run_capture(&cmd, Duration::from_secs(timeout));
        let Some(r) = r else {
            plog("VMRUN", format!("vmrun {desc} TIMED OUT after {timeout}s - VMware is hung or busy"));
            console_log("ERROR", &format!("vmrun {desc} timed out after {timeout}s"));
            return None;
        };
        let el = now_f() - t0;
        if el > 5.0 {
            plog("VMRUN", format!("SLOW vmrun {desc} took {el:.1}s rc={}", r.code));
        } else if r.code != 0 {
            let out: String = format!("{}{}", r.stdout, r.stderr).trim().chars().take(160).collect();
            plog("VMRUN", format!("vmrun {desc} rc={} {:.0}ms {out:?}", r.code, el * 1000.0));
        } else {
            plog_verbose("VMRUN", format!("vmrun {desc} ok {:.0}ms", el * 1000.0));
        }
        Some(r)
    }

    pub fn available(&self) -> bool {
        self.get(|s| !s.vmrun_path.is_empty() && Path::new(&s.vmrun_path).exists())
    }

    pub fn list_running(&self) -> Vec<String> {
        self.vmrun(&["list"], 25)
            .map(|r| r.stdout.lines().map(|l| l.trim().to_string()).filter(|l| l.to_lowercase().ends_with(".vmx")).collect())
            .unwrap_or_default()
    }

    pub fn is_running(&self) -> bool {
        let vmx = self.get(|s| s.vmx.clone());
        if vmx.is_empty() {
            return false;
        }
        let target = normcase_abs(&vmx);
        self.list_running().iter().any(|p| normcase_abs(p) == target)
    }

    pub fn start(&self, gui: bool) -> bool {
        self.ensure_vnc_in_vmx();
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["start", &vmx, if gui { "gui" } else { "nogui" }], 180).map(|r| r.code == 0).unwrap_or(false)
    }
    pub fn stop(&self, hard: bool) -> Option<RunResult> {
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["stop", &vmx, if hard { "hard" } else { "soft" }], 90)
    }
    pub fn reset(&self, hard: bool) -> Option<RunResult> {
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["reset", &vmx, if hard { "hard" } else { "soft" }], 90)
    }
    pub fn suspend(&self) -> Option<RunResult> {
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["suspend", &vmx], 90)
    }
    pub fn list_snapshots(&self) -> Vec<String> {
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["listSnapshots", &vmx], 40)
            .map(|r| r.stdout.lines().skip(1).map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
            .unwrap_or_default()
    }
    pub fn take_snapshot(&self, name: &str) -> Option<RunResult> {
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["snapshot", &vmx, name], 180)
    }
    pub fn revert_snapshot(&self, name: &str) -> Option<RunResult> {
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["revertToSnapshot", &vmx, name], 180)
    }
    pub fn delete_snapshot(&self, name: &str) -> Option<RunResult> {
        let vmx = self.get(|s| s.vmx.clone());
        self.vmrun(&["deleteSnapshot", &vmx, name], 120)
    }

    /// RemoteDisplay.vnc.* values in the .vmx (lowercase keys: enabled, port, keymap, password, key).
    pub fn read_vmx_vnc(&self) -> HashMap<&'static str, Option<String>> {
        let mut info: HashMap<&'static str, Option<String>> = ["enabled", "port", "keymap", "password", "key"].iter().map(|k| (*k, None)).collect();
        let vmx = self.get(|s| s.vmx.clone());
        if let Ok(b) = std::fs::read(&vmx) {
            for ln in String::from_utf8_lossy(&b).lines() {
                let Some((k, v)) = ln.split_once('=') else { continue };
                let k = k.trim().to_lowercase();
                let v = v.trim().trim_matches('"').to_string();
                let slot = match k.as_str() {
                    "remotedisplay.vnc.enabled" => "enabled",
                    "remotedisplay.vnc.port" => "port",
                    "remotedisplay.vnc.keymap" => "keymap",
                    "remotedisplay.vnc.password" => "password",
                    "remotedisplay.vnc.key" => "key",
                    _ => continue,
                };
                info.insert(slot, Some(v));
            }
        }
        info
    }

    pub fn resolve_port_conflict(&self, auto: bool) -> (bool, String) {
        if self.is_running() {
            return (false, "vm is running - cannot check safely".into());
        }
        let (host, port, auto_kill) = self.get(|s| (s.host.clone(), s.port, s.auto_kill_squatters));
        if !vnc_port_conflict(port, &host) {
            return (false, String::new());
        }
        let msg = format!("port {port} is already in use by another VNC server on this PC (TightVNC/RealVNC/UltraVNC usually take 5900)");
        if !auto {
            return (true, msg);
        }
        if auto_kill {
            let killed = kill_vnc_squatters(&format!("it was holding port {port}"));
            if !killed.is_empty() && !vnc_port_conflict(port, &host) {
                return (true, format!("stopped {} - port {port} is free now", killed.join(", ")));
            }
        }
        let newp = pick_free_vnc_port(5901.max(port.saturating_add(1)), 5920, &host);
        self.with(|s| s.port = newp);
        console_log("SYSTEM", &format!("{msg} - moving the VM's VNC to port {newp}."));
        dbg("vnc", &format!("port conflict on {port}, switched to {newp}"));
        (true, format!("{msg}. Moved this VM to port {newp}."))
    }

    pub fn ensure_vnc_in_vmx(&self) -> bool {
        let vmx = self.get(|s| s.vmx.clone());
        if vmx.is_empty() || !Path::new(&vmx).exists() {
            return false;
        }
        self.resolve_port_conflict(true);
        let mut pw = self.get(|s| s.password.clone());
        if pw.chars().count() > 8 {
            console_log("SYSTEM", "vnc passwords are limited to 8 characters - truncating.");
            pw = pw.chars().take(8).collect();
            self.with(|s| s.password = pw.clone());
        }
        let (port, keymap) = self.get(|s| (s.port, s.keymap.clone()));
        let mut want: Vec<(String, String)> = vec![
            ("RemoteDisplay.vnc.enabled".into(), "\"TRUE\"".into()),
            ("RemoteDisplay.vnc.port".into(), format!("\"{port}\"")),
            ("RemoteDisplay.vnc.keyMap".into(), "\"us\"".into()),
        ];
        if !pw.is_empty() {
            want.push(("RemoteDisplay.vnc.password".into(), format!("\"{pw}\"")));
        }
        let drop: HashSet<&str> = if pw.is_empty() { ["remotedisplay.vnc.password", "remotedisplay.vnc.key"].into() } else { HashSet::new() };
        let res = (|| -> std::io::Result<()> {
            let text = String::from_utf8_lossy(&std::fs::read(&vmx)?).to_string();
            let mut lines: Vec<String> = text.lines().map(String::from).collect();
            let mut changed = false;
            let key_of = |ln: &str| ln.split('=').next().unwrap_or("").trim().to_lowercase();
            if !drop.is_empty() {
                let before = lines.len();
                lines.retain(|ln| !drop.contains(key_of(ln).as_str()));
                if lines.len() != before {
                    changed = true;
                    console_log("SYSTEM", "removed the VNC password from the .vmx (no password set).");
                }
            }
            for (key, val) in &want {
                let lower: Vec<String> = lines.iter().map(|l| key_of(l)).collect();
                let newln = format!("{key} = {val}");
                match lower.iter().position(|l| *l == key.to_lowercase()) {
                    Some(idx) => {
                        if lines[idx].trim() != newln {
                            lines[idx] = newln;
                            changed = true;
                        }
                    }
                    None => {
                        lines.push(newln);
                        changed = true;
                    }
                }
            }
            if changed {
                let bak = format!("{vmx}.yt2vm.bak");
                if !Path::new(&bak).exists() {
                    if let Err(e) = std::fs::copy(&vmx, &bak) {
                        trace("VMwareController.ensure_vnc_in_vmx", &e);
                    }
                }
                std::fs::write(&vmx, lines.join("\n") + "\n")?;
                let base = Path::new(&vmx).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                console_log("SYSTEM", &format!("VNC written to {base}: port {port}, keymap {keymap}, password {}", if pw.is_empty() { "none" } else { "yes" }));
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                dbg("vnc", &format!("vmx now has: {:?}", self.read_vmx_vnc()));
                true
            }
            Err(e) => {
                console_log("ERROR", &format!("could not edit vmx: {e}"));
                false
            }
        }
    }

    fn cfg_str(&self, k: &str, d: &str) -> String {
        self.get(|s| match s.cfg.get(k) {
            Some(Value::String(v)) => v.clone(),
            Some(Value::Null) | None => d.into(),
            Some(v) => v.to_string(),
        })
    }
    fn cfg_f64(&self, k: &str, d: f64) -> Option<f64> {
        self.get(|s| match s.cfg.get(k) {
            None => Some(d),
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(v)) => v.trim().parse().ok(),
            Some(Value::Bool(b)) => Some(*b as i64 as f64),
            _ => None,
        })
    }

    fn clear_stuck_modifiers(client: &RfbClient) {
        for ks in [0xFFE1u32, 0xFFE2, 0xFFE3, 0xFFE4, 0xFFE9, 0xFFEA, 0xFE03, 0xFFEB, 0xFFEC] {
            if let Err(e) = client.key_up(&char::from_u32(ks).unwrap().to_string()) {
                trace("VMwareController._clear_stuck_modifiers", &e);
            }
        }
    }

    fn ask_vnc_password(&self) -> Option<String> {
        if self.get(|s| s.asking_pw) {
            return None;
        }
        self.with(|s| s.asking_pw = true);
        let (host, port) = self.get(|s| (s.host.clone(), s.port));
        let r = VNC_PW_PROMPT.read().as_ref().and_then(|f| f(&host, port)).map(|p| p.chars().take(8).collect());
        self.with(|s| s.asking_pw = false);
        r
    }

    pub fn port_open(host: &str, port: u16, timeout: f64) -> bool {
        tcp_listening(host, port, timeout)
    }

    fn try_connect(host: &str, port: u16, pw: Option<&str>, timeout: f64) -> Result<Arc<RfbClient>, String> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (h, p) = (host.to_string(), pw.map(String::from));
        let _ = std::thread::Builder::new().name("vnc-connect".into()).spawn(move || {
            let _ = tx.send(RfbClient::connect(&h, port, p.as_deref(), Duration::from_secs_f64(timeout)));
        });
        match rx.recv_timeout(Duration::from_secs_f64(timeout)) {
            Ok(r) => r,
            Err(_) => Err("__timeout__".into()),
        }
    }

    pub fn connect(&self) -> bool {
        self.connect_t(6.0)
    }

    pub fn connect_t(&self, timeout: f64) -> bool {
        let _g = self.lock.lock();
        let t0 = now_f();
        let (host0, port) = self.get(|s| (s.host.clone(), s.port));
        let mut hosts: Vec<String> = vec![];
        for h in [Some(host0.clone()), Some("127.0.0.1".into()), get_local_ipv4("Ethernet", false), Some("localhost".into())].into_iter().flatten() {
            if !h.is_empty() && !hosts.contains(&h) {
                hosts.push(h);
            }
        }
        let live = hosts.iter().find(|h| Self::port_open(h, port, 0.8)).cloned();
        let Some(live) = live else {
            self.with(|s| {
                s.client = None;
                s.status = format!("nothing is listening on port {port} (tried {}) - VNC is not enabled in the .vmx, the VM is off, or the port is wrong", hosts.join(", "));
            });
            dbg("vnc", &format!("port probe FAILED on all hosts {hosts:?}:{port} ({:.0}ms)", (now_f() - t0) * 1000.0));
            return false;
        };
        if live != host0 {
            dbg("vnc", &format!("vnc answered on {live} (not {host0}) - switching to it"));
            self.with(|s| s.host = live.clone());
        }
        let host = live;
        if !self.is_running() {
            self.with(|s| s.client = None);
            if self.get(|s| s.auto_kill_squatters) {
                let killed = kill_vnc_squatters(&format!("it answered on {host}:{port} while the VM was off"));
                if !killed.is_empty() {
                    self.set_status(format!("stopped host VNC server ({}) that was holding {host}:{port}. Start the VM and try again.", killed.join(", ")));
                    dbg("vnc", "killed foreign vnc server that was squatting our port");
                    return false;
                }
            }
            self.set_status(format!("something is listening on {host}:{port} but the VM is NOT running - that is another VNC server on this PC (TightVNC?). Use 'Kill TightVNC / host VNC' on the VMS tab."));
            dbg("vnc", "port answered but vm is off - refusing to connect to a foreign vnc server");
            return false;
        }
        dbg("vnc", &format!("port {host}:{port} is open, connecting..."));
        self.disconnect();
        let mut candidates: Vec<Option<String>> = vec![];
        let mut add = |p: Option<String>| {
            let key = p.clone().unwrap_or_default();
            if !candidates.iter().any(|c| c.clone().unwrap_or_default() == key) {
                candidates.push(p);
            }
        };
        let own = self.get(|s| s.password.clone());
        if !own.is_empty() {
            add(Some(own));
        }
        add(None);
        add(Some("1234".into()));
        for saved in load_saved_vnc_pass() {
            add(Some(saved));
        }
        let mut result: Result<Arc<RfbClient>, String> = Err("no attempt".into());
        let mut ok = false;
        let mut last_err = String::new();
        for pw in &candidates {
            let p = pw.as_deref().filter(|p| !p.is_empty());
            result = Self::try_connect(&host, port, p, timeout);
            match &result {
                Err(e) if e == "__timeout__" => {
                    self.with(|s| {
                        s.client = None;
                        s.status = format!("vnc connect timed out after {timeout}s");
                    });
                    dbg("vnc", &self.status());
                    return false;
                }
                Ok(c) => {
                    self.with(|s| s.client = Some(c.clone()));
                    if let Some(p) = p {
                        self.with(|s| s.password = p.to_string());
                        save_vnc_pass(p);
                    }
                    dbg("vnc", &format!("authenticated with {}", if p.is_some() { "password" } else { "no password" }));
                    ok = true;
                    break;
                }
                Err(e) => {
                    last_err = e.clone();
                    let shown = match p {
                        None => "blank".to_string(),
                        Some(x) => format!("'{x}'"),
                    };
                    dbg("vnc", &format!("auth attempt with {shown} failed: {}", e.chars().take(80).collect::<String>()));
                }
            }
        }
        if !ok {
            self.with(|s| s.client = None);
            match self.ask_vnc_password() {
                Some(asked) => {
                    self.with(|s| s.password = asked.clone());
                    save_vnc_pass(&asked);
                    let p = if asked.is_empty() { None } else { Some(asked.as_str()) };
                    match Self::try_connect(&host, port, p, timeout) {
                        Ok(c) => {
                            self.with(|s| s.client = Some(c));
                            dbg("vnc", "authenticated with the password you entered");
                            result = Ok(self.client().unwrap());
                        }
                        Err(e) => {
                            let e = if e == "__timeout__" { "unknown".to_string() } else { e };
                            self.set_status(format!("vnc password rejected: {}", e.chars().take(100).collect::<String>()));
                            dbg("vnc", &self.status());
                            return false;
                        }
                    }
                }
                None => result = Err(last_err),
            }
        }
        let client = match result {
            Err(e) => {
                self.with(|s| s.client = None);
                let msg = e.to_lowercase();
                let vv = if self.get(|s| s.vmx.is_empty()) { HashMap::new() } else { self.read_vmx_vnc() };
                let st = if msg.contains("password") || msg.contains("auth") || msg.contains("security") || msg.contains("vncauth") {
                    if vv.get("password").cloned().flatten().filter(|x| !x.is_empty()).is_some() || vv.get("key").cloned().flatten().filter(|x| !x.is_empty()).is_some() {
                        "VNC password mismatch. The .vmx has a password set - either type it in the VMS tab, or power the VM OFF and press 'Enable VNC in .vmx' with the password box empty to remove it.".to_string()
                    } else {
                        "VNC server wants a password but the .vmx has none we can read (VMware may have stored an encoded one). Power the VM OFF and press 'Enable VNC in .vmx' to clear it.".to_string()
                    }
                } else {
                    format!("vnc connect failed: {e}")
                };
                self.set_status(st.clone());
                dbg_err("vnc", &st, Some(&e));
                return false;
            }
            Ok(c) => c,
        };
        *client.timeout.lock() = Duration::from_secs(10);
        Self::clear_stuck_modifiers(&client);
        self.with(|s| {
            s.last_ok = now_f();
            s.status = format!("connected {}::{}", s.host, s.port);
        });
        dbg("vnc", &format!("CONNECTED in {:.0}ms", (now_f() - t0) * 1000.0));
        true
    }

    pub fn disconnect(&self) {
        let c = self.with(|s| s.client.take());
        if let Some(c) = c {
            c.disconnect();
        }
    }

    fn screen_size(&self) -> (i64, i64) {
        if let Some(c) = self.client() {
            let (w, h) = c.screen_size();
            let (w, h) = (w as i64, h as i64);
            if (100..=16384).contains(&w) && (100..=16384).contains(&h) {
                self.with(|s| s.fb = Some((w, h)));
            }
        }
        self.get(|s| s.fb).unwrap_or((1024, 768))
    }

    fn clamp(&self, x: i64, y: i64) -> (i64, i64) {
        let (w, h) = self.screen_size();
        (x.clamp(0, w - 1), y.clamp(0, h - 1))
    }

    fn ensure_pos(&self) -> (i64, i64) {
        if !self.get(|s| s.pos_known) {
            let (w, h) = self.screen_size();
            self.with(|s| {
                s.mx = w / 2;
                s.my = h / 2;
                s.pos_known = true;
            });
        }
        let (mx, my) = self.get(|s| (s.mx, s.my));
        let (x, y) = self.clamp(mx, my);
        self.with(|s| {
            s.mx = x;
            s.my = y;
        });
        (x, y)
    }

    /// Make sure there is a live VNC client (reconnects after 120 s idle or when asked).
    pub fn need(&self, fresh: bool) -> bool {
        let _g = self.lock.lock();
        let idle = now_f() - self.get(|s| s.last_ok);
        let dead = self.client().map(|c| !c.is_alive()).unwrap_or(true);
        if dead || fresh || idle > 120.0 {
            self.connect();
        }
        if self.client().is_none() {
            let st = self.status();
            self.set_status(format!("{} (is VNC enabled in the .vmx and the VM running?)", if st.is_empty() { "vnc not connected" } else { &st }));
            console_log("ERROR", &format!("vmware input unavailable: {}", self.status()));
            return false;
        }
        true
    }

    fn alt_numpad(&self, c: &RfbClient, ch: char) -> bool {
        let code = (ch as u32).to_string();
        let alt = "\u{FFE9}";
        let r = (|| -> Result<(), String> {
            c.key_down(alt)?;
            let res = (|| {
                for d in code.chars() {
                    let n = d.to_digit(10).unwrap();
                    c.key_press(&char::from_u32(0xFFB0 + n).unwrap().to_string())?;
                    sleep(0.02);
                }
                Ok::<(), String>(())
            })();
            c.key_up(alt)?;
            res
        })();
        match r {
            Ok(()) => {
                dbg("vnc", &format!("typed {ch:?} via Alt+{code} (no key for it on a US keyboard)"));
                true
            }
            Err(e) => {
                dbg_err("vnc", &format!("alt+numpad failed for {ch:?}"), Some(&e));
                false
            }
        }
    }

    pub fn type_text(&self, text: &str) {
        if !self.need(false) {
            return;
        }
        let mut text: String = text.to_string();
        if text.chars().count() > MAX_TYPE {
            dbg("vmware", &format!("type request {} chars > {MAX_TYPE}, truncating", text.chars().count()));
            console_log("SYSTEM", &format!("typing truncated to {MAX_TYPE} chars (command too long)"));
            text = text.chars().take(MAX_TYPE).collect();
        }
        let gl = self.get(|s| s.guest_layout.clone());
        let lay = if gl.is_empty() { crate::vbox::keyboard_layout() } else { gl };
        let lay = if lay.is_empty() { "US".to_string() } else { lay.to_uppercase() };
        let lay = match lay.as_str() {
            "DK" | "DA" => "DANISH".to_string(),
            "US" | "EN" => "US".to_string(),
            "DE" => "GERMAN".to_string(),
            "FR" => "FRENCH".to_string(),
            "UK" | "GB" => "UK".to_string(),
            "TR" => "TURKISH".to_string(),
            _ => lay,
        };
        let (shift, alt_r, alt_l, ctrl_l) = ("\u{FFE1}", "\u{FFEA}", "\u{FFE9}", "\u{FFE3}");
        let altgr_mode = self.cfg_str("altgr_mode", "alt_r").to_lowercase();
        let per_char = self.cfg_f64("vmware_settle", 1.0).map(|v| (v - 1.0).max(0.0) * 0.01).unwrap_or(0.0);
        let mut fails = 0;
        let _g = self.lock.lock();
        let Some(c) = self.client() else { return };
        let n = text.chars().count();
        for ch in text.chars() {
            let r = (|| -> Result<(), String> {
                match ch {
                    ' ' => c.key_press("space")?,
                    '\n' => c.key_press("return")?,
                    '\t' => c.key_press("tab")?,
                    _ => {
                        let (base, need_shift, need_altgr) = vnc_char_for(ch, &lay);
                        match base {
                            None => {
                                self.alt_numpad(&c, ch);
                            }
                            Some(_) if need_altgr && altgr_mode == "numpad" => {
                                self.alt_numpad(&c, ch);
                            }
                            Some(b) if !need_shift && !need_altgr => c.key_press(&b)?,
                            Some(b) => {
                                let mut held: Vec<&str> = vec![];
                                let res = (|| {
                                    if need_shift {
                                        c.key_down(shift)?;
                                        held.push(shift);
                                    }
                                    if need_altgr {
                                        if altgr_mode == "ctrl_alt" {
                                            c.key_down(ctrl_l)?;
                                            held.push(ctrl_l);
                                            c.key_down(alt_l)?;
                                            held.push(alt_l);
                                        } else {
                                            c.key_down(alt_r)?;
                                            held.push(alt_r);
                                        }
                                    }
                                    c.key_press(&b)
                                })();
                                for m in held.iter().rev() {
                                    if let Err(e) = c.key_up(m) {
                                        trace("VMwareController.type_text", &e);
                                    }
                                }
                                res?;
                            }
                        }
                    }
                }
                if !matches!(ch, ' ' | '\n' | '\t') && is_dead_key(ch, &lay) {
                    c.key_press("space")?;
                }
                if per_char > 0.0 {
                    sleep(per_char);
                }
                Ok(())
            })();
            if let Err(e) = r {
                fails += 1;
                dbg_err("vmware", &format!("type char {ch:?} failed (continuing)"), Some(&e));
                Self::clear_stuck_modifiers(&c);
                if fails > 8 {
                    self.with(|s| {
                        s.status = format!("type error: {e}");
                        s.client = None;
                    });
                    return;
                }
            }
        }
        Self::clear_stuck_modifiers(&c);
        self.touch();
        dbg("vmware", &format!("typed {n} chars over vnc{}", if fails > 0 { format!(" ({fails} retried)") } else { String::new() }));
    }

    pub fn press_key(&self, name: &str) {
        let n = name.to_lowercase().trim().to_string();
        let k = vkm(&n);
        let _g = self.lock.lock();
        if !self.need(false) {
            return;
        }
        let c = self.client().unwrap();
        let r = c.key_down(&k).and_then(|_| {
            sleep(0.02);
            c.key_up(&k)
        });
        match r {
            Ok(()) => {
                self.touch();
                let shown = if k.chars().count() == 1 { format!("{:#x}", k.chars().next().unwrap() as u32) } else { format!("'{k}'") };
                dbg("vmware", &format!("pressed key '{name}' (keysym {shown}) over vnc"));
            }
            Err(e) => {
                self.with(|s| {
                    s.status = format!("key error: {e}");
                    s.client = None;
                });
                dbg_err("vmware", "press_key failed - dropping session", Some(&e));
            }
        }
    }

    pub fn key_combo(&self, combo: &str) {
        let names = parse_combo_keys(combo);
        if names.is_empty() {
            return;
        }
        let mapped: Vec<String> = names.iter().map(|k| vkm(k)).collect();
        let _g = self.lock.lock();
        if !self.need(false) {
            return;
        }
        let c = self.client().unwrap();
        let mut err = None;
        for k in &mapped {
            if let Err(e) = c.key_down(k) {
                err = Some(e);
                break;
            }
            sleep(0.03);
        }
        for k in mapped.iter().rev() {
            if let Err(e) = c.key_up(k) {
                trace("VMwareController.key_combo", &e);
            }
            sleep(0.03);
        }
        if let Some(e) = err {
            // Python lets the exception escape to _vmware_exec's caller
            self.set_status(format!("combo error: {e}"));
            return;
        }
        self.touch();
        dbg("vmware", &format!("combo {names:?} sent over vnc"));
    }

    pub fn click(&self, button: i64, count: i64) {
        let _g = self.lock.lock();
        if !self.need(false) {
            return;
        }
        let c = self.client().unwrap();
        let r = (|| {
            let (x, y) = self.ensure_pos();
            c.mouse_move(x, y)?;
            for _ in 0..count.clamp(1, 20) {
                c.mouse_press(button)?;
                sleep(0.03);
            }
            Ok::<_, String>((x, y))
        })();
        match r {
            Ok((x, y)) => {
                self.touch();
                dbg("vmware", &format!("click btn={button} x{count} at ({x},{y})"));
            }
            Err(e) => {
                self.set_status(format!("click error: {e}"));
                dbg_err("vmware", "click failed", Some(&e));
            }
        }
    }

    pub fn test_connection(&self) -> (bool, String) {
        let vmx = self.get(|s| s.vmx.clone());
        if vmx.is_empty() {
            return (false, "no .vmx selected".into());
        }
        if !Path::new(&vmx).exists() {
            return (false, format!(".vmx does not exist: {vmx}"));
        }
        if let Ok(b) = std::fs::read(&vmx) {
            let txt = String::from_utf8_lossy(&b).to_lowercase();
            let after = txt.rsplit("remotedisplay.vnc.enabled").next().unwrap_or("");
            if !txt.contains("remotedisplay.vnc.enabled") || !after.chars().take(20).collect::<String>().contains("\"true\"") {
                return (false, "VNC is not enabled in the .vmx - power the VM OFF and press 'Enable VNC in .vmx'".into());
            }
        }
        if !self.is_running() {
            return (false, "the VM is not running - start it first".into());
        }
        if !self.connect() {
            let (h, p) = self.get(|s| (s.host.clone(), s.port));
            return (false, format!("could not connect to {h}::{p} - {}", self.status()));
        }
        let _g = self.lock.lock();
        let c = self.client().unwrap();
        let sh = vkm("shift");
        let (h, p) = self.get(|s| (s.host.clone(), s.port));
        match c.key_down(&sh).and_then(|_| {
            sleep(0.05);
            c.key_up(&sh)
        }) {
            Ok(()) => (true, format!("connected to {h}::{p} and sent a test keypress (shift). If the guest ignored it, check RemoteDisplay.vnc.keyMap in the .vmx.")),
            Err(e) => (false, format!("connected but sending failed: {e}")),
        }
    }

    pub fn move_abs(&self, x: i64, y: i64) {
        if !self.need(false) {
            return;
        }
        let _g = self.lock.lock();
        let (x, y) = self.clamp(x, y);
        let Some(c) = self.client() else { return };
        match c.mouse_move(x, y) {
            Ok(()) => self.with(|s| {
                s.mx = x;
                s.my = y;
                s.pos_known = true;
                s.last_ok = now_f();
            }),
            Err(e) => self.set_status(format!("move error: {e}")),
        }
    }

    pub fn move_rel(&self, dx: i64, dy: i64) {
        if !self.need(false) {
            return;
        }
        let (x, y) = {
            let _g = self.lock.lock();
            self.ensure_pos()
        };
        self.move_abs(x + dx, y + dy);
    }

    pub fn scroll(&self, amount: i64) {
        if !self.need(false) || amount == 0 {
            return;
        }
        let btn = if amount > 0 { 4 } else { 5 };
        let _g = self.lock.lock();
        let Some(c) = self.client() else { return };
        let r = (|| {
            let (x, y) = self.ensure_pos();
            c.mouse_move(x, y)?;
            for _ in 0..amount.abs().min(10) {
                c.mouse_press(btn)?;
                sleep(0.02);
            }
            Ok::<(), String>(())
        })();
        match r {
            Ok(()) => self.touch(),
            Err(e) => self.set_status(format!("scroll error: {e}")),
        }
    }

    pub fn drag(&self, dx: i64, dy: i64) {
        if !self.need(false) {
            return;
        }
        let _g = self.lock.lock();
        let Some(c) = self.client() else { return };
        let r = (|| {
            let (sx, sy) = self.ensure_pos();
            let (tx, ty) = self.clamp(sx + dx, sy + dy);
            c.mouse_move(sx, sy)?;
            c.mouse_down(1)?;
            let steps = 10;
            for i in 1..=steps {
                c.mouse_move(sx + ((tx - sx) * i).div_euclid(steps), sy + ((ty - sy) * i).div_euclid(steps))?;
                sleep(0.015);
            }
            c.mouse_up(1)?;
            Ok::<_, String>((tx, ty))
        })();
        match r {
            Ok((tx, ty)) => self.with(|s| {
                s.mx = tx;
                s.my = ty;
                s.pos_known = true;
                s.last_ok = now_f();
            }),
            Err(e) => self.set_status(format!("drag error: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos() {
        assert_eq!(parse_combo_keys("ctrl+alt+del"), vec!["ctrl", "alt", "del"]);
        assert_eq!(parse_combo_keys("winr"), vec!["win", "r"]);
        assert_eq!(parse_combo_keys("ctrlshiftesc"), vec!["ctrl", "shift", "esc"]);
    }

    #[test]
    fn vnc_chars() {
        assert_eq!(vnc_char_for('a', "US"), (Some("a".into()), false, false));
        // German z sits where US y is
        assert_eq!(vnc_char_for('z', "GERMAN"), (Some("y".into()), false, false));
        assert_eq!(vnc_char_for('Z', "GERMAN"), (Some("y".into()), true, false));
        // German @ is AltGr+q
        assert_eq!(vnc_char_for('@', "GERMAN"), (Some("q".into()), false, true));
    }
}
