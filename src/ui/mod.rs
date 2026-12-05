//! The window: egui port of QtAppUI / SidebarShell (side nav, header tallies, page stack,
//! chat pane, status bar, toasts, command palette) and the UI timer (process_ui_queue).

pub mod guide;
pub mod pages;
pub mod pages2;
pub mod pages3;
pub mod theme;
pub mod widgets;
pub mod icons;
pub mod updates;

use eframe::egui;
use crate::app::{App, UiEvent};
use crate::logging::{plog, GUI_LOG};
use crate::state::{now_f, LIVE, STATS};
use egui::{Color32, CornerRadius, Margin, RichText, Stroke};
use once_cell::sync::OnceCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use theme::{fmono, fsemi, fui, Tokens};
use icons::group_icon;
use widgets::mixc;
use std::collections::HashMap;

static CTX: OnceCell<egui::Context> = OnceCell::new();

/// Wake the UI thread (Python _QtBridge.poke).
pub fn poke() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

/// Nav groups (yt2vm.py _ng). Plugins / Plugin Market / Plugin Docs are left out of the port.
pub const NAV: &[(&str, &[&str])] = &[
    ("Main", &["Dashboard", "VM Config", "Commands", "AI", "Settings", "Updates"]),
    ("Control", &["Keys", "Mouse", "Macros", "Quick Type", "Win Apps"]),
    ("Machine", &["VMS", "Snapshots", "ChangeVM", "Command Power", "OS Voting", "Real PC", "System"]),
    ("Stream", &["OBS", "Discord", "Overlays", "Media", "Music Queue", "Chat Tools", "Moderation"]),
    ("Tools", &["Automation", "Event Log", "Replay", "Backup", "Appearance", "Extra Things", "Help", "Diagnostics"]),
];

/// The nav group a page belongs to.
pub fn group_of(page: &str) -> &'static str {
    NAV.iter().find(|(_, it)| it.contains(&page)).map(|(g, _)| *g).unwrap_or("Main")
}

/// _PAGE_BLURB: the one-line description under the page title.
pub fn page_blurb(page: &str) -> &'static str {
    match page {
        "Dashboard" => "Live overview of chat, the machine and the stream.",
        "VM Config" => "Pick the backend, the target VM and the snapshot chat reverts to.",
        "Commands" => "Built-in chat commands and your own macros.",
        "AI" => "Let a vision AI watch the VM and play it with chat commands, learning as it goes.",
        "Settings" => "Prefix, layout, timings and how much load chat is allowed to put on the VM.",
        "Updates" => "How often YT2VM looks for a new version on GitHub, and what it does when it finds one.",
        "Keys" => "Send keys, text and combos straight into the VM.",
        "Mouse" => "Move, click and scroll inside the VM.",
        "Macros" => "One-click command sequences.",
        "Quick Type" => "Type whole blocks into the VM and keep reusable snippets.",
        "Win Apps" => "Launch Windows apps inside the VM through Win+R.",
        "VMS" => "Switch between VirtualBox and VMware and set up VNC input.",
        "Snapshots" => "Create, restore and delete snapshots for the active VM.",
        "OS Voting" => "Let chat vote on which OS runs next.",
        "Real PC" => "Route chat input to a physical machine through the Pico.",
        "System" => "Live internals and the recovery buttons.",
        "OBS" => "Scenes, media playback, the relay and overlay flashes.",
        "Overlays" => "Browser sources for OBS, served from this app.",
        "Media" => "Music queue controls and VM volume.",
        "Music Queue" => "What is playing and what is up next.",
        "Chat Tools" => "Announcements, flashes and test messages.",
        "Moderation" => "Blacklist viewers and manage votes.",
        "Discord" => "Run the same chat-plays commands from a Discord server, alongside or instead of YouTube.",
        "Automation" => "Commands that run on a timer.",
        "Event Log" => "Mod actions, votes, music and the raw chat log.",
        "Replay" => "Re-play recorded chat to the overlays with the original timing.",
        "Backup" => "Export logs and back up your configuration.",
        "Appearance" => "Theme, accent colour and text size.",
        "Extra Things" => "Run extra instances for multi-streaming.",
        "Help" => "Every chat command and who can use it.",
        "Diagnostics" => "Dependency, backend and recovery checks in one report.",
        "ChangeVM" => "Which VMs !changevm can switch to, and the snapshot each one reverts to.",
        "Command Power" => "Who can run the big VM commands, and how often.",
        _ => "",
    }
}

const NAME_COLORS: [&str; 8] = ["#7AA2F7", "#9ECE6A", "#E0AF68", "#BB9AF7", "#7DCFFF", "#F7768E", "#73DACA", "#FF9E64"];

fn crc32(b: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &x in b {
        c ^= x as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// ChatDelegate row: time, badge, coloured name, then the message.
fn chat_row(ui: &mut egui::Ui, t: &Tokens, c: &ChatLine) {
    let tag = match c.kind.as_str() {
        k @ ("usr" | "cmd" | "sys" | "err" | "mod") => k,
        _ => "usr",
    };
    egui::Frame::new().inner_margin(Margin { left: 14, right: 12, top: 5, bottom: 6 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(&c.t).font(fmono(8.0)).color(t.get("faint")));
            if !c.badge.is_empty() {
                let (bg, fg) = match c.badge.as_str() {
                    "OWNER" => (t.get("accent"), t.get("on_accent")),
                    "MOD" => (t.get("violet_tint"), t.get("violet")),
                    _ => (t.get("raised"), t.get("muted")),
                };
                egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(5, 1)).show(ui, |ui| {
                    ui.label(RichText::new(&c.badge).font(theme::fbold(7.0)).color(fg));
                });
            }
            let name = c.user.trim_start_matches('@');
            let ncol = if tag == "usr" || tag == "cmd" {
                let k = theme::col(NAME_COLORS[(crc32(name.to_lowercase().as_bytes()) % 8) as usize]);
                if t.dark { k } else { mixc(k, Color32::BLACK, 0.42) }
            } else {
                match tag {
                    "sys" => t.get("ok"),
                    "err" => t.get("bad"),
                    _ => t.get("violet"),
                }
            };
            if c.src == "discord" {
                ui.label(RichText::new("DC").font(fsemi(8.0)).color(t.get("violet_soft")));
            }
            ui.add(egui::Label::new(RichText::new(name).font(fsemi(9.5)).color(ncol)).truncate());
        });
        let mcol = match tag {
            "cmd" => mixc(t.get("accent_text"), t.get("text"), 0.30),
            "sys" => t.get("muted"),
            "err" => t.get("bad_soft"),
            _ => t.get("text"),
        };
        let font = if tag == "cmd" { fmono(9.0) } else { fui(9.5) };
        ui.add(egui::Label::new(RichText::new(&c.text).font(font).color(mcol)).wrap());
    });
}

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
    pub last_in_group: HashMap<String, String>,
    pub chat_follow: bool,
    pub upd_restore_ask: bool,
    pub chat_count: usize,
    applied_theme: (String, String, i64),
    title: String,
    minimized_once: bool,
}

impl Gui {
    pub fn new(app: Arc<App>, cc: &eframe::CreationContext<'_>) -> Self {
        let _ = CTX.set(cc.egui_ctx.clone());
        theme::install_fonts(&cc.egui_ctx);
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
            last_in_group: HashMap::new(),
            chat_follow: true,
            upd_restore_ask: false,
            chat_count: 0,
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
                self.chat_count += 1;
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
    /// Rail: logo, one button per nav group, theme + guide at the bottom.
    fn rail(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        let full = ui.max_rect();
        let p = ui.painter().clone();
        p.rect_filled(full, CornerRadius::ZERO, t.get("rail"));
        p.line_segment([full.right_top() + egui::vec2(-0.5, 0.0), full.right_bottom() + egui::vec2(-0.5, 0.0)], Stroke::new(1.0, t.get("line")));
        let logo = egui::Rect::from_center_size(egui::pos2(full.center().x, full.top() + 14.0 + 19.0), egui::vec2(38.0, 38.0));
        icons::logo(&p, logo);
        let cur_group = group_of(&self.page);
        let mut y = logo.bottom() + 14.0 + 3.0;
        for (group, items) in NAV {
            let r = egui::Rect::from_min_size(egui::pos2(full.left(), y), egui::vec2(64.0, 46.0));
            if self.rail_button(ui, &t, r, group_icon(group), group, *group == cur_group) {
                let target = self.last_in_group.get(*group).cloned().unwrap_or_else(|| items[0].to_string());
                self.goto(&target);
            }
            y += 49.0;
        }
        let gb = egui::Rect::from_min_size(egui::pos2(full.left(), full.bottom() - 14.0 - 40.0), egui::vec2(64.0, 40.0));
        let tb = gb.translate(egui::vec2(0.0, -43.0));
        if self.rail_button(ui, &t, tb, if t.dark { "sun" } else { "moon" }, "Switch light / dark", false) {
            pages3::toggle_dark_light(self);
        }
        if self.rail_button(ui, &t, gb, "guide", "User guide", false) {
            self.guide = Some(guide::Guide::new());
        }
    }

    /// RailButton: hover / active rounded backdrop, accent bar on the left edge, 20 px icon.
    fn rail_button(&self, ui: &mut egui::Ui, t: &Tokens, r: egui::Rect, icon: &str, tip: &str, active: bool) -> bool {
        let resp = ui.interact(r, egui::Id::new(("rail", tip)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let hov = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
        let act = ui.ctx().animate_bool_with_time(resp.id.with("a"), active, 0.22);
        let p = ui.painter();
        let bg = mixc(mixc(t.get("rail"), t.get("raised"), hov), t.get("accent_tint"), act);
        if act > 0.01 || hov > 0.01 {
            p.rect_filled(egui::Rect::from_min_max(r.min + egui::vec2(12.0, 3.0), r.max - egui::vec2(12.0, 3.0)), CornerRadius::same(11), bg);
        }
        if act > 0.01 {
            let bh = (r.height() - 22.0) * act;
            p.rect_filled(egui::Rect::from_center_size(egui::pos2(r.left() + 1.6, r.center().y), egui::vec2(3.2, bh)), CornerRadius::same(2), t.get("accent"));
        }
        let col = mixc(mixc(t.get("muted"), t.get("hi"), hov), t.get("accent_text"), act);
        icons::draw(p, icon, egui::Rect::from_center_size(r.center(), egui::vec2(20.0, 20.0)), col, 1.65, Some(bg));
        if resp.hovered() {
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), resp.id.with("tip"), egui::PopupAnchor::Position(egui::pos2(r.right() + 6.0, r.center().y - 12.0)))
                .gap(0.0)
                .show(|ui| ui.label(RichText::new(tip).font(fsemi(9.0)).color(t.get("hi"))));
        }
        resp.clicked()
    }

    /// SideNav: brand, search box, the current group's pages, the executor card.
    fn side_nav(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        let full = ui.max_rect();
        ui.painter().rect_filled(full, CornerRadius::ZERO, t.get("side"));
        ui.painter().line_segment([full.right_top() + egui::vec2(-0.5, 0.0), full.right_bottom() + egui::vec2(-0.5, 0.0)], Stroke::new(1.0, t.get("line")));
        ui.add_space(20.0);
        let name = self.app.st.lock().app_name.clone();
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(name).font(fsemi(17.0)).color(t.get("hi")));
                ui.label(RichText::new(format!("Control desk  {}", crate::paths::VERSION)).font(fui(8.5)).color(t.get("faint")));
            });
        });
        ui.add_space(16.0);
        // SearchBox
        let sr = egui::Rect::from_min_size(egui::pos2(full.left() + 14.0, ui.cursor().top()), egui::vec2(full.width() - 28.0, 38.0));
        ui.allocate_rect(sr, egui::Sense::hover());
        let sresp = ui.interact(sr, egui::Id::new("navsearch"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let sh = ui.ctx().animate_bool_with_time(sresp.id.with("h"), sresp.hovered(), 0.12);
        {
            let p = ui.painter();
            let r = sr.shrink(0.5);
            p.rect_filled(r, CornerRadius::same(10), t.get("input"));
            p.rect_stroke(r, CornerRadius::same(10), Stroke::new(1.0, mixc(t.get("line"), t.get("muted"), 0.6 * sh)), egui::StrokeKind::Inside);
            icons::draw(p, "search", egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 7.5), egui::vec2(15.0, 15.0)), t.get("faint"), 1.5, None);
            p.text(egui::pos2(r.left() + 36.0, r.center().y), egui::Align2::LEFT_CENTER, "Search or jump to...", fui(9.5), t.get("faint"));
            let kg = p.layout_no_wrap("Ctrl K".into(), fmono(8.0), t.get("muted"));
            let kw = kg.size().x + 12.0;
            let kr = egui::Rect::from_min_size(egui::pos2(r.right() - kw - 8.0, r.center().y - 10.0), egui::vec2(kw, 20.0));
            p.rect_filled(kr, CornerRadius::same(6), t.get("raised"));
            p.galley(kr.center() - kg.size() / 2.0, kg, t.get("muted"));
        }
        if sresp.clicked() {
            self.palette = Some((String::new(), 0));
        }
        ui.add_space(18.0);
        let group = group_of(&self.page);
        let items: Vec<&str> = NAV.iter().find(|(g, _)| *g == group).map(|(_, it)| it.to_vec()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.label(RichText::new(group).font(fsemi(12.0)).color(t.get("hi")));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(20.0);
                ui.label(RichText::new(format!("{} pages", items.len())).font(fui(8.5)).color(t.get("faint")));
            });
        });
        ui.add_space(6.0);
        let act_h = 104.0;
        let list_h = (full.bottom() - ui.cursor().top() - act_h - 22.0).max(60.0);
        egui::ScrollArea::vertical().id_salt(("nav", group)).max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for it in &items {
                let badge = match *it {
                    "Music Queue" => self.app.music.st.lock().queue.len(),
                    "Automation" => self.app.st.lock().automations.len(),
                    _ => 0,
                };
                if self.nav_item(ui, &t, it, if badge > 0 { badge.to_string() } else { String::new() }) {
                    self.goto(it);
                }
            }
        });
        // ActivityCard
        let ar = egui::Rect::from_min_max(egui::pos2(full.left() + 14.0, full.bottom() - 14.0 - act_h), egui::pos2(full.right() - 14.0, full.bottom() - 14.0));
        let (cur, qn, wv) = (self.app.st.lock().exec_current.clone(), self.app.cmd_queue.qsize(), self.app.cmd_queue.waiting_viewers());
        let busy = !cur.trim().is_empty();
        let p = ui.painter();
        p.rect_filled(ar.shrink(0.5), CornerRadius::same(12), t.get("card"));
        p.rect_stroke(ar.shrink(0.5), CornerRadius::same(12), Stroke::new(1.0, t.get("line")), egui::StrokeKind::Inside);
        let x = ar.left() + 14.0;
        let mut y = ar.top() + 12.0;
        p.circle_filled(egui::pos2(x + 4.0, y + 8.0), 4.0, if busy { t.get("ok") } else { t.get("faint") });
        p.text(egui::pos2(x + 14.0, y + 8.0), egui::Align2::LEFT_CENTER, if busy { "Executing" } else { "Executor idle" }, fsemi(8.5), t.get("muted"));
        y += 22.0;
        let cmd = if busy { if cur.chars().count() > 30 { format!("{}...", cur.chars().take(27).collect::<String>()) } else { cur.clone() } } else { "Nothing running".into() };
        p.text(egui::pos2(x, y + 8.0), egui::Align2::LEFT_CENTER, cmd, fmono(9.0), if busy { t.get("hi") } else { t.get("faint") });
        y += 22.0;
        let bar = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(ar.width() - 28.0, 3.0));
        p.rect_filled(bar, CornerRadius::same(2), t.get("raised"));
        if busy {
            let ph = ((ui.input(|i| i.time) % 1.4) / 1.4) as f32;
            let e = if ph < 0.5 { 4.0 * ph * ph * ph } else { 1.0 - (-2.0 * ph + 2.0f32).powi(3) / 2.0 };
            let seg = bar.width() * 0.38;
            let sx = bar.left() - seg + e * (bar.width() + seg);
            let r = egui::Rect::from_min_max(egui::pos2(sx.max(bar.left()), bar.top()), egui::pos2((sx + seg).min(bar.right()), bar.bottom()));
            if r.width() > 0.0 {
                p.rect_filled(r, CornerRadius::same(2), t.get("ok"));
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(25));
        }
        y += 12.0;
        let sub = format!("Queue {qn}") + &if wv > 0 { format!("  /  {wv} viewer{} waiting", if wv != 1 { "s" } else { "" }) } else { String::new() };
        p.text(egui::pos2(x, y + 7.0), egui::Align2::LEFT_CENTER, sub, fui(8.5), t.get("faint"));
    }

    /// NavItem: 36 px row, 17 px icon, label, badge; the active row gets the accent tint and bar.
    fn nav_item(&self, ui: &mut egui::Ui, t: &Tokens, label: &str, badge: String) -> bool {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 36.0), egui::Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = self.page == label;
        let hov = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.10);
        let act = ui.ctx().animate_bool_with_time(resp.id.with("a"), on, 0.23);
        let p = ui.painter();
        let side = t.get("side");
        let r = egui::Rect::from_min_max(egui::pos2(rect.left() + 10.0, rect.top() + 1.0), egui::pos2(rect.right() - 12.0, rect.bottom() - 1.0));
        let bg = mixc(mixc(side, t.get("hi"), 0.05 * hov), mixc(side, t.get("accent"), 0.13), act);
        if act > 0.01 || hov > 0.01 {
            p.rect_filled(r, CornerRadius::same(9), bg);
        }
        if act > 0.01 {
            let h = (r.height() - 18.0) * act;
            p.rect_filled(egui::Rect::from_center_size(egui::pos2(rect.left() + 14.5, r.center().y), egui::vec2(3.0, h)), CornerRadius::same(2), t.get("accent"));
        }
        let fg = mixc(mixc(t.get("muted"), t.get("hi"), hov), t.get("hi"), act);
        let icol = mixc(mixc(t.get("faint"), t.get("text"), hov), t.get("accent_text"), act);
        icons::draw(p, icons::page_icon(label), egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 8.5), egui::vec2(17.0, 17.0)), icol, 1.45, None);
        p.text(egui::pos2(r.left() + 39.0, r.center().y), egui::Align2::LEFT_CENTER, label, if on { fsemi(10.0) } else { fui(10.0) }, fg);
        if !badge.is_empty() {
            let g = p.layout_no_wrap(badge, fsemi(8.0), t.get("text"));
            let bw = g.size().x + 14.0;
            let br = egui::Rect::from_min_size(egui::pos2(r.right() - bw - 8.0, r.center().y - 9.0), egui::vec2(bw, 18.0));
            p.rect_filled(br, CornerRadius::same(9), mixc(bg, t.get("hi"), 0.09));
            p.galley(br.center() - g.size() / 2.0, g, t.get("text"));
        }
        resp.clicked()
    }

    /// Header: breadcrumb, page title, blurb; the tally pills on the right.
    fn header(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        let full = ui.max_rect();
        ui.painter().line_segment([full.left_bottom() + egui::vec2(0.0, -0.5), full.right_bottom() + egui::vec2(0.0, -0.5)], Stroke::new(1.0, t.get("line")));
        let (alive, running) = {
            let st = self.app.st.lock();
            (st.listening_to_chat && !st.active_url.is_empty(), self.vm_running)
        };
        let qn = self.app.cmd_queue.qsize();
        let viewers = LIVE.lock().viewers.clone();
        let obs = self.obs_ok.load(Ordering::SeqCst);
        let inner = egui::Rect::from_min_max(full.min + egui::vec2(32.0, 14.0), full.max - egui::vec2(26.0, 12.0));
        // tallies, right-aligned on the crumb + title rows
        let tr = egui::Rect::from_min_max(egui::pos2(inner.left(), inner.top()), egui::pos2(inner.right(), inner.top() + 48.0));
        let mut tl = ui.new_child(egui::UiBuilder::new().max_rect(tr).layout(egui::Layout::right_to_left(egui::Align::Center)));
        tl.spacing_mut().item_spacing.x = 8.0;
        widgets::tally(&mut tl, &t, &format!("{viewers} viewers"), "neutral", false);
        widgets::tally(&mut tl, &t, &format!("Queue {qn}"), if qn > 25 { "warn" } else { "neutral" }, false);
        widgets::tally(&mut tl, &t, if obs { "OBS linked" } else { "OBS offline" }, if obs { "ok" } else { "off" }, true);
        widgets::tally(&mut tl, &t, if running { "VM running" } else { "VM stopped" }, if running { "ok" } else { "off" }, true);
        widgets::tally(&mut tl, &t, if alive { "ON AIR" } else { "OFF AIR" }, if alive { "onair" } else { "off" }, true);
        let tally_w = tl.min_rect().width();
        let mut l = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        l.spacing_mut().item_spacing.y = 2.0;
        let group = group_of(&self.page);
        l.label(RichText::new(group.to_uppercase()).font(fsemi(8.5)).color(t.get("accent_text")));
        l.allocate_ui(egui::vec2(inner.width() - tally_w - 14.0, 34.0), |ui| {
            ui.add(egui::Label::new(RichText::new(&self.page).font(fsemi(21.0)).color(t.get("hi"))).truncate());
        });
        l.add(egui::Label::new(RichText::new(page_blurb(&self.page)).font(fui(9.5)).color(t.get("muted"))).truncate());
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        let full = ui.max_rect();
        ui.painter().line_segment([full.left_top() + egui::vec2(0.0, 0.5), full.right_top() + egui::vec2(0.0, 0.5)], Stroke::new(1.0, t.get("line")));
        let be = self.app.st.lock().backend.clone();
        let up = (now_f() - *crate::state::SCRIPT_START).max(0.0) as i64;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.label(RichText::new(format!("{}  /  {}", if be == "vmware" { "VMware" } else { "VirtualBox" }, crate::vbox::vm_name())).font(fui(8.5)).color(t.get("muted")));
            ui.label(RichText::new("Ctrl K  palette     Ctrl Tab  next page     Ctrl L  console     Ctrl J  chat").font(fui(8.5)).color(t.get("faint")));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::btn(ui, &t, if self.chat_hidden { "Show chat" } else { "Hide chat" }, "link", "sm", None, None).clicked() {
                    self.toggle_chat();
                }
                ui.label(RichText::new(format!("Up {}h {:02}m", up / 3600, (up % 3600) / 60)).font(fui(8.5)).color(t.get("muted")));
            });
        });
    }

    fn toggle_chat(&mut self) {
        self.chat_hidden = !self.chat_hidden;
        self.app.cfg.write().set("ui_chat_hidden", serde_json::json!(self.chat_hidden));
        self.app.save_settings();
    }

    /// Go to a page and remember it as its group's last page (SidebarShell.select).
    pub fn goto(&mut self, page: &str) {
        self.page = page.to_string();
        self.last_in_group.insert(group_of(page).to_string(), page.to_string());
    }

    /// ChatPane: title + connection pill, message list or empty state, follow toggle + Clear.
    fn chat_pane(&mut self, ui: &mut egui::Ui) {
        let t = self.tok.clone();
        let full = ui.max_rect();
        ui.painter().line_segment([full.left_top() + egui::vec2(0.5, 0.0), full.left_bottom() + egui::vec2(0.5, 0.0)], Stroke::new(1.0, t.get("line")));
        let alive = {
            let st = self.app.st.lock();
            st.listening_to_chat && !st.active_url.is_empty()
        };
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            ui.label(RichText::new("Live chat").font(fsemi(14.0)).color(t.get("hi")));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(16.0);
                let txt = if alive { "connected" } else { "offline" };
                let g = ui.painter().layout_no_wrap(txt.into(), fsemi(8.5), Color32::WHITE);
                let (r, _) = ui.allocate_exact_size(egui::vec2(g.size().x + 32.0, 24.0), egui::Sense::hover());
                let p = ui.painter();
                let r = r.shrink(0.5);
                p.rect_filled(r, CornerRadius::same(12), if alive { t.get("ok_tint") } else { t.get("panel") });
                p.rect_stroke(r, CornerRadius::same(12), Stroke::new(1.0, if alive { t.get("ok_edge") } else { t.get("line") }), egui::StrokeKind::Inside);
                p.circle_filled(egui::pos2(r.left() + 13.0, r.center().y), 3.5, if alive { t.get("ok") } else { t.get("faint") });
                p.galley_with_override_text_color(egui::pos2(r.left() + 22.0, r.center().y - g.size().y / 2.0), g, if alive { t.get("ok_soft") } else { t.get("faint") });
            });
        });
        ui.horizontal(|ui| {
            ui.add_space(18.0);
            let n = self.chat_count;
            let sub = if n == 0 { "No messages yet".to_string() } else { format!("{n} message{} this session", if n != 1 { "s" } else { "" }) };
            ui.label(RichText::new(sub).font(fui(9.0)).color(t.get("faint")));
        });
        ui.add_space(10.0);
        let div = |ui: &mut egui::Ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().rect_filled(r, CornerRadius::ZERO, t.get("line"));
        };
        div(ui);
        // divider + spacing + 30 px toggle/button row + bottom padding
        let foot_h = 30.0 + 10.0 + 14.0 + 3.0 * ui.spacing().item_spacing.y + 2.0;
        let list_h = (ui.available_height() - foot_h).max(40.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), list_h), |ui| {
            if self.chat.is_empty() {
                ui.add_space((list_h / 2.0 - 70.0).max(0.0));
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.allocate_ui(egui::vec2(ui.available_width() - 24.0, 140.0), |ui| {
                        widgets::empty_state_icon(ui, &t, "chat", "Waiting for chat", "Viewer messages show up here as soon as the chat bot is connected.");
                    });
                });
                ui.allocate_space(egui::vec2(ui.available_width(), ui.available_height()));
                return;
            }
            egui::ScrollArea::vertical().id_salt("chatpane").stick_to_bottom(self.chat_follow).auto_shrink([false, false]).max_height(list_h).show(ui, |ui| {
                ui.add_space(8.0);
                for c in &self.chat {
                    chat_row(ui, &t, c);
                }
            });
        });
        div(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            widgets::toggle_f(ui, &t, &mut self.chat_follow, "Follow new messages", 9.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(14.0);
                if widgets::btn(ui, &t, "Clear", "neutral", "sm", Some("trash"), None).clicked() {
                    self.chat.clear();
                    self.chat_count = 0;
                }
            });
        });
    }

    /// Toasts: top-centre of the page area, coloured edge, kind title, life bar (ToastHost).
    fn toasts_layer(&mut self, ctx: &egui::Context, main: egui::Rect) {
        let now = now_f();
        let life = |k: &str| if k == "bad" || k == "err" { 8.0 } else { 4.5 };
        self.toasts.retain(|t| now - t.born < life(&t.kind));
        if self.toasts.is_empty() {
            return;
        }
        let t = self.tok.clone();
        egui::Area::new(egui::Id::new("toasts")).order(egui::Order::Foreground).fixed_pos(egui::pos2(main.center().x - 180.0, main.top() + 10.0)).show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            for to in &self.toasts {
                let (col, ttl) = match to.kind.as_str() {
                    "ok" => (t.get("ok"), "Done"),
                    "warn" => (t.get("warn"), "Warning"),
                    "err" | "bad" => (t.get("bad"), "Error"),
                    _ => (t.get("accent"), "Notice"),
                };
                let frac = (1.0 - (now - to.born) / life(&to.kind)).clamp(0.0, 1.0) as f32;
                let resp = egui::Frame::new()
                    .fill(t.get("raised"))
                    .stroke(Stroke::new(1.0, mixc(t.get("line"), col, 0.35)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin { left: 18, right: 14, top: 11, bottom: 12 })
                    .shadow(egui::epaint::Shadow { offset: [0, 6], blur: 28, spread: 0, color: Color32::from_black_alpha(110) })
                    .show(ui, |ui| {
                        ui.set_width(328.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(ttl).font(fsemi(8.5)).color(if t.dark { col } else { mixc(col, Color32::BLACK, 0.25) }));
                        ui.add(egui::Label::new(RichText::new(&to.text).font(fui(10.0)).color(t.get("hi"))).wrap());
                    });
                let r = resp.response.rect;
                let p = ui.painter();
                p.rect_filled(egui::Rect::from_min_size(r.min + egui::vec2(0.5, 6.0), egui::vec2(4.0, r.height() - 12.0)), CornerRadius::same(2), col);
                p.rect_filled(egui::Rect::from_min_size(egui::pos2(r.left() + 6.0, r.bottom() - 3.0), egui::vec2((r.width() - 12.0) * frac, 2.5)), CornerRadius::same(1), mixc(t.get("raised"), col, 0.8));
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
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
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::J)) {
            self.toggle_chat();
        }
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Tab)) {
            let all: Vec<&str> = NAV.iter().flat_map(|(_, it)| it.iter().copied()).collect();
            let back = ctx.input(|i| i.modifiers.shift);
            let i = all.iter().position(|p| *p == self.page).unwrap_or(0);
            let n = all.len();
            let next = all[if back { (i + n - 1) % n } else { (i + 1) % n }];
            self.goto(next);
        }
        let t = self.tok.clone();
        egui::Panel::bottom("status")
            .exact_size(30.0)
            .frame(egui::Frame::new().fill(t.get("rail")).inner_margin(Margin { left: 16, right: 12, top: 0, bottom: 0 }))
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("rail").exact_size(64.0).resizable(false).frame(egui::Frame::new().fill(t.get("rail"))).show(ui, |ui| self.rail(ui));
        egui::Panel::left("nav").exact_size(232.0).resizable(false).frame(egui::Frame::new().fill(t.get("side"))).show(ui, |ui| self.side_nav(ui));
        if !self.chat_hidden {
            egui::Panel::right("chat")
                .exact_size(330.0)
                .resizable(false)
                .frame(egui::Frame::new().fill(t.get("panel")))
                .show(ui, |ui| self.chat_pane(ui));
        }
        egui::Panel::top("header").exact_size(96.0).frame(egui::Frame::new().fill(t.get("bg"))).show(ui, |ui| self.header(ui));
        let main = egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.get("bg")).inner_margin(Margin { left: 24, right: 24, top: 20, bottom: 12 }))
            .show(ui, |ui| {
                let page = self.page.clone();
                pages::show(self, ui, &page);
            })
            .response
            .rect;
        self.toasts_layer(&ctx, main);
        self.palette_layer(&ctx);
        updates::dialogs(self, &ctx);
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
