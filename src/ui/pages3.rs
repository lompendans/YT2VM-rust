//! Pages, part 3: Keys, Mouse, Macros, Quick Type, Win Apps, Snapshots, Real PC, System, OBS,
//! Overlays, Media, Chat Tools, Moderation, Automation, Event Log, Replay, Backup, Appearance,
//! Extra Things, Help, Diagnostics; plus the theme / motion helpers.

use eframe::egui;
use super::pages::scroll;
use super::widgets::*;
use super::Gui;
use crate::app::App;
use crate::state::{now_f, LIVE};
use egui::{RichText, Ui};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;

const PULSE_ACCENTS: &[(&str, &str)] = &[("", "Teal"), ("9b7bff", "Violet"), ("ff5c7a", "Red"), ("ffc13b", "Gold"), ("4da3ff", "Blue"), ("6ee26a", "Green")];

fn pulse_defaults() -> serde_json::Map<String, Value> {
    json!({"theme": "glass", "side": "left", "commands": "show", "fade": "0", "max": 24, "accent": "",
           "avatars": true, "rail": true, "system": true, "hud": true, "stats": false, "time": false, "group": true})
    .as_object()
    .cloned()
    .unwrap_or_default()
}

const HELP_LINES: &[(&str, &str, &str)] = &[
    ("VIEWER", "!type <text>", "type text into the VM"),
    ("VIEWER", "!send <text>", "type text then press Enter"),
    ("VIEWER", "!key <key>", "press a single key (enter, esc, f5...)"),
    ("VIEWER", "!combo a+b", "key combo (win+r, ctrl+c...)"),
    ("VIEWER", "!click / !rclick / !mclick [n]", "mouse clicks"),
    ("VIEWER", "!move <dir> <amt>", "move cursor"),
    ("VIEWER", "!abs <x> <y>", "move cursor to coords"),
    ("VIEWER", "!scroll <amt>", "scroll wheel"),
    ("VIEWER", "!drag <dx> <dy>", "click-drag mouse"),
    ("VIEWER", "!cmd / !run <text>", "run in cmd / Win+R"),
    ("VIEWER", "!startvm", "boot the VM"),
    ("VIEWER", "!music <url> [true]", "queue a song"),
    ("VIEWER", "!roll / !coinflip", "random number / coin"),
    ("VIEWER", "!skipsong / !pausesong ...", "start a music vote"),
    ("VIEWER", "!revert / !restartvm", "start a vote (mods bypass)"),
    ("VIEWER", "!changevm <os>", "vote for the next OS (if enabled)"),
    ("MOD", "!ban / !unban <user>", "blacklist / un-blacklist"),
    ("MOD", "!timeout / !mute <user> <mins>", "timed ban"),
    ("MOD", "!warn <user> <msg>", "warn flash"),
    ("MOD", "!scene <name>", "switch OBS scene"),
    ("MOD", "!shout / !alert / !pin <msg>", "flash overlays"),
    ("MOD", "!announce / !nuke", "announce / clear chat"),
    ("MOD", "!flash <msg>", "flash overlays"),
    ("MOD", "!hydrate !clip !brb !back", "hype flashes"),
    ("MOD", "!applause !hype !f !8ball", "fun flashes"),
    ("MOD", "!countdown <n> / !disco", "countdown / party"),
    ("MOD", "!coin / !bigroll", "coin / big roll flash"),
    ("MOD", "!skip / !kill / !rebuild", "skip song / kill vbox / rebuild COM"),
    ("MOD", "!vmstatus / !stats", "status flashes"),
    ("MOD", "!lockdown / !unlock", "mods-only chat toggle"),
    ("MOD", "!snapshotnow / !revertnow / !restartnow", "instant VM actions"),
    ("MOD", "!clearvotes / !title <text>", "clear votes / set title"),
    ("OWNER", "!replay", "replay chat with original timing"),
    ("OWNER", "!pausechat / !enablechat", "freeze / open chat"),
    ("OWNER", "!tob64 / !eb64", "turn the encoding filter off / on"),
    ("MOD", "!unblock <user>", "clear a sender blocked by the encoding filter"),
];

/// Box contents for the pages in this file.
pub struct Forms3 {
    keys_text: String,
    abs_x: String,
    abs_y: String,
    qtype_text: String,
    snip_entry: String,
    snap_sel: String,
    snaps: Vec<String>,
    snap_new: String,
    pico_port: String,
    pico_target: String,
    pico_status: String,
    obs_host: String,
    obs_port: String,
    obs_pw: String,
    flash: String,
    media_url: String,
    announce: String,
    chat_flash: String,
    inject: String,
    mod_user: String,
    mod_status: String,
    mod_sel: Option<usize>,
    auto_int: String,
    auto_cmd: String,
    auto_sel: Option<usize>,
    ev_src: String,
    ev_filter: String,
    ev_auto: bool,
    ev_lines: Vec<(String, &'static str)>,
    ev_loaded: f64,
    replay_speed: String,
    replay_maxgap: String,
    replay_status: String,
    backup_status: String,
    help_filter: String,
    diag: Vec<(String, &'static str)>,
    console_shown: bool,
}

impl Forms3 {
    pub fn load(app: &Arc<App>) -> Forms3 {
        let o = crate::obs::OBS.read();
        let (port, target) = {
            let ports = crate::pico::list_serial_ports();
            (app.cfg.read().str("pico_port", ports.first().map(|s| s.as_str()).unwrap_or("")), app.st.lock().pico_target.clone())
        };
        let mut f = Forms3 {
            keys_text: String::new(),
            abs_x: String::new(),
            abs_y: String::new(),
            qtype_text: String::new(),
            snip_entry: String::new(),
            snap_sel: String::new(),
            snaps: vec![],
            snap_new: String::new(),
            pico_port: port,
            pico_target: if target.is_empty() { "vm".into() } else { target },
            pico_status: "status: not connected".into(),
            obs_host: o.host.clone(),
            obs_port: o.port.to_string(),
            obs_pw: o.password.clone(),
            flash: String::new(),
            media_url: String::new(),
            announce: String::new(),
            chat_flash: String::new(),
            inject: String::new(),
            mod_user: String::new(),
            mod_status: String::new(),
            mod_sel: None,
            auto_int: String::new(),
            auto_cmd: String::new(),
            auto_sel: None,
            ev_src: crate::paths::modlogs_file(),
            ev_filter: String::new(),
            ev_auto: false,
            ev_lines: vec![],
            ev_loaded: 0.0,
            replay_speed: "1".into(),
            replay_maxgap: "8".into(),
            replay_status: String::new(),
            backup_status: String::new(),
            help_filter: String::new(),
            diag: vec![],
            console_shown: false,
        };
        drop(o);
        f.replay_status = app.replay_status_text();
        f
    }

    pub fn on_call(&mut self, app: &Arc<App>, name: &str) {
        match name {
            "_apply_snaps_tab" => {
                let (snaps, pick) = app.apply_snaps_tab();
                self.snaps = snaps;
                self.snap_sel = pick;
            }
            "_show_diag" => self.diag = App::diag_lines(&app.diag_report.lock()).into_iter().collect(),
            "_replay_update" => self.replay_status = app.replay_status_text(),
            _ => {}
        }
    }
}

pub fn show(g: &mut Gui, ui: &mut Ui, page: &str) -> bool {
    match page {
        "Keys" => scroll(ui, |ui| keys(g, ui)),
        "Mouse" => scroll(ui, |ui| mouse(g, ui)),
        "Macros" => scroll(ui, |ui| macros(g, ui)),
        "Quick Type" => scroll(ui, |ui| quicktype(g, ui)),
        "Win Apps" => scroll(ui, |ui| winapps(g, ui)),
        "Snapshots" => scroll(ui, |ui| snapshots(g, ui)),
        "Real PC" => scroll(ui, |ui| realpc(g, ui)),
        "System" => scroll(ui, |ui| system(g, ui)),
        "OBS" => scroll(ui, |ui| obs(g, ui)),
        "Overlays" => scroll(ui, |ui| overlays(g, ui)),
        "Media" => scroll(ui, |ui| media(g, ui)),
        "Chat Tools" => scroll(ui, |ui| chattools(g, ui)),
        "Moderation" => scroll(ui, |ui| moderation(g, ui)),
        "Automation" => scroll(ui, |ui| automation(g, ui)),
        "Event Log" => eventlog(g, ui),
        "Replay" => scroll(ui, |ui| replay(g, ui)),
        "Backup" => scroll(ui, |ui| backup(g, ui)),
        "Appearance" => scroll(ui, |ui| appearance(g, ui)),
        "Extra Things" => scroll(ui, |ui| extra(g, ui)),
        "Help" => help(g, ui),
        "Diagnostics" => diagnostics(g, ui),
        _ => return false,
    }
    true
}

fn gap(ui: &mut Ui) {
    ui.add_space(12.0);
}

// ---------------------------------------------------------------------- Keys / Mouse / Macros
fn keys(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("Type text"), None, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut f.keys_text).font(egui::TextStyle::Monospace).hint_text("Text to type into the VM").desired_width(ui.available_width() - 230.0));
            if button(ui, &t, "Type", "primary").clicked() {
                app.send_cmd("!type", &f.keys_text);
            }
            if button(ui, &t, "Send (+Enter)", "go").clicked() {
                app.send_cmd("!send", &f.keys_text);
            }
        });
    });
    gap(ui);
    let common = ["enter", "esc", "tab", "space", "backspace", "delete", "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "insert", "capslock"];
    card(ui, &t, Some("Keys"), None, |ui| {
        if let Some(i) = grid_buttons(ui, &t, "keysgrid", &common, 8) {
            app.send_cmd("!key", common[i]);
        }
    });
    gap(ui);
    let nums = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
    card(ui, &t, Some("Numbers"), None, |ui| {
        if let Some(i) = grid_buttons(ui, &t, "numgrid", &nums, 10) {
            app.send_cmd("!key", nums[i]);
        }
    });
    gap(ui);
    let fk: Vec<String> = (1..=12).map(|i| format!("f{i}")).collect();
    let fkr: Vec<&str> = fk.iter().map(|s| s.as_str()).collect();
    card(ui, &t, Some("Function keys"), None, |ui| {
        if let Some(i) = grid_buttons(ui, &t, "fgrid", &fkr, 12) {
            app.send_cmd("!key", fkr[i]);
        }
    });
    gap(ui);
    let combos = [
        ("Win+R", "win+r"),
        ("Win+D", "win+d"),
        ("Win+E", "win+e"),
        ("Alt+Tab", "alt+tab"),
        ("Alt+F4", "alt+f4"),
        ("Ctrl+C", "ctrl+c"),
        ("Ctrl+V", "ctrl+v"),
        ("Ctrl+A", "ctrl+a"),
        ("Ctrl+Z", "ctrl+z"),
        ("Ctrl+Shift+Esc", "ctrl+shift+esc"),
        ("Ctrl+Alt+Del", "ctrl+alt+delete"),
        ("Win", "win"),
    ];
    let labels: Vec<&str> = combos.iter().map(|c| c.0).collect();
    card(ui, &t, Some("Combos"), None, |ui| {
        if let Some(i) = grid_buttons(ui, &t, "combogrid", &labels, 4) {
            app.send_cmd("!combo", combos[i].1);
        }
    });
}

fn mouse(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    card(ui, &t, Some("Move"), None, |ui| {
        let m = ["Move up", "Move down", "Move left", "Move right"];
        if let Some(i) = grid_buttons(ui, &t, "mv", &m, 4) {
            app.send_cmd("!move", ["up 60", "down 60", "left 60", "right 60"][i]);
        }
    });
    gap(ui);
    card(ui, &t, Some("Click and scroll"), None, |ui| {
        let m = ["Left click", "Right click", "Middle click", "Double click", "Scroll up", "Scroll down"];
        if let Some(i) = grid_buttons(ui, &t, "clk", &m, 3) {
            let (c, a) = [("!click", ""), ("!rclick", ""), ("!mclick", ""), ("!click", "2"), ("!scroll", "3"), ("!scroll", "-3")][i];
            app.send_cmd(c, a);
        }
    });
    gap(ui);
    let f = &mut g.f.p3;
    card(ui, &t, Some("Go to a position"), None, |ui| {
        ui.horizontal(|ui| {
            muted(ui, &t, "X");
            ui.add(egui::TextEdit::singleline(&mut f.abs_x).hint_text("x").desired_width(90.0));
            muted(ui, &t, "Y");
            ui.add(egui::TextEdit::singleline(&mut f.abs_y).hint_text("y").desired_width(90.0));
            if button(ui, &t, "Go", "primary").clicked() {
                app.send_cmd("!abs", &format!("{} {}", f.abs_x.trim(), f.abs_y.trim()));
            }
        });
    });
}

fn macros(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    card(ui, &t, Some("Quick macros"), Some("One-click command sequences. Build your own on the Commands page."), |ui| {
        let m = ["Open Run", "Open Notepad", "Open browser", "Minimize all", "Task Manager", "File Explorer", "Select all", "Screenshot"];
        match grid_buttons(ui, &t, "macros", &m, 4) {
            Some(0) => app.send_cmd("!combo", "win+r"),
            Some(1) => app.send_chain(&[("!combo", "win+r"), ("!wait", "0.6"), ("!send", "notepad")]),
            Some(2) => app.send_chain(&[("!combo", "win+r"), ("!wait", "0.6"), ("!send", "https://youtube.com")]),
            Some(3) => app.send_cmd("!combo", "win+d"),
            Some(4) => app.send_cmd("!combo", "ctrl+shift+esc"),
            Some(5) => app.send_cmd("!combo", "win+e"),
            Some(6) => app.send_cmd("!combo", "ctrl+a"),
            Some(7) => app.send_cmd("!key", "printscreen"),
            _ => {}
        }
    });
}

fn quicktype(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("Type a block"), Some("Every line is typed, with Enter between lines."), |ui| {
        ui.add(egui::TextEdit::multiline(&mut f.qtype_text).font(egui::TextStyle::Monospace).desired_rows(7).desired_width(f32::INFINITY));
        match grid_buttons(ui, &t, "qt", &["Type block", "Type block + Enter"], 2) {
            Some(0) => app.qtype_send(&f.qtype_text, false),
            Some(1) => app.qtype_send(&f.qtype_text, true),
            _ => {}
        }
    });
    gap(ui);
    card(ui, &t, Some("Snippets"), Some("Saved text you type often"), |ui| {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut f.snip_entry).font(egui::TextStyle::Monospace).hint_text("New snippet").desired_width(ui.available_width() - 80.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (button(ui, &t, "Save", "go").clicked() || enter) && app.snip_add(&f.snip_entry) {
                f.snip_entry.clear();
            }
        });
        // _refresh_snippets: one row per snippet with Type / Send / delete
        let snips = app.snippets();
        if snips.is_empty() {
            empty_state(ui, &t, "No snippets yet", "Save text you type often above");
        }
        for (i, s) in snips.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(s).monospace());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, &t, "Delete", "ghost").clicked() {
                        app.snip_del(i);
                    }
                    if button(ui, &t, "Send", "go").clicked() {
                        app.send_cmd("!send", s);
                    }
                    if button(ui, &t, "Type", "neutral").clicked() {
                        app.send_cmd("!type", s);
                    }
                });
            });
        }
    });
}

fn winapps(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let apps = [
        ("Notepad", "notepad"),
        ("Calculator", "calc"),
        ("Paint", "mspaint"),
        ("Explorer", "explorer"),
        ("Command Prompt", "cmd"),
        ("Task Manager", "taskmgr"),
        ("Control Panel", "control"),
        ("Registry", "regedit"),
        ("WordPad", "write"),
        ("Snipping Tool", "snippingtool"),
        ("Edge", "msedge"),
        ("Chrome", "chrome"),
        ("Settings", "ms-settings:"),
        ("Char Map", "charmap"),
        ("Services", "services.msc"),
        ("Device Mgr", "devmgmt.msc"),
    ];
    let labels: Vec<&str> = apps.iter().map(|a| a.0).collect();
    card(ui, &t, Some("Windows apps"), Some("Launches through Win+R inside the VM."), |ui| {
        if let Some(i) = grid_buttons(ui, &t, "apps", &labels, 4) {
            app.launch_app(apps[i].1);
        }
        ui.add_space(8.0);
        if button(ui, &t, "Open Run dialog", "neutral").clicked() {
            app.send_cmd("!combo", "win+r");
        }
    });
}

fn snapshots(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    if f.snaps.is_empty() && f.snap_sel.is_empty() {
        f.snap_sel = " ".into();
        app.refresh_snaps_tab();
    }
    card(ui, &t, Some("Snapshots of the active VM"), None, |ui| {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("snapcb").selected_text(f.snap_sel.trim().to_string()).width(320.0).show_ui(ui, |ui| {
                for s in f.snaps.clone() {
                    ui.selectable_value(&mut f.snap_sel, s.clone(), s);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut f.snap_sel).desired_width(180.0));
            if button(ui, &t, "Refresh", "neutral").clicked() {
                app.refresh_snaps_tab();
            }
        });
        ui.add_space(6.0);
        let s = f.snap_sel.trim().to_string();
        match grid_buttons(ui, &t, "snapb", &["Restore selected", "Set as target", "Delete selected"], 3) {
            Some(0) => app.snap_restore(&s),
            Some(1) => app.snap_set_target(&s),
            Some(2) => app.snap_delete(&s),
            _ => {}
        }
    });
    gap(ui);
    card(ui, &t, Some("New snapshot"), None, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut f.snap_new).font(egui::TextStyle::Monospace).hint_text("Snapshot name").desired_width(ui.available_width() - 150.0));
            if button(ui, &t, "Create snapshot", "go").clicked() {
                app.send_cmd("makesnapshot", &f.snap_new);
            }
        });
    });
}

// ---------------------------------------------------------------------- Real PC / System
fn realpc(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("Pico HID control"), Some("Route chat commands to a physical machine through your Pico 2 W over USB serial."), |ui| {
        egui::Grid::new("pico").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
            ui.label("Serial port");
            ui.horizontal(|ui| {
                let ports = crate::pico::list_serial_ports();
                combo(ui, "picoport", &mut f.pico_port, &ports, 200.0);
                ui.add(egui::TextEdit::singleline(&mut f.pico_port).desired_width(120.0));
            });
            ui.end_row();
            ui.label("Target");
            if segmented(ui, &t, &mut f.pico_target, &[("vm", "VM only"), ("pico", "Real PC only"), ("both", "Both")]) {
                app.apply_pico_target(&f.pico_target);
            }
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if button(ui, &t, "Connect", "go").clicked() {
                let (_, msg) = app.pico_connect(&f.pico_port, &f.pico_target);
                f.pico_status = msg;
            }
            if button(ui, &t, "Disconnect", "neutral").clicked() {
                app.pico_disconnect();
                f.pico_status = "status: not connected".into();
            }
            if button(ui, &t, "Test (types 'hi')", "neutral").clicked() {
                app.pico_test();
            }
        });
        ui.label(RichText::new(&f.pico_status).monospace().color(t.get("muted")));
    });
    gap(ui);
    card(ui, &t, Some("Firmware protocol"), Some("One command per line over serial"), |ui| {
        ui.label(RichText::new("TYPE <t>  |  SEND <t>  |  KEY <k>  |  COMBO a+b  |  CLICK  |  RCLICK  |  MOVE dx dy  |  SCROLL n").monospace().size(11.0).color(t.get("faint")));
    });
}

fn system(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    // _sys_diag_tick
    let up = (now_f() - *crate::state::SCRIPT_START).max(0.0) as i64;
    let threads = app.threads.handles.lock().len();
    let txt = format!(
        "uptime      {}h {}m {}s\nqueue size  {}\nthreads     {}\ncom locked  {}\nvm running  {}\nreplay msgs {}",
        up / 3600,
        (up % 3600) / 60,
        up % 60,
        app.cmd_queue.qsize(),
        threads,
        if crate::vbcom::has_keyboard() { "yes" } else { "no" },
        if g.vm_running { "yes" } else { "no" },
        app.st.lock().replay_buffer.len()
    );
    card(ui, &t, Some("Live internals"), None, |ui| {
        ui.label(RichText::new(txt).monospace().color(t.get("ok_soft")));
    });
    gap(ui);
    card(ui, &t, Some("Recovery"), None, |ui| {
        let b = ["Rebuild COM", "Kill VBox tasks", "Kill VBox global iface", "Close crash dialogs", "Force fix VM", "Clear command queue", "Garbage collect", "Restart app"];
        match grid_buttons(ui, &t, "recov", &b, 3) {
            Some(0) => app.st.lock().force_session_refresh = true,
            Some(1) => {
                let a = app.clone();
                std::thread::spawn(move || a.kill_vbox_tasks());
            }
            Some(2) => {
                let a = app.clone();
                std::thread::spawn(move || {
                    a.kill_vbox_global();
                });
            }
            Some(3) => {
                let a = app.clone();
                std::thread::spawn(move || {
                    a.dismiss_crash_dialogs();
                });
            }
            Some(4) => app.send_cmd("forcefixvm", ""),
            Some(5) => app.clear_commands(),
            Some(6) => {} // no garbage collector in Rust
            Some(7) => app.restart_app(),
            _ => {}
        }
    });
}

// ---------------------------------------------------------------------- OBS / Overlays / Media
fn obs(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("OBS connection"), Some("The obs-websocket server in OBS (Tools > WebSocket Server Settings)"), |ui| {
        egui::Grid::new("obsc").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("Host");
            ui.add(egui::TextEdit::singleline(&mut f.obs_host).font(egui::TextStyle::Monospace).desired_width(320.0));
            ui.end_row();
            ui.label("Port");
            ui.add(egui::TextEdit::singleline(&mut f.obs_port).font(egui::TextStyle::Monospace).desired_width(320.0));
            ui.end_row();
            ui.label("Password");
            ui.add(egui::TextEdit::singleline(&mut f.obs_pw).password(true).font(egui::TextStyle::Monospace).desired_width(320.0));
            ui.end_row();
        });
        if button(ui, &t, "Save OBS settings", "primary").clicked() {
            app.save_obs(&f.obs_host, &f.obs_port, &f.obs_pw);
        }
    });
    gap(ui);
    card(ui, &t, Some("Scenes and music"), None, |ui| {
        muted(ui, &t, "Switch scene");
        let scenes = [
            ("Main", crate::obs::scene_main()),
            ("Revert", crate::obs::scene_revert()),
            ("Starting", crate::obs::scene_starting()),
            ("Change", crate::obs::scene_changevm()),
            ("Error", crate::obs::scene_error()),
        ];
        let labels: Vec<&str> = scenes.iter().map(|s| s.0).collect();
        if let Some(i) = grid_buttons(ui, &t, "scenes", &labels, 5) {
            let s = scenes[i].1.clone();
            std::thread::spawn(move || crate::obs::set_obs_scene(&s));
        }
        ui.add_space(6.0);
        match grid_buttons(ui, &t, "obsmedia", &["Play", "Pause", "Stop", "Restart", "Skip song"], 5) {
            Some(4) => app.skip_song(),
            Some(i) => crate::obs::obs_media_action(["OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART"][i]),
            None => {}
        }
    });
    gap(ui);
    card(
        ui,
        &t,
        Some("Scene guard"),
        Some("After every scene switch YT2VM checks that OBS really moved to the new scene and switches again if it didn't. While the guard is on it keeps checking: if OBS ends up on one of the scenes above (for example stuck on Starting after the VM is up), it puts the right one back. Scenes you switch to yourself that aren't in the list above are left alone."),
        |ui| {
            let mut on = app.cfg.read().bool("obs_scene_guard", true);
            if toggle(ui, &t, &mut on, "Keep OBS on the right scene") {
                app.cfg.write().set("obs_scene_guard", json!(on));
                crate::obs::obs_scene_guard(Some(on));
                app.save_settings();
                g.toast(if on { "Scene guard on" } else { "Scene guard off" }, if on { "ok" } else { "info" });
            }
            // _obs_guard_refresh
            let st = crate::obs::obs_scene_guard(None);
            let txt = if st.want.is_empty() {
                "no scene switched yet".to_string()
            } else {
                let ok = st.seq == st.done_seq;
                let seen = if st.cur_t > 0.0 { format!("OBS shows '{}' ({}s ago)", st.cur, (now_f() - st.cur_t) as i64) } else { "OBS not checked yet".into() };
                let mut s = format!("should be '{}'  |  {seen}  |  {}", st.want, if ok { "confirmed".to_string() } else { format!("switching (try {})", st.tries) });
                if st.fixes > 0 {
                    s += &format!("  |  fixed {} wrong scene(s)", st.fixes);
                }
                if st.gave_up == format!("{}:{}", st.seq, st.want) {
                    s += "  |  gave up - check the scene name in OBS";
                }
                s
            };
            ui.label(RichText::new(txt).monospace().size(11.5).color(t.get("muted")));
        },
    );
    gap(ui);
    card(ui, &t, Some("IronControl relay"), Some("Remote control panel and LAN clients"), |ui| {
        ui.horizontal(|ui| {
            if button(ui, &t, "Launch relay", "primary").clicked() {
                app.launch_relay();
            }
            if button(ui, &t, "Control panel", "neutral").clicked() {
                app.open_relay("/control");
            }
            if button(ui, &t, "LAN clients", "neutral").clicked() {
                app.open_relay("/clients");
            }
        });
    });
    gap(ui);
    let f = &mut g.f.p3;
    card(ui, &t, Some("Flash a message"), Some("Shows on every overlay at once"), |ui| {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut f.flash).hint_text("Type a message for the overlays...").desired_width(ui.available_width() - 80.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (button(ui, &t, "Send", "primary").clicked() || enter) && app.send_flash_ui(&f.flash) {
                f.flash.clear();
            }
        });
    });
}

fn pulse_opts(app: &App) -> serde_json::Map<String, Value> {
    let mut o = pulse_defaults();
    if let Some(Value::Object(cur)) = app.cfg.read().get("pulse_opts") {
        for (k, v) in cur {
            if o.contains_key(k) {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    o
}

fn vstr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    }
}

/// _pulse_url
pub fn pulse_url(app: &App) -> String {
    let o = pulse_opts(app);
    let d = pulse_defaults();
    let mut q = vec![];
    if vstr(&o["theme"]) != vstr(&d["theme"]) {
        q.push(vstr(&o["theme"]));
    }
    if vstr(&o["side"]) == "right" {
        q.push("right".into());
    }
    for k in ["commands", "fade", "max", "accent"] {
        if vstr(&o[k]) != vstr(&d[k]) {
            q.push(format!("{k}={}", vstr(&o[k])));
        }
    }
    for k in ["avatars", "rail", "system", "hud", "stats", "time", "group"] {
        if truthy(&o[k]) != truthy(&d[k]) {
            q.push(format!("{k}={}", if truthy(&o[k]) { 1 } else { 0 }));
        }
    }
    let port = crate::web::FLASK_PORT.load(Ordering::Relaxed);
    format!("http://localhost:{port}/pulse{}", if q.is_empty() { String::new() } else { format!("?{}", q.join("&")) })
}

fn pulse_set(app: &App, key: &str, value: Value) {
    let mut o = pulse_opts(app);
    o.insert(key.into(), value);
    app.cfg.write().set("pulse_opts", Value::Object(o));
    app.save_settings();
}

fn overlays(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let port = crate::web::FLASK_PORT.load(Ordering::Relaxed);
    let list = [
        ("Pulse", "/pulse"),
        ("VM Status", "/vmstatus"),
        ("OG Classic", "/ogchat"),
        ("Liquid Glass", "/obsnew"),
        ("Classic Dark", "/oldobsnew"),
        ("Legacy", "/obs"),
        ("Big Stats", "/obs2"),
        ("Live Stats", "/stats"),
        ("Clock", "/clock"),
        ("Ultra Debug", "/ultradebug"),
        ("Debug Chat", "/debugchat"),
        ("Index", "/"),
    ];
    let labels: Vec<&str> = list.iter().map(|l| l.0).collect();
    card(ui, &t, Some("OBS overlays"), Some(&format!("Local server on port {port}. Add these as Browser Sources in OBS.")), |ui| {
        if let Some(i) = grid_buttons(ui, &t, "ovl", &labels, 4) {
            app.open_local(list[i].1);
        }
    });
    gap(ui);
    // _build_pulse_card
    let o = pulse_opts(&app);
    card(
        ui,
        &t,
        Some("Pulse chat"),
        Some("YT2VM's own chat overlay. Every viewer gets a colour and an avatar on a timeline rail, commands show up as chips, and a bar on top shows live votes and the command that is running right now. Pick the look here, then copy the link into an OBS Browser Source (a tall source like 460 x 900 works well). Short links work too: /pulse is Glass, /pulse?paper, /pulse?midnight, /pulse?solid, /pulse?mono, and add &right for avatars on the right."),
        |ui| {
            let url = pulse_url(&app);
            ui.horizontal(|ui| {
                if button(ui, &t, "Open", "neutral").clicked() {
                    let _ = crate::tools::open_path(&url);
                }
                if button(ui, &t, "Copy link", "primary").clicked() {
                    ui.ctx().copy_text(url.clone());
                    g.toast("Copied to clipboard", "ok");
                }
            });
            let segs: [(&str, &str, &[(&str, &str)]); 5] = [
                ("Look", "theme", &[("glass", "Glass"), ("midnight", "Midnight"), ("solid", "Solid"), ("paper", "Paper"), ("mono", "Mono")]),
                ("Accent", "accent", PULSE_ACCENTS),
                ("Side", "side", &[("left", "Avatars left"), ("right", "Avatars right")]),
                ("Commands", "commands", &[("show", "Show as chips"), ("hide", "Hide"), ("only", "Only commands")]),
                ("Fade out after", "fade", &[("0", "Never"), ("30", "30 s"), ("60", "1 min"), ("120", "2 min")]),
            ];
            egui::Grid::new("pulse").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (label, key, opts) in segs {
                    ui.label(label);
                    let mut cur = vstr(&o[key]);
                    if !opts.iter().any(|(v, _)| *v == cur) {
                        cur = opts[0].0.to_string();
                    }
                    if segmented(ui, &t, &mut cur, opts) {
                        pulse_set(&app, key, json!(cur));
                    }
                    ui.end_row();
                }
                ui.label("Max messages");
                let mut mx = vstr(&o["max"]).parse::<i64>().unwrap_or(24).clamp(3, 80);
                if spin(ui, &mut mx, 3, 80) {
                    pulse_set(&app, "max", json!(mx));
                }
                ui.end_row();
                ui.label("Show");
                ui.vertical(|ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (key, text) in [("avatars", "Avatars"), ("rail", "Timeline rail"), ("system", "System messages"), ("hud", "Vote + running bar"), ("stats", "Viewers and likes"), ("time", "Time"), ("group", "Group messages")] {
                            let mut on = truthy(&o[key]);
                            if toggle(ui, &t, &mut on, text) {
                                pulse_set(&app, key, json!(on));
                            }
                            ui.add_space(6.0);
                        }
                    });
                });
                ui.end_row();
            });
            ui.label(RichText::new(url).monospace().color(t.get("accent")));
        },
    );
    gap(ui);
    card(ui, &t, Some("Overlay controls"), None, |ui| {
        let b = ["Toggle chat visible", "Toggle split mode", "Copy Glass URL", "Copy Stats URL", "Copy OG Chat URL", "Copy Classic Dark URL"];
        match grid_buttons(ui, &t, "ovc", &b, 2) {
            Some(0) => app.toggle_overlay_chat(),
            Some(1) => app.toggle_split_overlay(),
            Some(i) => {
                let p = ["/obsnew", "/stats", "/ogchat", "/oldobsnew"][i - 2];
                ui.ctx().copy_text(format!("http://localhost:{port}{p}"));
                g.toast("Copied to clipboard", "ok");
            }
            None => {}
        }
        ui.add_space(8.0);
        let sizes = [(1.0, "Small"), (1.4, "Normal"), (1.8, "Big"), (2.3, "Huge")];
        let cur_scale = LIVE.lock().overlay_scale;
        let cur = sizes.iter().min_by(|a, b| (a.0 - cur_scale).abs().partial_cmp(&(b.0 - cur_scale).abs()).unwrap()).map(|s| s.0).unwrap_or(1.4);
        let opts: Vec<(String, &str)> = sizes.iter().map(|(v, l)| (format!("{v}"), *l)).collect();
        let optr: Vec<(&str, &str)> = opts.iter().map(|(v, l)| (v.as_str(), *l)).collect();
        let mut sel = format!("{cur}");
        ui.horizontal(|ui| {
            ui.label("Chat size");
            if segmented(ui, &t, &mut sel, &optr) {
                app.set_overlay_scale(&sel);
            }
        });
        faint(ui, &t, "Changes the text size on every chat overlay live, no OBS refresh needed. Add ?scale=1.6 to one overlay's URL to pin its size.");
    });
}

fn media(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("Add a song"), None, |ui| {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut f.media_url).font(egui::TextStyle::Monospace).hint_text("YouTube or SoundCloud URL").desired_width(ui.available_width() - 120.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (button(ui, &t, "Add to queue", "go").clicked() || enter) && app.media_add(&f.media_url) {
                f.media_url.clear();
            }
        });
    });
    gap(ui);
    card(ui, &t, Some("Playback"), None, |ui| {
        match grid_buttons(ui, &t, "pb", &["Play", "Pause", "Stop", "Restart", "Skip", "Clear queue"], 3) {
            Some(4) => app.skip_song(),
            Some(5) => {
                app.music.st.lock().queue.clear();
                app.log("[system]", "music queue cleared.", "sysmsg");
            }
            Some(i) => crate::obs::obs_media_action(["OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART"][i]),
            None => {}
        }
    });
    gap(ui);
    card(ui, &t, Some("VM volume"), None, |ui| match grid_buttons(ui, &t, "vol", &["Volume +", "Volume -", "Mute"], 3) {
        Some(0) => app.send_cmd("!volumeup", "2"),
        Some(1) => app.send_cmd("!volumedown", "2"),
        Some(2) => app.send_cmd("!key", "vol_mute"),
        _ => {}
    });
}

// ---------------------------------------------------------------------- Chat Tools / Moderation
fn chattools(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let mut export = false;
    {
        let f = &mut g.f.p3;
        card(ui, &t, Some("Send to chat and overlays"), None, |ui| {
            // measure before the grid: inside a grid cell available_width collapses
            let w = (ui.available_width() - 200.0).max(160.0);
            egui::Grid::new("ct").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                ui.label("Announce");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut f.announce).hint_text("Announcement text").desired_width(w));
                    if button(ui, &t, "Send", "primary").clicked() {
                        app.log("[announcement]", &f.announce, "sysmsg");
                    }
                });
                ui.end_row();
                ui.label("Flash");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut f.chat_flash).hint_text("Flash text").desired_width(w));
                    if button(ui, &t, "Flash", "primary").clicked() {
                        app.send_flash(&f.chat_flash, "info", 6);
                    }
                });
                ui.end_row();
                ui.label("Test message");
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(&mut f.inject).font(egui::TextStyle::Monospace).hint_text("!type hello   (runs as the console)").desired_width(w));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if button(ui, &t, "Inject", "go").clicked() || enter {
                        app.inject_test(&f.inject);
                    }
                });
                ui.end_row();
            });
        });
        gap(ui);
        card(ui, &t, Some("Chat history"), None, |ui| match grid_buttons(ui, &t, "ch", &["Clear chat history", "Export all messages", "Pause chat"], 3) {
            Some(0) => app.clear_chat_history(),
            Some(1) => export = true,
            Some(2) => app.toggle_pause_chat(),
            _ => {}
        });
    }
    if export {
        super::pages::export_messages(g);
    }
}

fn moderation(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("Moderate a viewer"), None, |ui| {
        field(ui, &t, "User", &mut f.mod_user, "@username");
        ui.add_space(6.0);
        match grid_buttons(ui, &t, "modb", &["Blacklist", "Un-blacklist", "Pause chat", "Clear votes"], 4) {
            Some(0) => {
                if let Some(s) = app.mod_blacklist(&f.mod_user, true) {
                    f.mod_status = s;
                }
            }
            Some(1) => {
                if let Some(s) = app.mod_blacklist(&f.mod_user, false) {
                    f.mod_status = s;
                }
            }
            Some(2) => app.toggle_pause_chat(),
            Some(3) => f.mod_status = app.mod_clear_votes(),
            _ => {}
        }
        ui.label(RichText::new(&f.mod_status).monospace().color(t.get("muted")));
    });
    gap(ui);
    card(ui, &t, Some("Blacklisted users"), None, |ui| {
        let mut users: Vec<String> = app.st.lock().blacklisted_users.iter().cloned().collect();
        users.sort();
        if users.is_empty() {
            empty_state(ui, &t, "Nobody is blacklisted", "Blacklist a viewer above or with !ban in chat");
        }
        if let Some(i) = list_box(ui, "modlist", &users, &mut f.mod_sel, 240.0) {
            f.mod_user = users[i].clone();
        }
    });
}

// ---------------------------------------------------------------------- Automation / Event Log / Replay / Backup
fn automation(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("Timed commands"), Some("Run a command automatically every N seconds: a periodic !say, a keep-alive key, a scheduled revert."), |ui| {
        ui.horizontal(|ui| {
            muted(ui, &t, "Every (s)");
            ui.add(egui::TextEdit::singleline(&mut f.auto_int).hint_text("60").desired_width(90.0));
            ui.add_space(6.0);
            muted(ui, &t, "Command");
            let r = ui.add(egui::TextEdit::singleline(&mut f.auto_cmd).font(egui::TextStyle::Monospace).hint_text("!key f15").desired_width(ui.available_width() - 70.0));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (button(ui, &t, "Add", "go").clicked() || enter) && app.add_automation(&f.auto_int, &f.auto_cmd) {
                f.auto_int.clear();
                f.auto_cmd.clear();
            }
        });
        // _refresh_auto_list
        let items: Vec<String> = app.automations().iter().map(|a| format!("every {}s   ->   {}", vstr(&a["interval"]), vstr(&a["cmd"]))).collect();
        if items.is_empty() {
            empty_state(ui, &t, "No timed commands", "Add one above or pick a preset");
        }
        list_box(ui, "autos", &items, &mut f.auto_sel, 240.0);
        ui.horizontal(|ui| {
            if button(ui, &t, "Delete selected", "danger").clicked() {
                if let Some(i) = f.auto_sel.take() {
                    app.del_automation(i);
                }
            }
            if button(ui, &t, "Run selected now", "go").clicked() {
                if let Some(i) = f.auto_sel {
                    app.run_automation_now(i);
                }
            }
            if button(ui, &t, "Clear all", "neutral").clicked() {
                app.clear_automations();
                f.auto_sel = None;
            }
        });
    });
    gap(ui);
    card(ui, &t, Some("Quick presets"), None, |ui| {
        let presets = [("Keep-alive key  /60s", 60.0, "!key f15"), ("Auto snapshot  /600s", 600.0, "makesnapshot auto"), ("Follow reminder  /300s", 300.0, "!say Type !help for commands"), ("Auto revert  /900s", 900.0, "revert")];
        let labels: Vec<&str> = presets.iter().map(|p| p.0).collect();
        if let Some(i) = grid_buttons(ui, &t, "presets", &labels, 4) {
            app.add_automation_preset(presets[i].1, presets[i].2);
        }
    });
}

/// _load_log
fn load_log(app: &App, path: &str, flt: &str) -> Vec<(String, &'static str)> {
    let flt = flt.trim().to_lowercase();
    let mut out = vec![];
    let mut emit = |line: String, tag: &'static str| {
        if flt.is_empty() || line.to_lowercase().contains(&flt) {
            out.push((line, tag));
        }
    };
    if path == "__console__" {
        let msgs: Vec<String> = app.st.lock().recent_bot_messages.iter().cloned().collect();
        for m in msgs.iter().skip(msgs.len().saturating_sub(400)) {
            let l = m.to_lowercase();
            let tag = if l.contains("[err") || l.contains("[error") { "err" } else if l.contains("running") { "cmd" } else { "dim" };
            emit(m.clone(), tag);
        }
    } else if !std::path::Path::new(path).exists() {
        emit("(no entries yet)".into(), "dim");
    } else if path == crate::paths::allmsglogs_file() {
        match std::fs::read_to_string(path) {
            Ok(s) => {
                let lines: Vec<&str> = s.lines().collect();
                for line in lines.iter().skip(lines.len().saturating_sub(500)) {
                    if let Ok(e) = serde_json::from_str::<Value>(line.trim().trim_end_matches(',')) {
                        let msg = vstr(e.get("message").unwrap_or(&json!("")));
                        let tag = if msg.starts_with('!') { "cmd" } else { "" };
                        emit(format!("[{}] {}: {msg}", vstr(e.get("time").unwrap_or(&json!(""))), vstr(e.get("username").unwrap_or(&json!("")))), tag);
                    }
                }
            }
            Err(e) => emit(format!("(error reading log: {e})"), "err"),
        }
    } else {
        match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|s| serde_json::from_str::<Value>(&s).map_err(|e| e.to_string())) {
            Ok(Value::Array(data)) => {
                for e in data.iter().skip(data.len().saturating_sub(500)) {
                    let g = |k: &str| e.get(k).map(vstr).unwrap_or_default();
                    let t = g("time");
                    if e.get("command").is_some() {
                        emit(format!("[{t}] {}  ->  {}", g("username"), g("command")), "cmd");
                    } else if e.get("vote").is_some() {
                        emit(format!("[{t}] {}  {}  {}  {}", g("action"), g("user"), g("vote"), g("progress")), "mod");
                    } else if e.get("title").is_some() {
                        emit(format!("[{t}] {}  {}  {}", g("action"), g("user"), g("title")), "");
                    } else {
                        let mut m = e.as_object().cloned().unwrap_or_default();
                        m.remove("time");
                        emit(format!("[{t}] {}", Value::Object(m)), "dim");
                    }
                }
            }
            Ok(_) => {}
            Err(e) => emit(format!("(error reading log: {e})"), "err"),
        }
    }
    out
}

fn eventlog(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    let srcs = [
        ("__console__".to_string(), "Live console"),
        (crate::paths::modlogs_file(), "Mod / owner"),
        (crate::paths::voteslogs_file(), "Votes"),
        ("musiclog.json".to_string(), "Music"),
        (crate::paths::allmsglogs_file(), "All messages"),
    ];
    let optr: Vec<(&str, &str)> = srcs.iter().map(|(k, l)| (k.as_str(), *l)).collect();
    let mut reload = f.ev_loaded == 0.0;
    ui.horizontal(|ui| {
        if segmented(ui, &t, &mut f.ev_src, &optr) {
            reload = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            toggle(ui, &t, &mut f.ev_auto, "Auto-refresh");
        });
    });
    ui.horizontal(|ui| {
        if ui.add(egui::TextEdit::singleline(&mut f.ev_filter).font(egui::TextStyle::Monospace).hint_text("Filter...").desired_width(ui.available_width() - 100.0)).changed() {
            reload = true;
        }
        if button(ui, &t, "Refresh", "neutral").clicked() {
            reload = true;
        }
    });
    // _eventlog_tick
    let lp = app.cfg.read().bool("low_power", false);
    if f.ev_auto && now_f() - f.ev_loaded > if lp { 5.0 } else { 2.5 } {
        reload = true;
    }
    if reload {
        f.ev_lines = load_log(&app, &f.ev_src, &f.ev_filter);
        f.ev_loaded = now_f();
    }
    ui.add_space(8.0);
    log_view(ui, &t, "evlog", &f.ev_lines);
}

fn log_view(ui: &mut Ui, t: &super::theme::Tokens, id: &str, lines: &[(String, &str)]) {
    egui::Frame::new().fill(t.get("card")).stroke(egui::Stroke::new(1.0, t.get("line"))).corner_radius(egui::CornerRadius::same(10)).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
        egui::ScrollArea::both().id_salt(id).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
            for (l, tag) in lines {
                let (c, strong) = match *tag {
                    "cmd" => (t.get("info"), false),
                    "err" | "fail" => (t.get("bad"), false),
                    "mod" | "ok" => (t.get("ok"), false),
                    "warn" => (t.get("warn"), false),
                    "dim" => (t.get("faint"), false),
                    "hdr" | "role" => (t.get("accent"), true),
                    "desc" => (t.get("muted"), false),
                    _ => (t.get("text"), false),
                };
                let mut rt = RichText::new(l).monospace().color(c);
                if strong {
                    rt = rt.strong();
                }
                ui.label(rt);
            }
        });
    });
}

fn replay(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    card(ui, &t, Some("Replay chat"), Some("Re-plays recorded chat to the overlays with the original timing between messages. Commands are shown, never re-executed."), |ui| {
        ui.horizontal(|ui| {
            muted(ui, &t, "Speed x");
            ui.add(egui::TextEdit::singleline(&mut f.replay_speed).desired_width(80.0));
            ui.add_space(10.0);
            muted(ui, &t, "Max gap (s)");
            ui.add(egui::TextEdit::singleline(&mut f.replay_maxgap).desired_width(80.0));
        });
        ui.label(RichText::new(app.replay_status_text()).monospace().color(t.get("muted")));
        match grid_buttons(ui, &t, "rp", &["Start replay", "Stop replay", "Clear buffer"], 3) {
            Some(0) => {
                *app.threads.replay_opts.lock() = Some((f.replay_speed.clone(), f.replay_maxgap.clone()));
                app.start_replay();
            }
            Some(1) => app.stop_replay(),
            Some(2) => {
                app.st.lock().replay_buffer.clear();
                app.replay_update();
            }
            _ => {}
        }
    });
}

fn backup(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let mut export = false;
    {
        let f = &mut g.f.p3;
        card(ui, &t, Some("Backup and export"), None, |ui| {
            match grid_buttons(ui, &t, "bk", &["Export all messages", "Backup config", "Save snapshot list", "Open script folder", "Clear server log", "Reload settings"], 3) {
                Some(0) => export = true,
                Some(1) => f.backup_status = app.backup_config(),
                Some(2) => app.save_snaplist(),
                Some(3) => {
                    if let Some(s) = app.open_folder() {
                        f.backup_status = s;
                    }
                }
                Some(4) => f.backup_status = app.clear_server_log(),
                Some(5) => f.backup_status = app.reload_settings(),
                _ => {}
            }
            ui.label(RichText::new(&f.backup_status).monospace().color(t.get("muted")));
        });
    }
    if export {
        super::pages::export_messages(g);
    }
}

// ---------------------------------------------------------------------- Appearance + theme helpers
pub fn apply_theme(app: &App, key: &str) {
    app.cfg.write().set("ui_theme", json!(key));
    app.save_settings();
}

pub fn apply_accent(app: &App, color: Option<&str>) {
    {
        let mut c = app.cfg.write();
        match color {
            Some(col) if !col.is_empty() => c.set("accent_color", json!(col)),
            _ => {
                c.0.remove("accent_color");
            }
        }
    }
    app.save_settings();
}

pub fn set_text_size(g: &mut Gui, d: i64) {
    let d = d.clamp(-1, 2);
    g.app.cfg.write().set("ui_text_size", json!(d));
    g.app.save_settings();
    let name = match d {
        -1 => "compact",
        0 => "normal",
        1 => "large",
        _ => "larger",
    };
    g.toast(&format!("Text size set to {name}."), "ok");
}

pub fn set_motion(g: &mut Gui, level: &str) {
    let lv = if ["full", "reduced", "off"].contains(&level) { level } else { "full" };
    g.app.cfg.write().set("ui_motion", json!(lv));
    g.app.save_settings();
    let lp = if g.app.cfg.read().bool("low_power", false) { " Low power mode keeps it off for now." } else { "" };
    g.toast(&format!("Motion set to {lv}.{lp}"), "ok");
}

pub fn toggle_dark_light(g: &mut Gui) {
    let cur = g.app.cfg.read().str("ui_theme", "original");
    let dark = super::theme::STUDIO_BASE.iter().find(|b| b.key == cur).map(|b| b.dark).unwrap_or(true);
    let next = if dark {
        if cur == "glass" || cur == "better" {
            "daylight"
        } else {
            "light"
        }
    } else {
        "original"
    };
    apply_theme(&g.app, next);
}

fn appearance(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let cur = app.cfg.read().str("ui_theme", "original");
    card(ui, &t, Some("Theme"), Some("Changes apply right away and are saved."), |ui| {
        let w = (ui.available_width() - 36.0) / 4.0;
        egui::Grid::new("themes").spacing([10.0, 10.0]).show(ui, |ui| {
            for (i, b) in super::theme::STUDIO_BASE.iter().enumerate() {
                // ThemeSwatch: a little preview of the theme's colors
                let bt = super::theme::studio_resolve(b.key, None);
                let on = b.key == cur;
                let r = egui::Frame::new()
                    .fill(bt.get("bg"))
                    .stroke(egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { t.get("accent") } else { t.get("line") }))
                    .corner_radius(egui::CornerRadius::same(10))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        // a grid cell lays out left-to-right; the swatch stacks top-down
                        ui.vertical(|ui| {
                            ui.set_width(w - 22.0);
                            ui.horizontal(|ui| {
                                for k in ["side", "card", "accent", "ok", "bad"] {
                                    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                                    ui.painter().rect_filled(rect, egui::CornerRadius::same(4), bt.get(k));
                                }
                            });
                            ui.label(RichText::new(b.name).strong().color(bt.get("hi")));
                            ui.add(egui::Label::new(RichText::new(b.desc).size(11.0).color(bt.get("muted"))).wrap());
                        });
                    })
                    .response
                    .interact(egui::Sense::click());
                if r.clicked() {
                    apply_theme(&app, b.key);
                }
                if (i + 1) % 4 == 0 {
                    ui.end_row();
                }
            }
        });
    });
    gap(ui);
    let accent = app.cfg.read().str("accent_color", "");
    card(ui, &t, Some("Accent"), Some("Used for primary buttons, the active page and focus rings."), |ui| {
        ui.horizontal_wrapped(|ui| {
            for (name, col) in [
                ("Theme default", None),
                ("Amber", Some("#F2A53A")),
                ("Signal red", Some("#E5484D")),
                ("Green", Some("#3DBE7E")),
                ("Cyan", Some("#22C3E6")),
                ("Blue", Some("#5B8CFF")),
                ("Violet", Some("#9D7BFF")),
                ("Pink", Some("#EC5FA8")),
                ("Teal", Some("#2CB9A6")),
            ] {
                let on = col.map(|c| c.eq_ignore_ascii_case(&accent)).unwrap_or(accent.is_empty());
                let c = col.map(super::theme::col).unwrap_or_else(|| super::theme::col(super::theme::base_accent(&cur)));
                let b = egui::Button::new(RichText::new(format!("●  {name}")).color(if on { t.get("hi") } else { t.get("muted") }))
                    .fill(if on { t.get("raised") } else { egui::Color32::TRANSPARENT })
                    .stroke(egui::Stroke::new(1.0, if on { c } else { t.get("line") }));
                if ui.add(b).clicked() {
                    apply_accent(&app, col);
                }
            }
        });
    });
    gap(ui);
    card(ui, &t, Some("Text size and motion"), None, |ui| {
        egui::Grid::new("txt").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("Text size");
            let mut d = app.cfg.read().i64("ui_text_size", 0).to_string();
            if segmented(ui, &t, &mut d, &[("-1", "Compact"), ("0", "Normal"), ("1", "Large"), ("2", "Larger")]) {
                set_text_size(g, d.parse().unwrap_or(0));
            }
            ui.end_row();
            ui.label("Motion");
            let mut m = app.cfg.read().str("ui_motion", "full").to_lowercase();
            if segmented(ui, &t, &mut m, &[("full", "Full"), ("reduced", "Reduced"), ("off", "Off")]) {
                set_motion(g, &m);
            }
            ui.end_row();
        });
        faint(ui, &t, "Page transitions, button feedback, sliding notices and live indicators. Low power mode turns it off.");
    });
    gap(ui);
    card(ui, &t, Some("Behaviour"), None, |ui| {
        let mut on = app.cfg.read().bool("ui_toasts", true);
        if toggle(ui, &t, &mut on, "Pop-up notices for errors, warnings and passed votes") {
            app.cfg.write().set("ui_toasts", json!(on));
            app.save_settings();
        }
    });
}

// ---------------------------------------------------------------------- Extra / Help / Diagnostics
fn extra(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let id = *crate::paths::INSTANCE_ID;
    let port = crate::web::FLASK_PORT.load(Ordering::Relaxed);
    card(ui, &t, Some("Multi-streaming"), Some("Launch more copies of the app. Each one serves its overlays on the next port (5001, 5002, 5003...)."), |ui| {
        if id == 1 {
            let labels: Vec<String> = (0..5).map(|i| format!("Spawn multi-stream {}  (port {})", i + 1, 5001 + i)).collect();
            let lr: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
            if let Some(i) = grid_buttons(ui, &t, "ms", &lr, 2) {
                let suf = ["", "2", "3", "4", "5"][i];
                if let Err(e) = app.spawn_multistream(suf) {
                    app.log("[system]", &format!("[error] multistream: {e}"), "err");
                }
            }
        } else {
            ui.horizontal(|ui| {
                pill(ui, &t, "ACTIVE", "violet");
                ui.label(RichText::new(format!("This is multi-stream {}, running on port {port}.", id - 1)).strong().color(t.get("violet_soft")));
            });
        }
    });
}

fn help(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let mut open_guide = false;
    let f = &mut g.f.p3;
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut f.help_filter).font(egui::TextStyle::Monospace).hint_text("Filter commands...").desired_width(ui.available_width() - 160.0));
        if button(ui, &t, "Open user guide", "primary").clicked() {
            open_guide = true;
        }
    });
    ui.add_space(8.0);
    // _render_help
    let flt = f.help_filter.trim().to_lowercase();
    let mut lines: Vec<(String, &str)> = vec![];
    let mut cur: Option<&str> = None;
    for (role, cmd, desc) in HELP_LINES {
        let line = format!("{cmd}   -   {desc}");
        if !flt.is_empty() && !line.to_lowercase().contains(&flt) && !role.to_lowercase().contains(&flt) {
            continue;
        }
        if cur != Some(role) {
            if cur.is_some() {
                lines.push((String::new(), ""));
            }
            lines.push((role.to_string(), "role"));
            cur = Some(role);
        }
        lines.push((format!("  {cmd:<40}{desc}"), "cmd"));
    }
    log_view(ui, &t, "help", &lines);
    if open_guide {
        g.guide = Some(super::guide::Guide::new());
    }
}

/// _toggle_console
fn toggle_console(shown: &mut bool) {
    #[cfg(windows)]
    // SAFETY: GetConsoleWindow/ShowWindow on our own console.
    unsafe {
        let h = windows_sys::Win32::System::Console::GetConsoleWindow();
        if h.is_null() {
            return;
        }
        *shown = !*shown;
        windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h, if *shown { 5 } else { 0 });
    }
    #[cfg(not(windows))]
    let _ = shown;
}

fn diagnostics(g: &mut Gui, ui: &mut Ui) {
    let t = g.tok.clone();
    let app = g.app.clone();
    let f = &mut g.f.p3;
    if f.diag.is_empty() {
        f.diag.push(("running checks...".into(), "dim"));
        app.refresh_diag();
    }
    match grid_buttons(ui, &t, "diag", &["Run checks", "Copy report", "Open session log", "Open crash log", "Open debug log", "Show / hide console"], 6) {
        Some(0) => app.refresh_diag(),
        Some(1) => {
            // _copy_diag
            let r = app.diag_report.lock().clone();
            ui.ctx().copy_text(r);
            g.toast("Report copied", "ok");
        }
        Some(2) => app.open_file(&crate::paths::session_log()),
        Some(3) => app.open_file(&crate::paths::crash_log()),
        Some(4) => app.open_debug_log(),
        Some(5) => toggle_console(&mut g.f.p3.console_shown),
        _ => {}
    }
    faint(ui, &t, "Run the app with  --debug  for a full command-by-command trace.");
    ui.add_space(6.0);
    log_view(ui, &t, "diaglog", &g.f.p3.diag);
}
