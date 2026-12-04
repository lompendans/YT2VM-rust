//! Pages, part 2: VMS, ChangeVM, Command Power, OS Voting (with the "program for this VM" dialog),
//! Discord and the AI player.

use eframe::egui;
use super::pages::scroll;
use super::widgets::*;
use super::Gui;
use crate::app::App;
use crate::state::now_f;
use egui::{RichText, Ui};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;

type SnapMap = HashMap<String, Vec<String>>;

/// Shared slots background jobs write into.
#[derive(Default)]
struct Bg2 {
    cv_snaps: Option<SnapMap>,
    osv_snaps: Option<SnapMap>,
    vm_list_reloaded: bool,
    ip: Option<(String, bool)>,
    vmw_status: Option<(String, &'static str)>,
    vnc_port: Option<u16>,
    vnc_pw_cleared: bool,
    vnc_live: Option<(String, String)>,
    ai_rows: Option<(Vec<i64>, Vec<String>)>,
    ai_probe: Option<Value>,
}

struct ProgDlg {
    name: Option<String>,
    prog: String,
    vb_name: String,
    vmx: String,
    pw: String,
}

struct VmRow {
    on: bool,
    alias: String,
    snap: String,
    opts: Vec<String>,
}

pub struct Forms2 {
    bg: Arc<Mutex<Bg2>>,
    // VMS
    vmrun: String,
    vnc_port: String,
    vnc_pw: String,
    vnc_host: String,
    vnc_keymap: String,
    settle: String,
    ip_text: (String, bool),
    vmw_status: (String, &'static str),
    vnc_live: (String, String),
    vnc_tick: f64,
    vms_scanned: bool,
    // ChangeVM
    cv_rows: BTreeMap<String, VmRow>,
    cv_names: Vec<String>,
    cv_hint: String,
    cv_loaded: bool,
    // Command Power
    cp: Vec<(String, String, String)>,
    cp_hint: String,
    // OS voting
    osv_cmd: String,
    osv_rows: BTreeMap<String, VmRow>,
    osv_names: Vec<String>,
    osv_hint: String,
    osv_loaded: bool,
    prog_dlg: Option<ProgDlg>,
    // Discord
    dc_token: String,
    dc_show: bool,
    dc_owner: String,
    sf_user: String,
    sf_pass: String,
    sf_dir: String,
    enc_sel: Option<usize>,
    enc_test: String,
    enc_test_res: (String, &'static str),
    // AI
    ai_prov: String,
    ai_model: String,
    ai_models: Vec<String>,
    ai_url: String,
    ai_key: String,
    ai_found: String,
    ai_vm: String,
    ai_task: String,
    ai_prompt: String,
    ai_blocked: String,
    ai_search: String,
    ai_ids: Vec<i64>,
    ai_rows: Vec<String>,
    ai_sel: Option<usize>,
    ai_new: String,
    ai_log: VecDeque<(String, String)>,
    ai_line_seen: u64,
    ai_shot: Option<egui::TextureHandle>,
    ai_shot_sig: (usize, u64),
    ai_prompt_view: Option<String>,
    ai_loaded: bool,
}

const CP_CMDS: [&str; 13] = ["!revert", "!startvm", "!shutdown", "!restartvm", "!switchsnapshot", "!makesnapshot", "!changevm", "!remake2", "!fixvm", "!forcefixvm", "!snapshotnow", "!revertnow", "!restartnow"];

fn vstr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn ai_get(app: &App, key: &str) -> Option<Value> {
    app.cfg.read().get("ai").and_then(|c| c.get(key)).cloned()
}

fn ai_set(app: &App, key: &str, value: Value) {
    {
        let mut c = app.cfg.write();
        let mut o = c.get("ai").and_then(|v| v.as_object()).cloned().unwrap_or_default();
        o.insert(key.into(), value);
        c.set("ai", Value::Object(o));
    }
    app.save_settings();
}

fn prov_by_name(name: &str) -> Option<&'static crate::ai::Provider> {
    crate::ai::AI_PROVIDERS.iter().find(|p| p.name == name)
}

fn prov_by_key(key: &str) -> &'static crate::ai::Provider {
    crate::ai::AI_PROVIDERS.iter().find(|p| p.key == key).unwrap_or(&crate::ai::AI_PROVIDERS[0])
}

impl Forms2 {
    pub fn load(app: &Arc<App>) -> Forms2 {
        let c = app.cfg.read();
        let st = app.st.lock();
        let cp = CP_CMDS
            .iter()
            .map(|cm| {
                let e = st.command_power.get(*cm).cloned().unwrap_or(Value::Null);
                let mut lvl = e.get("level").map(vstr).unwrap_or_else(|| "everyone".into());
                if lvl.starts_with("admin") {
                    lvl = "admins only".into();
                } else if lvl != "everyone" && lvl != "disabled" {
                    lvl = "everyone".into();
                }
                let cd = e.get("countdown").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
                (cm.to_string(), lvl, cd.to_string())
            })
            .collect();
        let tok = crate::secrets::discord_token_load();
        let pk = app.ai.pcfg("provider", "ollama");
        let f = Forms2 {
            bg: Default::default(),
            vmrun: c.str("vmrun_path", &st.vmrun_path),
            vnc_port: st.vnc_port.to_string(),
            vnc_pw: st.vnc_password.clone(),
            vnc_host: c.str("vnc_host", "127.0.0.1"),
            vnc_keymap: st.vnc_keymap.clone(),
            settle: crate::app::fmt_g(c.f64("vmware_settle", 1.0)),
            ip_text: ("detecting local ip...".into(), false),
            vmw_status: ("status: idle".into(), "muted"),
            vnc_live: ("VNC INPUT: unknown".into(), String::new()),
            vnc_tick: 0.0,
            vms_scanned: false,
            cv_rows: BTreeMap::new(),
            cv_names: vec![],
            cv_hint: String::new(),
            cv_loaded: false,
            cp,
            cp_hint: String::new(),
            osv_cmd: String::new(),
            osv_rows: BTreeMap::new(),
            osv_names: vec![],
            osv_hint: String::new(),
            osv_loaded: false,
            prog_dlg: None,
            dc_token: if tok.is_empty() { String::new() } else { crate::app::App::discord_token_mask() },
            dc_show: false,
            dc_owner: c.str("discord_owner_ids", ""),
            sf_user: c.str("guest_user", ""),
            sf_pass: String::new(),
            sf_dir: c.str("sendfile_dir", ""),
            enc_sel: None,
            enc_test: String::new(),
            enc_test_res: (String::new(), "muted"),
            ai_prov: prov_by_key(&pk).name.to_string(),
            ai_model: app.ai.pcfg("model", ""),
            ai_models: vec![],
            ai_url: String::new(),
            ai_key: String::new(),
            ai_found: "Not checked yet.".into(),
            ai_vm: String::new(),
            ai_task: app.ai.pcfg("task", ""),
            ai_prompt: app.ai.pcfg("system_prompt", ""),
            ai_blocked: c.get("ai").and_then(|a| a.get("blocked")).map(vstr).unwrap_or_else(|| crate::ai::AI_DEFAULT_BLOCKED.into()),
            ai_search: String::new(),
            ai_ids: vec![],
            ai_rows: vec![],
            ai_sel: None,
            ai_new: String::new(),
            ai_log: VecDeque::new(),
            ai_line_seen: 0,
            ai_shot: None,
            ai_shot_sig: (0, 0),
            ai_prompt_view: None,
            ai_loaded: false,
        };
        drop(st);
        drop(c);
        let mut f = f;
        f.osv_cmd = app.osvote_cmd_name();
        f
    }

    pub fn on_call(&mut self, app: &Arc<App>, name: &str) {
        match name {
            "_refresh_osvote" => self.refresh_osvote(app),
            "_cv_refresh" => self.cv_refresh(app),
            "_ai_detected" => {
                let probe = app.ai_probe_res.lock().clone();
                if let Some(r) = probe {
                    self.ai_detected(app, r);
                }
            }
            "_ai_task_changed" => self.ai_task = app.ai.pcfg("task", ""),
            _ => {}
        }
    }

    fn take_bg(&mut self, app: &Arc<App>) {
        let mut b = self.bg.lock();
        if let Some(res) = b.cv_snaps.take() {
            apply_snaps(app, &mut self.cv_rows, res);
        }
        if let Some(res) = b.osv_snaps.take() {
            apply_snaps(app, &mut self.osv_rows, res);
        }
        let reloaded = std::mem::take(&mut b.vm_list_reloaded);
        if let Some(ip) = b.ip.take() {
            self.ip_text = ip;
        }
        if let Some(s) = b.vmw_status.take() {
            self.vmw_status = s;
        }
        if let Some(p) = b.vnc_port.take() {
            self.vnc_port = p.to_string();
        }
        if std::mem::take(&mut b.vnc_pw_cleared) {
            self.vnc_pw.clear();
        }
        if let Some(l) = b.vnc_live.take() {
            if l != self.vnc_live {
                crate::logging::plog("VNC", l.0.replace("VNC INPUT: ", "vnc input: "));
                self.vnc_live = l;
            }
        }
        if let Some((ids, rows)) = b.ai_rows.take() {
            self.ai_ids = ids;
            self.ai_rows = rows;
            self.ai_sel = None;
        }
        let probe = b.ai_probe.take();
        drop(b);
        if let Some(r) = probe {
            *app.ai_probe_res.lock() = Some(r.clone());
            self.ai_detected(app, r);
        }
        if reloaded {
            // _vm_lists_rerender
            self.refresh_osvote(app);
            if self.cv_loaded {
                self.cv_refresh(app);
            }
        }
    }

    // ------------------------------------------------------------------ shared VM list helpers
    fn vm_lists_reload(&mut self, app: &Arc<App>) {
        let bg = self.bg.clone();
        let me = app.clone();
        app.run_bg("vm-list-reload", move || {
            me.vm_list_fetch();
            bg.lock().vm_list_reloaded = true;
            super::poke();
        });
    }

    /// _cv_refresh
    fn cv_refresh(&mut self, app: &Arc<App>) {
        self.cv_loaded = true;
        let vms = app.vm_list(false);
        let cur = crate::vbox::vm_name();
        let (wl, snaps) = {
            let st = app.st.lock();
            (st.changevm_whitelist.clone(), st.changevm_snapshots.clone())
        };
        self.cv_rows = vms
            .iter()
            .map(|n| {
                let s = snaps.get(n).map(vstr).unwrap_or_default();
                (n.clone(), VmRow { on: wl.contains(n) || (wl.is_empty() && *n == cur), alias: String::new(), snap: s.clone(), opts: vec![s] })
            })
            .collect();
        self.cv_names = vms.clone();
        self.cv_hint = format!("{} VM(s) found   /   whitelisted: {}", vms.len(), if wl.is_empty() { "current VM only".to_string() } else { wl.len().to_string() });
        if !vms.is_empty() {
            let bg = self.bg.clone();
            let me = app.clone();
            app.run_bg("cv-snaps", move || {
                let r = snaps_for(&me, &vms);
                bg.lock().cv_snaps = Some(r);
                super::poke();
            });
        }
    }

    /// _refresh_osvote
    fn refresh_osvote(&mut self, app: &Arc<App>) {
        self.osv_loaded = true;
        let names = app.vm_list(false);
        self.osv_names = names.clone();
        if names.is_empty() {
            self.osv_rows.clear();
            self.osv_hint.clear();
            return;
        }
        let (wl, snaps) = {
            let st = app.st.lock();
            (st.changevm_whitelist.clone(), st.changevm_snapshots.clone())
        };
        let aliases = app.cfg.read().obj("changevm_aliases");
        self.osv_rows = names
            .iter()
            .map(|n| {
                let s = snaps.get(n).map(vstr).unwrap_or_default();
                (n.clone(), VmRow { on: wl.contains(n), alias: aliases.get(n).map(vstr).unwrap_or_default(), snap: s.clone(), opts: vec![s] })
            })
            .collect();
        let on: Vec<&String> = names.iter().filter(|n| wl.contains(n)).collect();
        self.osv_hint = format!(
            "{} VM(s) found, {} votable{}",
            names.len(),
            on.len(),
            if on.is_empty() { " - chat can't vote yet".to_string() } else { format!(": {}", on.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")) }
        );
        let bg = self.bg.clone();
        let me = app.clone();
        app.run_bg("osvote-snaps", move || {
            let r = snaps_for(&me, &names);
            bg.lock().osv_snaps = Some(r);
            super::poke();
        });
    }
}

/// _snaps_for
fn snaps_for(app: &App, names: &[String]) -> SnapMap {
    let path = {
        let p = app.cfg.read().str("vbox_path", &crate::vbox::vbox_manage_cmd());
        if p.is_empty() { crate::vbox::vbox_manage_cmd() } else { p }
    };
    let mut paths: Option<BTreeMap<String, String>> = None;
    let mut res = SnapMap::new();
    for n in names {
        let s = if app.vm_program(n) == "vmware" {
            let p = paths.get_or_insert_with(|| app.vm_paths());
            match p.get(n) {
                Some(vmx) if std::path::Path::new(vmx).is_file() => {
                    let vmrun = app.cfg.read().str("vmrun_path", &app.st.lock().vmrun_path);
                    let ctl = crate::vmware::VMwareController::new(&vmrun, vmx, "127.0.0.1", 5900, "", "us");
                    if ctl.available() { ctl.list_snapshots() } else { vec![] }
                }
                _ => vec![],
            }
        } else {
            crate::vbox::get_vbox_snapshots(&path, n)
        };
        res.insert(n.clone(), s);
    }
    res
}

/// _cv_apply_snaps / _osv_apply_snaps
fn apply_snaps(app: &App, rows: &mut BTreeMap<String, VmRow>, res: SnapMap) {
    let saved = app.st.lock().changevm_snapshots.clone();
    for (n, snaps) in res {
        let Some(r) = rows.get_mut(&n) else { continue };
        let want = saved.get(&n).map(vstr).filter(|s| !s.is_empty()).unwrap_or_else(|| r.snap.clone());
        r.opts = if snaps.is_empty() { vec![String::new()] } else { snaps.clone() };
        r.snap = if snaps.contains(&want) { want } else { snaps.last().cloned().unwrap_or_default() };
    }
}

pub fn show(g: &mut Gui, ui: &mut Ui, page: &str) -> bool {
    let app = g.app.clone();
    g.f.p2.take_bg(&app);
    match page {
        "VMS" => scroll(ui, |ui| vms(g, ui)),
        "ChangeVM" => scroll(ui, |ui| changevm(g, ui)),
        "Command Power" => scroll(ui, |ui| command_power(g, ui)),
        "OS Voting" => scroll(ui, |ui| osvoting(g, ui)),
        "Discord" => scroll(ui, |ui| discord(g, ui)),
        "AI" => scroll(ui, |ui| ai(g, ui)),
        _ => return false,
    }
    prog_dialog(g, ui.ctx());
    true
}

fn gap(ui: &mut Ui) {
    ui.add_space(12.0);
}

fn spin_sfx(ui: &mut Ui, v: &mut i64, lo: i64, hi: i64, sfx: &str) -> bool {
    ui.add(egui::DragValue::new(v).range(lo..=hi).suffix(sfx)).changed()
}

/// Segmented over numbers: picks the nearest option for the current value.
fn seg_num(ui: &mut Ui, t: &super::theme::Tokens, cur: f64, opts: &[(f64, &str)]) -> Option<f64> {
    let near = opts.iter().min_by(|a, b| (a.0 - cur).abs().partial_cmp(&(b.0 - cur).abs()).unwrap()).map(|o| o.0).unwrap_or(cur);
    let keys: Vec<(String, &str)> = opts.iter().map(|(v, l)| (crate::app::fmt_g(*v), *l)).collect();
    let kr: Vec<(&str, &str)> = keys.iter().map(|(k, l)| (k.as_str(), *l)).collect();
    let mut sel = crate::app::fmt_g(near);
    if segmented(ui, t, &mut sel, &kr) {
        return sel.parse().ok();
    }
    None
}

fn prog_button(ui: &mut Ui, g_t: &super::theme::Tokens, app: &App, name: &str) -> bool {
    let vmw = app.vm_program(name) == "vmware";
    button(ui, g_t, if vmw { "VMware" } else { "VirtualBox" }, "neutral").on_hover_text(format!("Which program runs {name}. Click to change it.")).clicked()
}

fn open_prog_dialog(f: &mut Forms2, app: &App, name: Option<&str>) {
    let progs = app.vm_programs();
    let entry = name.and_then(|n| progs.get(n)).and_then(|v| v.as_object()).cloned().unwrap_or_default();
    let prog = name.map(|n| app.vm_program(n)).unwrap_or_else(|| "vmware".into());
    let kinds = app.st.lock().vm_kinds.clone();
    let mut vb_names: Vec<String> = kinds.iter().filter(|(_, k)| *k == "virtualbox").map(|(n, _)| n.clone()).collect();
    if vb_names.is_empty() {
        vb_names = app.st.lock().vm_cache.1.clone();
    }
    vb_names.sort_by_key(|s| s.to_lowercase());
    let vb_name = match name {
        Some(n) if prog == "virtualbox" => n.to_string(),
        _ => vb_names.first().cloned().unwrap_or_default(),
    };
    let vmx = entry.get("vmx").map(vstr).filter(|s| !s.is_empty()).unwrap_or_else(|| name.and_then(|n| app.vm_paths().get(n).cloned()).unwrap_or_default());
    f.prog_dlg = Some(ProgDlg { name: name.map(|s| s.to_string()), prog, vb_name, vmx, pw: entry.get("vnc_password").map(vstr).unwrap_or_default() });
}

/// _vm_program_dialog (egui window)
fn prog_dialog(g: &mut Gui, ctx: &egui::Context) {
    let Some(mut d) = g.f.p2.prog_dlg.take() else { return };
    let t = g.tok.clone();
    let app = g.app.clone();
    let mut keep = true;
    let mut save = false;
    let title = d.name.as_ref().map(|n| format!("Program for {n}")).unwrap_or_else(|| "Add a VM".into());
    egui::Window::new(title).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).fixed_size(egui::vec2(640.0, 0.0)).show(ctx, |ui| {
        muted(ui, &t, "Pick the program the VM runs in. YT2VM switches between VirtualBox and VMware by itself when chat changes the VM.");
        ui.add_space(6.0);
        segmented(ui, &t, &mut d.prog, &[("virtualbox", "VirtualBox"), ("vmware", "VMware")]);
        ui.add_space(6.0);
        if d.prog == "virtualbox" {
            let kinds = app.st.lock().vm_kinds.clone();
            let mut names: Vec<String> = kinds.iter().filter(|(_, k)| *k == "virtualbox").map(|(n, _)| n.clone()).collect();
            names.sort_by_key(|s| s.to_lowercase());
            ui.horizontal(|ui| {
                ui.label("VM name");
                combo(ui, "progvb", &mut d.vb_name, &names, 220.0);
                ui.add(egui::TextEdit::singleline(&mut d.vb_name).desired_width(200.0));
            });
            faint(ui, &t, "The VM's name in VirtualBox.");
        } else {
            ui.horizontal(|ui| {
                ui.label(".vmx file");
                ui.add(egui::TextEdit::singleline(&mut d.vmx).font(egui::TextStyle::Monospace).hint_text("C:\\Users\\you\\Documents\\Virtual Machines\\Win10\\Win10.vmx").desired_width(420.0));
                if button(ui, &t, "Browse", "neutral").clicked() {
                    let dir = std::path::Path::new(d.vmx.trim().trim_matches('"')).parent().map(|p| p.to_path_buf());
                    let mut fd = rfd::FileDialog::new().set_title("Pick the VM's .vmx file").add_filter("VMware VM", &["vmx"]);
                    if let Some(dd) = dir.filter(|p| p.is_dir()) {
                        fd = fd.set_directory(dd);
                    }
                    if let Some(p) = fd.pick_file() {
                        d.vmx = p.to_string_lossy().into_owned();
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label("VNC password");
                ui.add(egui::TextEdit::singleline(&mut d.pw).password(true).char_limit(8).hint_text("empty = no password").desired_width(200.0));
            });
            faint(ui, &t, "YT2VM talks to VMware over VNC. It turns VNC on in the .vmx for you when it starts the VM. Max 8 characters.");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if button(ui, &t, "Save", "primary").clicked() {
                save = true;
            }
            if button(ui, &t, "Cancel", "neutral").clicked() {
                keep = false;
            }
        });
    });
    if save {
        keep = false;
        let progs = app.vm_programs();
        let kinds = app.st.lock().vm_kinds.clone();
        let res = if d.prog == "vmware" {
            let path = d.vmx.trim().trim_matches('"').to_string();
            if !path.to_lowercase().ends_with(".vmx") || !std::path::Path::new(&path).is_file() {
                g.toast("Pick an existing .vmx file", "bad");
                None
            } else {
                let mut new = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let norm = |p: &str| std::path::absolute(p).map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_else(|_| p.to_lowercase());
                let same = norm(&path);
                for (n, e) in &progs {
                    if Some(n) != d.name.as_ref() && e.get("program").map(vstr).as_deref() == Some("vmware") && norm(&e.get("vmx").map(vstr).unwrap_or_default()) == same {
                        new = n.clone();
                    }
                }
                if kinds.get(&new).map(|s| s.as_str()) == Some("virtualbox")
                    && Some(&new) != d.name.as_ref()
                    && progs.get(&new).and_then(|e| e.get("program")).map(vstr).as_deref() != Some("vmware")
                {
                    new = format!("{new} (VMware)");
                }
                let pw: String = d.pw.chars().take(8).collect();
                Some((new, json!({"program": "vmware", "vmx": path, "vnc_password": pw})))
            }
        } else {
            let new = d.vb_name.trim().to_string();
            if new.is_empty() {
                g.toast("Type the VM's VirtualBox name", "bad");
                None
            } else {
                Some((new, json!({"program": "virtualbox"})))
            }
        };
        match res {
            Some((new, rec)) => vm_program_save(g, d.name.as_deref(), &new, rec),
            None => keep = true,
        }
    }
    if keep {
        g.f.p2.prog_dlg = Some(d);
    }
}

/// _vm_program_save
fn vm_program_save(g: &mut Gui, old: Option<&str>, new: &str, rec: Value) {
    let app = g.app.clone();
    let mut progs = app.vm_programs();
    let program = rec["program"].as_str().unwrap_or("virtualbox").to_string();
    if let Some(o) = old.filter(|o| *o != new) {
        progs.remove(o);
        let mut st = app.st.lock();
        let mut c = app.cfg.write();
        if st.changevm_whitelist.iter().any(|n| n == o) && !st.changevm_whitelist.iter().any(|n| n == new) {
            st.changevm_whitelist = st.changevm_whitelist.iter().map(|n| if n == o { new.to_string() } else { n.clone() }).collect();
            c.set("changevm_whitelist", json!(st.changevm_whitelist));
        }
        if let Some(v) = st.changevm_snapshots.remove(o) {
            st.changevm_snapshots.insert(new.to_string(), v);
            c.set("changevm_snapshots", json!(st.changevm_snapshots));
        }
        let mut al = c.obj("changevm_aliases");
        if let Some(v) = al.remove(o) {
            al.insert(new.to_string(), v);
            c.set("changevm_aliases", Value::Object(al));
        }
    }
    progs.insert(new.to_string(), rec.clone());
    app.cfg.write().set("vm_programs", Value::Object(progs));
    let vmn = crate::vbox::vm_name();
    let cur = old == Some(vmn.as_str()) || new == vmn;
    app.save_settings();
    {
        let mut st = app.st.lock();
        if let Some(o) = old.filter(|o| *o != new) {
            st.vm_kinds.remove(o);
        }
        st.vm_kinds.insert(new.to_string(), program.clone());
        let (_, names) = st.vm_cache.clone();
        let mut names: Vec<String> = names.into_iter().filter(|n| Some(n.as_str()) != old).collect();
        if !names.iter().any(|n| n == new) {
            names.push(new.to_string());
        }
        names.sort_by_key(|s| s.to_lowercase());
        st.vm_cache = (now_f(), names);
    }
    let what = if program == "vmware" { "VMware" } else { "VirtualBox" };
    let backend = app.st.lock().backend.clone();
    let set_vmw = |app: &App| {
        let mut st = app.st.lock();
        st.vmx_path = vstr(&rec["vmx"]);
        let pw = vstr(&rec["vnc_password"]);
        st.vnc_password = if pw.is_empty() { app.cfg.read().str("vnc_password", "") } else { pw };
        drop(st);
        app.cfg.write().set("vmx_path", rec["vmx"].clone());
    };
    if cur && program != backend {
        if old == Some(vmn.as_str()) && old != Some(new) {
            crate::vbox::G.write().vm_name = new.to_string();
            app.cfg.write().set("vm_name", json!(new));
        }
        if program == "vmware" {
            set_vmw(&app);
        }
        let me = app.clone();
        let p = program.clone();
        app.run_bg("backend-switch", move || me.switch_backend(&p, false));
        g.toast(&format!("{new} now runs in {what} - YT2VM switched to {what}"), "ok");
    } else {
        if cur && program == "vmware" {
            set_vmw(&app);
            app.save_settings();
        }
        g.toast(&format!("{new} runs in {what}"), "ok");
    }
    app.log("[system]", &format!("{new} is set to run in {what}."), "sysmsg");
    let f = &mut g.f.p2;
    f.refresh_osvote(&app);
    if f.cv_loaded {
        f.cv_refresh(&app);
    }
    f.vm_lists_reload(&app);
}

// ---------------------------------------------------------------------- VMS
fn vmw_action(f: &mut Forms2, app: &Arc<App>, action: &'static str) {
    let vm = app.vmware();
    if app.st.lock().vmx_path.is_empty() {
        f.vmw_status = ("status: no .vmx selected".into(), "bad");
        return;
    }
    if !vm.available() {
        f.vmw_status = ("status: vmrun.exe not found - set the path above".into(), "bad");
        return;
    }
    crate::logging::plog("VMWARE", format!("action requested: {action}"));
    f.vmw_status = (format!("status: {}...", action.replace('_', " ")), "muted");
    let bg = f.bg.clone();
    let me = app.clone();
    crate::logging::spawn(&format!("vmw-{action}"), move || {
        let msg = match action {
            "start" => (if vm.start(true) { "vm started" } else { "start failed (check vmrun path / .vmx)" }).to_string(),
            "stop" => {
                vm.stop(false);
                "stop sent".into()
            }
            "reset" => {
                vm.reset(false);
                "reset sent".into()
            }
            "suspend" => {
                vm.suspend();
                "suspend sent".into()
            }
            "kill_vnc" => {
                let k = crate::vmware::kill_vnc_squatters("manual");
                if k.is_empty() { "no host VNC server was running (nothing to stop)".into() } else { format!("stopped: {}", k.join(", ")) }
            }
            "fix_port" => {
                if vm.is_running() {
                    "power the VM OFF first, then press this again".into()
                } else {
                    let (hit, why) = vm.resolve_port_conflict(true);
                    let port = vm.with(|s| s.port);
                    if hit {
                        me.st.lock().vnc_port = port;
                        me.cfg.write().set("vnc_port", json!(port));
                        me.save_settings();
                        bg.lock().vnc_port = Some(port);
                        vm.ensure_vnc_in_vmx();
                        format!("{why} - .vmx updated, start the VM now")
                    } else {
                        format!("no conflict: port {port} is free for this VM")
                    }
                }
            }
            "forget_pw" => {
                let p = crate::vmware::VNC_PASS_FILE;
                if std::path::Path::new(p).exists() {
                    match std::fs::remove_file(p) {
                        Ok(_) => format!("cleared {p}"),
                        Err(e) => format!("could not clear: {e}"),
                    }
                } else {
                    format!("cleared {p}")
                }
            }
            "clear_pw" => {
                vm.with(|s| s.password.clear());
                me.st.lock().vnc_password.clear();
                me.cfg.write().set("vnc_password", "");
                me.save_settings();
                bg.lock().vnc_pw_cleared = true;
                if vm.is_running() {
                    "power the VM OFF first - the .vmx cannot be edited while it runs".into()
                } else {
                    vm.ensure_vnc_in_vmx();
                    "vnc password removed from the .vmx - start the VM and test again".into()
                }
            }
            "vnc_setup" => {
                if vm.ensure_vnc_in_vmx() {
                    let (p, k) = vm.with(|s| (s.port, s.keymap.clone()));
                    format!("vnc enabled in .vmx (port {p}, keymap {k})")
                } else {
                    "could not edit .vmx".into()
                }
            }
            "connect" => {
                vm.connect();
                vm.status()
            }
            "test" => {
                let (ok, msg) = vm.test_connection();
                let info = vm.read_vmx_vnc();
                let g = |k: &str| info.get(k).cloned().flatten();
                me.log(
                    "[system]",
                    &format!(
                        "[vmx] enabled={} port={} keymap={} password={}",
                        g("enabled").unwrap_or_else(|| "None".into()),
                        g("port").unwrap_or_else(|| "None".into()),
                        g("keymap").unwrap_or_else(|| "None".into()),
                        if g("password").is_some() || g("key").is_some() { "SET" } else { "none" }
                    ),
                    "sysmsg",
                );
                me.log("[system]", &format!("{}{msg}", if ok { "[vnc ok] " } else { "[vnc fail] " }), if ok { "sysmsg" } else { "err" });
                msg
            }
            _ => "unknown action".into(),
        };
        crate::logging::plog("VMWARE", format!("action {action}: {msg}"));
        let bad = msg.contains("fail") || msg.contains("could not");
        bg.lock().vmw_status = Some((format!("status: {msg}"), if bad { "bad" } else { "ok" }));
        super::poke();
    });
}

fn vms(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p2;
    if !f.vms_scanned {
        f.vms_scanned = true;
        app.scan_vms("");
        let bg = f.bg.clone();
        crate::logging::spawn("detect-ip", move || {
            let ip = crate::vmware::get_local_ipv4("", true);
            crate::logging::plog("NET", format!("local ipv4 detected: {}", ip.as_deref().unwrap_or("none")));
            let s = ip.clone().unwrap_or_else(|| "not detected".into());
            bg.lock().ip = Some((format!("this pc: {s}   (vnc is tried on 127.0.0.1 and {})", ip.as_deref().unwrap_or("lan ip")), ip.is_some()));
            super::poke();
        });
    }
    // _vnc_tick
    let lp = app.cfg.read().bool("low_power", false);
    if now_f() - f.vnc_tick > if lp { 6.0 } else { 3.0 } {
        f.vnc_tick = now_f();
        if app.st.lock().backend != "vmware" {
            f.bg.lock().vnc_live = Some(("VNC INPUT: n/a (backend is virtualbox)".into(), "#71717A".into()));
        } else {
            let bg = f.bg.clone();
            let me = app.clone();
            app.run_bg("vnc-status", move || {
                let r = me.vnc_status_work();
                bg.lock().vnc_live = Some(r);
                super::poke();
            });
        }
    }
    let be = app.st.lock().backend.clone();
    card(ui, &t, Some("Active backend"), Some("VirtualBox is the default. Switch to VMware Workstation to drive a .vmx over VNC."), |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(be.to_uppercase()).monospace().size(22.0).strong().color(if be == "vmware" { t.get("violet") } else { t.get("ok") }));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (label, name) in [("Switch to VMware", "vmware"), ("Use VirtualBox", "virtualbox")] {
                    if button(ui, &t, label, "neutral").clicked() {
                        if let Err(e) = app.set_backend(name) {
                            app.log("[system]", &format!("[error] {e}"), "err");
                        }
                    }
                }
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("VMware setup"), None, |ui| {
        egui::Grid::new("vmwset").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("vmrun.exe");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut f.vmrun).font(egui::TextStyle::Monospace).desired_width(420.0));
                if button(ui, &t, "Browse", "neutral").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("select vmrun.exe").add_filter("vmrun", &["exe"]).pick_file() {
                        f.vmrun = p.to_string_lossy().into_owned();
                        app.cfg.write().set("vmrun_path", json!(f.vmrun));
                        app.save_settings();
                    }
                }
            });
            ui.end_row();
            ui.label("VNC");
            ui.horizontal(|ui| {
                faint(ui, &t, "port");
                ui.add(egui::TextEdit::singleline(&mut f.vnc_port).font(egui::TextStyle::Monospace).desired_width(70.0));
                faint(ui, &t, "password");
                ui.add(egui::TextEdit::singleline(&mut f.vnc_pw).password(true).desired_width(120.0));
                faint(ui, &t, "host");
                ui.add(egui::TextEdit::singleline(&mut f.vnc_host).font(egui::TextStyle::Monospace).desired_width(120.0));
                faint(ui, &t, "keymap");
                combo(ui, "keymap", &mut f.vnc_keymap, &["us".to_string(), "dk".to_string()], 70.0);
            });
            ui.end_row();
            ui.label("Key delay");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut f.settle).desired_width(80.0));
                faint(ui, &t, "x   (1.0 = normal, raise it if commands get skipped, lower it to go faster)");
            });
            ui.end_row();
        });
        ui.label(RichText::new(&f.ip_text.0).monospace().size(11.0).color(if f.ip_text.1 { t.get("ok") } else { t.get("faint") }));
        if button(ui, &t, "Save VMware settings", "go").clicked() {
            app.save_vmware_settings(&crate::settings::VmwareForm {
                vmrun_path: f.vmrun.clone(),
                vnc_port: f.vnc_port.clone(),
                vnc_password: f.vnc_pw.clone(),
                vnc_keymap: f.vnc_keymap.clone(),
                vnc_host: f.vnc_host.clone(),
                settle: f.settle.clone(),
            });
        }
    });
    gap(ui);
    // _render_vms
    let found = app.vmx_found.lock().clone();
    let vmx_path = app.st.lock().vmx_path.clone();
    card(ui, &t, Some("Your virtual machines (.vmx)"), None, |ui| {
        if button(ui, &t, "Rescan", "neutral").clicked() {
            app.scan_vms("");
        }
        let (root, list) = found.unwrap_or_default();
        let hint = if !root.is_empty() {
            format!("scanned: {root}")
        } else {
            let w = if cfg!(windows) {
                "Documents\\Virtual Machines"
            } else if cfg!(target_os = "macos") {
                "~/Virtual Machines.localized"
            } else {
                "~/vmware and ~/Documents"
            };
            format!("scanned VMware's default location ({w})")
        };
        faint(ui, &t, &hint);
        if list.is_empty() {
            empty_state(ui, &t, "No .vmx files found here", "Use the button below to pick your VM folder.");
        }
        let norm = |p: &str| if cfg!(windows) { p.to_lowercase().replace('/', "\\") } else { p.to_string() };
        for p in list.iter().take(40) {
            let path = std::path::Path::new(p);
            let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let sel = norm(p) == norm(&vmx_path);
            egui::Frame::new().fill(if sel { t.get("accent_tint") } else { t.get("raised") }).corner_radius(egui::CornerRadius::same(8)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&name).monospace().color(if sel { t.get("hi") } else { t.get("text") }));
                        faint(ui, &t, &path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default());
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, &t, "Select", "primary").clicked() {
                            // _select_vmx
                            app.st.lock().vmx_path = p.clone();
                            app.cfg.write().set("vmx_path", json!(p));
                            app.save_settings();
                            f.vmw_status = ("status: vm selected - hit 'Enable VNC in .vmx' while it is powered off".into(), "accent");
                            app.scan_vms("");
                        }
                        if sel {
                            pill(ui, &t, "SELECTED", "accent");
                        }
                    });
                });
            });
            ui.add_space(4.0);
        }
        let selname = if vmx_path.is_empty() {
            "selected: (none)".to_string()
        } else {
            format!("selected: {}", std::path::Path::new(&vmx_path).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
        };
        ui.label(RichText::new(selname).monospace().color(t.get("accent")));
        if button(ui, &t, "This is not my VM folder  -  browse manually...", "neutral").clicked() {
            if let Some(dir) = rfd::FileDialog::new().set_title("select the folder that holds your VMware VMs").pick_folder() {
                let d = dir.to_string_lossy().into_owned();
                app.cfg.write().set("vm_folder", json!(d));
                app.save_settings();
                app.scan_vms(&d);
            }
        }
    });
    gap(ui);
    card(ui, &t, Some("VMware controls"), None, |ui| {
        let acts = [
            ("Start VM", "start"),
            ("Stop VM", "stop"),
            ("Reset VM", "reset"),
            ("Suspend", "suspend"),
            ("Connect VNC", "connect"),
            ("Enable VNC in .vmx", "vnc_setup"),
            ("Test VNC input", "test"),
            ("Remove VNC password", "clear_pw"),
            ("Forget saved VNC passwords", "forget_pw"),
            ("Fix VNC port conflict", "fix_port"),
            ("Kill TightVNC / host VNC", "kill_vnc"),
        ];
        let labels: Vec<&str> = acts.iter().map(|a| a.0).collect();
        if let Some(i) = grid_buttons(ui, &t, "vmwacts", &labels, 3) {
            vmw_action(f, &app, acts[i].1);
        }
        ui.label(RichText::new(&f.vmw_status.0).monospace().color(t.get(f.vmw_status.1)));
        let c = if f.vnc_live.1.is_empty() { t.get("faint") } else { super::theme::col(&f.vnc_live.1) };
        ui.label(RichText::new(&f.vnc_live.0).monospace().strong().color(c));
    });
}

// ---------------------------------------------------------------------- ChangeVM / Command Power
fn vm_row(ui: &mut Ui, t: &super::theme::Tokens, app: &App, name: &str, row: &mut VmRow, alias: bool, id: &str) -> (bool, bool) {
    let cur = name == crate::vbox::vm_name();
    let (mut prog, mut switch) = (false, false);
    egui::Frame::new().fill(if cur { t.get("accent_tint") } else { t.get("raised") }).corner_radius(egui::CornerRadius::same(8)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            toggle(ui, t, &mut row.on, name);
            if cur {
                pill(ui, t, "CURRENT", "accent");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if alias && button(ui, t, "Switch now", "primary").clicked() {
                    switch = true;
                }
                if prog_button(ui, t, app, name) {
                    prog = true;
                }
                let opts = row.opts.clone();
                egui::ComboBox::from_id_salt(format!("{id}-{name}")).selected_text(row.snap.clone()).width(if alias { 170.0 } else { 240.0 }).show_ui(ui, |ui| {
                    for o in opts {
                        ui.selectable_value(&mut row.snap, o.clone(), o);
                    }
                });
                faint(ui, t, "snapshot");
                if alias {
                    let r = ui.add(egui::TextEdit::singleline(&mut row.alias).font(egui::TextStyle::Monospace).hint_text(App::default_alias(name)).desired_width(130.0));
                    let a = if row.alias.is_empty() { App::default_alias(name) } else { row.alias.clone() };
                    r.on_hover_text(format!("Viewers type {}", app.os_word(&a)));
                    faint(ui, t, "name");
                }
            });
        });
    });
    ui.add_space(4.0);
    (prog, switch)
}

fn changevm(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p2;
    if !f.cv_loaded {
        f.cv_refresh(&app);
    }
    let mut dlg: Option<Option<String>> = None;
    let mut save = false;
    card(
        ui,
        &t,
        Some("Whitelisted VMs and snapshots"),
        Some("!changevm switches the active VM and reverts its snapshot. Pick which VMs viewers can switch to, and which snapshot each one reverts to. An empty whitelist means only the current VM is allowed."),
        |ui| {
            ui.horizontal(|ui| {
                let mut on = app.st.lock().changevm_enabled;
                if toggle(ui, &t, &mut on, "Enable !changevm") {
                    // _apply_changevm_enabled
                    app.st.lock().changevm_enabled = on;
                    app.log("[system]", &format!("!changevm {}.", if on { "enabled" } else { "disabled" }), "sysmsg");
                }
                if button(ui, &t, "Add VM", "primary").clicked() {
                    dlg = Some(None);
                }
                if button(ui, &t, "Refresh VM list", "neutral").clicked() {
                    f.vm_lists_reload(&app);
                }
            });
            ui.add_space(6.0);
            if f.cv_names.is_empty() {
                empty_state(ui, &t, "No VMs found", "Add one in VirtualBox (or pick a .vmx on the VMS page) and press Refresh.");
            }
            for n in f.cv_names.clone() {
                if let Some(r) = f.cv_rows.get_mut(&n) {
                    if vm_row(ui, &t, &app, &n, r, false, "cv").0 {
                        dlg = Some(Some(n.clone()));
                    }
                }
            }
            ui.horizontal(|ui| {
                if button(ui, &t, "Save ChangeVM list", "primary").clicked() {
                    save = true;
                }
                faint(ui, &t, &f.cv_hint);
            });
        },
    );
    if let Some(n) = dlg {
        open_prog_dialog(f, &app, n.as_deref());
    }
    if save {
        // _cv_save
        let wl: Vec<String> = f.cv_names.iter().filter(|n| f.cv_rows.get(*n).map(|r| r.on).unwrap_or(false)).cloned().collect();
        let snaps: BTreeMap<String, Value> = f.cv_rows.iter().filter(|(_, r)| !r.snap.trim().is_empty()).map(|(n, r)| (n.clone(), json!(r.snap.trim()))).collect();
        {
            let mut st = app.st.lock();
            st.changevm_whitelist = wl.clone();
            st.changevm_snapshots = snaps.clone();
        }
        {
            let mut c = app.cfg.write();
            c.set("changevm_whitelist", json!(wl));
            c.set("changevm_snapshots", json!(snaps));
        }
        app.save_settings();
        f.cv_hint = format!("saved: {} whitelisted VM(s)", wl.len());
        app.log("[system]", &format!("changevm whitelist: {}", if wl.is_empty() { "current VM only".to_string() } else { format!("{wl:?}") }), "sysmsg");
        f.refresh_osvote(&app);
        g.toast("ChangeVM list saved", "ok");
    }
}

fn command_power(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let mut saved = false;
    let f = &mut g.f.p2;
    card(
        ui,
        &t,
        Some("Who can run VM commands"),
        Some("Set every advanced command to Everyone, Admins only or Disabled, plus an optional per-user countdown. A countdown blocks the same viewer from running that command again until it runs out (0 = off). The owner always gets through."),
        |ui| {
            egui::Grid::new("cp").num_columns(3).spacing([18.0, 8.0]).show(ui, |ui| {
                for h in ["Command", "Access", "Countdown (s)"] {
                    muted(ui, &t, h);
                }
                ui.end_row();
                for (cm, lvl, cd) in f.cp.iter_mut() {
                    ui.label(RichText::new(cm.as_str()).monospace().color(t.get("hi")));
                    segmented(ui, &t, lvl, &[("everyone", "Everyone"), ("admins only", "Admins only"), ("disabled", "Disabled")]);
                    ui.add(egui::TextEdit::singleline(cd).desired_width(100.0));
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                if button(ui, &t, "Save command power", "primary").clicked() {
                    // _cp_save
                    let mut power = BTreeMap::new();
                    for (cm, lvl, cd) in &f.cp {
                        let v = cd.trim().parse::<f64>().unwrap_or(0.0).clamp(0.0, 3600.0);
                        power.insert(cm.clone(), json!({"level": lvl, "countdown": v}));
                    }
                    app.st.lock().command_power = power.clone();
                    app.cfg.write().set("command_power", json!(power));
                    app.save_settings();
                    f.cp_hint = format!("saved: {} command(s)", power.len());
                    app.log("[system]", &format!("command power updated: {} command(s)", power.len()), "sysmsg");
                    saved = true;
                }
                faint(ui, &t, &f.cp_hint);
            });
        },
    );
    if saved {
        g.toast("Command power saved", "ok");
    }
}

// ---------------------------------------------------------------------- OS voting
fn osv_set(app: &App, key: &str, value: Value) {
    if key == "vote_time" {
        crate::votes::set_vote_timeout(value.as_i64().unwrap_or(60));
    }
    app.cfg.write().set(key, value);
    app.save_settings();
}

fn osv_clashes(app: &App) -> Vec<String> {
    let taken = app.builtin_cmd_names();
    let pre = app.prefix();
    app.votable_vms().into_iter().filter(|(_, a)| taken.contains(a)).map(|(n, a)| format!("{n} ({pre}{a})")).collect()
}

fn osv_live_text(app: &App) -> String {
    let now = now_f();
    let mut items: Vec<(String, usize, i64, i64)> = app
        .votes
        .lock()
        .list
        .iter()
        .filter(|(_, v)| v.os)
        .map(|(_, v)| (v.os_name.clone(), v.voters.len(), v.target, (v.expires - now).max(0.0) as i64))
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.1));
    let mut lines: Vec<String> = items
        .iter()
        .map(|(os, n, need, left)| {
            let fill = ((20.0 * *n as f64 / (*need).max(1) as f64).round() as usize).min(20);
            let name: String = os.chars().take(28).collect();
            format!("{name:<28} [{}{}] {n}/{need}  {left}s", "#".repeat(fill), ".".repeat(20 - fill))
        })
        .collect();
    if lines.is_empty() {
        let st = app.st.lock();
        let (on, cv, sw, last) = (st.osvoting_enabled, st.changevm_enabled, st.switching_vm, st.os_last_switch);
        drop(st);
        if !(on && cv) {
            lines.push("OS voting is off.".into());
        } else if sw {
            lines.push("Switching VMs...".into());
        } else {
            let cool = app.cfg_int("osvote_cooldown", 300, 0, 7200);
            let left = (last + cool as f64 - now) as i64;
            if left > 0 {
                lines.push(format!("No OS vote running. Next vote opens in {}m {:02}s.", left / 60, left % 60));
            } else {
                let o = app.osvote_options_text(&app.votable_vms());
                lines.push(format!("No OS vote running. Chat can start one with {}.", if o.is_empty() { "- pick votable VMs below".into() } else { o }));
            }
        }
    }
    lines.join("\n")
}

fn osvoting(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    if !g.f.p2.osv_loaded {
        g.f.p2.refresh_osvote(&app);
    }
    let mut toasts: Vec<(String, &str)> = vec![];
    let pre = app.prefix();
    card(
        ui,
        &t,
        Some("OS voting"),
        Some("Viewers vote for the next OS with the vote command plus the OS name. The first OS to reach the votes needed wins, the current VM shuts down and the winner starts from its snapshot."),
        |ui| {
            let mut on = app.st.lock().osvoting_enabled;
            if toggle(ui, &t, &mut on, "Enable viewer voting") {
                // toggle_osvoting
                app.set_osvoting(on);
                if on && !app.st.lock().changevm_enabled {
                    toasts.push(("OS voting is on, but !changevm is turned off on the ChangeVM page".into(), "warn"));
                } else if on && app.votable_vms().is_empty() {
                    toasts.push(("OS voting is on - now pick the votable VMs below".into(), "info"));
                }
            }
            egui::Grid::new("osv").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                ui.label("How chat votes");
                ui.vertical(|ui| {
                    let mut style = app.osvote_style();
                    if segmented(ui, &t, &mut style, &[("cmd", "Command + name"), ("direct", "Name as command"), ("both", "Both")]) {
                        // _osv_set_style
                        osv_set(&app, "osvote_style", json!(style));
                        let bad = if style != "cmd" { osv_clashes(&app) } else { vec![] };
                        if !bad.is_empty() {
                            toasts.push((format!("These names are already commands, give them another name: {}", bad.join(", ")), "warn"));
                        } else {
                            let ex: Vec<String> = app.votable_vms().iter().take(3).map(|(_, a)| app.os_word(a)).collect();
                            toasts.push((format!("Chat votes like: {}", if ex.is_empty() { "pick votable VMs below".into() } else { ex.join(", ") }), "ok"));
                            g.f.p2.osv_loaded = false;
                        }
                    }
                    faint(ui, &t, "Command + name: !os win7.   Name as command: !win7, !winxp, !win10 - each votable VM's name below is its own command.");
                });
                ui.end_row();
                ui.label("Vote command");
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&pre).monospace().color(t.get("muted")));
                        let r = ui.add(egui::TextEdit::singleline(&mut g.f.p2.osv_cmd).font(egui::TextStyle::Monospace).hint_text("changevm").desired_width(200.0));
                        if r.lost_focus() {
                            // _osv_set_cmd
                            let raw = g.f.p2.osv_cmd.trim().trim_start_matches('!').to_lowercase();
                            let mut clean: String = raw.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_').collect();
                            if clean.is_empty() {
                                clean = "changevm".into();
                            }
                            if crate::encfilter::KNOWN_CMDS.contains(&clean.as_str()) && clean != "changevm" {
                                toasts.push((format!("!{clean} is already a command, pick another name"), "bad"));
                                g.f.p2.osv_cmd = app.osvote_cmd_name();
                            } else {
                                g.f.p2.osv_cmd = clean.clone();
                                if clean != app.cfg.read().str("osvote_cmd", "") {
                                    osv_set(&app, "osvote_cmd", json!(clean));
                                    toasts.push((format!("OS vote command is now {pre}{clean}"), "ok"));
                                    g.f.p2.osv_loaded = false;
                                }
                            }
                        }
                    });
                    faint(ui, &t, "Used with Command + name, like !os win7. Mods can always force a switch with !changevm <name>.");
                });
                ui.end_row();
                ui.label("Votes needed");
                ui.vertical(|ui| {
                    let mut v = app.cfg_int("osvote_needed", 3, 1, 200);
                    if spin(ui, &mut v, 1, 200) {
                        osv_set(&app, "osvote_needed", json!(v));
                    }
                    faint(ui, &t, "How many different viewers must vote for the same OS.");
                });
                ui.end_row();
                ui.label("Vote time");
                ui.vertical(|ui| {
                    if let Some(v) = seg_num(ui, &t, app.cfg_int("osvote_time", 90, 15, 1800) as f64, &[(30.0, "30s"), (60.0, "1m"), (90.0, "90s"), (120.0, "2m"), (300.0, "5m")]) {
                        osv_set(&app, "osvote_time", json!(v as i64));
                    }
                    faint(ui, &t, "An OS vote that doesn't reach the votes needed in time is dropped.");
                });
                ui.end_row();
                ui.label("Cooldown after a switch");
                ui.vertical(|ui| {
                    if let Some(v) = seg_num(ui, &t, app.cfg_int("osvote_cooldown", 300, 0, 7200) as f64, &[(0.0, "Off"), (120.0, "2m"), (300.0, "5m"), (600.0, "10m"), (1800.0, "30m")]) {
                        osv_set(&app, "osvote_cooldown", json!(v as i64));
                    }
                    faint(ui, &t, "Stops chat from flipping the OS again right away.");
                });
                ui.end_row();
            });
        },
    );
    gap(ui);
    card(ui, &t, Some("Live vote"), Some("What chat is voting for right now."), |ui| {
        ui.horizontal(|ui| {
            if button(ui, &t, "Cancel OS vote", "danger").clicked() {
                // _osv_cancel
                let n = {
                    let mut v = app.votes.lock();
                    let before = v.list.len();
                    v.list.retain(|(_, x)| !x.os);
                    before - v.list.len()
                };
                if n > 0 {
                    app.vote_say("the OS vote was cancelled.", None, 0.0);
                }
                toasts.push((if n > 0 { "OS vote cancelled" } else { "No OS vote running" }.into(), if n > 0 { "ok" } else { "info" }));
            }
            if button(ui, &t, "Reset cooldown", "neutral").clicked() {
                app.st.lock().os_last_switch = 0.0;
                toasts.push(("OS vote cooldown reset".into(), "ok"));
            }
        });
        ui.label(RichText::new(osv_live_text(&app)).monospace());
    });
    gap(ui);
    let mut dlg: Option<Option<String>> = None;
    let mut switch: Option<String> = None;
    let mut save = false;
    let f = &mut g.f.p2;
    card(
        ui,
        &t,
        Some("Votable VMs"),
        Some("Turn on the VMs chat can vote for. The name is what viewers type; leave it empty to use the VM name without spaces. Each VM starts from the snapshot picked here."),
        |ui| {
            ui.horizontal(|ui| {
                if button(ui, &t, "Add VM", "primary").clicked() {
                    dlg = Some(None);
                }
                if button(ui, &t, "Refresh", "neutral").clicked() {
                    f.vm_lists_reload(&app);
                }
            });
            if f.osv_names.is_empty() {
                empty_state(ui, &t, "No VMs found", "Check the VBoxManage path on the VM Config page, or pick a .vmx on the VMS page.");
            }
            for n in f.osv_names.clone() {
                if let Some(r) = f.osv_rows.get_mut(&n) {
                    let (p, s) = vm_row(ui, &t, &app, &n, r, true, "osv");
                    if p {
                        dlg = Some(Some(n.clone()));
                    }
                    if s {
                        switch = Some(n.clone());
                    }
                }
            }
            ui.horizontal(|ui| {
                if button(ui, &t, "Save votable VMs", "primary").clicked() {
                    save = true;
                }
                faint(ui, &t, &f.osv_hint);
            });
        },
    );
    gap(ui);
    card(ui, &t, Some("Other votes"), Some("Votes needed when viewers type !revert, !restartvm or !forcefixvm, and how long those votes stay open."), |ui| {
        egui::Grid::new("ov").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("!revert");
            let mut v = app.vote_need("revert");
            if spin_sfx(ui, &mut v, 1, 100, " votes") {
                osv_set(&app, "vote_needed_revert", json!(v));
            }
            ui.end_row();
            ui.label("!restartvm / !forcefixvm");
            let mut v = app.vote_need("restart");
            if spin_sfx(ui, &mut v, 1, 100, " votes") {
                osv_set(&app, "vote_needed_restart", json!(v));
            }
            ui.end_row();
            ui.label("Vote time");
            if let Some(v) = seg_num(ui, &t, app.cfg_int("vote_time", 60, 15, 900) as f64, &[(30.0, "30s"), (60.0, "1m"), (120.0, "2m"), (300.0, "5m")]) {
                osv_set(&app, "vote_time", json!(v as i64));
            }
            ui.end_row();
        });
    });
    if let Some(n) = dlg {
        open_prog_dialog(f, &app, n.as_deref());
    }
    if let Some(n) = switch {
        // _osv_switch_now
        if n == crate::vbox::vm_name() {
            toasts.push((format!("Already running {n}"), "info"));
        } else {
            let s = app.st.lock().changevm_snapshots.get(&n).map(vstr).unwrap_or_default();
            if app.switch_to_vm(&n, &s, "[console]") {
                toasts.push((format!("Switching to {n}..."), "info"));
            }
        }
    }
    if save {
        // _osv_save
        let mut wl = vec![];
        let mut aliases = serde_json::Map::new();
        let mut snaps = app.st.lock().changevm_snapshots.clone();
        let mut seen: HashMap<String, String> = HashMap::new();
        let builtin = app.builtin_cmd_names();
        let style = app.osvote_style();
        let mut bad = None;
        for n in &f.osv_names {
            let Some(r) = f.osv_rows.get(n) else { continue };
            if r.on {
                wl.push(n.clone());
            }
            let a = App::vm_slug(&r.alias);
            if !a.is_empty() {
                aliases.insert(n.clone(), json!(a));
            }
            if !r.snap.trim().is_empty() {
                snaps.insert(n.clone(), json!(r.snap.trim()));
            }
            let key = if a.is_empty() { App::default_alias(n) } else { a };
            if r.on {
                if let Some(other) = seen.get(&key) {
                    bad = Some(format!("{n} and {other} both use the name '{key}' - give one a different name"));
                    break;
                }
                seen.insert(key.clone(), n.clone());
                if style != "cmd" && builtin.contains(&key) {
                    bad = Some(format!("{pre}{key} is already a command - give {n} another name"));
                    break;
                }
            }
        }
        if let Some(b) = bad {
            toasts.push((b, "bad"));
        } else {
            {
                let mut st = app.st.lock();
                st.changevm_whitelist = wl.clone();
                st.changevm_snapshots = snaps.clone();
            }
            {
                let mut c = app.cfg.write();
                c.set("changevm_whitelist", json!(wl));
                c.set("changevm_snapshots", json!(snaps));
                c.set("changevm_aliases", Value::Object(aliases));
            }
            app.save_settings();
            app.log("[system]", &format!("votable VMs: {}", if wl.is_empty() { "none".to_string() } else { wl.join(", ") }), "sysmsg");
            toasts.push((format!("Saved {} votable VM(s)", wl.len()), "ok"));
            f.refresh_osvote(&app);
            if f.cv_loaded {
                f.cv_refresh(&app);
            }
        }
    }
    if !g.f.p2.osv_loaded {
        g.f.p2.refresh_osvote(&app);
    }
    for (m, k) in toasts {
        g.toast(&m, k);
    }
}

// ---------------------------------------------------------------------- Discord
fn discord(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let dc = app.discord.clone();
    let hint = g.discord_hint.clone();
    let f = &mut g.f.p2;
    let running = dc.running();
    let mode = app.cfg.read().str("discord_mode", "crossplay");
    let (state, detail) = dc.state();
    // header (BridgeMark + state + the crossplay button)
    ui.horizontal(|ui| {
        dot(ui, match state.as_str() {
            "online" => t.get("ok"),
            "connecting" | "installing" => t.get("warn"),
            "error" => t.get("bad"),
            _ => t.get("faint"),
        }, 16.0, state == "online");
        ui.vertical(|ui| {
            ui.label(RichText::new("Discord bridge").size(20.0).strong().color(t.get("hi")));
            let mut txt = match state.as_str() {
                "online" => "Online".to_string(),
                "connecting" => "Connecting".into(),
                "installing" => "Installing discord.py".into(),
                "error" => "Problem".into(),
                "stopped" => "Stopped".into(),
                s => crate::ui::theme::sentence_case(s),
            };
            if dc.online() {
                let ch = dc.channel_name(app.did("discord_channel_id"));
                txt = format!("Online as {}{}", dc.user_tag(), if ch.is_empty() { "  -  pick a command channel below".to_string() } else { format!("  -  commands from {ch}") });
            } else if !detail.is_empty() {
                txt = format!("{txt} - {detail}");
            }
            let role = match state.as_str() {
                "online" => "ok",
                "connecting" | "installing" => "warn",
                "error" => "bad",
                _ => "muted",
            };
            ui.label(RichText::new(txt).color(t.get(role)));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (label, var) = if running {
                ("Stop the Discord bot", "danger")
            } else if mode == "crossplay" {
                ("Enable Discord & YouTube crossplay", "primary")
            } else {
                ("Enable Discord bot", "primary")
            };
            if button(ui, &t, label, var).clicked() {
                app.toggle_crossplay(&f.dc_token, &mode);
            }
        });
    });
    gap(ui);
    card(ui, &t, Some("Bot token"), Some("From the Discord Developer Portal > your app > Bot > Reset Token. It is saved (encrypted on Windows) so it survives a crash or restart."), |ui| {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut f.dc_token).password(!f.dc_show).font(egui::TextStyle::Monospace).hint_text("Paste the bot token").desired_width(ui.available_width() - 200.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            toggle(ui, &t, &mut f.dc_show, "Show");
            if button(ui, &t, "Save token", "neutral").clicked() || enter {
                app.save_discord_token(&f.dc_token);
                if !crate::secrets::discord_token_load().is_empty() {
                    f.dc_token = App::discord_token_mask();
                }
            }
        });
        if !hint.0.is_empty() {
            ui.label(RichText::new(&hint.0).size(11.5).color(t.get(if hint.1.is_empty() { "muted" } else { hint.1.as_str() })));
        }
    });
    gap(ui);
    card(ui, &t, Some("Mode"), None, |ui| {
        ui.columns(2, |cols| {
            for (i, (val, title, sub)) in [
                ("crossplay", "Discord + YouTube crossplay", "Both chats drive the VM at once. Votes and commands are shared."),
                ("discord", "Discord only", "Only Discord can run commands. YouTube chat still shows, but its commands are ignored."),
            ]
            .iter()
            .enumerate()
            {
                let on = mode == *val;
                let r = egui::Frame::new()
                    .fill(if on { t.get("accent_tint") } else { t.get("raised") })
                    .stroke(egui::Stroke::new(1.0, if on { t.get("accent") } else { t.get("line") }))
                    .corner_radius(egui::CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(12))
                    .show(&mut cols[i], |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(*title).strong().color(t.get("hi")));
                        ui.label(RichText::new(*sub).size(11.5).color(t.get("muted")));
                    })
                    .response
                    .interact(egui::Sense::click());
                if r.clicked() && !on {
                    app.on_discord_mode(val);
                }
            }
        });
    });
    gap(ui);
    card(
        ui,
        &t,
        Some("Server & channels"),
        Some("Pick these after the bot is online. The command channel is where viewers type: a text channel, or the chat inside a voice channel (VC:), the bot reads it without joining the call."),
        |ui| {
            if button(ui, &t, "Refresh", "neutral").clicked() && !app.discord_rescan() {
                g_toast_later(ui, "Start the bot first");
            }
            // _fill_discord_combos / _fill_channel_combos
            let guilds = dc.guilds();
            let gid = app.did("discord_guild_id");
            if gid == 0 {
                if let Some(first) = guilds.first() {
                    app.discord_set_guild(first.0);
                }
            }
            let gsel = guilds.iter().find(|x| x.0 == gid).map(|x| format!("{}  ({})", x.1, x.0)).unwrap_or_else(|| {
                if gid != 0 && guilds.is_empty() {
                    format!("saved server {gid}")
                } else if guilds.is_empty() {
                    "(bot offline - start it, then Refresh)".into()
                } else {
                    String::new()
                }
            });
            let chans: Vec<(u64, String)> = guilds
                .iter()
                .find(|x| x.0 == gid)
                .map(|x| x.2.iter().map(|(cid, name, ok)| (*cid, format!("{}{}", dc.chan_label(*cid, name), if *ok { "" } else { "  (no access)" }))).collect())
                .unwrap_or_default();
            egui::Grid::new("dcg").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("Server");
                egui::ComboBox::from_id_salt("dcguild").selected_text(gsel).width(360.0).show_ui(ui, |ui| {
                    for (id, name, _) in &guilds {
                        if ui.selectable_label(*id == gid, format!("{name}  ({id})")).clicked() {
                            app.discord_set_guild(*id);
                        }
                    }
                });
                ui.end_row();
                for (label, key, cfgkey, allow_none) in [("Command channel", "channel", "discord_channel_id", false), ("Log channel (optional)", "log", "discord_log_channel_id", true)] {
                    ui.label(label);
                    let cur = app.did(cfgkey);
                    let sel = chans.iter().find(|c| c.0 == cur).map(|c| c.1.clone()).unwrap_or_else(|| {
                        if cur != 0 && chans.is_empty() {
                            format!("saved channel {cur}")
                        } else if allow_none && cur == 0 {
                            "(none)".into()
                        } else if chans.is_empty() {
                            "(no channels)".into()
                        } else {
                            String::new()
                        }
                    });
                    egui::ComboBox::from_id_salt(format!("dc{key}")).selected_text(sel).width(360.0).show_ui(ui, |ui| {
                        if allow_none && ui.selectable_label(cur == 0, "(none)").clicked() {
                            app.discord_pick_channel(key, None);
                        }
                        for (cid, l) in &chans {
                            if ui.selectable_label(*cid == cur, l).clicked() {
                                app.discord_pick_channel(key, Some(*cid));
                            }
                        }
                    });
                    ui.end_row();
                }
                ui.label("Extra owner IDs");
                ui.vertical(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut f.dc_owner).font(egui::TextStyle::Monospace).hint_text("123456789012345678, ...").desired_width(360.0));
                    if r.lost_focus() {
                        app.save_discord_owners(&f.dc_owner);
                    }
                    faint(ui, &t, "Server admins already count as mods. Add user IDs here (comma-separated) to grant owner rights to specific people.");
                });
                ui.end_row();
            });
            for (key, label) in [("discord_screens", "Post a VM screenshot with each 'Pressed:' batch"), ("discord_log_all", "Log every command and message to the log channel")] {
                let mut on = app.cfg.read().bool(key, true);
                if toggle(ui, &t, &mut on, label) {
                    app.save_discord_toggle(key, on);
                }
            }
        },
    );
    gap(ui);
    card(
        ui,
        &t,
        Some("File drop (!sendfile)"),
        Some("Admins and the owner type !sendfile with a file attached (or upload it right after) and the bot copies it onto the VM desktop. The file is never opened on this PC: it goes to a temp folder, is copied into the VM with VirtualBox Guest Additions or VMware Tools, and is deleted right away."),
        |ui| {
            if button(ui, &t, "Send test file", "go").clicked() {
                app.test_sendfile(&f.sf_user, &f.sf_dir, &f.sf_pass);
                f.sf_pass.clear();
            }
            let mut on = app.cfg.read().bool("sendfile_enabled", true);
            if toggle(ui, &t, &mut on, "Let admins and the owner send files to the VM") {
                app.save_discord_toggle("sendfile_enabled", on);
            }
            let saved_pw = !crate::secrets::guest_password_load().is_empty();
            egui::Grid::new("sf").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("VM username");
                let r1 = ui.add(egui::TextEdit::singleline(&mut f.sf_user).font(egui::TextStyle::Monospace).hint_text("Windows user inside the VM").desired_width(360.0));
                ui.end_row();
                ui.label("VM password");
                let mut save = r1.lost_focus();
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let r = ui.add(egui::TextEdit::singleline(&mut f.sf_pass).password(true).hint_text(if saved_pw { "saved - type to change" } else { "password of that user" }).desired_width(280.0));
                        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || button(ui, &t, "Save", "primary").clicked() {
                            save = true;
                        }
                    });
                    faint(ui, &t, "Used only to copy files into the VM. Stored encrypted for your Windows account.");
                });
                ui.end_row();
                ui.label("Put files in");
                ui.vertical(|ui| {
                    if ui.add(egui::TextEdit::singleline(&mut f.sf_dir).font(egui::TextStyle::Monospace).hint_text("C:\\Users\\{user}\\Desktop").desired_width(360.0)).lost_focus() {
                        save = true;
                    }
                    faint(ui, &t, "Folder inside the VM. Leave empty for that user's Desktop.");
                });
                ui.end_row();
                if save && app.save_sendfile_settings(&f.sf_user, &f.sf_dir, &f.sf_pass) {
                    f.sf_pass.clear();
                }
                ui.label("Max file size");
                let cur_mb = app.cfg.read().i64("sendfile_max_mb", 50) as f64;
                if let Some(v) = seg_num(ui, &t, cur_mb, &[(10.0, "10 MB"), (25.0, "25 MB"), (50.0, "50 MB"), (100.0, "100 MB")]) {
                    app.cfg.write().set("sendfile_max_mb", json!(v as i64));
                    app.save_settings();
                }
                ui.end_row();
            });
        },
    );
    gap(ui);
    // Encoding filter + _sync_security_marks
    let on = app.b64_filter_on();
    card(
        ui,
        &t,
        Some("Encoding filter"),
        Some("Blocks base64, base32, base16/hex, base58, base62, base36, base85/ascii85, binary, escape sequences, char codes and decoder calls on YouTube and Discord. A long code-looking token only counts when it really decodes to text, a file or a program, so links, hashes, IDs, passwords and normal scripts get through. The console, the owner, admins and mods are never blocked. A blocked command is not run and the viewer gets a warning; only repeat offenders are blocked from commands, and the block runs out by itself. !tob64 / !eb64 turn it off / on, !unblock <user> clears one sender."),
        |ui| {
            ui.horizontal(|ui| {
                let mut v = on;
                if toggle(ui, &t, &mut v, "Block encoded payloads from viewers") {
                    app.set_b64_filter(v);
                }
                pill(ui, &t, if on { "ON" } else { "OFF" }, if on { "ok" } else { "bad" });
            });
            let (strikes, mins) = app.enc_policy();
            egui::Grid::new("encp").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("Block from commands on the");
                ui.horizontal(|ui| {
                    if let Some(v) = seg_num(ui, &t, strikes as f64, &[(1.0, "1st"), (2.0, "2nd"), (3.0, "3rd"), (5.0, "5th")]) {
                        app.cfg.write().set("enc_strikes", json!(v as i64));
                        app.save_settings();
                    }
                    muted(ui, &t, "encoded command within 10 min");
                });
                ui.end_row();
                ui.label("Block lasts");
                let opts = [("10", "10 min"), ("60", "1 hour"), ("1440", "1 day"), ("0", "Until unblocked")];
                let mut cur = if mins == 0 { "0".to_string() } else { [10i64, 60, 1440].iter().min_by_key(|v| (*v - mins).abs()).unwrap().to_string() };
                if segmented(ui, &t, &mut cur, &opts) {
                    app.cfg.write().set("enc_ban_minutes", json!(cur.parse::<i64>().unwrap_or(60)));
                    app.save_settings();
                }
                ui.end_row();
            });
            let (rows, users) = {
                let mut lst = app.offenders.lock();
                let expired = !lst.expire().is_empty();
                let now = now_f();
                let mut items: Vec<(&String, &crate::encfilter::Offense)> = lst.0.iter().collect();
                items.sort_by(|a, b| b.1.t.partial_cmp(&a.1.t).unwrap_or(std::cmp::Ordering::Equal));
                let rows: Vec<String> = items
                    .iter()
                    .map(|(u, e)| {
                        let left = if e.until > 0.0 { format!("{} min left", (((e.until - now) / 60.0).floor() as i64 + 1).max(1)) } else { "until unblocked".into() };
                        let m = e.msg.replace('\n', " ");
                        format!("{u}  |  {left}  |  {}{}", e.why, if m.is_empty() { String::new() } else { format!("  |  {}", m.chars().take(90).collect::<String>()) })
                    })
                    .collect();
                let users: Vec<String> = items.iter().map(|(u, _)| (*u).clone()).collect();
                drop(lst);
                if expired {
                    app.save_offenders();
                }
                (rows, users)
            };
            ui.horizontal(|ui| {
                let n = users.len();
                ui.label(RichText::new(if n > 0 { format!("{n} sender{} blocked from commands right now.", if n != 1 { "s" } else { "" }) } else { "Nobody is blocked.".into() }).size(11.5).color(t.get(if n > 0 { "warn" } else { "muted" })));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, &t, "Clear the block list", "neutral").clicked() {
                        app.clear_offenders();
                    }
                    if button(ui, &t, "Unblock selected", "primary").clicked() {
                        match f.enc_sel.and_then(|i| users.get(i)) {
                            Some(u) => app.enc_unblock(Some(u)),
                            None => g_toast_later(ui, "Select a blocked sender first"),
                        }
                        f.enc_sel = None;
                    }
                });
            });
            let shown = if rows.is_empty() { vec!["(nobody)".to_string()] } else { rows };
            list_box(ui, "enclist", &shown, &mut f.enc_sel, 120.0);
            faint(ui, &t, "Recently blocked commands");
            let hits: Vec<String> = app
                .st
                .lock()
                .enc_hits
                .iter()
                .rev()
                .map(|h| {
                    let ts = chrono::DateTime::from_timestamp(h["t"].as_f64().unwrap_or(0.0) as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default();
                    let msg: String = vstr(&h["msg"]).chars().take(120).collect();
                    format!("{ts} {:<7} {:<18} {} {}  |  {msg}", vstr(&h["src"]), vstr(&h["user"]), if h["banned"].as_bool().unwrap_or(false) { "BLOCKED " } else { "warned  " }, vstr(&h["why"]))
                })
                .collect();
            let hits = if hits.is_empty() { vec!["(nothing blocked yet)".to_string()] } else { hits };
            egui::ScrollArea::vertical().id_salt("enchits").max_height(120.0).auto_shrink([false, true]).show(ui, |ui| {
                for h in &hits {
                    ui.label(RichText::new(h).monospace().size(11.0));
                }
            });
            faint(ui, &t, "Test a message");
            if ui.add(egui::TextEdit::singleline(&mut f.enc_test).font(egui::TextStyle::Monospace).hint_text("paste a chat message or command to see if the filter would block it").desired_width(f32::INFINITY)).changed() {
                f.enc_test_res = app.enc_test_run(&f.enc_test);
            }
            if !f.enc_test_res.0.is_empty() {
                ui.label(RichText::new(&f.enc_test_res.0).color(t.get(f.enc_test_res.1)));
            }
        },
    );
    gap(ui);
    // Live status (_discord_poll)
    let stats = dc.stats();
    card(ui, &t, Some("Live status"), None, |ui| {
        ui.horizontal(|ui| {
            let bot = match state.as_str() {
                "online" => "online",
                "connecting" => "...",
                "installing" => "setup",
                "error" => "error",
                "stopped" => "off",
                s => s,
            };
            let role = match state.as_str() {
                "online" => "ok",
                "error" => "bad",
                _ => "muted",
            };
            stat_cell(ui, &t, "Bot", bot, role);
            for (title, key) in [("Messages", "in"), ("Commands", "cmds"), ("Screens", "shots"), ("Blocked", "blocked"), ("Errors", "errors")] {
                stat_cell(ui, &t, title, &stats.get(key).map(vstr).unwrap_or_else(|| "0".into()), "hi");
            }
        });
        muted(ui, &t, "Recent events");
        let ev = dc.events();
        egui::ScrollArea::vertical().id_salt("dcev").max_height(170.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
            for (ts, line) in ev.iter().skip(ev.len().saturating_sub(40)) {
                ui.label(RichText::new(format!("{ts}  {line}")).monospace().size(11.0));
            }
        });
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(700));
}

/// A toast from inside a closure that can't reach the Gui: goes through the app's UI queue.
fn g_toast_later(_ui: &Ui, text: &str) {
    if let Some(a) = crate::web::MAIN_APP.get() {
        a.toast(text, "info");
    }
}

/// StatCell
fn stat_cell(ui: &mut Ui, t: &super::theme::Tokens, title: &str, val: &str, role: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(title).size(11.0).color(t.get("faint")));
        ui.label(RichText::new(val).size(18.0).strong().color(t.get(role)));
    });
    ui.add_space(18.0);
}

// ---------------------------------------------------------------------- AI
impl Forms2 {
    fn ai_cur_provider(&self, app: &App) -> String {
        prov_by_name(&self.ai_prov).map(|p| p.key.to_string()).unwrap_or_else(|| {
            let p = app.ai.pcfg("provider", "ollama");
            if p.is_empty() { "ollama".into() } else { p }
        })
    }

    fn ai_fill_conn(&mut self, app: &App) {
        let pk = self.ai_cur_provider(app);
        self.ai_url = ai_get(app, &format!("url_{pk}")).map(|v| vstr(&v)).unwrap_or_default();
        self.ai_key = ai_get(app, &format!("key_{pk}")).map(|v| vstr(&v)).unwrap_or_default();
        self.ai_fill_models(app);
    }

    /// Returns None on a bad address, else whether the address changed.
    fn ai_save_conn(&mut self, app: &App) -> Option<bool> {
        let pk = self.ai_cur_provider(app);
        let raw = self.ai_url.trim().to_string();
        let mut url = raw.clone();
        if !raw.is_empty() {
            match crate::ai::ai_base_url(&pk, &raw) {
                Ok(u) => url = u,
                Err(e) => {
                    app.toast(&e, "warn");
                    self.ai_found = e;
                    return None;
                }
            }
            if url != raw {
                self.ai_url = url.clone();
            }
        }
        let changed = url != ai_get(app, &format!("url_{pk}")).map(|v| vstr(&v)).unwrap_or_default();
        ai_set(app, &format!("url_{pk}"), json!(url));
        ai_set(app, &format!("key_{pk}"), json!(self.ai_key.trim()));
        Some(changed)
    }

    fn ai_fill_models(&mut self, app: &App) {
        let pk = self.ai_cur_provider(app);
        let res = app.ai_probe_res.lock().clone().unwrap_or(Value::Null);
        let show_all = ai_get(app, "all_models").and_then(|v| v.as_bool()).unwrap_or(false);
        let mut names: Vec<String> = res[&pk]["models"]
            .as_array()
            .map(|a| a.iter().filter(|m| show_all || m["vision"].as_bool().unwrap_or(false)).map(|m| vstr(&m["name"])).collect())
            .unwrap_or_default();
        let cur = app.ai.pcfg("model", "");
        if !cur.is_empty() && !names.contains(&cur) {
            names.insert(0, cur.clone());
        }
        self.ai_model = if names.contains(&cur) { cur } else { names.first().cloned().unwrap_or_default() };
        self.ai_models = if names.is_empty() { vec![String::new()] } else { names };
    }

    fn ai_pick_model(&mut self, app: &App) {
        let mdl = self.ai_model.trim().to_string();
        let pk = self.ai_cur_provider(app);
        ai_set(app, "provider", json!(pk));
        ai_set(app, "model", json!(mdl));
        let caps = ai_get(app, "model_caps").unwrap_or(Value::Null);
        let info = &caps[format!("{pk}:{mdl}")];
        if info.is_object() && !info["vision"].as_bool().unwrap_or(false) {
            app.toast(&format!("{mdl} doesn't seem to read images - the AI needs a vision model to see the VM"), "warn");
        } else {
            app.toast(&format!("AI model: {mdl}"), "ok");
        }
    }

    fn ai_detect(&mut self, app: &Arc<App>, only: Option<String>) {
        if self.ai_save_conn(app).is_none() {
            return;
        }
        self.ai_found = "Looking for AI apps ...".into();
        let bg = self.bg.clone();
        let me = app.clone();
        app.run_bg("ai-detect", move || {
            let keys: Vec<String> = match only {
                Some(k) => vec![k],
                None => crate::ai::AI_PROVIDERS.iter().map(|p| p.key.to_string()).collect(),
            };
            let mut res = me.ai_probe_res.lock().clone().and_then(|v| v.as_object().cloned()).unwrap_or_default();
            let hs: Vec<_> = keys
                .into_iter()
                .map(|k| {
                    let url = ai_get(&me, &format!("url_{k}")).map(|v| vstr(&v)).unwrap_or_default();
                    let key = ai_get(&me, &format!("key_{k}")).map(|v| vstr(&v)).unwrap_or_default();
                    std::thread::spawn(move || {
                        if k == "custom" && url.is_empty() {
                            return (k, json!({"ok": false, "models": [], "error": "no address set"}));
                        }
                        let r = crate::ai::ai_probe(&k, &url, &key, 2.5);
                        (k, r)
                    })
                })
                .collect();
            for h in hs {
                if let Ok((k, r)) = h.join() {
                    res.insert(k, r);
                }
            }
            bg.lock().ai_probe = Some(Value::Object(res));
            super::poke();
        });
    }

    /// _ai_detected
    fn ai_detected(&mut self, app: &App, res: Value) {
        let mut caps = ai_get(app, "model_caps").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let mut parts = vec![];
        for p in crate::ai::AI_PROVIDERS.iter() {
            let r = &res[p.key];
            if r.is_null() {
                continue;
            }
            if r["ok"].as_bool().unwrap_or(false) {
                let models = r["models"].as_array().cloned().unwrap_or_default();
                let vis = models.iter().filter(|m| m["vision"].as_bool().unwrap_or(false)).count();
                for m in &models {
                    caps.insert(format!("{}:{}", p.key, vstr(&m["name"])), json!({"vision": m["vision"].as_bool().unwrap_or(false), "thinking": m["thinking"].as_bool().unwrap_or(false)}));
                }
                parts.push(format!("{}: {vis} vision model(s) of {}", p.name, models.len()));
            } else if p.key != "custom" || vstr(&r["error"]) != "no address set" {
                let e = vstr(&r["error"]);
                parts.push(format!("{}: {}", p.name, if e.is_empty() { "not found".into() } else { e }));
            }
        }
        ai_set(app, "model_caps", Value::Object(caps));
        let ok: Vec<&str> = crate::ai::AI_PROVIDERS.iter().filter(|p| res[p.key]["ok"].as_bool().unwrap_or(false)).map(|p| p.name).collect();
        let cur = prov_by_key(&self.ai_cur_provider(app));
        let cr = &res[cur.key];
        let missing: Vec<&str> = crate::ai::AI_PROVIDERS
            .iter()
            .filter(|p| p.key != cur.key && !res[p.key].is_null() && !res[p.key]["ok"].as_bool().unwrap_or(false) && vstr(&res[p.key]["error"]) == "not running")
            .map(|p| p.name)
            .collect();
        let mut lines = vec![];
        if !cr.is_null() {
            if cr["ok"].as_bool().unwrap_or(false) {
                let models = cr["models"].as_array().cloned().unwrap_or_default();
                let vis = models.iter().filter(|m| m["vision"].as_bool().unwrap_or(false)).count();
                lines.push(format!(
                    "{} at {}: {vis} vision model(s) of {}{}",
                    cur.name,
                    vstr(&cr["url"]),
                    models.len(),
                    if vis == 0 && cur.kind == "ollama" { ". Get one with: ollama pull qwen2.5vl" } else { "" }
                ));
            } else {
                let u = vstr(&cr["url"]);
                let e = vstr(&cr["error"]);
                lines.push(format!("{} at {}: {}", cur.name, if u.is_empty() { "?".into() } else { u }, if e.is_empty() { "not found".into() } else { e }));
            }
        }
        for x in parts {
            if !x.starts_with(&format!("{}:", cur.name)) && !missing.iter().any(|m| x == format!("{m}: not running")) {
                lines.push(x);
            }
        }
        if !missing.is_empty() {
            lines.push(format!("Not running here: {}", missing.join(", ")));
        }
        if ok.is_empty() {
            lines.push("No AI app found. Install Ollama (ollama.com) and run: ollama pull qwen2.5vl".into());
        }
        self.ai_found = lines.join("\n");
        if !ok.is_empty() && !res[self.ai_cur_provider(app).as_str()]["ok"].as_bool().unwrap_or(false) {
            if let Some(first) = prov_by_name(ok[0]) {
                self.ai_prov = first.name.into();
                ai_set(app, "provider", json!(first.key));
                self.ai_fill_conn(app);
            }
        } else {
            self.ai_fill_models(app);
        }
        if app.ai.pcfg("model", "").is_empty() && !self.ai_model.is_empty() {
            self.ai_pick_model(app);
        }
    }

    fn ai_search_run(&mut self, app: &Arc<App>) {
        let q = self.ai_search.trim().to_string();
        let bg = self.bg.clone();
        let me = app.clone();
        app.run_bg("ai-search", move || {
            let Some(mem) = me.ai.mem() else { return };
            let rows = if q.is_empty() { mem.recent(200, None) } else { mem.search(&q, 200, None, "learnings") };
            let ids = rows.iter().map(|r| r.id).collect();
            let mut items: Vec<String> = rows
                .iter()
                .map(|r| {
                    let ts = chrono::DateTime::from_timestamp(r.ts as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%m-%d %H:%M").to_string()).unwrap_or_default();
                    format!("[{}] {}   ({}, {ts}, used {}x)", r.kind, r.text, if r.who.is_empty() { "-" } else { &r.who }, r.uses)
                })
                .collect();
            if items.is_empty() {
                items.push(if q.is_empty() { "(nothing learned yet)".into() } else { "(no matches)".into() });
            }
            bg.lock().ai_rows = Some((ids, items));
            super::poke();
        });
    }

    fn ai_save_task(&mut self, app: &App, quiet: bool) {
        let t = self.ai_task.trim().to_string();
        if quiet && t == app.ai.pcfg("task", "").trim() {
            return;
        }
        app.ai_set_task(&t, "streamer");
        if !quiet {
            app.toast("Task saved - the AI uses it from its next step", "ok");
        }
    }
}

fn ai_toggle(ui: &mut Ui, t: &super::theme::Tokens, app: &App, key: &str, label: &str, default: bool) -> bool {
    let mut on = ai_get(app, key).map(|v| v.as_bool().unwrap_or(default)).unwrap_or(default);
    if toggle(ui, t, &mut on, label) {
        ai_set(app, key, json!(on));
        return true;
    }
    false
}

fn ai_spin(ui: &mut Ui, app: &App, key: &str, default: i64, lo: i64, hi: i64, sfx: &str) {
    let mut v = ai_get(app, key).and_then(|v| v.as_f64().or_else(|| vstr(&v).parse().ok())).map(|f| f as i64).unwrap_or(default).clamp(lo, hi);
    if spin_sfx(ui, &mut v, lo, hi, sfx) {
        ai_set(app, key, json!(v));
    }
}

fn ai_seg_num(ui: &mut Ui, t: &super::theme::Tokens, app: &App, key: &str, opts: &[(f64, &str)], default: f64, int: bool) {
    let cur = ai_get(app, key).and_then(|v| v.as_f64()).unwrap_or(default);
    if let Some(v) = seg_num(ui, t, cur, opts) {
        ai_set(app, key, if int { json!(v as i64) } else { json!(v) });
    }
}

fn ai_seg_str(ui: &mut Ui, t: &super::theme::Tokens, app: &App, key: &str, opts: &[(&str, &str)], default: &str) {
    let mut cur = ai_get(app, key).map(|v| vstr(&v)).unwrap_or_else(|| default.into());
    if !opts.iter().any(|o| o.0 == cur) {
        cur = default.into();
    }
    if segmented(ui, t, &mut cur, opts) {
        ai_set(app, key, json!(cur));
    }
}

fn row(ui: &mut Ui, label: &str, hint: Option<&str>, t: &super::theme::Tokens, add: impl FnOnce(&mut Ui)) {
    ui.label(label);
    ui.vertical(|ui| {
        ui.horizontal_wrapped(add);
        if let Some(h) = hint {
            faint(ui, t, h);
        }
    });
    ui.end_row();
}

fn ai(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let ag = app.ai.clone();
    let mut toasts: Vec<(String, &str)> = vec![];
    let f = &mut g.f.p2;
    if !f.ai_loaded {
        f.ai_loaded = true;
        f.ai_fill_conn(&app);
        f.ai_search_run(&app);
        let vmn = crate::vbox::vm_name();
        f.ai_vm = ag.target_vm();
        if f.ai_vm.is_empty() {
            f.ai_vm = vmn;
        }
        if ag.mem().is_none() {
            f.ai_found = format!("The learning database couldn't be opened ({}). The AI still works, without learning.", ag.mem_error.lock());
        }
    }
    // _ai_refresh: the state, stats, live view, screenshot and log
    let running = ag.running();
    let enabled = app.cfg.read().bool("ai_enabled", false);
    let (st, detail, stats, last, notes, jpeg, new_lines) = {
        let i = ag.inner.lock();
        let mut st = if running { i.state.clone() } else { "off".into() };
        if running && ag.is_paused() {
            st = "paused".into();
        }
        let new = i.line_no.saturating_sub(f.ai_line_seen) as usize;
        let items: Vec<(String, String)> = if new > 0 { i.lines.iter().skip(i.lines.len().saturating_sub(new)).cloned().collect() } else { vec![] };
        f.ai_line_seen = i.line_no;
        let jsig = i.last_jpeg.as_ref().map(|j| (j.len(), j.iter().take(256).map(|b| *b as u64).sum::<u64>()));
        let jpeg = match jsig {
            Some(s) if s != f.ai_shot_sig => {
                f.ai_shot_sig = s;
                i.last_jpeg.clone()
            }
            _ => None,
        };
        (
            st,
            i.detail.clone(),
            i.stats.clone(),
            (i.last.observation.clone(), i.last.thinking.clone(), i.last.plan.clone(), i.last.commands.clone()),
            i.state_data.get("notes").map(vstr).unwrap_or_default(),
            jpeg,
            items,
        )
    };
    for it in new_lines.into_iter().rev().take(200).rev() {
        f.ai_log.push_back(it);
        while f.ai_log.len() > 600 {
            f.ai_log.pop_front();
        }
    }
    if let Some(j) = jpeg {
        if let Ok(img) = image::load_from_memory(&j) {
            let rgba = img.to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
            f.ai_shot = Some(ui.ctx().load_texture("ai_shot", ci, Default::default()));
        }
    }
    let sf = |k: &str| stats.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    card(ui, &t, Some("AI player"), Some("A vision model watches the VM and plays it with the same commands viewers use. Every step it gets a screenshot, decides, runs its commands, waits until they finished and looks again."), |ui| {
        let mut on = enabled;
        if toggle(ui, &t, &mut on, "Let the AI control the VM") {
            // _ai_toggle_enabled
            app.cfg.write().set("ai_enabled", json!(on));
            app.save_settings();
            if !on && ag.running() {
                ag.stop("AI control turned off");
            }
            toasts.push((if on { "AI control is on - press Start" } else { "AI control is off" }.into(), if on { "ok" } else { "info" }));
        }
        ui.horizontal(|ui| {
            let role = match st.as_str() {
                "paused" | "waiting" => "warn",
                "thinking" => "violet",
                "acting" => "ok",
                "learning" => "accent",
                _ => "info",
            };
            pill(ui, &t, &st.to_uppercase(), role);
            let det = if st != "off" { detail.clone() } else if !enabled { "AI control is off.".into() } else { "Ready - press Start.".into() };
            muted(ui, &t, &det);
        });
        ui.horizontal(|ui| {
            let model_set = !ag.pcfg("model", "").is_empty();
            if button(ui, &t, "Start", "go").clicked() {
                if !enabled {
                    toasts.push(("Turn on 'Let the AI control the VM' first".into(), "warn"));
                } else if !model_set {
                    toasts.push(("Pick a model first - press Detect if the list is empty".into(), "warn"));
                } else {
                    f.ai_save_task(&app, true);
                    ag.start();
                    toasts.push(("AI started".into(), "ok"));
                }
            }
            if button(ui, &t, "Pause", "neutral").clicked() {
                ag.pause();
            }
            if button(ui, &t, "Resume", "neutral").clicked() {
                ag.resume();
            }
            if button(ui, &t, "One step", "neutral").clicked() {
                if !enabled {
                    toasts.push(("Turn on 'Let the AI control the VM' first".into(), "warn"));
                } else if !model_set {
                    toasts.push(("Pick a model first".into(), "warn"));
                } else {
                    f.ai_save_task(&app, true);
                    ag.step_once();
                }
            }
            if button(ui, &t, "Stop", "danger").clicked() {
                ag.stop("stopped from the AI page");
            }
        });
        let avg = sf("ms_total") / (sf("steps") + sf("parse_errors")).max(1.0) / 1000.0;
        let up = if running && sf("started") > 0.0 { (now_f() - sf("started")) as i64 } else { 0 };
        let (dbc, evc) = ag.mem().map(|m| m.counts()).unwrap_or((0, 0));
        let tok = sf("tokens");
        let cells: [(&str, String); 12] = [
            ("Steps", (sf("steps") as i64).to_string()),
            ("Commands", (sf("commands") as i64).to_string()),
            ("Refused", (sf("rejected") as i64).to_string()),
            ("Errors", ((sf("model_errors") + sf("parse_errors") + sf("shot_errors")) as i64).to_string()),
            ("Avg reply", format!("{avg:.1}s")),
            ("Tokens", if tok >= 1000.0 { format!("{:.1}k", tok / 1000.0) } else { (tok as i64).to_string() }),
            ("Learned", (sf("learned") as i64).to_string()),
            ("Tasks done", (sf("tasks_done") as i64).to_string()),
            ("Learnings", dbc.to_string()),
            ("Chat events", evc.to_string()),
            ("Read_Learnings", (sf("lookups") as i64).to_string()),
            ("Running", if up > 0 { format!("{}h{:02}m", up / 3600, (up % 3600) / 60) } else { "-".into() }),
        ];
        egui::Grid::new("aicells").spacing([18.0, 8.0]).show(ui, |ui| {
            for (i, (k, v)) in cells.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_min_width(72.0);
                    ui.add(egui::Label::new(RichText::new(*k).size(11.0).color(t.get("faint"))).wrap_mode(egui::TextWrapMode::Extend));
                    ui.add(egui::Label::new(RichText::new(v).size(17.0).strong().color(t.get("hi"))).wrap_mode(egui::TextWrapMode::Extend));
                });
                if i % 6 == 5 {
                    ui.end_row();
                }
            }
        });
    });
    gap(ui);
    card(ui, &t, Some("What the AI sees and thinks"), Some("Updated after every step."), |ui| {
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(384.0, 216.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, egui::CornerRadius::same(8), t.get("bg"));
            match &f.ai_shot {
                Some(tex) => {
                    let s = tex.size_vec2();
                    let k = (rect.width() / s.x).min(rect.height() / s.y);
                    let r = egui::Rect::from_center_size(rect.center(), s * k);
                    ui.painter().image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                }
                None => {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "no screenshot yet", egui::FontId::proportional(13.0), t.get("faint"));
                }
            }
            ui.vertical(|ui| {
                let plan = last.2.iter().enumerate().map(|(i, x)| format!("{}. {x}", i + 1)).collect::<Vec<_>>().join("\n");
                let cmds = last.3.join(" | ");
                for (title, v, mono) in [("Sees", &last.0, false), ("Thinks", &last.1, false), ("Plan", &plan, false), ("Last commands", &cmds, true), ("Notes", &notes, false)] {
                    ui.label(RichText::new(title).size(11.0).strong().color(t.get("faint")));
                    let s: String = if v.is_empty() { "-".into() } else { v.chars().take(1200).collect() };
                    let mut rt = RichText::new(s).color(t.get("text"));
                    if mono {
                        rt = rt.monospace();
                    }
                    ui.add(egui::Label::new(rt).wrap().selectable(true));
                }
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("AI provider and model"), Some("YT2VM looks for Ollama, LM Studio, Jan, KoboldCpp, llama.cpp / LocalAI and vLLM on this PC, or on another PC at the address you type. Only models that can read images are listed, because the AI has to see the screen."), |ui| {
        if button(ui, &t, "Detect", "primary").clicked() {
            f.ai_detect(&app, None);
        }
        muted(ui, &t, &f.ai_found.clone());
        egui::Grid::new("aiprov").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("Provider");
            let names: Vec<String> = crate::ai::AI_PROVIDERS.iter().map(|p| p.name.to_string()).collect();
            if combo(ui, "aiprov", &mut f.ai_prov, &names, 280.0) {
                // _ai_pick_provider
                let pk = f.ai_cur_provider(&app);
                ai_set(&app, "provider", json!(pk));
                f.ai_fill_conn(&app);
                let found = app.ai_probe_res.lock().clone().map(|r| r[&pk]["ok"].as_bool().unwrap_or(false)).unwrap_or(false);
                if !found {
                    f.ai_detect(&app, Some(pk));
                }
            }
            ui.end_row();
            ui.label("Model");
            ui.vertical(|ui| {
                let models = f.ai_models.clone();
                if combo(ui, "aimodel", &mut f.ai_model, &models, 380.0) {
                    f.ai_pick_model(&app);
                }
                if ai_toggle(ui, &t, &app, "all_models", "Also show models without image support", false) {
                    f.ai_fill_models(&app);
                }
            });
            ui.end_row();
            let pk = f.ai_cur_provider(&app);
            let ph = prov_by_key(&pk).url;
            row(ui, "Address", Some("Empty = this PC. To use the AI on another PC, type its address, like 192.168.1.20 (the port is added for you). That PC has to allow network connections - see the message after Test."), &t, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut f.ai_url).font(egui::TextStyle::Monospace).hint_text(if ph.is_empty() { "https://api.example.com/v1" } else { ph }).desired_width(380.0));
                if r.lost_focus() && f.ai_save_conn(&app) == Some(true) {
                    f.ai_detect(&app, Some(pk.clone()));
                }
                if button(ui, &t, "Test", "neutral").clicked() {
                    f.ai_detect(&app, Some(pk.clone()));
                }
            });
            row(ui, "API key", Some("For Custom: any OpenAI-compatible service (OpenAI, OpenRouter, Groq ...). Stored in settings.json."), &t, |ui| {
                if ui.add(egui::TextEdit::singleline(&mut f.ai_key).password(true).font(egui::TextStyle::Monospace).hint_text("only for online services").desired_width(380.0)).lost_focus() {
                    f.ai_save_conn(&app);
                }
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("Task and VM"), Some("What the AI should do, and on which VM. Task, model and extra instructions can be saved per VM."), |ui| {
        egui::Grid::new("aitask").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            row(ui, "VM", Some("The AI plays the VM YT2VM is running. If you pick another one, it waits until YT2VM switched to it."), &t, |ui| {
                let vmn = crate::vbox::vm_name();
                let mut vms = app.vm_list(false);
                if vms.is_empty() && !vmn.is_empty() {
                    vms.push(vmn.clone());
                }
                let cur = ag.target_vm();
                if !cur.is_empty() && !vms.contains(&cur) {
                    vms.insert(0, cur);
                }
                if combo(ui, "aivm", &mut f.ai_vm, &vms, 300.0) {
                    // _ai_pick_vm
                    let v = f.ai_vm.trim().to_string();
                    ai_set(&app, "vm", json!(v));
                    let prof = app.cfg.read().get("ai_profiles").and_then(|p| p.get(&v)).cloned();
                    if let Some(prof) = prof {
                        f.ai_task = prof.get("task").map(vstr).unwrap_or_default();
                        f.ai_prompt = prof.get("system_prompt").map(vstr).unwrap_or_default();
                        if let Some(p) = prof.get("provider").map(vstr).and_then(|k| crate::ai::AI_PROVIDERS.iter().find(|p| p.key == k)) {
                            f.ai_prov = p.name.into();
                            f.ai_fill_conn(&app);
                        }
                        toasts.push((format!("Loaded the AI profile for {v}"), "ok"));
                    }
                    if !v.is_empty() && v != vmn {
                        toasts.push((format!("YT2VM is on {vmn}. Press 'Switch to it' so the AI can play {v}."), "info"));
                    }
                }
                if button(ui, &t, "Switch to it", "primary").clicked() {
                    let v = f.ai_vm.trim().to_string();
                    if v.is_empty() || v == vmn {
                        toasts.push((format!("Already on {vmn}"), "info"));
                    } else {
                        let s = app.st.lock().changevm_snapshots.get(&v).map(vstr).unwrap_or_default();
                        if app.switch_to_vm(&v, &s, "[console]") {
                            toasts.push((format!("Switching to {v} ..."), "info"));
                        }
                    }
                }
            });
            ui.label("Task");
            ui.add(egui::TextEdit::multiline(&mut f.ai_task).hint_text("Example: open Paint and draw a house, then save it to the desktop.").desired_rows(4).desired_width(f32::INFINITY));
            ui.end_row();
            row(ui, "", None, &t, |ui| {
                if button(ui, &t, "Save task", "primary").clicked() {
                    f.ai_save_task(&app, false);
                }
                if button(ui, &t, "Save as this VM's profile", "neutral").clicked() {
                    // _ai_save_profile
                    let v = if f.ai_vm.trim().is_empty() { crate::vbox::vm_name() } else { f.ai_vm.trim().to_string() };
                    let mut profs = app.cfg.read().obj("ai_profiles");
                    profs.insert(v.clone(), json!({"task": f.ai_task.trim(), "system_prompt": f.ai_prompt.trim(), "provider": f.ai_cur_provider(&app), "model": f.ai_model.trim()}));
                    app.cfg.write().set("ai_profiles", Value::Object(profs));
                    app.save_settings();
                    toasts.push((format!("Saved the AI profile for {v}"), "ok"));
                }
            });
            row(ui, "Keep going 24/7", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "continuous", "When a task is done, pick a new goal and keep playing", true);
            });
            row(ui, "Task limits", Some("0 = no limit. When a limit is hit the task is closed with a summary."), &t, |ui| {
                ai_spin(ui, &app, "task_minutes", 0, 0, 100000, " min");
                ai_spin(ui, &app, "task_steps", 0, 0, 1000000, " steps");
            });
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "announce_done", "Tell viewers when a task is done", true);
            });
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "autostart", "Start the AI when YT2VM starts (if AI control is on)", false);
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("Thinking and behaviour"), Some("How much the AI reasons, how creative it is, and how fast it plays."), |ui| {
        egui::Grid::new("aibeh").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            row(ui, "Thinking", Some("More thinking is smarter but slower. Thinking models (gpt-oss, qwen3, deepseek-r1 ...) also get their own reasoning switched on."), &t, |ui| {
                let opts: Vec<(&str, &str)> = ["off", "low", "medium", "high"].iter().map(|k| (*k, crate::ai::ai_thinking(k).0)).collect();
                ai_seg_str(ui, &t, &app, "thinking", &opts, "low");
            });
            row(ui, "Creativity", None, &t, |ui| ai_seg_num(ui, &t, &app, "temperature", &[(0.1, "Precise"), (0.4, "Balanced"), (0.8, "Creative"), (1.2, "Wild")], 0.4, false));
            row(ui, "Reply length", None, &t, |ui| ai_seg_num(ui, &t, &app, "max_tokens", &[(400.0, "Short"), (900.0, "Normal"), (1800.0, "Long"), (3500.0, "Very long")], 900.0, true));
            row(ui, "Commands per step", None, &t, |ui| ai_spin(ui, &app, "max_cmds", 8, 1, 50, ""));
            row(ui, "Pause between steps", None, &t, |ui| ai_spin(ui, &app, "step_gap", 2, 0, 600, " s"));
            row(ui, "Wait after commands", Some("Extra time after the commands finished, so windows can open before the next screenshot."), &t, |ui| ai_spin(ui, &app, "settle", 1, 0, 60, " s"));
            row(ui, "Command time limit", None, &t, |ui| ai_spin(ui, &app, "cmd_timeout", 60, 5, 3600, " s"));
            row(ui, "Model time limit", None, &t, |ui| {
                ai_spin(ui, &app, "model_timeout", 180, 10, 3600, " s");
                ai_spin(ui, &app, "retries", 2, 0, 10, " retries");
            });
            row(ui, "Screenshot size", None, &t, |ui| ai_seg_num(ui, &t, &app, "shot_width", &[(768.0, "768"), (1024.0, "1024"), (1280.0, "1280"), (1600.0, "1600")], 1024.0, true));
            row(ui, "Context size", Some("Ollama only. Bigger remembers more per step but needs more video memory."), &t, |ui| {
                ai_seg_num(ui, &t, &app, "num_ctx", &[(4096.0, "4k"), (8192.0, "8k"), (16384.0, "16k"), (32768.0, "32k")], 8192.0, true)
            });
            row(ui, "Recent steps shown", None, &t, |ui| ai_spin(ui, &app, "history_steps", 6, 1, 20, ""));
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "json_mode", "Force JSON replies (Ollama)", true);
            });
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "save_shots", "Save every screenshot to ai_screens", false);
                ai_spin(ui, &app, "keep_shots", 300, 10, 100000, " kept");
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("Safety"), Some("The AI runs as the user [ai] through the normal command filter and Protect VM rules, like a viewer. Instead of viewer cooldowns it has its own speed limit below."), |ui| {
        egui::Grid::new("aisafe").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            row(ui, "Never allowed", Some("Commands the AI may never use, comma separated."), &t, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut f.ai_blocked).font(egui::TextStyle::Monospace).hint_text(crate::ai::AI_DEFAULT_BLOCKED).desired_width(600.0));
                if r.lost_focus() {
                    ai_set(&app, "blocked", json!(f.ai_blocked.trim()));
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        toasts.push(("Blocked commands saved".into(), "ok"));
                    }
                }
            });
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "allow_staff", "Allow !revert, !restartvm and !fixvm (unless blocked above)", false);
            });
            row(ui, "Max commands", None, &t, |ui| ai_spin(ui, &app, "max_per_min", 60, 1, 10000, " / min"));
            row(ui, "Let viewers play first", Some("The AI waits until viewers sent no commands for this long. 0 = play alongside viewers."), &t, |ui| ai_spin(ui, &app, "viewer_idle", 0, 0, 3600, " s"));
            row(ui, "Pause after errors", None, &t, |ui| ai_spin(ui, &app, "max_errors", 8, 1, 1000, " in a row"));
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "show_on_stream", "Show the AI's commands in chat overlays", true);
            });
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "can_say", "Let the AI post short messages on stream", true);
                ai_toggle(ui, &t, &app, "say_discord", "and in Discord", true);
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("Learning"), Some("The AI learns from its own commands and screenshots, from viewers' commands, and from everything said in YouTube chat and Discord. It looks things up with its Read_Learnings tool and gets related lessons every step."), |ui| {
        if button(ui, &t, "Learn from chat now", "primary").clicked() {
            // _ai_reflect_now
            if ag.pcfg("model", "").is_empty() {
                toasts.push(("Pick a model first".into(), "warn"));
            } else {
                toasts.push(("Learning from recent chat and commands ...".into(), "info"));
                let me = app.clone();
                app.run_bg("ai-reflect", move || {
                    let n = me.ai.reflect(true);
                    me.toast(&format!("Learned {n} new lesson(s)"), if n > 0 { "ok" } else { "info" });
                });
            }
        }
        egui::Grid::new("ailearn").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            for (k, l, d) in [
                ("learn_chat", "Learn from YouTube chat and Discord messages", true),
                ("learn_viewers", "Learn from the commands viewers run", true),
                ("learn_results", "Learn what its own commands did", true),
            ] {
                row(ui, "", None, &t, |ui| {
                    ai_toggle(ui, &t, &app, k, l, d);
                });
            }
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "auto_recall", "Show related learnings to the AI every step", true);
                ai_spin(ui, &app, "recall_n", 8, 0, 40, " items");
            });
            row(ui, "", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "learn_idle", "Keep learning from chat while the AI isn't playing (every 10 min)", false);
            });
            row(ui, "Learn from chat every", None, &t, |ui| ai_spin(ui, &app, "reflect_every", 15, 0, 10000, " steps"));
            row(ui, "Chat lines per step", None, &t, |ui| ai_spin(ui, &app, "chat_lines", 15, 0, 80, ""));
            row(ui, "!teach", Some("Viewers explain things to the AI: !teach !combo win+r opens the Run box. Lessons from non-mods are marked unverified."), &t, |ui| {
                ai_seg_str(ui, &t, &app, "teach", &[("everyone", "Everyone"), ("mods", "Mods only"), ("off", "Off")], "everyone")
            });
            row(ui, "!ai", None, &t, |ui| {
                ai_toggle(ui, &t, &app, "viewer_ask", "Viewers can talk to the AI with !ai <message>", true);
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("Learnings database"), Some("Everything the AI has learned. Search it, add your own facts or delete wrong ones."), |ui| {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut f.ai_search).hint_text("search learnings ... (empty = newest)").desired_width(420.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if button(ui, &t, "Search", "primary").clicked() || enter {
                f.ai_search_run(&app);
            }
            if button(ui, &t, "Delete selected", "danger").clicked() {
                // _ai_delete_learning
                match (f.ai_sel.and_then(|i| f.ai_ids.get(i)), ag.mem()) {
                    (Some(id), Some(m)) => {
                        m.delete(*id);
                        toasts.push(("Learning deleted".into(), "ok"));
                        f.ai_search_run(&app);
                    }
                    _ => toasts.push(("Select a learning first".into(), "info")),
                }
            }
        });
        let rows = f.ai_rows.clone();
        list_box(ui, "ailist", &rows, &mut f.ai_sel, 220.0);
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut f.ai_new).hint_text("teach the AI something yourself ...").desired_width(420.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if button(ui, &t, "Add", "go").clicked() || enter {
                // _ai_add_learning
                let tx = f.ai_new.trim().to_string();
                if tx.chars().count() >= 4 {
                    if let Some(m) = ag.mem() {
                        m.add("streamer_note", &tx, "streamer", &ag.target_vm(), true);
                        ag.log("learning", &format!("streamer taught: {tx}"), json!({"learning": tx, "kind": "streamer_note"}));
                        f.ai_new.clear();
                        toasts.push(("Added to the AI's learnings".into(), "ok"));
                        f.ai_search_run(&app);
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, &t, "Open folder", "neutral").clicked() {
                    app.open_folder();
                }
                if button(ui, &t, "Export logs and learnings", "neutral").clicked() {
                    ai_export(&app);
                }
            });
        });
    });
    gap(ui);
    card(ui, &t, Some("Extra instructions"), Some("Added to the AI's built-in prompt (commands, screen rules, answer format). Saved per VM with the profile button."), |ui| {
        if button(ui, &t, "Show the full prompt", "neutral").clicked() {
            let sys_p = ag.system_prompt(1024, 576);
            let ctx = ag.context(None, (1024, 576), (1920, 1080));
            f.ai_prompt_view = Some(format!("SYSTEM PROMPT\n{}\n{sys_p}\n\nEVERY STEP (example)\n{}\n{ctx}", "=".repeat(60), "=".repeat(60)));
        }
        ui.add(egui::TextEdit::multiline(&mut f.ai_prompt).hint_text("Example: You are a friendly AI called Iron. Talk to viewers often. Never close OBS.").desired_rows(6).desired_width(f32::INFINITY));
        if button(ui, &t, "Save instructions", "primary").clicked() {
            // _ai_save_prompt
            ai_set(&app, "system_prompt", json!(f.ai_prompt.trim()));
            let v = ag.target_vm();
            let mut profs = app.cfg.read().obj("ai_profiles");
            if let Some(Value::Object(p)) = profs.get_mut(&v) {
                p.insert("system_prompt".into(), json!(f.ai_prompt.trim()));
                app.cfg.write().set("ai_profiles", Value::Object(profs));
                app.save_settings();
            }
            toasts.push(("Instructions saved".into(), "ok"));
        }
    });
    gap(ui);
    card(ui, &t, Some("AI log"), Some(&format!("Everything the AI does. The full log with ai_thinking, ai_commands and timestamps is in {}.", crate::ai::AI_LOG_FILE)), |ui| {
        egui::ScrollArea::vertical().id_salt("ailog").max_height(260.0).min_scrolled_height(260.0).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            for (kind, line) in &f.ai_log {
                let role = match kind.as_str() {
                    "error" => "bad",
                    "warning" => "warn",
                    "learning" | "read_learnings" | "search_chat" => "accent",
                    "task" => "ok",
                    "say" | "viewer" => "info",
                    "control" => "muted",
                    _ => "text",
                };
                ui.label(RichText::new(line).monospace().size(11.0).color(t.get(role)));
            }
        });
    });
    if let Some(p) = f.ai_prompt_view.clone() {
        let mut open = true;
        egui::Window::new("The AI's prompt").open(&mut open).default_size(egui::vec2(780.0, 540.0)).show(ui.ctx(), |ui| {
            muted(ui, &t, "Exactly what the model gets, plus a screenshot every step.");
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(p).monospace().size(11.5)).selectable(true));
            });
        });
        if !open {
            f.ai_prompt_view = None;
        }
    }
    for (m, k) in toasts {
        g.toast(&m, k);
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(700));
}

/// _ai_export: ai logs, state and the learnings as a zip next to the exe.
fn ai_export(app: &Arc<App>) {
    let me = app.clone();
    app.run_bg("ai-export", move || {
        let name = format!("ai_export_{}.zip", chrono::Local::now().format("%Y%m%d_%H%M%S"));
        let part = format!("{name}.part");
        let r: Result<(), String> = (|| {
            let file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
            let mut z = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            let log1 = format!("{}.1", crate::ai::AI_LOG_FILE);
            for fpath in [crate::ai::AI_LOG_FILE, log1.as_str(), crate::ai::AI_STATE_FILE] {
                if let Ok(b) = std::fs::read(fpath) {
                    z.start_file(fpath, opts).map_err(|e| e.to_string())?;
                    std::io::Write::write_all(&mut z, &b).map_err(|e| e.to_string())?;
                }
            }
            if let Some(m) = me.ai.mem() {
                z.start_file("ai_learnings.json", opts).map_err(|e| e.to_string())?;
                let s = serde_json::to_string_pretty(&m.export()).map_err(|e| e.to_string())?;
                std::io::Write::write_all(&mut z, s.as_bytes()).map_err(|e| e.to_string())?;
            }
            z.finish().map_err(|e| e.to_string())?;
            std::fs::rename(&part, &name).map_err(|e| e.to_string())
        })();
        match r {
            Ok(_) => me.toast(&format!("Saved {name} next to yt2vm"), "ok"),
            Err(e) => me.toast(&format!("Export failed: {e}"), "bad"),
        }
    });
}
