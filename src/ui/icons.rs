//! Port of yt2vm.py draw_icon / _PAGE_ICONS / paint_logo: line icons drawn on a 20x20 grid
//! with the egui painter (no icon font, same shapes as the Qt app).

use eframe::egui;
use egui::{epaint::CubicBezierShape, epaint::QuadraticBezierShape, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke};
use std::f32::consts::PI;

/// _PAGE_ICONS: nav label -> icon name.
pub fn page_icon(label: &str) -> &'static str {
    match label {
        "Dashboard" => "dashboard",
        "VM Config" => "vmconfig",
        "Commands" => "commands",
        "AI" => "ai",
        "Settings" => "settings",
        "Updates" => "download",
        "Keys" => "keys",
        "Mouse" => "mouse",
        "Macros" => "macros",
        "Quick Type" => "quicktype",
        "Win Apps" => "winapps",
        "VMS" => "vms",
        "Snapshots" => "snapshots",
        "OS Voting" => "osvoting",
        "Real PC" => "realpc",
        "System" => "system",
        "OBS" => "obs",
        "Discord" => "bridge",
        "Overlays" => "overlays",
        "Media" => "media",
        "Music Queue" => "music",
        "Chat Tools" => "chattools",
        "Moderation" => "moderation",
        "Automation" => "automation",
        "Event Log" => "eventlog",
        "Replay" => "replay",
        "Backup" => "backup",
        "Appearance" => "appearance",
        "Extra Things" => "extra",
        "Help" => "help",
        "Diagnostics" => "diagnostics",
        _ => "sparkle",
    }
}

/// _NG_ICON: nav group -> rail icon.
pub fn group_icon(group: &str) -> &'static str {
    match group {
        "Main" => "main",
        "Control" => "control",
        "Machine" => "machine",
        "Stream" => "stream",
        _ => "tools",
    }
}

/// Icons the Python app passes to Button(..., icon=) for a given label.
pub fn button_icon(label: &str) -> Option<&'static str> {
    Some(match label {
        "Add to queue" | "Add" | "Add VM" => "plus",
        "Browse" | "Open folder" | "This is not my VM folder  -  browse manually..." => "folder",
        "Cancel OS vote" | "Disconnect" => "close",
        "Check now" | "Detect" | "Refresh VM list" | "Refresh" | "Reset cooldown" | "Switch to it" => "refresh",
        "Clear the block list" | "Clear" | "Delete selected" => "trash",
        "Connect chat" | "Inject" | "Run selected now" | "Start" => "play",
        "Connect" => "chip",
        "Enable Discord & YouTube crossplay" => "bridge",
        "Export logs and learnings" => "download",
        "Got it, close guide" | "Save ChangeVM list" | "Save OBS settings" | "Save VM configuration" | "Save VMware settings"
        | "Save all settings" | "Save command power" | "Save command" | "Save instructions" | "Save task" | "Save votable VMs"
        | "Unblock selected" => "check",
        "Launch relay" => "globe",
        "Learn from chat now" => "sparkle",
        "One step" | "Skip song" => "skip",
        "Run" | "Send" | "Send test file" => "send",
        "Save as this VM's profile" => "copy",
        "Save token" => "key",
        "Search" => "search",
        "Show the full prompt" => "eye",
        "Test (types 'hi')" => "text",
        _ => return None,
    })
}

/// A path built like a QPainterPath, flattened to points.
struct PathB {
    pts: Vec<Pos2>,
    closed: bool,
}

impl PathB {
    fn new(p: Pos2) -> Self {
        PathB { pts: vec![p], closed: false }
    }
    fn empty() -> Self {
        PathB { pts: vec![], closed: false }
    }
    fn line_to(&mut self, p: Pos2) {
        self.pts.push(p);
    }
    fn last(&self) -> Pos2 {
        *self.pts.last().unwrap_or(&Pos2::ZERO)
    }
    fn quad_to(&mut self, c: Pos2, e: Pos2) {
        let s = self.last();
        let q = QuadraticBezierShape::from_points_stroke([s, c, e], false, Color32::TRANSPARENT, Stroke::NONE);
        self.pts.extend(q.flatten(Some(0.15)).into_iter().skip(1));
    }
    fn cubic_to(&mut self, c1: Pos2, c2: Pos2, e: Pos2) {
        let s = self.last();
        let q = CubicBezierShape::from_points_stroke([s, c1, c2, e], false, Color32::TRANSPARENT, Stroke::NONE);
        self.pts.extend(q.flatten(Some(0.15)).into_iter().skip(1));
    }
    /// QPainterPath.arcTo(rect, start, sweep): Qt angles in degrees, counter-clockwise, y up.
    fn arc_to(&mut self, r: Rect, start: f32, sweep: f32) {
        let n = ((sweep.abs() / 6.0).ceil() as usize).max(4);
        for i in 0..=n {
            self.pts.push(ellipse_pt(r, start + sweep * i as f32 / n as f32));
        }
    }
    fn arc_move_to(&mut self, r: Rect, a: f32) {
        self.pts.clear();
        self.pts.push(ellipse_pt(r, a));
    }
    fn close(&mut self) {
        self.closed = true;
    }
}

fn ellipse_pt(r: Rect, deg: f32) -> Pos2 {
    let a = deg.to_radians();
    Pos2::new(r.center().x + r.width() / 2.0 * a.cos(), r.center().y - r.height() / 2.0 * a.sin())
}

struct Pen<'a> {
    p: &'a Painter,
    x0: f32,
    y0: f32,
    u: f32,
    col: Color32,
    w: f32,
}

impl Pen<'_> {
    fn pt(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.x0 + x * self.u, self.y0 + y * self.u)
    }
    fn stroke(&self) -> Stroke {
        Stroke::new(self.w, self.col)
    }
    /// Round caps / joins like the Qt pen: a dot under every vertex.
    fn caps(&self, pts: &[Pos2]) {
        for p in pts {
            self.p.circle_filled(*p, self.w / 2.0, self.col);
        }
    }
    fn line(&self, xy: &[f32]) {
        let pts: Vec<Pos2> = xy.chunks(2).map(|c| self.pt(c[0], c[1])).collect();
        self.caps(&pts);
        self.p.add(Shape::line(pts, self.stroke()));
    }
    fn dot(&self, x: f32, y: f32, r: f32) {
        self.p.circle_filled(self.pt(x, y), r * self.u, self.col);
    }
    fn rbox(&self, x1: f32, y1: f32, x2: f32, y2: f32, r: f32, fill: Option<Color32>) {
        let rect = Rect::from_two_pos(self.pt(x1, y1), self.pt(x2, y2));
        let cr = CornerRadius::same((r * self.u).round().clamp(0.0, 255.0) as u8);
        if let Some(f) = fill {
            self.p.rect_filled(rect, cr, f);
        }
        self.p.rect_stroke(rect, cr, self.stroke(), egui::StrokeKind::Middle);
    }
    fn bx(&self, x1: f32, y1: f32, x2: f32, y2: f32) {
        self.rbox(x1, y1, x2, y2, 1.8, None)
    }
    fn circle(&self, cx: f32, cy: f32, r: f32, fill: Option<Color32>) {
        if let Some(f) = fill {
            self.p.circle_filled(self.pt(cx, cy), r * self.u, f);
        }
        self.p.circle_stroke(self.pt(cx, cy), r * self.u, self.stroke());
    }
    fn rect(&self, x1: f32, y1: f32, x2: f32, y2: f32) -> Rect {
        Rect::from_two_pos(self.pt(x1, y1), self.pt(x2, y2))
    }
    /// QPainter.drawArc on the circle (cx, cy, r).
    fn arc(&self, cx: f32, cy: f32, r: f32, start: f32, span: f32) {
        let mut b = PathB::empty();
        b.arc_to(self.rect(cx - r, cy - r, cx + r, cy + r), start, span);
        self.draw(&b);
    }
    fn draw(&self, b: &PathB) {
        if b.pts.len() < 2 {
            return;
        }
        self.caps(&b.pts[..1]);
        self.caps(&b.pts[b.pts.len() - 1..]);
        if b.closed {
            self.p.add(Shape::closed_line(b.pts.clone(), self.stroke()));
        } else {
            self.p.add(Shape::line(b.pts.clone(), self.stroke()));
        }
    }
}

/// draw_icon(p, name, rect, col, w, bg)
pub fn draw(p: &Painter, name: &str, rect: Rect, col: Color32, w: f32, bg: Option<Color32>) {
    let s = rect.width().min(rect.height());
    let u = s / 20.0;
    let x0 = rect.min.x + (rect.width() - s) / 2.0;
    let y0 = rect.min.y + (rect.height() - s) / 2.0;
    let k = Pen { p, x0, y0, u, col, w };
    let pt = |x: f32, y: f32| k.pt(x, y);
    match name {
        "main" | "dashboard" => {
            k.bx(2.5, 2.5, 9.0, 9.0);
            k.bx(11.0, 2.5, 17.5, 9.0);
            k.bx(2.5, 11.0, 9.0, 17.5);
            k.bx(11.0, 11.0, 17.5, 17.5);
        }
        "control" | "keys" => {
            k.rbox(1.5, 4.5, 18.5, 15.5, 2.2, None);
            for x in [5.5, 8.5, 11.5, 14.5] {
                k.dot(x, 8.4, 0.95);
            }
            k.line(&[6.5, 12.0, 13.5, 12.0]);
        }
        "machine" => {
            k.bx(2.0, 3.0, 18.0, 13.5);
            k.line(&[10.0, 13.8, 10.0, 16.8]);
            k.line(&[6.5, 17.0, 13.5, 17.0]);
        }
        "stream" => {
            k.dot(10.0, 10.0, 1.9);
            for r in [4.6, 8.2] {
                k.arc(10.0, 10.0, r, -42.0, 84.0);
                k.arc(10.0, 10.0, r, 138.0, 84.0);
            }
        }
        "tools" => {
            for (y, kx) in [(5.0, 13.0), (10.0, 6.5), (15.0, 11.0)] {
                k.line(&[2.5, y, 17.5, y]);
                k.circle(kx, y, 2.2, Some(bg.unwrap_or(Color32::TRANSPARENT)));
            }
        }
        "sun" => {
            k.circle(10.0, 10.0, 3.6, None);
            for i in 0..8 {
                let a = i as f32 * PI / 4.0;
                k.line(&[10.0 + 5.6 * a.cos(), 10.0 + 5.6 * a.sin(), 10.0 + 7.8 * a.cos(), 10.0 + 7.8 * a.sin()]);
            }
        }
        "moon" => {
            // filled disc minus an offset disc (QPainterPath.subtracted)
            p.circle_filled(pt(10.0, 10.0), 7.0 * u, col);
            p.circle_filled(pt(13.5, 7.3), 6.5 * u, bg.unwrap_or(Color32::BLACK));
        }
        "guide" | "help" => {
            k.circle(10.0, 10.0, 8.0, None);
            k.line(&[7.4, 7.6, 8.2, 5.9, 10.0, 5.3, 11.9, 5.9, 12.6, 7.6, 11.6, 9.4, 10.0, 10.6, 10.0, 12.0]);
            k.dot(10.0, 14.6, 1.0);
        }
        "chat" | "chattools" => {
            k.rbox(2.0, 3.0, 18.0, 13.8, 2.4, None);
            k.line(&[6.0, 13.8, 4.8, 17.6, 10.0, 13.8]);
        }
        "note" | "music" => {
            k.line(&[8.0, 15.0, 8.0, 3.5, 16.0, 2.0, 16.0, 13.5]);
            k.line(&[8.0, 7.0, 16.0, 5.5]);
            p.add(Shape::ellipse_filled(pt(5.8, 15.0), egui::vec2(2.8 * u, 2.5 * u), col));
            p.add(Shape::ellipse_filled(pt(13.8, 13.5), egui::vec2(2.8 * u, 2.5 * u), col));
        }
        "bolt" | "macros" => k.line(&[11.5, 2.0, 5.5, 11.0, 10.0, 11.0, 8.5, 18.0, 14.5, 9.0, 10.0, 9.0, 11.5, 2.0]),
        "bridge" | "discord" => {
            k.rbox(2.0, 2.5, 18.0, 14.0, 3.0, None);
            k.line(&[6.2, 14.0, 5.0, 17.6, 9.8, 14.0]);
            k.line(&[5.4, 8.3, 9.0, 8.3]);
            k.line(&[7.2, 6.5, 7.2, 10.1]);
            k.dot(12.6, 7.2, 1.05);
            k.dot(14.6, 9.4, 1.05);
        }
        "terminal" | "commands" => {
            k.rbox(1.8, 3.0, 18.2, 17.0, 2.2, None);
            k.line(&[5.2, 7.5, 8.2, 10.0, 5.2, 12.5]);
            k.line(&[10.0, 13.0, 14.5, 13.0]);
        }
        "gear" | "settings" => {
            for i in 0..8 {
                let a = i as f32 * PI / 4.0;
                k.line(&[10.0 + 6.0 * a.cos(), 10.0 + 6.0 * a.sin(), 10.0 + 8.2 * a.cos(), 10.0 + 8.2 * a.sin()]);
            }
            k.circle(10.0, 10.0, 5.6, None);
            k.circle(10.0, 10.0, 2.2, None);
        }
        "vmconfig" => {
            k.bx(2.0, 3.0, 18.0, 13.5);
            k.line(&[10.0, 13.8, 10.0, 16.8]);
            k.line(&[6.5, 17.0, 13.5, 17.0]);
            k.circle(10.0, 8.2, 2.1, None);
        }
        "mouse" => {
            k.rbox(5.5, 2.0, 14.5, 18.0, 4.5, None);
            k.line(&[10.0, 2.4, 10.0, 7.6]);
            k.line(&[5.8, 7.8, 14.2, 7.8]);
        }
        "quicktype" | "text" => {
            k.line(&[3.0, 4.0, 13.0, 4.0]);
            k.line(&[8.0, 4.0, 8.0, 16.0]);
            k.line(&[13.5, 9.0, 17.0, 9.0]);
            k.line(&[15.25, 9.0, 15.25, 16.0]);
            k.line(&[13.5, 16.0, 17.0, 16.0]);
        }
        "winapps" | "apps" => {
            k.rbox(2.5, 2.5, 9.0, 9.0, 1.4, None);
            k.rbox(11.0, 2.5, 17.5, 9.0, 1.4, None);
            k.rbox(2.5, 11.0, 9.0, 17.5, 1.4, None);
            k.line(&[14.25, 11.5, 14.25, 17.0]);
            k.line(&[11.5, 14.25, 17.0, 14.25]);
        }
        "vms" | "server" => {
            k.rbox(2.5, 2.5, 17.5, 8.5, 1.6, None);
            k.rbox(2.5, 11.5, 17.5, 17.5, 1.6, None);
            k.dot(6.0, 5.5, 0.9);
            k.dot(6.0, 14.5, 0.9);
            k.line(&[10.0, 5.5, 14.5, 5.5]);
            k.line(&[10.0, 14.5, 14.5, 14.5]);
        }
        "snapshots" | "camera" => {
            k.rbox(1.8, 5.2, 18.2, 16.5, 2.2, None);
            k.line(&[6.5, 5.2, 7.8, 2.8, 12.2, 2.8, 13.5, 5.2]);
            k.circle(10.0, 10.8, 3.4, None);
        }
        "osvoting" | "vote" => {
            k.bx(2.5, 7.0, 17.5, 17.5);
            k.line(&[6.5, 7.0, 6.5, 2.5, 13.5, 2.5, 13.5, 7.0]);
            k.line(&[7.0, 12.0, 9.2, 14.2, 13.2, 10.0]);
        }
        "realpc" | "chip" => {
            k.rbox(4.5, 4.5, 15.5, 15.5, 1.6, None);
            k.rbox(7.6, 7.6, 12.4, 12.4, 0.8, None);
            for v in [7.5, 10.0, 12.5] {
                k.line(&[v, 1.8, v, 4.5]);
                k.line(&[v, 15.5, v, 18.2]);
                k.line(&[1.8, v, 4.5, v]);
                k.line(&[15.5, v, 18.2, v]);
            }
        }
        "system" | "pulse" => k.line(&[1.8, 10.5, 5.5, 10.5, 7.6, 4.5, 11.2, 16.0, 13.4, 8.4, 14.8, 10.5, 18.2, 10.5]),
        "obs" | "record" => {
            k.circle(10.0, 10.0, 8.0, None);
            p.circle_filled(pt(10.0, 10.0), 3.6 * u, col);
        }
        "overlays" | "layers" => {
            let mut b = PathB::new(pt(10.0, 2.5));
            b.line_to(pt(18.0, 6.8));
            b.line_to(pt(10.0, 11.1));
            b.line_to(pt(2.0, 6.8));
            b.close();
            k.draw(&b);
            k.line(&[2.0, 10.5, 10.0, 14.8, 18.0, 10.5]);
            k.line(&[2.0, 14.0, 10.0, 18.3, 18.0, 14.0]);
        }
        "media" | "play" => {
            let mut b = PathB::new(pt(6.0, 3.5));
            b.line_to(pt(16.0, 10.0));
            b.line_to(pt(6.0, 16.5));
            b.close();
            k.draw(&b);
        }
        "pause" => {
            k.line(&[7.0, 4.0, 7.0, 16.0]);
            k.line(&[13.0, 4.0, 13.0, 16.0]);
        }
        "skip" | "step" => {
            let mut b = PathB::new(pt(4.5, 4.0));
            b.line_to(pt(12.5, 10.0));
            b.line_to(pt(4.5, 16.0));
            b.close();
            k.draw(&b);
            k.line(&[15.5, 4.0, 15.5, 16.0]);
        }
        "moderation" | "shield" => {
            let mut b = PathB::new(pt(10.0, 1.8));
            b.line_to(pt(17.0, 4.6));
            b.line_to(pt(16.4, 10.4));
            b.quad_to(pt(15.0, 15.4), pt(10.0, 18.2));
            b.quad_to(pt(5.0, 15.4), pt(3.6, 10.4));
            b.line_to(pt(3.0, 4.6));
            b.close();
            k.draw(&b);
            k.line(&[7.0, 10.0, 9.2, 12.2, 13.2, 8.0]);
        }
        "docs" | "book" => {
            k.line(&[10.0, 4.5, 10.0, 17.0]);
            let mut b = PathB::new(pt(10.0, 4.5));
            b.quad_to(pt(6.0, 2.4), pt(2.0, 3.6));
            b.line_to(pt(2.0, 15.6));
            b.quad_to(pt(6.0, 14.6), pt(10.0, 17.0));
            b.quad_to(pt(14.0, 14.6), pt(18.0, 15.6));
            b.line_to(pt(18.0, 3.6));
            b.quad_to(pt(14.0, 2.4), pt(10.0, 4.5));
            k.draw(&b);
        }
        "automation" | "clock" => {
            k.circle(10.0, 10.0, 8.0, None);
            k.line(&[10.0, 5.5, 10.0, 10.0, 13.2, 12.0]);
        }
        "eventlog" | "list" => {
            for y in [5.0, 10.0, 15.0] {
                k.dot(4.0, y, 1.0);
                k.line(&[7.5, y, 17.0, y]);
            }
        }
        "replay" => {
            let r = k.rect(2.5, 2.5, 17.5, 17.5);
            let mut b = PathB::empty();
            b.arc_move_to(r, 140.0);
            b.arc_to(r, 140.0, -300.0);
            k.draw(&b);
            k.line(&[2.6, 3.8, 3.3, 7.6, 7.0, 6.6]);
            let mut t = PathB::new(pt(8.5, 7.0));
            t.line_to(pt(13.0, 10.0));
            t.line_to(pt(8.5, 13.0));
            t.close();
            k.draw(&t);
        }
        "backup" | "archive" => {
            k.rbox(2.0, 3.0, 18.0, 7.0, 1.2, None);
            k.rbox(3.5, 7.0, 16.5, 17.0, 1.4, None);
            k.line(&[8.0, 10.5, 12.0, 10.5]);
        }
        "appearance" | "palette" => {
            let mut b = PathB::new(pt(10.0, 2.2));
            b.cubic_to(pt(4.5, 2.2), pt(2.0, 6.2), pt(2.0, 10.2));
            b.cubic_to(pt(2.0, 14.8), pt(5.6, 17.8), pt(9.6, 17.8));
            b.cubic_to(pt(11.6, 17.8), pt(11.6, 15.4), pt(10.8, 14.4));
            b.cubic_to(pt(10.0, 13.2), pt(11.0, 11.6), pt(12.6, 11.6));
            b.line_to(pt(14.8, 11.6));
            b.cubic_to(pt(16.8, 11.6), pt(18.0, 10.2), pt(18.0, 8.4));
            b.cubic_to(pt(18.0, 4.8), pt(14.4, 2.2), pt(10.0, 2.2));
            k.draw(&b);
            k.dot(6.0, 9.0, 1.1);
            k.dot(8.6, 5.6, 1.1);
            k.dot(13.0, 5.8, 1.1);
        }
        "extra" | "copies" => {
            k.bx(6.0, 2.5, 17.5, 14.0);
            k.line(&[13.5, 17.5, 4.0, 17.5, 2.5, 16.0, 2.5, 6.5]);
        }
        "diagnostics" | "wrench" => {
            let mut b = PathB::new(pt(12.5, 2.5));
            b.cubic_to(pt(10.0, 2.5), pt(8.4, 4.8), pt(9.2, 7.4));
            b.line_to(pt(2.8, 13.8));
            b.cubic_to(pt(1.8, 14.8), pt(2.0, 16.6), pt(3.0, 17.2));
            b.cubic_to(pt(3.6, 18.0), pt(5.2, 18.2), pt(6.2, 17.2));
            b.line_to(pt(12.6, 10.8));
            b.cubic_to(pt(15.2, 11.6), pt(17.5, 10.0), pt(17.5, 7.5));
            b.line_to(pt(14.6, 8.6));
            b.line_to(pt(11.4, 5.4));
            b.line_to(pt(12.5, 2.5));
            k.draw(&b);
        }
        "plus" | "add" => {
            k.line(&[10.0, 4.0, 10.0, 16.0]);
            k.line(&[4.0, 10.0, 16.0, 10.0]);
        }
        "close" | "x" => {
            k.line(&[5.0, 5.0, 15.0, 15.0]);
            k.line(&[15.0, 5.0, 5.0, 15.0]);
        }
        "check" | "ok" => k.line(&[4.0, 10.5, 8.2, 14.5, 16.0, 5.8]),
        "refresh" | "reload" => {
            let r = k.rect(3.0, 3.0, 17.0, 17.0);
            let mut b = PathB::empty();
            b.arc_move_to(r, 30.0);
            b.arc_to(r, 30.0, 290.0);
            k.draw(&b);
            k.line(&[16.6, 2.8, 16.2, 7.0, 12.0, 6.6]);
        }
        "trash" | "delete" => {
            k.line(&[3.0, 5.0, 17.0, 5.0]);
            k.line(&[7.5, 5.0, 8.0, 2.8, 12.0, 2.8, 12.5, 5.0]);
            k.line(&[4.6, 5.0, 5.6, 17.2, 14.4, 17.2, 15.4, 5.0]);
        }
        "folder" => {
            let mut b = PathB::new(pt(2.0, 5.0));
            for (x, y) in [(2.0, 16.0), (18.0, 16.0), (18.0, 7.0), (9.5, 7.0), (8.0, 4.6), (3.0, 4.6)] {
                b.line_to(pt(x, y));
            }
            b.close();
            k.draw(&b);
        }
        "link" | "copy" => {
            k.rbox(6.5, 6.5, 17.5, 17.5, 2.0, None);
            k.line(&[13.5, 6.5, 13.5, 3.8, 12.0, 2.5, 4.0, 2.5, 2.5, 4.0, 2.5, 12.0, 4.0, 13.5, 6.5, 13.5]);
        }
        "power" => {
            let r = k.rect(3.0, 3.8, 17.0, 17.8);
            let mut b = PathB::empty();
            b.arc_move_to(r, 125.0);
            b.arc_to(r, 125.0, 290.0);
            k.draw(&b);
            k.line(&[10.0, 2.0, 10.0, 9.5]);
        }
        "revert" | "undo" => {
            k.line(&[3.0, 7.0, 6.5, 3.5]);
            k.line(&[3.0, 7.0, 6.5, 10.5]);
            let mut b = PathB::new(pt(3.0, 7.0));
            b.line_to(pt(12.0, 7.0));
            b.cubic_to(pt(15.5, 7.0), pt(17.5, 9.5), pt(17.5, 12.0));
            b.cubic_to(pt(17.5, 14.5), pt(15.5, 17.0), pt(12.0, 17.0));
            b.line_to(pt(7.0, 17.0));
            k.draw(&b);
        }
        "key" => {
            k.circle(6.0, 10.0, 3.6, None);
            k.line(&[9.6, 10.0, 18.0, 10.0, 18.0, 13.0]);
            k.line(&[15.0, 10.0, 15.0, 12.5]);
        }
        "cpu" => {
            k.rbox(4.5, 4.5, 15.5, 15.5, 1.6, None);
            for v in [7.5, 12.5] {
                k.line(&[v, 1.8, v, 4.5]);
                k.line(&[v, 15.5, v, 18.2]);
                k.line(&[1.8, v, 4.5, v]);
                k.line(&[15.5, v, 18.2, v]);
            }
        }
        "send" | "arrow" => {
            k.line(&[3.0, 10.0, 16.0, 10.0]);
            k.line(&[11.0, 5.0, 16.0, 10.0, 11.0, 15.0]);
        }
        "eye" => {
            let mut b = PathB::new(pt(1.8, 10.0));
            b.quad_to(pt(10.0, 1.6), pt(18.2, 10.0));
            b.quad_to(pt(10.0, 18.4), pt(1.8, 10.0));
            k.draw(&b);
            k.circle(10.0, 10.0, 2.8, None);
        }
        "sparkle" | "star" | "spark" => {
            let mut b = PathB::new(pt(10.0, 2.0));
            b.quad_to(pt(11.0, 9.0), pt(18.0, 10.0));
            b.quad_to(pt(11.0, 11.0), pt(10.0, 18.0));
            b.quad_to(pt(9.0, 11.0), pt(2.0, 10.0));
            b.quad_to(pt(9.0, 9.0), pt(10.0, 2.0));
            k.draw(&b);
        }
        "leaf" | "eco" => {
            let mut b = PathB::new(pt(4.0, 16.0));
            b.cubic_to(pt(3.0, 7.0), pt(9.0, 3.0), pt(17.0, 3.0));
            b.cubic_to(pt(17.0, 11.0), pt(13.0, 17.0), pt(4.0, 16.0));
            k.draw(&b);
            k.line(&[4.0, 16.0, 11.5, 8.5]);
        }
        "download" | "export" => {
            k.line(&[10.0, 2.5, 10.0, 12.5]);
            k.line(&[5.8, 8.5, 10.0, 12.7, 14.2, 8.5]);
            k.line(&[3.0, 13.5, 3.0, 17.0, 17.0, 17.0, 17.0, 13.5]);
        }
        "minimize" => {
            k.line(&[4.0, 14.0, 16.0, 14.0]);
            k.rbox(3.0, 3.0, 17.0, 17.0, 2.4, None);
        }
        "ai" | "robot" => {
            k.rbox(4.0, 6.0, 16.0, 16.5, 3.2, None);
            k.line(&[10.0, 6.0, 10.0, 3.2]);
            k.dot(10.0, 2.6, 1.3);
            k.dot(7.4, 10.6, 1.25);
            k.dot(12.6, 10.6, 1.25);
            k.line(&[7.6, 13.6, 12.4, 13.6]);
            k.line(&[4.0, 10.0, 2.0, 10.0, 2.0, 12.6]);
            k.line(&[16.0, 10.0, 18.0, 10.0, 18.0, 12.6]);
        }
        "search" | "find" => {
            k.circle(8.6, 8.6, 5.4, None);
            k.line(&[12.6, 12.6, 17.0, 17.0]);
        }
        "globe" | "web" => {
            k.circle(10.0, 10.0, 7.5, None);
            k.line(&[2.5, 10.0, 17.5, 10.0]);
            let mut b = PathB::new(pt(10.0, 2.5));
            b.cubic_to(pt(6.0, 6.0), pt(6.0, 14.0), pt(10.0, 17.5));
            b.cubic_to(pt(14.0, 14.0), pt(14.0, 6.0), pt(10.0, 2.5));
            k.draw(&b);
        }
        _ => k.circle(10.0, 10.0, 7.0, None),
    }
}

/// Allocate a square and draw an icon in it.
pub fn icon(ui: &mut egui::Ui, name: &str, size: f32, col: Color32) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    draw(ui.painter(), name, rect, col, (size / 11.0).max(1.4), None);
    r
}

/// paint_logo: amber chat bubble with a prompt chevron on a dark tile.
pub fn logo(p: &Painter, rect: Rect) {
    let s = rect.width() / 256.0;
    let o = rect.min;
    let pt = |x: f32, y: f32| Pos2::new(o.x + x * s, o.y + y * s);
    let small = rect.width() <= 24.0;
    // tile: vertical gradient #2A323D -> #0E1217 (two halves approximate it)
    let cr = CornerRadius::same((58.0 * s).round() as u8);
    p.rect_filled(rect, cr, Color32::from_rgb(0x1c, 0x22, 0x2a));
    let top = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.center().y));
    p.rect_filled(top, CornerRadius { nw: cr.nw, ne: cr.ne, sw: 0, se: 0 }, Color32::from_rgb(0x24, 0x2b, 0x35));
    p.circle_filled(pt(128.0, 96.0), 110.0 * s, Color32::from_rgba_unmultiplied(242, 165, 58, 18));
    if !small {
        p.rect_stroke(rect.shrink(1.5 * s), cr, Stroke::new((3.0 * s).max(1.0), Color32::from_rgba_unmultiplied(255, 255, 255, 22)), egui::StrokeKind::Inside);
    }
    let k = if rect.width() <= 32.0 { 1.16 } else { 1.0 };
    let pk = |x: f32, y: f32| {
        let c = pt(128.0, 124.0);
        let q = pt(x, y);
        Pos2::new(c.x + (q.x - c.x) * k, c.y + (q.y - c.y) * k)
    };
    let bub = Rect::from_two_pos(pk(46.0, 58.0), pk(210.0, 170.0));
    let bcr = CornerRadius::same((26.0 * s * k).round() as u8);
    p.rect_filled(bub, bcr, Color32::from_rgb(0xF6, 0xA5, 0x46));
    let upper = Rect::from_min_max(bub.min, Pos2::new(bub.max.x, bub.center().y));
    p.rect_filled(upper, CornerRadius { nw: bcr.nw, ne: bcr.ne, sw: 0, se: 0 }, Color32::from_rgb(0xFB, 0xB5, 0x58));
    p.add(Shape::convex_polygon(vec![pk(76.0, 160.0), pk(64.0, 206.0), pk(118.0, 162.0)], Color32::from_rgb(0xF0, 0x8E, 0x2C), Stroke::NONE));
    let ink = Color32::from_rgb(0x15, 0x1A, 0x20);
    let w = (if small { 19.0 } else { 16.0 }) * s * k;
    let st = Stroke::new(w, ink);
    for q in [pk(84.0, 90.0), pk(112.0, 114.0), pk(84.0, 138.0), pk(130.0, 138.0), pk(170.0, 138.0)] {
        p.circle_filled(q, w / 2.0, ink);
    }
    p.add(Shape::line(vec![pk(84.0, 90.0), pk(112.0, 114.0), pk(84.0, 138.0)], st));
    p.line_segment([pk(130.0, 138.0), pk(170.0, 138.0)], st);
}
