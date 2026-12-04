//! egui versions of the Qt widget classes (Card, Dot, Spark, OkBar, Segmented, TallyPill, Pill,
//! Button variants, Toggle, LineEdit, Divider, EmptyState, FormGrid ...).

use eframe::egui;
use super::theme::{fsemi, fui, Tokens};
use egui::Rect;
use egui::{Color32, CornerRadius, Margin, RichText, Sense, Stroke, Ui, Vec2};

/// Card: rounded panel with an optional title and subtitle (Qt Card: radius 14, pad 18,
/// display 12.5 title, muted 9 pt subtitle, faint top highlight on dark themes).
pub fn card<R>(ui: &mut Ui, t: &Tokens, title: Option<&str>, sub: Option<&str>, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_pad(ui, t, title, sub, 18, add)
}

pub fn card_pad<R>(ui: &mut Ui, t: &Tokens, title: Option<&str>, sub: Option<&str>, pad: i8, add: impl FnOnce(&mut Ui) -> R) -> R {
    let resp = egui::Frame::new()
        .fill(t.get("card"))
        .stroke(Stroke::new(1.0, t.get("line")))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin { left: pad, right: pad, top: if title.is_some() { pad - 2 } else { pad }, bottom: pad })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(tt) = title {
                ui.label(RichText::new(tt).font(fsemi(12.5)).color(t.get("hi")));
            }
            if let Some(s) = sub {
                ui.add(egui::Label::new(RichText::new(s).font(fui(9.0)).color(t.get("muted"))).wrap());
            }
            if title.is_some() || sub.is_some() {
                ui.add_space(8.0);
            }
            add(ui)
        });
    if t.dark {
        let r = resp.response.rect;
        ui.painter().line_segment(
            [egui::pos2(r.left() + 14.0, r.top() + 1.5), egui::pos2(r.right() - 14.0, r.top() + 1.5)],
            Stroke::new(1.0, Color32::from_white_alpha(9)),
        );
    }
    resp.inner
}

/// Page header (title + one-line description), like the Qt page intro.
pub fn page_title(ui: &mut Ui, t: &Tokens, title: &str, desc: &str) {
    ui.label(RichText::new(title).font(fsemi(16.0)).color(t.get("hi")));
    if !desc.is_empty() {
        ui.label(RichText::new(desc).font(fui(9.5)).color(t.get("muted")));
    }
    ui.add_space(8.0);
}

pub fn section(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text.to_uppercase()).font(fsemi(8.0)).color(t.get("faint")));
}

pub fn muted(ui: &mut Ui, t: &Tokens, text: &str) -> egui::Response {
    ui.label(RichText::new(text).color(t.get("muted")))
}

pub fn faint(ui: &mut Ui, t: &Tokens, text: &str) -> egui::Response {
    ui.label(RichText::new(text).font(fui(8.5)).color(t.get("faint")))
}

/// Status dot. With `pulse` it breathes (the Qt Dot pulse animation).
pub fn dot(ui: &mut Ui, color: Color32, size: f32, pulse: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size + 4.0), Sense::hover());
    let p = ui.painter();
    if pulse {
        let ph = (ui.input(|i| i.time) % 2.0 / 2.0) as f32;
        let r = size / 2.0 + 4.0 * ph;
        p.circle_filled(rect.center(), r, color.gamma_multiply(0.35 * (1.0 - ph)));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    }
    p.circle_filled(rect.center(), size / 2.0, color);
}

pub fn mixc(a: Color32, b: Color32, k: f32) -> Color32 {
    a.lerp_to_gamma(b, k.clamp(0.0, 1.0))
}

/// _btn_palette(variant): (bg, fg, border, hover, glow)
fn btn_palette(t: &Tokens, variant: &str) -> (Option<Color32>, Color32, Option<Color32>, Option<Color32>, Color32) {
    match variant {
        "primary" => (Some(t.get("accent")), t.get("on_accent"), Some(t.get("accent")), Some(t.get("accent_hover")), t.get("accent")),
        "ghost" => (None, t.get("text"), None, Some(mixc(t.get("bg"), t.get("hi"), 0.06)), t.get("accent")),
        "link" => (None, t.get("accent_text"), None, None, t.get("accent")),
        v => {
            let sem = match v {
                "go" => Some("ok"),
                "danger" => Some("bad"),
                "warn" => Some("warn"),
                "soft" => Some("accent"),
                "info" => Some("info"),
                "violet" => Some("violet"),
                _ => None,
            };
            match sem {
                Some(s) => {
                    let tint = t.get(&format!("{s}_tint"));
                    (Some(tint), t.get(&format!("{s}_soft")), Some(t.get(&format!("{s}_edge"))), Some(mixc(tint, t.get(s), 0.20)), t.get(s))
                }
                None => (Some(t.get("raised")), t.get("text"), Some(t.get("line")), Some(t.get("raised_hover")), t.get("accent")),
            }
        }
    }
}

/// Qt Button: painted pill with optional line icon. size: "sm" (30 px), "md" (36), "lg" (44).
/// `width` None sizes to the text. The icon defaults to the one the Qt app uses for the label.
pub fn btn(ui: &mut Ui, t: &Tokens, text: &str, variant: &str, size: &str, icon: Option<&str>, width: Option<f32>) -> egui::Response {
    let (h, padx, fpt) = match size {
        "sm" => (30.0, 11.0, 9.0),
        "lg" => (44.0, 20.0, 11.0),
        _ => (36.0, 15.0, 10.0),
    };
    let icon = icon.or_else(|| super::icons::button_icon(text));
    let font = fsemi(fpt);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE);
    let tw = galley.size().x;
    let isz = if icon.is_some() { (h * 0.42f32).round() } else { 0.0 };
    let gap = if icon.is_some() && !text.is_empty() { 8.0 } else { 0.0 };
    let natural = (tw + padx * 2.0 + isz + gap).max(h);
    let w = width.unwrap_or(natural);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let hov = ui.ctx().animate_bool_with_time(resp.id.with("hov"), resp.hovered(), 0.12);
    let press = if resp.is_pointer_button_down_on() { 1.0 } else { 0.0 };
    let r = rect.shrink(0.5 + 0.6 * press);
    let rad = CornerRadius::same((10.0f32).min(r.height() / 2.0 - 1.0) as u8);
    let (bg, fg, border, hover, glow) = btn_palette(t, variant);
    let en = ui.is_enabled();
    let p = ui.painter();
    match bg {
        Some(b) => {
            let fill = hover.map(|hc| mixc(b, hc, hov)).unwrap_or(b);
            p.rect_filled(r, rad, fill);
            if variant == "primary" {
                // top-lit gradient
                let top = Rect::from_min_max(r.min, egui::pos2(r.max.x, r.center().y));
                p.rect_filled(top, CornerRadius { nw: rad.nw, ne: rad.ne, sw: 0, se: 0 }, mixc(fill, Color32::WHITE, 0.07));
            }
        }
        None => {
            if let Some(hc) = hover {
                if hov > 0.01 {
                    p.rect_filled(r, rad, hc.gamma_multiply(hov));
                }
            }
        }
    }
    if let Some(b) = border {
        let edge = if variant == "primary" { b } else { mixc(b, glow, 0.45 * hov) };
        p.rect_stroke(r, rad, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    }
    let mut fgc = if variant == "link" { mixc(fg, t.get("hi"), 0.35 * hov) } else { fg };
    if !en {
        fgc = fgc.gamma_multiply(0.45);
    }
    let total = tw + isz + gap;
    let mut x = r.center().x - total / 2.0;
    if let Some(ic) = icon {
        let ir = Rect::from_min_size(egui::pos2(x, r.center().y - isz / 2.0), Vec2::splat(isz));
        super::icons::draw(p, ic, ir, fgc, (isz / 9.0).max(1.4), None);
        x += isz + gap;
    }
    p.galley_with_override_text_color(egui::pos2(x, r.center().y - galley.size().y / 2.0), galley, fgc);
    resp
}

/// Button variants: primary / go / danger / warn / neutral / ghost / link.
pub fn button(ui: &mut Ui, t: &Tokens, text: &str, variant: &str) -> egui::Response {
    btn(ui, t, text, variant, "md", None, None)
}

pub fn button_w(ui: &mut Ui, t: &Tokens, text: &str, variant: &str, width: f32) -> egui::Response {
    btn(ui, t, text, variant, "md", None, Some(width))
}

/// Segmented control (Qt Segmented: input track, raised chip under the pick). Returns true on change.
pub fn segmented(ui: &mut Ui, t: &Tokens, value: &mut String, opts: &[(&str, &str)]) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(t.get("input"))
        .stroke(Stroke::new(1.0, t.get("line")))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (k, label) in opts {
                    let on = value == k;
                    let g = ui.painter().layout_no_wrap(label.to_string(), fsemi(9.0), Color32::WHITE);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 22.0, 26.0), Sense::click());
                    let hov = resp.hovered();
                    let p = ui.painter();
                    if on {
                        p.rect_filled(rect, CornerRadius::same(7), t.get("raised"));
                        p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, t.get("line")), egui::StrokeKind::Inside);
                    }
                    let c = if on { t.get("hi") } else if hov { t.get("text") } else { t.get("muted") };
                    p.galley_with_override_text_color(rect.center() - g.size() / 2.0, g, c);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                        *value = k.to_string();
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Pill (QLabel pill): tint background, soft text, edge border, ui 8.5 semi.
/// kind: ok / bad / warn / info / violet / accent; "off" and "neutral" are muted chips.
pub fn pill(ui: &mut Ui, t: &Tokens, text: &str, kind: &str) {
    let role = match kind {
        "onair" => "bad",
        k @ ("ok" | "bad" | "warn" | "info" | "violet" | "accent") => k,
        _ => "",
    };
    let (bg, fg, edge) = if role.is_empty() {
        (t.get("raised"), if kind == "off" { t.get("faint") } else { t.get("text") }, t.get("line"))
    } else {
        (t.get(&format!("{role}_tint")), t.get(&format!("{role}_soft")), t.get(&format!("{role}_edge")))
    };
    egui::Frame::new().fill(bg).stroke(Stroke::new(1.0, edge)).corner_radius(CornerRadius::same(9)).inner_margin(Margin::symmetric(10, 2)).show(ui, |ui| {
        ui.label(RichText::new(text).font(fsemi(8.5)).color(fg));
    });
}

/// TallyPill (header): 30 px capsule, optional status dot, display 9.5.
/// state: onair / ok / warn / bad / neutral / off
pub fn tally(ui: &mut Ui, t: &Tokens, text: &str, state: &str, with_dot: bool) {
    let (bg, edge, dotc, fg) = match state {
        "onair" => {
            let ph = ((ui.input(|i| i.time) % 1.9) / 1.9) as f32;
            let s = 0.5 - 0.5 * (ph * std::f32::consts::TAU).cos();
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
            let bg = mixc(t.get("bad"), mixc(t.get("bad"), Color32::WHITE, 0.20), s);
            (bg, bg, mixc(Color32::WHITE, mixc(t.get("bad"), Color32::WHITE, 0.4), 1.0 - s), Color32::WHITE)
        }
        "ok" => (t.get("card"), t.get("line"), t.get("ok"), t.get("text")),
        "warn" => (t.get("warn_tint"), t.get("warn_edge"), t.get("warn"), t.get("hi")),
        "bad" => (t.get("bad_tint"), t.get("bad_edge"), t.get("bad"), t.get("hi")),
        "neutral" => (t.get("card"), t.get("line"), t.get("faint"), t.get("text")),
        _ => (t.get("bg"), t.get("line"), t.get("faint"), t.get("muted")),
    };
    let g = ui.painter().layout_no_wrap(text.to_string(), fsemi(9.5), Color32::WHITE);
    let w = g.size().x + if with_dot { 38.0 } else { 24.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
    let p = ui.painter();
    let r = rect.shrink(0.5);
    p.rect_filled(r, CornerRadius::same(15), bg);
    p.rect_stroke(r, CornerRadius::same(15), Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    let mut x = r.left() + 12.0;
    if with_dot {
        p.circle_filled(egui::pos2(x + 3.0, r.center().y), 3.6, dotc);
        x += 13.0;
    }
    p.galley_with_override_text_color(egui::pos2(x, r.center().y - g.size().y / 2.0), g, fg);
}

/// Sparkline (Spark): a filled line of recent values.
pub fn spark(ui: &mut Ui, data: &[f64], color: Color32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    if data.len() < 2 {
        return;
    }
    let max = data.iter().cloned().fold(1.0f64, f64::max);
    let n = data.len();
    let pts: Vec<egui::Pos2> = data
        .iter()
        .enumerate()
        .map(|(i, v)| egui::pos2(rect.left() + rect.width() * i as f32 / (n - 1) as f32, rect.bottom() - 2.0 - (rect.height() - 6.0) * (*v / max) as f32))
        .collect();
    let p = ui.painter_at(rect);
    let mut fill = pts.clone();
    fill.push(egui::pos2(rect.right(), rect.bottom()));
    fill.push(egui::pos2(rect.left(), rect.bottom()));
    for w in pts.windows(2) {
        p.add(egui::Shape::convex_polygon(
            vec![w[0], w[1], egui::pos2(w[1].x, rect.bottom()), egui::pos2(w[0].x, rect.bottom())],
            color.gamma_multiply(0.14),
            Stroke::NONE,
        ));
    }
    p.add(egui::Shape::line(pts, Stroke::new(2.0, color)));
}

/// OkBar: success-rate bar.
pub fn okbar(ui: &mut Ui, t: &Tokens, frac: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(4), t.get("bad_tint"));
    let mut r = rect;
    r.set_width(rect.width() * frac.clamp(0.0, 1.0));
    p.rect_filled(r, CornerRadius::same(4), t.get("ok"));
}

/// Labelled single-line box (LineEdit / _field).
pub fn field(ui: &mut Ui, t: &Tokens, label: &str, value: &mut String, hint: &str) -> egui::Response {
    ui.label(RichText::new(label).size(12.0).color(t.get("muted")));
    ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY))
}

pub fn password(ui: &mut Ui, t: &Tokens, label: &str, value: &mut String) -> egui::Response {
    ui.label(RichText::new(label).size(12.0).color(t.get("muted")));
    ui.add(egui::TextEdit::singleline(value).password(true).desired_width(f32::INFINITY))
}

/// ComboBox over strings. Returns true when the pick changed.
pub fn combo(ui: &mut Ui, id: &str, value: &mut String, opts: &[String], width: f32) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).selected_text(value.clone()).width(width).show_ui(ui, |ui| {
        for o in opts {
            if ui.selectable_label(value == o, o).clicked() && value != o {
                *value = o.clone();
                changed = true;
            }
        }
    });
    changed
}

/// Toggle switch with a label (Qt Toggle: 40x22 track, accent when on, white knob).
pub fn toggle(ui: &mut Ui, t: &Tokens, on: &mut bool, label: &str) -> bool {
    toggle_f(ui, t, on, label, 10.0)
}

pub fn toggle_f(ui: &mut Ui, t: &Tokens, on: &mut bool, label: &str, fpt: f32) -> bool {
    let g = if label.is_empty() { None } else { Some(ui.painter().layout_no_wrap(label.to_string(), fui(fpt), Color32::WHITE)) };
    let w = 40.0 + g.as_ref().map(|g| 12.0 + g.size().x).unwrap_or(0.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let mut flipped = false;
    if resp.clicked() {
        *on = !*on;
        flipped = true;
    }
    let k = ui.ctx().animate_bool_responsive(resp.id, *on);
    let hov = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
    let p = ui.painter();
    let track = Rect::from_min_size(egui::pos2(rect.left() + 0.5, rect.center().y - 11.0), Vec2::new(40.0, 22.0));
    let off = mixc(t.get("raised"), t.get("line"), 0.4 + 0.3 * hov);
    p.rect_filled(track, CornerRadius::same(11), mixc(off, t.get("accent"), k));
    let kr = 16.0;
    let kx = track.left() + 3.0 + (40.0 - kr - 6.0) * k;
    p.circle_filled(egui::pos2(kx + kr / 2.0, track.top() + 4.0 + kr / 2.0), kr / 2.0, Color32::from_black_alpha(46));
    p.circle_filled(egui::pos2(kx + kr / 2.0, track.top() + 3.0 + kr / 2.0), kr / 2.0 + 0.75 * hov, Color32::WHITE);
    if let Some(g) = g {
        let c = if *on { t.get("hi") } else { t.get("text") };
        p.galley_with_override_text_color(egui::pos2(track.right() + 12.0, rect.center().y - g.size().y / 2.0), g, c);
    }
    flipped
}

/// EmptyState: floating line icon, semi title, faint wrapped subtitle.
pub fn empty_state(ui: &mut Ui, t: &Tokens, title: &str, sub: &str) {
    empty_state_icon(ui, t, "chat", title, sub)
}

pub fn empty_state_icon(ui: &mut Ui, t: &Tokens, icon: &str, title: &str, sub: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(14.0);
        let ph = ((ui.input(|i| i.time) % 2.6) / 2.6) as f32;
        let dy = -4.0 * (std::f32::consts::TAU * ph).sin();
        let breath = 0.5 - 0.5 * (std::f32::consts::TAU * ph).cos();
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::hover());
        let col = mixc(t.get("faint"), t.get("accent_text"), 0.5 * breath);
        super::icons::draw(ui.painter(), icon, Rect::from_min_size(rect.min + Vec2::new(9.0, 7.0 + dy), Vec2::splat(36.0)), col, 1.8, None);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        ui.label(RichText::new(title).font(fsemi(10.5)).color(t.get("text")));
        ui.add(egui::Label::new(RichText::new(sub).font(fui(9.0)).color(t.get("faint"))).wrap());
        ui.add_space(14.0);
    });
}

/// Simple selectable list (ListBox). Returns the clicked index.
pub fn list_box(ui: &mut Ui, id: &str, items: &[String], selected: &mut Option<usize>, height: f32) -> Option<usize> {
    let mut clicked = None;
    egui::ScrollArea::vertical().id_salt(id).max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        for (i, it) in items.iter().enumerate() {
            if ui.selectable_label(*selected == Some(i), it).clicked() {
                *selected = Some(i);
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// Number box with clamping (_spin / NumberEdit). Returns true on change.
pub fn spin(ui: &mut Ui, value: &mut i64, lo: i64, hi: i64) -> bool {
    ui.add(egui::DragValue::new(value).range(lo..=hi)).changed()
}

pub fn spin_f(ui: &mut Ui, value: &mut f64, lo: f64, hi: f64, speed: f64) -> bool {
    ui.add(egui::DragValue::new(value).range(lo..=hi).speed(speed)).changed()
}

/// Grid of buttons (_grid_buttons). Returns the index clicked.
pub fn grid_buttons(ui: &mut Ui, t: &Tokens, id: &str, items: &[&str], cols: usize) -> Option<usize> {
    let mut hit = None;
    let w = ((ui.available_width() - 8.0 * (cols as f32 - 1.0)) / cols as f32).max(60.0);
    egui::Grid::new(id).spacing([8.0, 8.0]).show(ui, |ui| {
        for (i, label) in items.iter().enumerate() {
            if button_w(ui, t, label, "neutral", w).clicked() {
                hit = Some(i);
            }
            if (i + 1) % cols == 0 {
                ui.end_row();
            }
        }
    });
    hit
}
