//! egui versions of the Qt widget classes (Card, Dot, Spark, OkBar, Segmented, TallyPill, Pill,
//! Button variants, Toggle, LineEdit, Divider, EmptyState, FormGrid ...).

use eframe::egui;
use super::theme::Tokens;
use egui::{Color32, CornerRadius, Margin, RichText, Sense, Stroke, Ui, Vec2};

/// Card: rounded panel with an optional title and subtitle.
pub fn card<R>(ui: &mut Ui, t: &Tokens, title: Option<&str>, sub: Option<&str>, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(t.get("card"))
        .stroke(Stroke::new(1.0, t.get("line")))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(tt) = title {
                ui.label(RichText::new(tt).size(15.0).strong().color(t.get("hi")));
            }
            if let Some(s) = sub {
                ui.label(RichText::new(s).size(11.5).color(t.get("faint")));
            }
            if title.is_some() || sub.is_some() {
                ui.add_space(4.0);
            }
            add(ui)
        })
        .inner
}

/// Page header (title + one-line description), like the Qt page intro.
pub fn page_title(ui: &mut Ui, t: &Tokens, title: &str, desc: &str) {
    ui.label(RichText::new(title).size(22.0).strong().color(t.get("hi")));
    if !desc.is_empty() {
        ui.label(RichText::new(desc).color(t.get("muted")));
    }
    ui.add_space(8.0);
}

pub fn section(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text.to_uppercase()).size(11.0).strong().color(t.get("faint")));
}

pub fn muted(ui: &mut Ui, t: &Tokens, text: &str) -> egui::Response {
    ui.label(RichText::new(text).color(t.get("muted")))
}

pub fn faint(ui: &mut Ui, t: &Tokens, text: &str) -> egui::Response {
    ui.label(RichText::new(text).size(11.5).color(t.get("faint")))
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

/// Button variants: primary / go / danger / neutral / ghost.
pub fn button(ui: &mut Ui, t: &Tokens, text: &str, variant: &str) -> egui::Response {
    let (fill, fg) = match variant {
        "primary" => (t.get("accent"), t.get("on_accent")),
        "go" => (t.get("ok_tint"), t.get("ok_soft")),
        "danger" => (t.get("bad_tint"), t.get("bad_soft")),
        "ghost" => (Color32::TRANSPARENT, t.get("muted")),
        _ => (t.get("raised"), t.get("text")),
    };
    ui.add(egui::Button::new(RichText::new(text).color(fg)).fill(fill).min_size(Vec2::new(0.0, 30.0)))
}

pub fn button_w(ui: &mut Ui, t: &Tokens, text: &str, variant: &str, width: f32) -> egui::Response {
    let (fill, fg) = match variant {
        "primary" => (t.get("accent"), t.get("on_accent")),
        "go" => (t.get("ok_tint"), t.get("ok_soft")),
        "danger" => (t.get("bad_tint"), t.get("bad_soft")),
        "ghost" => (Color32::TRANSPARENT, t.get("muted")),
        _ => (t.get("raised"), t.get("text")),
    };
    ui.add_sized([width, 30.0], egui::Button::new(RichText::new(text).color(fg)).fill(fill))
}

/// Segmented control. Returns true when the value changed.
pub fn segmented(ui: &mut Ui, t: &Tokens, value: &mut String, opts: &[(&str, &str)]) -> bool {
    let mut changed = false;
    egui::Frame::new().fill(t.get("input")).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(3)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (k, label) in opts {
                let on = value == k;
                let b = egui::Button::new(RichText::new(*label).size(12.5).color(if on { t.get("hi") } else { t.get("muted") }))
                    .fill(if on { t.get("raised") } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE);
                if ui.add(b).clicked() && !on {
                    *value = k.to_string();
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Small rounded label (Pill / TallyPill). kind: ok / bad / warn / onair / off / neutral / info / violet.
pub fn pill(ui: &mut Ui, t: &Tokens, text: &str, kind: &str) {
    let (bg, fg) = match kind {
        "ok" => (t.get("ok_tint"), t.get("ok_soft")),
        "bad" | "onair" => (t.get("bad_tint"), t.get("bad_soft")),
        "warn" => (t.get("warn_tint"), t.get("warn_soft")),
        "info" => (t.get("info_tint"), t.get("info_soft")),
        "violet" => (t.get("violet_tint"), t.get("violet_soft")),
        "accent" => (t.get("accent_tint"), t.get("accent_soft")),
        "off" => (t.get("raised"), t.get("faint")),
        _ => (t.get("raised"), t.get("text")),
    };
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(9)).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(text).size(11.5).color(fg));
    });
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

/// Toggle switch with a label. Returns true when flipped.
pub fn toggle(ui: &mut Ui, t: &Tokens, on: &mut bool, label: &str) -> bool {
    let mut flipped = false;
    ui.horizontal(|ui| {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), Sense::click());
        if resp.clicked() {
            *on = !*on;
            flipped = true;
        }
        let k = ui.ctx().animate_bool_responsive(resp.id, *on);
        let p = ui.painter();
        let bg = if *on { t.get("accent") } else { t.get("raised") };
        p.rect_filled(rect, CornerRadius::same(10), bg);
        let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, k);
        p.circle_filled(egui::pos2(x, rect.center().y), 7.0, if *on { t.get("on_accent") } else { t.get("muted") });
        if ui.add(egui::Label::new(label).sense(Sense::click())).clicked() {
            *on = !*on;
            flipped = true;
        }
    });
    flipped
}

/// EmptyState: centred hint in an empty list.
pub fn empty_state(ui: &mut Ui, t: &Tokens, title: &str, sub: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(14.0);
        ui.label(RichText::new(title).color(t.get("muted")).strong());
        ui.label(RichText::new(sub).size(11.5).color(t.get("faint")));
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
