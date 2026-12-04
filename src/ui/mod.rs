//! The window: egui port of QtAppUI / SidebarShell (side nav, header tallies, page stack,
//! chat pane, status bar, toasts, command palette) and the UI timer (process_ui_queue).

pub mod guide;
pub mod pages;
pub mod pages2;
pub mod pages3;
pub mod theme;
pub mod widgets;

use eframe::egui;
use crate::app::{App, UiEvent};
use crate::logging::{plog, GUI_LOG};
use crate::state::{now_f, LIVE, STATS};
use egui::{Color32, CornerRadius, Margin, RichText, Stroke};
use once_cell::sync::OnceCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use theme::Tokens;

static CTX: OnceCell<egui::Context> = OnceCell::new();

/// Wake the UI thread (Python _QtBridge.poke).
pub fn poke() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

/// Nav groups (yt2vm.py _ng). Plugins / Plugin Market / Plugin Docs / Updates are left out of the port.
pub const NAV: &[(&str, &[&str])] = &[
    ("Main", &["Dashboard", "VM Config", "Commands", "AI", "Settings"]),
    ("Control", &["Keys", "Mouse", "Macros", "Quick Type", "Win Apps"]),
    ("Machine", &["VMS", "Snapshots", "ChangeVM", "Command Power", "OS Voting", "Real PC", "System"]),
    ("Stream", &["OBS", "Discord", "Overlays", "Media", "Music Queue", "Chat Tools", "Moderation"]),
    ("Tools", &["Automation", "Event Log", "Replay", "Backup", "Appearance", "Extra Things", "Help", "Diagnostics"]),
];

#[derive(Clone)]
pub struct ChatLine {
    pub user: String,
    pub text: String,
    pub kind: String,
    pub badge: String,
    pub src: String,
    pub t: String,
}

pub struct Toast {
    pub text: String,
    pub kind: String,
    pub born: f64,
}

pub struct Gui {
    pub app: Arc<App>,
    pub tok: Tokens,
    pub page: String,
    pub console: VecDeque<(String, String)>,
    pub console_filter: String,
    pub chat: VecDeque<ChatLine>,
    pub chat_hidden: bool,
    pub toasts: Vec<Toast>,
    pub status: (String, bool),
    pub cmd_entry: String,
    pub hist_viewers: VecDeque<f64>,
    pub hist_queue: VecDeque<f64>,
    pub hist_cpm: VecDeque<f64>,
    cmdlog: VecDeque<(f64, u64)>,
    last_sample: f64,
    last_slow: f64,
    last_vbox_refresh: f64,
    last_thread_check: f64,
    last_obs_probe: f64,
    pub vm_running: bool,
    pub obs_ok: Arc<AtomicBool>,
    pub cpm: i64,
    pub discord_hint: (String, String),
    pub palette: Option<(String, usize)>,
    pub f: pages::Forms,
    pub guide: Option<guide::Guide>,
    applied_theme: (String, String, i64),
    title: String,
    minimized_once: bool,
}

impl Gui {
    pub fn new(app: Arc<App>, cc: &eframe::CreationContext<'_>) -> Self {
        let _ = CTX.set(cc.egui_ctx.clone());
        let (theme_key, accent, delta, chat_hidden) = {
            let c = app.cfg.read();
            (c.str("ui_theme", "original"), c.str("accent_color", ""), c.i64("ui_text_size", 0), c.bool("ui_chat_hidden", false))
        };
        let tok = theme::studio_resolve(&theme_key, if accent.is_empty() { None } else { Some(&accent) });
        theme::apply(&cc.egui_ctx, &tok, delta as f32);
        let f = pages::Forms::load(&app);
        Gui {
            app,
            tok,
            page: "Dashboard".into(),
            console: VecDeque::new(),
            console_filter: "all".into(),
            chat: VecDeque::new(),
            chat_hidden,
            toasts: Vec::new(),
            status: ("Booting".into(), false),
            cmd_entry: String::new(),
            hist_viewers: VecDeque::new(),
            hist_queue: VecDeque::new(),
            hist_cpm: VecDeque::new(),
            cmdlog: VecDeque::new(),
            last_sample: 0.0,
            last_slow: 0.0,
            last_vbox_refresh: now_f(),
            last_thread_check: now_f(),
            last_obs_probe: 0.0,
            vm_running: false,
            obs_ok: Arc::new(AtomicBool::new(false)),
            cpm: 0,
            discord_hint: (String::new(), String::new()),
            palette: None,
            f,
            guide: if std::path::Path::new(guide::GUIDE_FLAG).exists() { None } else { Some(guide::Guide::new()) },
            applied_theme: (theme_key, accent, delta),
            title: String::new(),
            minimized_once: false,
        }
    }

    pub fn toast(&mut self, text: &str, kind: &str) {
        self.toasts.push(Toast { text: text.into(), kind: kind.into(), born: now_f() });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    /// process_ui_queue: drain the UI calls, the console, then the once-a-second work.
    fn tick(&mut self, ctx: &egui::Context) {
        self.app.st.lock().main_heartbeat = now_f();
        crate::crash::MAINLOOP_LIVE.store(true, Ordering::SeqCst);
        // _drain_ui_calls
        for _ in 0..400 {
            let Ok(ev) = self.app.ui_rx.try_recv() else { break };
            self.handle(ctx, ev);
        }
        // update_gui_console
        for _ in 0..150 {
            let Ok((level, msg)) = GUI_LOG.1.try_recv() else { break };
            let tag = if level == "CHAT" && msg.get(..40.min(msg.len())).map(|s| s.contains("] [debug] ")).unwrap_or(false) {
                "DEBUG".to_string()
            } else if ["SYSTEM", "ERROR", "EXEC", "CHAT"].contains(&level.as_str()) {
                level
            } else {
                "OTHER".into()
            };
            self.console.push_back((tag, msg));
            while self.console.len() > 300 {
                self.console.pop_front();
            }
        }
        let now = now_f();
        let lp = self.app.cfg.read().bool("low_power", false);
        if now - self.last_slow < if lp { 2.0 } else { 1.0 } {
            return;
        }
        self.last_slow = now;
        self.vm_running = self.app.vm_is_running();
        if now - self.last_obs_probe > 10.0 {
            self.last_obs_probe = now;
            let ok = self.obs_ok.clone();
            self.app.run_bg("obs-probe", move || ok.store(crate::obs::obs_reachable(), Ordering::SeqCst));
        }
        self.dash_tick(now);
        if now - self.last_vbox_refresh > if lp { 30.0 } else { 10.0 } {
            self.last_vbox_refresh = now;
            self.f.auto_refresh_vbox_ui(&self.app);
        }
        if now - self.last_thread_check > 15.0 {
            self.last_thread_check = now;
            self.app.start_app_threads();
        }
        self.app.votes_tick();
        // the title follows the VM and app name (_update_vm_label)
        let want = format!("{} {}: {}", self.app.st.lock().app_name, crate::paths::VERSION, crate::vbox::vm_name());
        if want != self.title {
            self.title = want.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(want));
        }
        // theme follows the Appearance page / palette
        let cur = {
            let c = self.app.cfg.read();
            (c.str("ui_theme", "original"), c.str("accent_color", ""), c.i64("ui_text_size", 0))
        };
        if cur != self.applied_theme {
            self.tok = theme::studio_resolve(&cur.0, if cur.1.is_empty() { None } else { Some(&cur.1) });
            theme::apply(ctx, &self.tok, cur.2 as f32);
            self.applied_theme = cur;
        }
    }

    /// _dash_tick: sample viewers / queue / commands-per-minute for the sparklines.
    fn dash_tick(&mut self, now: f64) {
        let executed = STATS.executed.load(Ordering::Relaxed);
        self.cmdlog.push_back((now, executed));
        while self.cmdlog.len() > 400 {
            self.cmdlog.pop_front();
        }
        let old = self.cmdlog.iter().find(|(ts, _)| now - ts <= 60.0).copied();
        self.cpm = match old {
            Some((ts, n)) if now - ts > 0.5 => {
                if now - ts >= 10.0 {
                    (((executed - n) as f64) * 60.0 / (now - ts).clamp(1.0, 60.0)).round() as i64
                } else {
                    (executed - n) as i64
                }
            }
            _ => 0,
        };
        if now - self.last_sample >= 2.0 {
            self.last_sample = now;
            let viewers = LIVE.lock().viewers.replace(',', "").parse::<f64>().unwrap_or(0.0);
            for (h, v) in [(&mut self.hist_viewers, viewers), (&mut self.hist_queue, self.app.cmd_queue.qsize() as f64), (&mut self.hist_cpm, self.cpm as f64)] {
                h.push_back(v);
                while h.len() > 150 {
                    h.pop_front();
                }
            }
        }
    }

    fn handle(&mut self, ctx: &egui::Context, ev: UiEvent) {
        match ev {
            UiEvent::Toast { text, kind } => self.toast(&text, &kind),
            UiEvent::ChatPane { user, text, kind, badge, src, .. } => {
                self.chat.push_back(ChatLine { user, text, kind, badge, src, t: chrono::Local::now().format("%H:%M").to_string() });
                while self.chat.len() > 300 {
                    self.chat.pop_front();
                }
            }
            UiEvent::Status(text) => {
                // update_status_display
                if self.status.0.to_lowercase() != text {
                    let err = text.contains("broke");
                    LIVE.lock().status = text.clone();
                    plog("STATUS", &text);
                    self.status = (theme::sentence_case(&text), err);
                }
            }
            UiEvent::Title(t) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
                self.title = t;
            }
            UiEvent::DiscordHint { text, kind } => self.discord_hint = (text, kind),
            UiEvent::SyncSecurityMarks | UiEvent::VmListChanged | UiEvent::ApplyMotionLevel => {}
            UiEvent::Call(name) => self.f.on_call(&self.app, &name),
        }
    }

    // ------------------------------------------------------------------ chrome
    fn side_nav(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(self.app.st.lock().app_name.clone()).size(18.0).strong().color(t.get("hi")));
            ui.label(RichText::new(crate::paths::VERSION).size(11.0).color(t.get("faint")));
        });
        ui.add_space(8.0);
        egui::ScrollArea::vertical().id_salt("nav").show(ui, |ui| {
            for (group, items) in NAV {
                ui.add_space(6.0);
                ui.label(RichText::new(group.to_uppercase()).size(10.5).strong().color(t.get("faint")));
                for it in *items {
                    let on = self.page == *it;
                    let badge = match *it {
                        "Music Queue" => self.app.music.st.lock().queue.len(),
                        "Automation" => self.app.st.lock().automations.len(),
                        _ => 0,
                    };
                    let label = if badge > 0 { format!("{it}   {badge}") } else { it.to_string() };
                    let b = egui::Button::new(RichText::new(label).color(if on { t.get("hi") } else { t.get("muted") }))
                        .fill(if on { t.get("raised") } else { Color32::TRANSPARENT })
                        .stroke(Stroke::NONE)
                        .min_size(egui::vec2(ui.available_width(), 28.0));
                    if ui.add(b).clicked() {
                        self.page = it.to_string();
                    }
                }
            }
        });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        let alive = {
            let st = self.app.st.lock();
            st.listening_to_chat && !st.active_url.is_empty()
        };
        let qn = self.app.cmd_queue.qsize();
        ui.horizontal(|ui| {
            ui.label(RichText::new(&self.page).size(18.0).strong().color(t.get("hi")));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(if self.chat_hidden { "Show chat" } else { "Hide chat" }).clicked() {
                    self.chat_hidden = !self.chat_hidden;
                    self.app.cfg.write().set("ui_chat_hidden", serde_json::json!(self.chat_hidden));
                    self.app.save_settings();
                }
                if ui.button("Ctrl+K").on_hover_text("Command palette").clicked() {
                    self.palette = Some((String::new(), 0));
                }
                let viewers = LIVE.lock().viewers.clone();
                widgets::pill(ui, &t, &format!("{viewers} viewers"), "neutral");
                widgets::pill(ui, &t, &format!("Queue {qn}"), if qn > 25 { "warn" } else { "neutral" });
                let obs = self.obs_ok.load(Ordering::SeqCst);
                widgets::pill(ui, &t, if obs { "OBS linked" } else { "OBS offline" }, if obs { "ok" } else { "off" });
                widgets::pill(ui, &t, if self.vm_running { "VM running" } else { "VM stopped" }, if self.vm_running { "ok" } else { "off" });
                widgets::pill(ui, &t, if alive { "On air" } else { "Off air" }, if alive { "onair" } else { "off" });
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        let be = self.app.st.lock().backend.clone();
        let up = (now_f() - *crate::state::SCRIPT_START).max(0.0) as i64;
        let (cur, wv) = (self.app.st.lock().exec_current.clone(), self.app.cmd_queue.waiting_viewers());
        ui.horizontal(|ui| {
            widgets::dot(ui, if self.vm_running { t.get("ok") } else { t.get("faint") }, 8.0, false);
            ui.label(RichText::new(format!("{}  /  {}", if be == "vmware" { "VMware" } else { "VirtualBox" }, crate::vbox::vm_name())).size(12.0).color(t.get("muted")));
            ui.separator();
            let act = if cur.is_empty() { "Idle".to_string() } else { format!("Running {cur}") };
            ui.label(RichText::new(format!("{act}   queue {}   waiting {wv}", self.app.cmd_queue.qsize())).size(12.0).color(t.get("faint")));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("Up {}h {:02}m", up / 3600, (up % 3600) / 60)).size(12.0).color(t.get("muted")));
            });
        });
    }

    fn chat_pane(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        ui.add_space(10.0);
        ui.label(RichText::new("Live chat").size(15.0).strong().color(t.get("hi")));
        ui.add_space(4.0);
        egui::ScrollArea::vertical().id_salt("chatpane").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            if self.chat.is_empty() {
                widgets::empty_state(ui, &t, "No messages yet", "Chat from YouTube and Discord shows up here");
            }
            for c in &self.chat {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&c.t).size(11.0).color(t.get("faint")));
                    if !c.badge.is_empty() {
                        widgets::pill(ui, &t, &c.badge, if c.badge == "OWNER" { "accent" } else { "info" });
                    }
                    let uc = if c.kind == "sys" { t.get("warn_soft") } else if c.src == "discord" { t.get("violet_soft") } else { t.get("hi") };
                    ui.label(RichText::new(&c.user).strong().color(uc));
                    let tc = if c.kind == "cmd" { t.get("accent_text") } else { t.get("text") };
                    ui.label(RichText::new(&c.text).color(tc));
                });
            }
        });
    }

    fn toasts_layer(&mut self, ctx: &egui::Context) {
        let now = now_f();
        self.toasts.retain(|t| now - t.born < 4.5);
        if self.toasts.is_empty() {
            return;
        }
        let t = self.tok.clone();
        egui::Area::new(egui::Id::new("toasts")).anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-24.0, -44.0)).show(ctx, |ui| {
            for to in &self.toasts {
                let edge = match to.kind.as_str() {
                    "ok" => t.get("ok"),
                    "warn" => t.get("warn"),
                    "err" | "bad" => t.get("bad"),
                    _ => t.get("info"),
                };
                egui::Frame::new()
                    .fill(t.get("raised"))
                    .stroke(Stroke::new(1.0, edge))
                    .corner_radius(CornerRadius::same(9))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(360.0);
                        ui.label(RichText::new(&to.text).color(t.get("hi")));
                    });
                ui.add_space(6.0);
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    /// CommandPalette: fuzzy search over pages and actions.
    fn palette_layer(&mut self, ctx: &egui::Context) {
        let Some((mut q, mut sel)) = self.palette.take() else { return };
        let t = self.tok.clone();
        let mut keep = true;
        let mut run: Option<String> = None;
        let items = pages::palette_actions(self);
        let mut hits: Vec<(i64, String)> = items.iter().filter_map(|it| pages::fuzzy(&q, it).map(|s| (s, it.clone()))).collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0));
        hits.truncate(12);
        egui::Window::new("palette")
            .title_bar(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
            .fixed_size(egui::vec2(520.0, 0.0))
            .frame(egui::Frame::new().fill(t.get("panel")).stroke(Stroke::new(1.0, t.get("line"))).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(12)))
            .show(ctx, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut q).hint_text("Go to a page or run an action...").desired_width(f32::INFINITY));
                r.request_focus();
                if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                    sel = (sel + 1).min(hits.len().saturating_sub(1));
                }
                if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                    sel = sel.saturating_sub(1);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    keep = false;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if let Some(h) = hits.get(sel) {
                        run = Some(h.1.clone());
                    }
                }
                for (i, (_, h)) in hits.iter().enumerate() {
                    if ui.selectable_label(i == sel, h).clicked() {
                        run = Some(h.clone());
                    }
                }
            });
        if let Some(r) = run {
            pages::palette_run(self, &r);
            keep = false;
        }
        if keep {
            self.palette = Some((q, sel));
        }
    }
}

impl eframe::App for Gui {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.tick(&ctx);
        if !self.minimized_once {
            self.minimized_once = true;
            if std::env::args().any(|a| a == "--relaunched" || a == "--minimized") || std::env::var("YT2VM_MINIMIZED").as_deref() == Ok("1") {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                if std::env::args().any(|a| a == "--relaunched") {
                    crate::logging::console_log("SYSTEM", "recovered from a crash - running minimized so the stream is not interrupted.");
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.app.on_closing();
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::K)) {
            self.palette = Some((String::new(), 0));
        }
        let t = self.tok.clone();
        egui::Panel::bottom("status")
            .exact_size(30.0)
            .frame(egui::Frame::new().fill(t.get("side")).inner_margin(Margin::symmetric(12, 4)))
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("nav")
            .exact_size(210.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(t.get("side")).inner_margin(Margin::symmetric(10, 0)))
            .show(ui, |ui| self.side_nav(ui));
        if !self.chat_hidden {
            egui::Panel::right("chat")
                .default_size(300.0)
                .frame(egui::Frame::new().fill(t.get("panel")).inner_margin(Margin::symmetric(12, 0)))
                .show(ui, |ui| self.chat_pane(ui));
        }
        egui::Panel::top("header")
            .exact_size(52.0)
            .frame(egui::Frame::new().fill(t.get("bg")).inner_margin(Margin::symmetric(24, 12)))
            .show(ui, |ui| self.header(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.get("bg")).inner_margin(Margin::symmetric(24, 12))).show(ui, |ui| {
            let page = self.page.clone();
            pages::show(self, ui, &page);
        });
        self.toasts_layer(&ctx);
        self.palette_layer(&ctx);
        if let Some(mut gd) = self.guide.take() {
            let name = self.app.st.lock().app_name.clone();
            if guide::show(&ctx, &t, &mut gd, &name) {
                self.guide = Some(gd);
            }
        }
        let lp = self.app.cfg.read().bool("low_power", false);
        ctx.request_repaint_after(std::time::Duration::from_millis(if lp { 250 } else { 100 }));
    }
}

/// Open the window and run until it closes.
pub fn run(app: Arc<App>) -> Result<(), String> {
    let (w, h) = (1440.0, 880.0);
    let icon = image::load_from_memory(crate::web::app_icon_bytes())
        .ok()
        .map(|i| i.to_rgba8())
        .map(|i| egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() });
    let mut vp = egui::ViewportBuilder::default().with_inner_size([w, h]).with_min_inner_size([1100.0, 640.0]).with_title(format!(
        "{} {}: {}",
        app.st.lock().app_name,
        crate::paths::VERSION,
        crate::vbox::vm_name()
    ));
    if let Some(i) = icon {
        vp = vp.with_icon(Arc::new(i));
    }
    let opts = eframe::NativeOptions { viewport: vp, ..Default::default() };
    plog("INIT", format!("entering the UI loop ({:.2}s after launch)", now_f() - *crate::state::SCRIPT_START));
    eframe::run_native("YT2VM", opts, Box::new(move |cc| Ok(Box::new(Gui::new(app, cc))))).map_err(|e| e.to_string())
}
