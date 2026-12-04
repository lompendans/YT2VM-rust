//! The Studio themes (yt2vm.py _STUDIO_BASE / _studio_resolve) and the color helpers
//! (_hx, _hex_to_rgb, _rgb_to_hex, mix, shade, _lum), applied to egui's Visuals.

use eframe::egui;
use egui::Color32;
use std::collections::HashMap;

pub struct Base {
    pub key: &'static str,
    pub name: &'static str,
    pub desc: &'static str,
    pub dark: bool,
    pub c: [(&'static str, &'static str); 16],
}

macro_rules! base {
    ($key:literal, $name:literal, $desc:literal, $dark:literal, $($k:ident = $v:literal),* $(,)?) => {
        Base { key: $key, name: $name, desc: $desc, dark: $dark, c: [$((stringify!($k), $v)),*] }
    };
}

pub const STUDIO_BASE: [Base; 8] = [
    base!("original", "Studio", "Graphite desk, amber tally accents. The default.", true,
        bg = "#111418", side = "#0D1014", panel = "#13171C", card = "#181D23", raised = "#222930", line = "#29313B", input = "#0C0F12",
        hi = "#F2F4F7", text = "#D3D8DF", muted = "#8C95A3", faint = "#5E6673", ok = "#3DBE7E", bad = "#E5484D", warn = "#E9A23B",
        violet = "#A08CF2", info = "#5AA9E6"),
    base!("light", "Studio light", "The same desk in daylight.", false,
        bg = "#F1F2F4", side = "#E7E9ED", panel = "#FAFAFB", card = "#FFFFFF", raised = "#E8EBEF", line = "#D4D9E0", input = "#FFFFFF",
        hi = "#0E1116", text = "#2B313B", muted = "#5E6673", faint = "#8D95A1", ok = "#1E9A62", bad = "#D3343A", warn = "#B5730A",
        violet = "#6A55D8", info = "#2F7FC1"),
    base!("zinc", "Zinc", "The previous neutral black look.", true,
        bg = "#09090B", side = "#0C0C11", panel = "#0F0F15", card = "#18181B", raised = "#27272A", line = "#27272A", input = "#09090B",
        hi = "#FAFAFA", text = "#D4D4D8", muted = "#A1A1AA", faint = "#71717A", ok = "#10B981", bad = "#EF4444", warn = "#F59E0B",
        violet = "#8B5CF6", info = "#3B82F6"),
    base!("better", "Midnight", "Deep navy, softer contrast.", true,
        bg = "#0B0D14", side = "#0D1018", panel = "#11141D", card = "#151823", raised = "#1F2433", line = "#232838", input = "#090B11",
        hi = "#F3F5FA", text = "#E0E4EE", muted = "#8D93A6", faint = "#5C6275", ok = "#34C38F", bad = "#F0606A", warn = "#F2B33D",
        violet = "#9B8CFF", info = "#5B9DFF"),
    base!("god", "Violet", "Dark plum with a violet accent.", true,
        bg = "#0C0914", side = "#0B0818", panel = "#120E20", card = "#171127", raised = "#231B38", line = "#2B2145", input = "#0A0712",
        hi = "#F6F2FF", text = "#E4DDF7", muted = "#9A8FB8", faint = "#655B82", ok = "#3CC98E", bad = "#F0607A", warn = "#F0B04A",
        violet = "#B79CFF", info = "#7FA8FF"),
    base!("glass", "Glass", "Cool blue steel.", true,
        bg = "#0A0E16", side = "#0A0F1A", panel = "#111827", card = "#141A28", raised = "#1E2638", line = "#2A3550", input = "#080C14",
        hi = "#F2F6FF", text = "#DCE4F5", muted = "#8FA0BF", faint = "#5A6884", ok = "#3CC79A", bad = "#F2646E", warn = "#F2B34A",
        violet = "#A38CFF", info = "#38BDF8"),
    base!("aurora", "Aurora", "Ink with a green signal accent.", true,
        bg = "#0A0D10", side = "#080B0E", panel = "#0F1418", card = "#131A1F", raised = "#1C252C", line = "#26323A", input = "#080B0D",
        hi = "#EEF6F3", text = "#D2E0DB", muted = "#86A098", faint = "#566962", ok = "#3DD68C", bad = "#F0646C", warn = "#E8B04A",
        violet = "#A08CF2", info = "#5AB8E6"),
    base!("daylight", "Daylight", "Bright paper with a blue accent.", false,
        bg = "#EDEFF5", side = "#F7F8FC", panel = "#FFFFFF", card = "#FBFCFE", raised = "#E6E9F0", line = "#D5DAE5", input = "#FFFFFF",
        hi = "#0A0D12", text = "#20252E", muted = "#565C6B", faint = "#8A91A0", ok = "#17935B", bad = "#CF3036", warn = "#A86A08",
        violet = "#6B54D6", info = "#1F6FC2"),
];

pub fn base_accent(key: &str) -> &'static str {
    match key {
        "light" => "#E59A2F",
        "zinc" => "#00E5FF",
        "better" => "#7AA2FF",
        "god" => "#B79CFF",
        "glass" => "#38BDF8",
        "aurora" => "#3DD6A4",
        "daylight" => "#2F7FD8",
        _ => "#F2A53A",
    }
}

pub fn hx(c: &str) -> String {
    let c = c.trim().to_lowercase();
    match c.as_str() {
        "white" => "#ffffff".into(),
        "black" => "#000000".into(),
        _ if c.len() == 4 && c.starts_with('#') => format!("#{}", c[1..].chars().flat_map(|ch| [ch, ch]).collect::<String>()),
        _ => c,
    }
}

pub fn hex_to_rgb(c: &str) -> (u8, u8, u8) {
    let c = hx(c);
    let h = c.trim_start_matches('#');
    if h.len() < 6 {
        return (0, 0, 0);
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    (p(0), p(2), p(4))
}

pub fn rgb_to_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Blend a toward b by t (0..1).
pub fn mix(a: &str, b: &str, t: f64) -> String {
    let (ar, ag, ab) = hex_to_rgb(a);
    let (br, bg, bb) = hex_to_rgb(b);
    let f = |x: u8, y: u8| ((x as f64) + ((y as f64) - (x as f64)) * t).round().clamp(0.0, 255.0) as u8;
    rgb_to_hex(f(ar, br), f(ag, bg), f(ab, bb))
}

/// Lighten (amount > 0) or darken (< 0).
pub fn shade(c: &str, amount: f64) -> String {
    if amount >= 0.0 { mix(c, "#ffffff", amount) } else { mix(c, "#000000", -amount) }
}

pub fn lum(c: &str) -> f64 {
    let (r, g, b) = hex_to_rgb(c);
    let ch = |v: u8| {
        let v = v as f64 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
}

pub fn col(c: &str) -> Color32 {
    let (r, g, b) = hex_to_rgb(c);
    Color32::from_rgb(r, g, b)
}

/// Resolved tokens for one theme (Python _studio_resolve).
#[derive(Clone, Debug)]
pub struct Tokens {
    pub key: String,
    pub dark: bool,
    pub m: HashMap<String, String>,
}

impl Tokens {
    pub fn get(&self, k: &str) -> Color32 {
        col(self.m.get(k).map(String::as_str).unwrap_or("#ff00ff"))
    }
    pub fn hex(&self, k: &str) -> String {
        self.m.get(k).cloned().unwrap_or_default()
    }
}

pub fn studio_resolve(name: &str, accent: Option<&str>) -> Tokens {
    let b = STUDIO_BASE.iter().find(|b| b.key == name).unwrap_or(&STUDIO_BASE[0]);
    let mut m: HashMap<String, String> = b.c.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let acc = accent.filter(|a| !a.is_empty()).map(String::from).unwrap_or_else(|| base_accent(b.key).to_string());
    m.insert("accent".into(), acc.clone());
    let dark = b.dark;
    m.insert("accent_hover".into(), if dark { mix(&acc, "#ffffff", 0.14) } else { mix(&acc, "#000000", 0.10) });
    m.insert("on_accent".into(), if lum(&acc) > 0.36 { "#16120B".into() } else { "#FFFFFF".into() });
    m.insert("accent_text".into(), if dark || lum(&acc) < 0.3 { acc.clone() } else { mix(&acc, "#000000", 0.32) });
    let card = m["card"].clone();
    let hi = m["hi"].clone();
    m.insert("sel".into(), mix(&card, &acc, if dark { 0.38 } else { 0.28 }));
    for role in ["ok", "bad", "warn", "violet", "info", "accent"] {
        let rc = m[role].clone();
        m.insert(format!("{role}_tint"), mix(&card, &rc, if dark { 0.18 } else { 0.12 }));
        m.insert(format!("{role}_edge"), mix(&card, &rc, if dark { 0.42 } else { 0.38 }));
        m.insert(format!("{role}_soft"), if dark { mix(&rc, &hi, 0.30) } else { mix(&rc, "#000000", 0.18) });
    }
    let raised = m["raised"].clone();
    m.insert("raised_hover".into(), mix(&raised, &hi, 0.07));
    let side = m["side"].clone();
    m.insert("rail".into(), if dark { mix(&side, "#000000", 0.30) } else { mix(&side, "#000000", 0.04) });
    let line = m["line"].clone();
    m.insert("border".into(), line);
    Tokens { key: b.key.into(), dark, m }
}

/// Push the tokens into egui (QSS in the Python app: build_qss).
pub fn apply(ctx: &egui::Context, t: &Tokens, text_delta: f32) {
    let mut v = if t.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = t.get("bg");
    v.window_fill = t.get("panel");
    v.extreme_bg_color = t.get("input");
    v.faint_bg_color = t.get("card");
    v.override_text_color = Some(t.get("text"));
    v.hyperlink_color = t.get("accent_text");
    v.selection.bg_fill = t.get("sel");
    v.selection.stroke.color = t.get("hi");
    v.window_stroke.color = t.get("line");
    v.widgets.noninteractive.bg_fill = t.get("card");
    v.widgets.noninteractive.bg_stroke.color = t.get("line");
    v.widgets.noninteractive.fg_stroke.color = t.get("text");
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = egui::CornerRadius::same(7);
    }
    v.widgets.inactive.bg_fill = t.get("raised");
    v.widgets.inactive.weak_bg_fill = t.get("raised");
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t.get("line"));
    v.widgets.inactive.fg_stroke.color = t.get("text");
    v.widgets.hovered.bg_fill = t.get("raised_hover");
    v.widgets.hovered.weak_bg_fill = t.get("raised_hover");
    v.widgets.hovered.bg_stroke.color = t.get("accent_edge");
    v.widgets.hovered.fg_stroke.color = t.get("hi");
    v.widgets.active.bg_fill = t.get("accent");
    v.widgets.active.weak_bg_fill = t.get("accent");
    v.widgets.active.fg_stroke.color = t.get("on_accent");
    ctx.set_theme(if t.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        // QF sizes: ui 10 pt body, semi-bold buttons, mono 9.5 pt
        for (ts, base, fam) in [
            (egui::TextStyle::Body, pt(10.0), egui::FontFamily::Proportional),
            (egui::TextStyle::Button, pt(9.5), egui::FontFamily::Name("semi".into())),
            (egui::TextStyle::Small, pt(8.5), egui::FontFamily::Proportional),
            (egui::TextStyle::Heading, pt(16.0), egui::FontFamily::Name("semi".into())),
            (egui::TextStyle::Monospace, pt(9.5), egui::FontFamily::Monospace),
        ] {
            s.text_styles.insert(ts, egui::FontId::new((base + text_delta).max(8.0), fam));
        }
        s.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(9);
        s.spacing.interact_size.y = 30.0;
    });
}

/// _sentence_case: "VM CONFIG" -> "VM config", keeping acronyms and brand names.
pub fn sentence_case(text: &str) -> String {
    const ACR: &[&str] = &["OBS", "VM", "VMS", "VNC", "IP", "URL", "PC", "UI", "COM", "API", "HID", "OS", "CPU", "YT", "ID", "LAN", "USB", "SDR", "HTML", "JSON",
        "CLI", "GPU", "RAM", "AI", "TOS", "FAQ", "DNS", "TCP", "HTTP", "IRL", "SSH", "QR", "RGB", "UK", "US", "DPI", "CSV", "PID", "MS", "XP", "UAC", "BIOS", "SMP"];
    const SPECIAL: &[(&str, &str)] = &[("VIRTUALBOX", "VirtualBox"), ("VMWARE", "VMware"), ("YOUTUBE", "YouTube"), ("VBOXMANAGE", "VBoxManage"),
        ("TIGHTVNC", "TightVNC"), ("PICO", "Pico"), ("WINDOWS", "Windows"), ("LINUX", "Linux"), ("TWITCH", "Twitch"), ("CUSTOMTKINTER", "CustomTkinter"),
        ("TTKBOOTSTRAP", "ttkbootstrap"), ("VMRUN", "vmrun"), ("WEBSOCKET", "WebSocket"), ("PYTCHAT", "pytchat"), ("IRONCONTROL", "IRONCONTROL"), ("YT2VM", "YT2VM")];
    let mut out = Vec::new();
    let mut first = true;
    for w in text.split(' ') {
        if w.is_empty() {
            out.push(String::new());
            continue;
        }
        let core: String = w.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
        if let Some((_, nice)) = SPECIAL.iter().find(|(k, _)| *k == core) {
            out.push(w.to_uppercase().replace(&core, nice));
        } else if ACR.contains(&core.as_str()) {
            out.push(w.to_uppercase());
        } else {
            let mut lw = w.to_lowercase();
            if first {
                if let Some((i, c)) = lw.char_indices().find(|(_, c)| c.is_alphabetic()) {
                    lw = format!("{}{}{}", &lw[..i], c.to_uppercase(), &lw[i + c.len_utf8()..]);
                }
            }
            out.push(lw);
        }
        if !core.is_empty() {
            first = false;
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(hx("#abc"), "#aabbcc");
        assert_eq!(mix("#000000", "#ffffff", 0.5), "#808080");
        let t = studio_resolve("original", None);
        assert_eq!(t.hex("on_accent"), "#16120B");
        assert_eq!(t.hex("accent"), "#F2A53A");
        assert_eq!(sentence_case("VM CONFIG"), "VM config");
        assert_eq!(sentence_case("open virtualbox now"), "Open VirtualBox now");
    }
}

// ------------------------------------------------------------------ fonts (_qt_pick_fonts / QF)

/// Load the Qt app's fonts from the system: Segoe UI (ui), Segoe UI Semibold (semi / display),
/// Cascadia Mono (mono). Missing files fall back to egui's bundled fonts.
pub fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts")).unwrap_or_default();
    let read = |names: &[&str]| names.iter().find_map(|n| std::fs::read(dir.join(n)).ok());
    let mut defs = egui::FontDefinitions::default();
    fn add(defs: &mut egui::FontDefinitions, key: &str, bytes: Option<Vec<u8>>, fam: egui::FontFamily) {
        if let Some(b) = bytes {
            defs.font_data.insert(key.into(), std::sync::Arc::new(egui::FontData::from_owned(b)));
            defs.families.entry(fam).or_default().insert(0, key.into());
        }
    }
    add(&mut defs, "ui", read(&["segoeui.ttf"]), egui::FontFamily::Proportional);
    add(&mut defs, "mono", read(&["CascadiaMono.ttf", "consola.ttf"]), egui::FontFamily::Monospace);
    let semi = read(&["seguisb.ttf", "segoeuib.ttf"]);
    let bold = read(&["segoeuib.ttf"]);
    // named families fall back to the proportional stack for missing glyphs
    let prop = defs.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    for (name, bytes) in [("semi", semi), ("bold", bold)] {
        let fam = egui::FontFamily::Name(name.into());
        defs.families.insert(fam.clone(), prop.clone());
        add(&mut defs, name, bytes, fam);
    }
    ctx.set_fonts(defs);
}

/// Qt point size -> egui points (96 dpi: 1 pt = 4/3 px).
pub fn pt(size: f32) -> f32 {
    size * 4.0 / 3.0
}

/// QF("ui", size)
pub fn fui(size: f32) -> egui::FontId {
    egui::FontId::new(pt(size), egui::FontFamily::Proportional)
}

/// QF("ui", size, "semi") and QF("display", size) (display defaults to semi-bold)
pub fn fsemi(size: f32) -> egui::FontId {
    egui::FontId::new(pt(size), egui::FontFamily::Name("semi".into()))
}

pub fn fbold(size: f32) -> egui::FontId {
    egui::FontId::new(pt(size), egui::FontFamily::Name("bold".into()))
}

/// QF("mono", size)
pub fn fmono(size: f32) -> egui::FontId {
    egui::FontId::new(pt(size), egui::FontFamily::Monospace)
}
