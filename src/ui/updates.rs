//! Updates page (build_updates_tab / _build_update_card) and the update dialogs
//! (_update_prompt, the "Updating To Version" screen, Restore previous version).

use super::theme::{fsemi, fui};
use super::widgets::*;
use super::Gui;
use crate::paths::VERSION;
use crate::updater::{self, EVERY, MODES, STATE};
use eframe::egui;
use egui::{RichText, Ui};

fn role(t: &super::theme::Tokens, r: &str) -> egui::Color32 {
    match r {
        "ok" | "bad" | "warn" | "info" | "faint" | "muted" => t.get(r),
        _ => t.get("muted"),
    }
}

pub fn page(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let (status, info, last, next, busy) = {
        let s = STATE.lock();
        (s.status.clone(), s.info.clone(), s.last_check, s.next_at, s.running)
    };
    let sub = format!("Running YT2VM {VERSION}. YT2VM follows the releases of github.com/{}.", updater::repo());
    card(ui, &t, Some("Updates"), Some(&sub), |ui| {
        ui.label(RichText::new(&status.0).font(fsemi(10.0)).color(role(&t, &status.1)));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if btn(ui, &t, "Check now", "primary", "sm", Some("refresh"), None).clicked() && !busy {
                updater::check_now(&app);
            }
            if let Some(i) = &info {
                if btn(ui, &t, &format!("Install {}", i.version), "go", "sm", Some("download"), None).clicked() {
                    updater::install_now(&app);
                }
            }
            let page = info.as_ref().map(|i| i.page.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| format!("https://github.com/{}/releases", updater::repo()));
            if btn(ui, &t, "What's new", "neutral", "sm", Some("book"), None).clicked() {
                let _ = open::that(&page);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn(ui, &t, "Restore previous version", "neutral", "sm", Some("undo"), None).clicked() {
                    g.upd_restore_ask = true;
                }
            });
        });
    });
    ui.add_space(10.0);
    card(ui, &t, Some("When to check"), Some("YT2VM always checks right after it starts. Pick how often it checks again while it's running."), |ui| {
        let mut v = updater::every(&app);
        if ui.horizontal(|ui| segmented(ui, &t, &mut v, EVERY)).inner {
            app.cfg.write().set("update_every", v.clone());
            app.save_settings();
            updater::reschedule(&app);
            let name = EVERY.iter().find(|(k, _)| *k == v).map(|(_, n)| n.to_lowercase()).unwrap_or_default();
            g.toast(&format!("Update checks: {name}"), "ok");
        }
        ui.add_space(4.0);
        let mut bits = Vec::new();
        if last > 0.0 {
            bits.push(format!("Last check {}", fmt_time(last)));
        }
        if updater::update_mode(&app) == "off" {
            bits.push("checks are off".into());
        } else if next > 0.0 {
            bits.push(format!("next check {}", fmt_time(next)));
        } else {
            bits.push("next check when YT2VM starts".into());
        }
        faint(ui, &t, &format!("{}.", bits.join(", ")));
    });
    ui.add_space(10.0);
    card(
        ui,
        &t,
        Some("When an update is found"),
        Some("Update automatically shows the 'Updating To Version' screen and restarts YT2VM by itself. If the VM is busy switching or reverting, it waits for that first."),
        |ui| {
            let mut m = updater::update_mode(&app);
            if ui.horizontal(|ui| segmented(ui, &t, &mut m, MODES)).inner {
                app.cfg.write().set("update_mode", m.clone());
                app.save_settings();
                updater::reschedule(&app);
                g.toast("Update setting saved", "ok");
            }
        },
    );
}

fn fmt_time(ts: f64) -> String {
    chrono::DateTime::from_timestamp(ts as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default()
}

fn dialog(ctx: &egui::Context, t: &super::theme::Tokens, id: &str, title: &str, sub: &str, add: impl FnOnce(&mut Ui)) {
    egui::Modal::new(egui::Id::new(id))
        .frame(egui::Frame::new().fill(t.get("panel")).stroke(egui::Stroke::new(1.0, t.get("line"))).corner_radius(14).inner_margin(22))
        .show(ctx, |ui| {
            ui.set_width(480.0);
            ui.label(RichText::new(title).font(fsemi(14.0)).color(t.get("hi")));
            ui.add_space(4.0);
            ui.label(RichText::new(sub).font(fui(9.5)).color(t.get("muted")));
            ui.add_space(14.0);
            add(ui);
        });
}

/// Ask-first prompt, the install progress screen and the restore confirmation.
pub fn dialogs(g: &mut Gui, ctx: &egui::Context) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let (prompt, prog) = {
        let s = STATE.lock();
        (s.prompt.clone(), s.progress.clone())
    };
    if let Some((ver, frac, text, fail)) = prog {
        dialog(ctx, &t, "upd-progress", &format!("Updating To Version {ver}"), &format!("YT2VM {VERSION} -> {ver}. It restarts by itself when it's done."), |ui| {
            okbar(ui, &t, frac);
            ui.add_space(8.0);
            ui.label(RichText::new(&text).font(fui(9.5)).color(if fail { t.get("bad") } else { t.get("muted") }));
            if fail {
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn(ui, &t, "Close", "neutral", "sm", Some(""), None).clicked() {
                        STATE.lock().progress = None;
                    }
                });
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return;
    }
    if let Some(info) = prompt {
        let kind = if info.prerelease { " (pre-release)" } else { "" };
        dialog(
            ctx,
            &t,
            "upd-prompt",
            "Update available",
            &format!("YT2VM {}{kind} is on GitHub (you have {VERSION}). Update now? YT2VM restarts by itself, and your current version is kept as a backup.", info.version),
            |ui| {
                ui.horizontal(|ui| {
                    if btn(ui, &t, "What's new", "ghost", "sm", Some("book"), None).clicked() {
                        let _ = open::that(&info.page);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if btn(ui, &t, "Update now", "primary", "sm", Some("download"), None).clicked() {
                            updater::install_now(&app);
                        }
                        if btn(ui, &t, "Not now", "neutral", "sm", Some(""), None).clicked() {
                            STATE.lock().prompt = None;
                        }
                    });
                });
            },
        );
        return;
    }
    if g.upd_restore_ask {
        let bak = updater::newest_backup();
        let sub = match &bak {
            Some(b) => format!(
                "Replace YT2VM with {} and restart? Turn updates to \"Don't check\" first if you don't want to be offered the newer version again.",
                b.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            ),
            None => "There's no backup from an earlier update.".into(),
        };
        dialog(ctx, &t, "upd-restore", "Restore previous version", &sub, |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if bak.is_some() {
                    if btn(ui, &t, "Restore and restart", "danger", "sm", Some("undo"), None).clicked() {
                        g.upd_restore_ask = false;
                        if let Err(e) = updater::restore_backup(&app) {
                            g.toast(&e, "err");
                        }
                    }
                    if btn(ui, &t, "Cancel", "neutral", "sm", Some(""), None).clicked() {
                        g.upd_restore_ask = false;
                    }
                } else if btn(ui, &t, "OK", "primary", "sm", Some(""), None).clicked() {
                    g.upd_restore_ask = false;
                }
            });
        });
    }
}
