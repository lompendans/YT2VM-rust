//! Pages, part 1: Dashboard, VM Config, Commands, Settings, Music Queue, the command palette,
//! and the shared page state (Forms).

use eframe::egui;
use super::widgets::*;
use super::theme::{fmono, fsemi, fui};
use super::{pages2, pages3, Gui};
use crate::app::App;
use crate::state::{now_f, LIVE, STATS};
use egui::{RichText, Ui};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub const COMMANDS_HELP: &str = "!type (!t) <text>\n   Types raw text into the VM.\n\n!key (!k) <key>\n   Presses a single key (e.g. !k enter)\n\n!combo (!c) <key>+<key>\n   Key combo (e.g. !c win+r)\n\n!click (!lc) [count]\n   Left clicks mouse.\n\n!rclick (!rc) [count]\n   Right clicks mouse.\n\n!move (!m) <dir> <amt>\n   Moves cursor by amount.\n\n!abs <x> <y>\n   Moves cursor to exact coords.\n\n!scroll <amt>\n   Scrolls mouse wheel.\n\n!drag (!d) <dx> <dy>\n   Clicks and drags mouse.\n\n!wait (!w) <seconds>\n   Pauses the action chain.\n\n!cmd <command>\n   Runs command in admin CMD.\n\n!run <command>\n   Runs command in Win+R dialog.\n\n!startvm\n   Boots the selected VM.\n\n!restartvm\n   Force restarts the VM.\n\n!shutdown\n   Power offs the VM.\n\n!revert\n   Restores target snapshot.\n\n!roll\n   Rolls a random number 1-100.\n\n!coinflip\n   Flips heads or tails.\n";

/// Results that background threads hand back to the UI thread.
#[derive(Default)]
pub struct Bg {
    pub vms: Option<Vec<String>>,
    pub snaps: Option<(String, Vec<String>)>,
    pub vbox_refresh: Option<(Vec<String>, String, Vec<String>)>,
}

/// Everything the pages' boxes hold (the Qt widgets' state).
pub struct Forms {
    pub bg: Arc<Mutex<Bg>>,
    // VM Config
    pub vbox_path: String,
    pub vm: String,
    pub vms: Vec<String>,
    pub snap: String,
    pub snaps: Vec<String>,
    pub vmx_map: BTreeMap<String, String>,
    // Commands
    pub macro_name: String,
    pub macro_actions: String,
    pub macro_sel: Option<usize>,
    // Settings
    pub general: crate::settings::GeneralForm,
    pub say_admin: bool,
    pub p2: pages2::Forms2,
    pub p3: pages3::Forms3,
}

fn num_text(v: Option<&serde_json::Value>, d: f64) -> String {
    match v {
        Some(serde_json::Value::Number(n)) => n.to_string(),
        Some(serde_json::Value::String(s)) => s.clone(),
        _ => d.to_string(),
    }
}

impl Forms {
    pub fn load(app: &Arc<App>) -> Forms {
        let c = app.cfg.read();
        let layout = c.str("keyboard_layout", "US");
        let mut load = BTreeMap::new();
        for (k, d) in [("viewer_cooldown", 1.5), ("queue_per_user", 2.0), ("queue_max_age", 30.0), ("music_queue_max", 8.0)] {
            load.insert(k.to_string(), (num_text(c.get(k), d), d));
        }
        let general = crate::settings::GeneralForm {
            auto_start: c.bool("auto_start", false),
            enable_chat: c.bool("enable_chat", true),
            keyboard_layout: if crate::settings::AVAILABLE_LAYOUTS.contains(&layout.as_str()) { layout } else { "US".into() },
            prefix: c.str("command_prefix", "!"),
            starting_scene: c.bool("enable_starting_scene", true),
            strict_live: c.bool("strict_live_check", true),
            app_name: c.str("app_name", "YT2VM"),
            ultra_speed: c.bool("ultra_speed", false),
            stats_interval: num_text(c.get("stats_interval"), 15.0),
            typing_speed: num_text(c.get("typing_speed"), 0.015),
            key_delay: num_text(c.get("key_delay"), 0.015),
            mouse_delay: num_text(c.get("mouse_delay"), 0.005),
            load,
        };
        let vbox_path = c.str("vbox_path", &crate::vbox::vbox_manage_cmd());
        drop(c);
        let (snap, say_admin) = {
            let st = app.st.lock();
            (st.current_snapshot.clone(), st.say_admin_only)
        };
        let mut f = Forms {
            bg: Default::default(),
            vbox_path,
            vm: crate::vbox::vm_name(),
            vms: vec![],
            snap,
            snaps: vec![],
            vmx_map: BTreeMap::new(),
            macro_name: String::new(),
            macro_actions: String::new(),
            macro_sel: None,
            general,
            say_admin,
            p2: pages2::Forms2::load(app),
            p3: pages3::Forms3::load(app),
        };
        f.refresh_vms(app);
        f
    }

    /// A refresh the core asked for by Python method name.
    pub fn on_call(&mut self, app: &Arc<App>, name: &str) {
        match name {
            "_update_vm_label" => {}
            "_render_vms" | "_refresh_osvote" | "_cv_refresh" | "_ai_detected" | "_ai_task_changed" | "_apply_snaps_tab" | "_show_diag"
            | "_refresh_snippets" | "_refresh_auto_list" | "_refresh_mod_list" | "_replay_update" | "refresh_macro_list" => {
                self.p2.on_call(app, name);
                self.p3.on_call(app, name);
            }
            _ => {
                self.p2.on_call(app, name);
                self.p3.on_call(app, name);
            }
        }
    }

    /// VM Config: refresh_vms.
    pub fn refresh_vms(&mut self, app: &Arc<App>) {
        if app.st.lock().backend == "vmware" {
            let vmxs = crate::app::find_vmx_files(None, 3);
            let names: Vec<String> = vmxs.iter().map(|v| std::path::Path::new(v).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()).collect();
            self.vmx_map = names.iter().cloned().zip(vmxs.iter().cloned()).collect();
            self.vms = if names.is_empty() { vec!["(no .vmx found - use VMS tab to browse)".into()] } else { names.clone() };
            let vmx = app.st.lock().vmx_path.clone();
            let cur = std::path::Path::new(&vmx).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if names.contains(&cur) {
                self.vm = cur;
            } else if let Some(n) = names.first() {
                self.vm = n.clone();
            }
            self.refresh_snaps(app);
            return;
        }
        let path = if self.vbox_path.trim().is_empty() { crate::vbox::vbox_manage_cmd() } else { self.vbox_path.trim().to_string() };
        let bg = self.bg.clone();
        let me = app.clone();
        app.run_bg("vm-config-list", move || {
            let vms = crate::vbox::get_all_vbox_vms(&path, false);
            if !vms.is_empty() {
                me.st.lock().vm_cache = (now_f(), vms.clone());
            }
            bg.lock().vms = Some(vms);
            super::poke();
        });
    }

    pub fn refresh_snaps(&mut self, app: &Arc<App>) {
        let cur = self.vm.clone();
        if cur.is_empty() || cur.starts_with('(') {
            return;
        }
        let vmware = app.st.lock().backend == "vmware";
        let path = if self.vbox_path.trim().is_empty() { crate::vbox::vbox_manage_cmd() } else { self.vbox_path.trim().to_string() };
        let bg = self.bg.clone();
        let me = app.clone();
        app.run_bg("vm-config-snaps", move || {
            let snaps = if vmware { me.vmware().list_snapshots() } else { crate::vbox::get_vbox_snapshots(&path, &cur) };
            bg.lock().snaps = Some((cur, snaps));
            super::poke();
        });
    }

    /// auto_refresh_vbox_ui (every 10 s, 30 s in low power).
    pub fn auto_refresh_vbox_ui(&mut self, app: &Arc<App>) {
        if crate::vbox::active_backend() == "vmware" {
            return;
        }
        let path = if self.vbox_path.trim().is_empty() { crate::vbox::vbox_manage_cmd() } else { self.vbox_path.trim().to_string() };
        let active = self.vm.clone();
        let bg = self.bg.clone();
        let me = app.clone();
        app.run_bg("vbox-refresh", move || {
            let vms = crate::vbox::get_all_vbox_vms(&path, true);
            if !vms.is_empty() {
                me.st.lock().vm_cache = (now_f(), vms.clone());
            }
            let snaps = if active.is_empty() { vec![] } else { crate::vbox::get_vbox_snapshots(&path, &active) };
            bg.lock().vbox_refresh = Some((vms, active, snaps));
            super::poke();
        });
    }

    /// Apply whatever the background jobs finished (apply / apply_snaps / _apply_vbox_refresh).
    fn take_bg(&mut self, app: &Arc<App>) {
        let (vms, snaps, refresh) = {
            let mut b = self.bg.lock();
            (b.vms.take(), b.snaps.take(), b.vbox_refresh.take())
        };
        if let Some(vms) = vms {
            if !vms.is_empty() {
                self.vms = vms.clone();
                let conf = app.cfg.read().str("vm_name", "");
                self.vm = if vms.contains(&conf) { conf } else { vms[0].clone() };
            } else {
                let e = crate::vbox::LAST_LIST_ERR.lock().clone();
                if !e.is_empty() {
                    self.vms = vec![format!("(no VMs - {})", e.chars().take(40).collect::<String>())];
                }
            }
            self.refresh_snaps(app);
        }
        if let Some((for_vm, s)) = snaps {
            if self.vm == for_vm {
                let cur = app.st.lock().current_snapshot.clone();
                if s.is_empty() {
                    self.snaps = vec![String::new()];
                    self.snap.clear();
                } else {
                    self.snap = if s.contains(&cur) { cur } else { s.last().cloned().unwrap_or_default() };
                    self.snaps = s;
                }
            }
        }
        if let Some((vms, active, s)) = refresh {
            if !vms.is_empty() {
                if self.vms != vms {
                    crate::logging::plog_verbose("VBOX", format!("vm list refreshed: {vms:?}"));
                    self.vms = vms.clone();
                }
                let vmn = crate::vbox::vm_name();
                if !vms.contains(&self.vm) && vms.contains(&vmn) {
                    self.vm = vmn;
                }
            }
            if !active.is_empty() && active == self.vm {
                self.snaps = if s.is_empty() { vec![String::new()] } else { s.clone() };
                let mut st = app.st.lock();
                if !s.contains(&st.current_snapshot) && !s.is_empty() {
                    st.current_snapshot = s.last().cloned().unwrap_or_default();
                    self.snap = st.current_snapshot.clone();
                    crate::logging::plog("VBOX", format!("snapshot target auto-set to {:?}", self.snap));
                }
            }
        }
    }
}

pub fn show(g: &mut Gui, ui: &mut Ui, page: &str) {
    let app = g.app.clone();
    g.f.take_bg(&app);
    match page {
        "Dashboard" => {
            let vis = ui.available_height();
            scroll(ui, |ui| dashboard(g, ui, vis))
        }
        "VM Config" => scroll(ui, |ui| vm_config(g, ui)),
        "Commands" => commands(g, ui),
        "Settings" => scroll(ui, |ui| settings(g, ui)),
        "Updates" => scroll(ui, |ui| super::updates::page(g, ui)),
        "Music Queue" => scroll(ui, |ui| music(g, ui)),
        _ => {
            if !pages2::show(g, ui, page) && !pages3::show(g, ui, page) {
                ui.label(format!("{page} is not available."));
            }
        }
    }
}

pub fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(ui.available_width());
        add(ui);
        ui.add_space(20.0);
    });
}

// ---------------------------------------------------------------------- Dashboard
fn metric(ui: &mut Ui, g: &Gui, title: &str, val: &str, val_role: &str, sub: &str, trend: (&str, &str), data: Option<(&[f64], &str)>, ok_frac: Option<f32>) {
    let t = g.tok.clone();
    card_pad(ui, &t, None, None, 0, |ui| {
        egui::Frame::new().inner_margin(egui::Margin { left: 18, right: 18, top: 14, bottom: 0 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).font(fsemi(9.0)).color(t.get("muted")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(trend.0).font(fui(8.5)).color(t.get(trend.1)));
                });
            });
            ui.label(RichText::new(val).font(fsemi(23.0)).color(t.get(val_role)));
            ui.label(RichText::new(sub).font(fui(8.5)).color(t.get("faint")));
        });
        if let Some((d, c)) = data {
            spark(ui, d, t.get(c), 40.0);
        }
        if let Some(f) = ok_frac {
            // OkBar sits where the sparklines are (40 px), inset 16 px
            ui.add_space(24.0);
            egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 4 }).show(ui, |ui| okbar(ui, &t, f));
        }
        ui.add_space(6.0);
    });
}

fn dashboard(g: &mut Gui, ui: &mut Ui, vis: f32) {
    let y0 = ui.cursor().top();
    let t = g.tok.clone();
    let app = g.app.clone();
    let (viewers, likes) = {
        let l = LIVE.lock();
        (l.viewers.clone(), l.likes.clone())
    };
    let qn = app.cmd_queue.qsize();
    let waiting = app.cmd_queue.waiting_viewers();
    let (ex, fa) = (STATS.executed.load(Ordering::Relaxed), STATS.failed.load(Ordering::Relaxed));
    let up = (now_f() - *crate::state::SCRIPT_START).max(0.0) as i64;
    let (h, m) = (up / 3600, (up % 3600) / 60);
    let (d, hh) = (h / 24, h % 24);
    let vh: Vec<f64> = g.hist_viewers.iter().copied().collect();
    let trend = if vh.len() >= 2 {
        let dv = vh[vh.len() - 1] - vh[vh.len().saturating_sub(30)];
        if dv != 0.0 { (format!("{}{} in 1m", if dv > 0.0 { "+" } else { "" }, dv as i64), if dv > 0.0 { "ok_soft" } else { "bad_soft" }) } else { ("steady".into(), "faint") }
    } else {
        (String::new(), "faint")
    };
    let qh: Vec<f64> = g.hist_queue.iter().copied().collect();
    let ch: Vec<f64> = g.hist_cpm.iter().copied().collect();
    ui.columns(4, |cols| {
        metric(&mut cols[0], g, "Viewers", &viewers, "hi", &format!("{likes} likes"), (&trend.0, trend.1), Some((&vh, "info")), None);
        metric(
            &mut cols[1],
            g,
            "Command queue",
            &qn.to_string(),
            if qn > 25 { "warn" } else { "hi" },
            &if waiting > 0 { format!("{waiting} viewer{} waiting", if waiting != 1 { "s" } else { "" }) } else { "Nobody waiting".into() },
            (if qn > 25 { "busy" } else { "" }, "warn"),
            Some((&qh, "accent")),
            None,
        );
        metric(&mut cols[2], g, "Commands / min", &g.cpm.to_string(), "hi", &format!("{ex} run  /  {fa} failed"), ("", "faint"), Some((&ch, "ok")), None);
        let rate = 1.0 - fa as f64 / (ex.max(1) as f64);
        metric(
            &mut cols[3],
            g,
            "Uptime",
            &if d > 0 { format!("{d}d {hh}h {m:02}m") } else { format!("{h}h {m:02}m") },
            "hi",
            &format!("Success rate {:.1}%", 100.0 * rate),
            ("", "faint"),
            None,
            Some(rate as f32),
        );
    });
    ui.add_space(10.0);
    // health tiles
    let (chat_on, pico_on) = {
        let st = app.st.lock();
        (st.listening_to_chat && !st.active_url.is_empty(), st.pico_enabled)
    };
    let dc = &app.discord;
    let flask = app.threads.started.lock().contains("flask");
    let obs = g.obs_ok.load(Ordering::SeqCst);
    let port = crate::web::FLASK_PORT.load(Ordering::Relaxed);
    let tiles = [
        ("Chat bot", chat_on, "Listening".to_string(), "Stopped"),
        ("Virtual machine", g.vm_running, "Running".into(), "Stopped"),
        ("Discord", dc.online(), "Online".into(), if dc.running() { "Connecting" } else { "Off" }),
        ("OBS", obs, "Linked".into(), "Offline"),
        ("Overlay server", flask, format!("Port {port}"), "Stopped"),
        ("Real PC", pico_on, "Connected".into(), "Not connected"),
    ];
    card_pad(ui, &t, None, None, 0, |ui| {
        let full = ui.max_rect();
        let cw = full.width() / 6.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(full.width(), 54.0), egui::Sense::hover());
        for (i, (nice, on, a, b)) in tiles.iter().enumerate() {
            let x = rect.left() + cw * i as f32;
            let p = ui.painter();
            if i > 0 {
                p.line_segment([egui::pos2(x, rect.top() + 12.0), egui::pos2(x, rect.bottom() - 12.0)], egui::Stroke::new(1.0, t.get("line")));
            }
            let c = egui::pos2(x + 20.0, rect.center().y);
            if *on {
                let ph = (ui.input(|i| i.time) % 2.0 / 2.0) as f32;
                p.circle_filled(c, 3.5 + 4.0 * ph, t.get("ok").gamma_multiply(0.35 * (1.0 - ph)));
            }
            p.circle_filled(c, 3.5, if *on { t.get("ok") } else { t.get("faint") });
            p.text(egui::pos2(x + 33.0, rect.center().y - 8.0), egui::Align2::LEFT_CENTER, *nice, fui(8.0), t.get("muted"));
            p.text(egui::pos2(x + 33.0, rect.center().y + 8.0), egui::Align2::LEFT_CENTER, if *on { a.as_str() } else { b }, fsemi(9.5), if *on { t.get("hi") } else { t.get("muted") });
        }
    });
    ui.add_space(10.0);
    // Columns are as tall as the left stack or the rest of the view, whichever is bigger;
    // the whole page scrolls when the window is too short, so nothing gets clipped.
    let rest = (vis - (ui.cursor().top() - y0) - 20.0).max(360.0);
    ui.horizontal_top(|ui| {
        let left_h = ui.allocate_ui_with_layout(egui::vec2(360.0, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            {
                ui.set_width(360.0);
                card(ui, &t, Some("Stream"), Some("YouTube link, @handle or video ID"), |ui| {
                    let mut url = app.st.lock().url_entry.clone();
                    let r = ui.add(egui::TextEdit::singleline(&mut url).hint_text("youtube.com/watch?v=...  or  @yourchannel").desired_width(f32::INFINITY));
                    if r.changed() {
                        app.st.lock().url_entry = url.clone();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let active = app.st.lock().active_url.clone();
                    if btn(ui, &t, if chat_on { "Reconnect chat" } else { "Connect chat" }, "primary", "md", Some("play"), Some(ui.available_width())).clicked() || enter {
                        app.go_live();
                    }
                    ui.horizontal(|ui| {
                        dot(ui, if chat_on { t.get("ok") } else { t.get("faint") }, 8.0, chat_on);
                        let txt = if chat_on { format!("Listening to {active}") } else if !active.is_empty() { "Chat listener off".into() } else { "Not connected".into() };
                        ui.label(RichText::new(txt).size(12.0).color(if chat_on { t.get("ok_soft") } else { t.get("faint") }));
                    });
                });
                ui.add_space(10.0);
                card(ui, &t, Some("Machine"), None, |ui| {
                    let (txt, err) = g.status.clone();
                    if ui.add(egui::Label::new(RichText::new(&txt).font(fsemi(15.0)).color(if err { t.get("bad") } else { t.get("ok") })).sense(egui::Sense::click())).clicked() {
                        app.cycle_vm();
                    }
                    faint(ui, &t, "Target VM  /  click to cycle");
                    if btn(ui, &t, &crate::vbox::vm_name(), "neutral", "md", Some("machine"), Some(ui.available_width())).clicked() {
                        app.cycle_vm();
                    }
                    let acts = ["Start VM", "Shut down", "Restart", "Revert", "Pause", "Resume", "Snapshot", "Rebuild COM"];
                    let icons = ["play", "power", "refresh", "undo", "pause", "play", "camera", "wrench"];
                    let w = (ui.available_width() - 8.0) / 2.0;
                    egui::Grid::new("machgrid").spacing([8.0, 8.0]).show(ui, |ui| {
                        for (i, a) in acts.iter().enumerate() {
                            let var = match *a {
                                "Start VM" => "go",
                                "Revert" => "danger",
                                _ => "neutral",
                            };
                            if btn(ui, &t, a, var, "sm", Some(icons[i]), Some(w)).clicked() {
                                match i {
                                    0 => app.vm_action("startvm", ""),
                                    1 => app.vm_action("shutdown", ""),
                                    2 => app.vm_action("restartvm", ""),
                                    3 => app.vm_action("revert", ""),
                                    4 => app.pause_vm(),
                                    5 => app.resume_vm(),
                                    6 => app.quick_snapshot(),
                                    _ => app.st.lock().force_session_refresh = true,
                                }
                            }
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                });
                ui.add_space(10.0);
                card(ui, &t, Some("Chat control"), None, |ui| {
                    let w = (ui.available_width() - 8.0) / 2.0;
                    egui::Grid::new("chatctl").spacing([8.0, 8.0]).show(ui, |ui| {
                        if btn(ui, &t, "Toggle chat", "neutral", "sm", Some("chat"), Some(w)).clicked() {
                            app.toggle_pause_chat();
                        }
                        if btn(ui, &t, "Low power", "neutral", "sm", Some("leaf"), Some(w)).clicked() {
                            toggle_low_power(&app);
                        }
                        ui.end_row();
                        if btn(ui, &t, "Export messages", "neutral", "sm", Some("download"), Some(w)).clicked() {
                            export_messages(g);
                        }
                        if btn(ui, &t, "Minimize", "neutral", "sm", Some("minimize"), Some(w)).clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    });
                });
            }
        })
        .response
        .rect
        .height();
        ui.add_space(14.0);
        let h = left_h.max(rest);
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), h), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_min_height(h);
            console(g, ui)
        });
    });
}

pub fn toggle_low_power(app: &App) {
    let v = !app.cfg.read().bool("low_power", false);
    app.cfg.write().set("low_power", serde_json::json!(v));
    app.save_settings();
    app.log("[system]", &format!("low power mode {}.", if v { "ON - lighter on old PCs" } else { "OFF" }), "sysmsg");
}

pub fn export_messages(g: &mut Gui) {
    if !std::path::Path::new(&crate::paths::allmsglogs_file()).exists() {
        g.toast("No messages logged yet.", "info");
        return;
    }
    if let Some(p) = rfd::FileDialog::new().set_title("save extracted messages").set_file_name("extracted_messages.txt").add_filter("text files", &["txt"]).save_file() {
        match g.app.extract_all_msgs(&p.to_string_lossy()) {
            Ok(n) => g.toast(&format!("Extracted {n} messages!"), "ok"),
            Err(e) => g.toast(&e, "err"),
        }
    }
}

fn console(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    card_pad(ui, &t, None, None, 0, |ui| {
        egui::Frame::new().inner_margin(egui::Margin { left: 18, right: 14, top: 12, bottom: 12 }).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Console").font(fsemi(12.5)).color(t.get("hi")));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn(ui, &t, "Clear", "ghost", "sm", Some("trash"), None).clicked() {
                        g.console.clear();
                    }
                    segmented(ui, &t, &mut g.console_filter, &[("all", "All"), ("chat", "Chat"), ("system", "System"), ("errors", "Errors")]);
                });
            });
        });
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().rect_filled(r, egui::CornerRadius::ZERO, t.get("line"));
        egui::Frame::new().inner_margin(egui::Margin { left: 18, right: 14, top: 10, bottom: 14 }).show(ui, |ui| {
        let h = (ui.available_height() - 56.0).max(120.0);
        egui::ScrollArea::vertical().id_salt("console").max_height(h).stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            for (tag, line) in &g.console {
                let show = match g.console_filter.as_str() {
                    "chat" => tag == "CHAT",
                    "system" => tag == "SYSTEM" || tag == "EXEC" || tag == "OTHER",
                    "errors" => tag == "ERROR",
                    _ => true,
                };
                if !show {
                    continue;
                }
                let c = match tag.as_str() {
                    "ERROR" => t.get("bad_soft"),
                    "SYSTEM" => t.get("info_soft"),
                    "EXEC" => t.get("ok_soft"),
                    "CHAT" => t.get("text"),
                    "DEBUG" => t.get("faint"),
                    _ => t.get("muted"),
                };
                ui.label(RichText::new(line).font(fmono(9.0)).color(c));
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut g.cmd_entry)
                    .font(fmono(9.5))
                    .hint_text("!type hello      Up / Down for history")
                    .margin(egui::Margin::symmetric(12, 9))
                    .desired_width(ui.available_width() - 90.0),
            );
            if r.has_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    if let Some(s) = app.cmd_history(-1) {
                        g.cmd_entry = s;
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    if let Some(s) = app.cmd_history(1) {
                        g.cmd_entry = s;
                    }
                }
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if btn(ui, &t, "Run", "primary", "md", Some("send"), None).clicked() || enter {
                if app.on_manual_cmd(&g.cmd_entry) {
                    g.cmd_entry.clear();
                }
                r.request_focus();
            }
        });
        });
    });
}

// ---------------------------------------------------------------------- VM Config
fn vm_config(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    card(ui, &t, Some("Virtual machine"), Some("Which backend drives the guest, and which VM and snapshot chat controls."), |ui| {
        let be = app.st.lock().backend.clone();
        egui::Grid::new("vmcfg").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Backend");
            ui.horizontal(|ui| {
                ui.label(RichText::new(be.to_uppercase()).monospace().strong().color(if be == "vmware" { t.get("violet") } else { t.get("ok") }));
                if button(ui, &t, "Use VirtualBox", "neutral").clicked() {
                    app.switch_backend("virtualbox", false);
                    g.f.refresh_vms(&app);
                }
                if button(ui, &t, "Switch to VMware", "neutral").clicked() {
                    app.switch_backend("vmware", false);
                    g.f.refresh_vms(&app);
                }
            });
            ui.end_row();
            ui.label("VBoxManage path");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut g.f.vbox_path).font(egui::TextStyle::Monospace).desired_width(420.0));
                if button(ui, &t, "Browse", "neutral").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("select vboxmanage.exe").add_filter("executable", &["exe"]).pick_file() {
                        g.f.vbox_path = p.to_string_lossy().into_owned();
                        g.f.refresh_vms(&app);
                    }
                }
            });
            ui.end_row();
            ui.label("Target VM");
            ui.horizontal(|ui| {
                let opts = g.f.vms.clone();
                if combo(ui, "cfgvm", &mut g.f.vm, &opts, 300.0) {
                    g.f.refresh_snaps(&app);
                }
                if button(ui, &t, "Refresh", "neutral").clicked() {
                    g.f.refresh_vms(&app);
                }
            });
            ui.end_row();
            ui.label("Target snapshot");
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    let opts = g.f.snaps.clone();
                    egui::ComboBox::from_id_salt("cfgsnap").selected_text(g.f.snap.clone()).width(300.0).show_ui(ui, |ui| {
                        for o in &opts {
                            ui.selectable_value(&mut g.f.snap, o.clone(), o);
                        }
                    });
                    ui.add(egui::TextEdit::singleline(&mut g.f.snap).desired_width(160.0).hint_text("or type a name"));
                    if button(ui, &t, "Refresh", "neutral").clicked() {
                        g.f.refresh_snaps(&app);
                    }
                });
                faint(ui, &t, "Chat's !revert goes back to this snapshot.");
            });
            ui.end_row();
        });
        ui.add_space(6.0);
        if button(ui, &t, "Save VM configuration", "primary").clicked() {
            app.save_vbox_settings(&g.f.vm, &g.f.vbox_path, &g.f.snap, &g.f.vmx_map);
        }
    });
}

// ---------------------------------------------------------------------- Commands
fn commands(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(380.0, ui.available_height()), egui::Layout::top_down(egui::Align::Min), |ui| {
            card(ui, &t, Some("Built-in commands"), Some("What viewers can type"), |ui| {
                egui::ScrollArea::vertical().id_salt("cmdhelp").auto_shrink([false, false]).show(ui, |ui| {
                    ui.label(RichText::new(COMMANDS_HELP).monospace());
                });
            });
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            card(ui, &t, Some("Custom command builder"), Some("Chain built-in commands with '|' to make your own"), |ui| {
                egui::Grid::new("macrob").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                    ui.label("Trigger");
                    ui.add(egui::TextEdit::singleline(&mut g.f.macro_name).font(egui::TextStyle::Monospace).hint_text("!hack").desired_width(f32::INFINITY));
                    ui.end_row();
                    ui.label("Action chain");
                    ui.add(egui::TextEdit::singleline(&mut g.f.macro_actions).font(egui::TextStyle::Monospace).hint_text("!combo win+r | !wait 1 | !send notepad").desired_width(f32::INFINITY));
                    ui.end_row();
                });
                let items = app.macro_list();
                ui.horizontal(|ui| {
                    if button(ui, &t, "Save command", "go").clicked() && app.save_custom_cmd(&g.f.macro_name, &g.f.macro_actions) {
                        g.f.macro_name.clear();
                        g.f.macro_actions.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, &t, "Delete selected", "danger").clicked() {
                            if let Some(line) = g.f.macro_sel.and_then(|i| items.get(i)) {
                                app.delete_custom_cmd(line);
                                g.f.macro_sel = None;
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                if items.is_empty() {
                    empty_state(ui, &t, "No custom commands yet", "Save one above and viewers can use it right away");
                }
                // on_macro_select: load the picked command into the boxes
                if let Some(i) = list_box(ui, "macros", &items, &mut g.f.macro_sel, 400.0) {
                    if let Some((n, a)) = items[i].split_once(" -> ") {
                        g.f.macro_name = n.to_string();
                        g.f.macro_actions = a.to_string();
                    }
                }
            });
        });
    });
}

// ---------------------------------------------------------------------- Settings
fn settings(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f;
    card(ui, &t, Some("General"), Some("Chat prefix, keyboard layout and what starts automatically"), |ui| {
        egui::Grid::new("gen").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Command prefix");
            ui.add(egui::TextEdit::singleline(&mut f.general.prefix).font(egui::TextStyle::Monospace).desired_width(90.0).horizontal_align(egui::Align::Center));
            ui.end_row();
            ui.label("Keyboard layout");
            let layouts: Vec<String> = crate::settings::AVAILABLE_LAYOUTS.iter().map(|s| s.to_string()).collect();
            combo(ui, "layout", &mut f.general.keyboard_layout, &layouts, 240.0);
            ui.end_row();
            ui.label("App name");
            let names: Vec<String> = ["YT2VM", "c2vm", "ycpv", "ytpvm"].iter().map(|s| s.to_string()).collect();
            combo(ui, "appname", &mut f.general.app_name, &names, 240.0);
            ui.end_row();
        });
        ui.separator();
        toggle(ui, &t, &mut f.general.auto_start, "Auto-start VM on launch");
        toggle(ui, &t, &mut f.general.enable_chat, "Enable chat listener");
        if toggle(ui, &t, &mut f.say_admin, "Require admin for !say") {
            app.update_say_admin(f.say_admin);
        }
        toggle(ui, &t, &mut f.general.starting_scene, "Enable the 'Starting' OBS scene");
        toggle(ui, &t, &mut f.general.strict_live, "Strict live check (only connect while the stream is live)");
    });
    ui.add_space(12.0);
    card(ui, &t, Some("Performance and timings"), Some("How fast input is sent to the VM"), |ui| {
        toggle(ui, &t, &mut f.general.ultra_speed, "Ultra speed mode (zero delay)");
        egui::Grid::new("perf").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            for (label, v) in [
                ("Stats update interval (s)", &mut f.general.stats_interval),
                ("Typing speed (s)", &mut f.general.typing_speed),
                ("Key press delay (s)", &mut f.general.key_delay),
                ("Mouse click delay (s)", &mut f.general.mouse_delay),
            ] {
                ui.label(label);
                ui.add(egui::TextEdit::singleline(v).desired_width(110.0));
                ui.end_row();
            }
        });
    });
    ui.add_space(12.0);
    card(
        ui,
        &t,
        Some("Chat load"),
        Some("With a busy chat each viewer gets a turn in order. A viewer's newest commands replace their oldest waiting ones, and anything that waits too long is skipped. Mods and you always go first."),
        |ui| {
            egui::Grid::new("load").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (k, label) in [
                    ("viewer_cooldown", "Viewer cooldown (s)"),
                    ("queue_per_user", "Commands waiting per viewer"),
                    ("queue_max_age", "Drop commands older than (s)"),
                    ("music_queue_max", "Songs waiting to download"),
                ] {
                    ui.label(label);
                    if let Some(e) = f.general.load.get_mut(k) {
                        ui.add(egui::TextEdit::singleline(&mut e.0).desired_width(110.0));
                    }
                    ui.end_row();
                }
            });
        },
    );
    ui.add_space(12.0);
    if button(ui, &t, "Save all settings", "primary").clicked() {
        app.save_general_settings(&f.general);
        f.general.prefix = app.st.lock().command_prefix.clone();
    }
}

// ---------------------------------------------------------------------- Music
fn music(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let (cur, queue) = {
        let m = app.music.st.lock();
        (m.current.clone(), m.queue.clone())
    };
    card(ui, &t, None, None, |ui| {
        ui.horizontal(|ui| {
            // MusicArt: equalizer bars while something plays
            let (rect, _) = ui.allocate_exact_size(egui::vec2(76.0, 76.0), egui::Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, egui::CornerRadius::same(12), t.get("accent_tint"));
            let ph = ui.input(|i| i.time) as f32;
            for k in 0..5 {
                let hgt = if cur.is_some() { 14.0 + 30.0 * (0.5 + 0.5 * (ph * 3.0 + k as f32 * 1.3).sin()) } else { 10.0 };
                let x = rect.left() + 14.0 + k as f32 * 11.0;
                p.rect_filled(egui::Rect::from_min_max(egui::pos2(x, rect.bottom() - 12.0 - hgt), egui::pos2(x + 7.0, rect.bottom() - 12.0)), egui::CornerRadius::same(3), t.get("accent"));
            }
            if cur.is_some() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new("Now playing").size(12.0).strong().color(t.get("muted")));
                ui.label(RichText::new(cur.as_ref().map(|s| s.title.clone()).unwrap_or_else(|| "Nothing playing".into())).size(20.0).color(t.get("hi")));
                faint(ui, &t, &cur.as_ref().map(|s| format!("Requested by {}", s.user)).unwrap_or_else(|| "Viewers queue songs with !music <url>".into()));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, &t, "Skip", "neutral").clicked() {
                    app.skip_song();
                }
                if button(ui, &t, "Pause", "neutral").clicked() {
                    crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE");
                }
                if button(ui, &t, "Play", "neutral").clicked() {
                    crate::obs::obs_media_action("OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY");
                }
            });
        });
    });
    ui.add_space(12.0);
    card(ui, &t, Some("Up next"), Some("Songs viewers asked for, in order"), |ui| {
        if queue.is_empty() {
            empty_state(ui, &t, "The queue is empty", "Viewers add songs with !music <url>");
        } else {
            for (i, s) in queue.iter().enumerate() {
                ui.label(format!("{}.  {}   ({})", i + 1, s.title, s.user));
            }
        }
    });
}

// ---------------------------------------------------------------------- palette
/// _fuzzy: score how well `q` matches `text` (None = no match).
pub fn fuzzy(q: &str, text: &str) -> Option<i64> {
    let q = q.trim().to_lowercase();
    let s = text.to_lowercase();
    let sc = |v: f64| Some((v * 100.0) as i64);
    if q.is_empty() {
        return sc(1.0);
    }
    if s.starts_with(&q) {
        return sc(100.0 - s.len() as f64 * 0.01);
    }
    if let Some(i) = s.find(&q) {
        return sc(80.0 - i as f64 - s.len() as f64 * 0.01);
    }
    let words: Vec<&str> = s.split(|c: char| c == '/' || c.is_whitespace()).filter(|w| !w.is_empty()).collect();
    if q.split_whitespace().all(|part| words.iter().any(|w| w.starts_with(part))) {
        return sc(60.0);
    }
    let sb: Vec<char> = s.chars().collect();
    let (mut pos, mut score, mut last) = (0usize, 0.0, -2i64);
    for ch in q.chars() {
        let k = sb[pos.min(sb.len())..].iter().position(|c| *c == ch).map(|k| k + pos)?;
        score += if k as i64 == last + 1 {
            3.0
        } else if k == 0 || " -/".contains(sb[k - 1]) {
            2.0
        } else {
            1.0
        };
        last = k as i64;
        pos = k + 1;
    }
    sc(20.0 + score - s.len() as f64 * 0.02)
}

const PALETTE_ACTIONS: &[&str] = &[
    "Connect chat",
    "Pause or resume chat commands",
    "Enable or stop the Discord bot",
    "Toggle the encoding filter",
    "Start VM",
    "Shut down VM",
    "Restart VM",
    "Revert to snapshot",
    "Take a quick snapshot",
    "Pause VM",
    "Resume VM",
    "Cycle target VM",
    "Rebuild COM session",
    "Clear command queue",
    "Close VirtualBox crash dialogs",
    "Toggle low power mode",
    "Switch light / dark",
    "Show or hide the chat pane",
    "Clear the console",
    "Export chat messages",
    "Open the output log",
    "Open the crash log",
    "Open the user guide",
    "Minimize window",
];

/// _palette_actions: pages, actions, themes, and "!..." lines run as console commands.
pub fn palette_actions(g: &Gui) -> Vec<String> {
    let mut v: Vec<String> = super::NAV.iter().flat_map(|(_, it)| it.iter().map(|p| format!("Go to {p}"))).collect();
    v.extend(PALETTE_ACTIONS.iter().map(|s| s.to_string()));
    for b in super::theme::STUDIO_BASE.iter() {
        v.push(format!("Theme: {}", b.name));
    }
    for lv in ["full", "reduced", "off"] {
        v.push(format!("Motion: {lv}"));
    }
    if let Some((q, _)) = &g.palette {
        if q.trim().starts_with('!') {
            v.insert(0, q.trim().to_string());
        }
    }
    v
}

pub fn palette_run(g: &mut Gui, item: &str) {
    let app = g.app.clone();
    if let Some(p) = item.strip_prefix("Go to ") {
        g.goto(p);
        return;
    }
    if let Some(name) = item.strip_prefix("Theme: ") {
        if let Some(b) = super::theme::STUDIO_BASE.iter().find(|b| b.name == name) {
            pages3::apply_theme(&app, b.key);
        }
        return;
    }
    if let Some(lv) = item.strip_prefix("Motion: ") {
        pages3::set_motion(g, lv);
        return;
    }
    if item.starts_with('!') {
        // _palette_run
        let pre = app.prefix();
        let cmd = if !item.starts_with(&pre) { format!("{pre}{}", &item[1..]) } else { item.to_string() };
        app.log_full("[console]", &cmd, "user", true, true);
        app.manual_cmd(&cmd);
        return;
    }
    match item {
        "Connect chat" => app.go_live(),
        "Pause or resume chat commands" => app.toggle_pause_chat(),
        "Enable or stop the Discord bot" => {
            let mode = app.cfg.read().str("discord_mode", "crossplay");
            app.toggle_crossplay("", &mode);
        }
        "Toggle the encoding filter" => app.palette_toggle_b64(),
        "Start VM" => app.vm_action("startvm", ""),
        "Shut down VM" => app.vm_action("shutdown", ""),
        "Restart VM" => app.vm_action("restartvm", ""),
        "Revert to snapshot" => app.vm_action("revert", ""),
        "Take a quick snapshot" => app.quick_snapshot(),
        "Pause VM" => app.pause_vm(),
        "Resume VM" => app.resume_vm(),
        "Cycle target VM" => app.cycle_vm(),
        "Rebuild COM session" => app.st.lock().force_session_refresh = true,
        "Clear command queue" => app.clear_commands(),
        "Close VirtualBox crash dialogs" => {
            let a = app.clone();
            std::thread::spawn(move || {
                a.dismiss_crash_dialogs();
            });
        }
        "Toggle low power mode" => toggle_low_power(&app),
        "Switch light / dark" => pages3::toggle_dark_light(g),
        "Show or hide the chat pane" => g.chat_hidden = !g.chat_hidden,
        "Clear the console" => g.console.clear(),
        "Export chat messages" => export_messages(g),
        "Open the output log" => app.open_file(&crate::paths::out_log()),
        "Open the crash log" => app.open_file(&crate::paths::crash_log()),
        "Open the user guide" => g.guide = Some(super::guide::Guide::new()),
        "Minimize window" => {
            if let Some(c) = super::CTX.get() {
                c.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_order() {
        assert!(fuzzy("dash", "Go to Dashboard").unwrap() > fuzzy("dash", "Clear the console").unwrap_or(0));
        assert!(fuzzy("start", "Start VM").unwrap() > fuzzy("start", "Restart VM").unwrap());
        assert_eq!(fuzzy("zzz", "Start VM"), None);
    }
}
