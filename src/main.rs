//! YT2VM — Rust port of https://github.com/reallyiron/YT2VM (original by @Reallyiron).
#![recursion_limit = "512"]
#![allow(dead_code)]

mod ai;
mod app;
mod chatplays;
mod commands;
mod config;
mod crash;
mod discord;
mod encfilter;
mod executor;
mod keyboard;
mod logging;
mod modcmds;
mod music;
mod obs;
mod paths;
mod pending;
mod pico;
mod queue;
mod rfb;
mod secrets;
mod settings;
mod state;
mod tools;
mod ui;
mod updater;
mod vbcom;
mod vbox;
mod vmctl;
mod vminput;
mod vmware;
mod web;
mod ytchat;
mod votes;
#[cfg(windows)]
mod win32dlg;

fn main() {
    paths::enter_appdir();
    updater::guard_check();
    crash::enable_faulthandler();
    crash::install_console_close();
    logging::plog("INIT", format!("YT2VM {} (Rust) starting", paths::VERSION));
    let vms = vbox::init_default_vm();
    let res = config::load_settings(&vbox::vm_name(), &vbox::vbox_manage_cmd());
    logging::plog("INIT", format!("vms={vms:?} settings keys={}", res.config.0.len()));
    let t0 = state::now_f();
    let app = app::App::new_arc(res.config);
    let _ = web::MAIN_APP.set(app.clone());
    // the target snapshot: the saved one, else the newest of the VM
    let saved = std::fs::read_to_string(paths::snap_file()).map(|s| s.trim().to_string()).unwrap_or_default();
    if !saved.is_empty() {
        app.st.lock().current_snapshot = saved;
    } else {
        let snaps = if app.st.lock().backend == "vmware" { app.vmware().list_snapshots() } else { vbox::get_vbox_snapshots(&vbox::vbox_manage_cmd(), &vbox::vm_name()) };
        if let Some(s) = snaps.last() {
            app.st.lock().current_snapshot = s.clone();
        }
    }
    {
        let a = app.clone();
        logging::spawn("obs-main-scene", move || {
            let _ = &a;
            obs::set_obs_scene(&obs::scene_main());
        });
    }
    app.start_terminal_thread();
    app.start_app_threads();
    let (ts, url) = {
        let st = app.st.lock();
        (st.twenty_four_seven_mode, st.active_url.clone())
    };
    if ts && !url.is_empty() {
        app.go_live();
    }
    let (dc_on, dc_mode) = {
        let c = app.cfg.read();
        (c.bool("discord_enabled", false), c.str("discord_mode", "crossplay"))
    };
    if dc_on && dc_mode != "disabled" {
        app.discord.attach(&app);
        let tok = secrets::discord_token_load();
        if !tok.is_empty() {
            app.discord.start(&tok, &dc_mode);
            logging::plog("DISCORD", "auto-starting bot (was enabled last session)");
        } else {
            logging::plog("DISCORD", "was enabled but no saved token - open the Discord page to paste it");
        }
    }
    updater::start(&app);
    {
        let a = app.clone();
        let note = res.note.clone();
        logging::spawn("boot-timers", move || {
            std::thread::sleep(std::time::Duration::from_millis(2200));
            if let Some(n) = note {
                a.toast(&n, "warn");
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            a.ai_boot();
        });
    }
    {
        let st = app.st.lock();
        logging::plog(
            "INIT",
            format!(
                "ChatPlaysApp ready in {:.2}s  backend={}  vm={}  chat_url={}  24/7={}",
                state::now_f() - t0,
                st.backend,
                vbox::vm_name(),
                if st.active_url.is_empty() { "none" } else { "set" },
                st.twenty_four_seven_mode
            ),
        );
    }
    if let Err(e) = ui::run(app.clone()) {
        logging::log_crash("__main__", &e);
        logging::out_flush(std::time::Duration::from_millis(1500));
        obs::set_obs_scene(&obs::scene_error());
        if crash::should_respawn() {
            if let Ok(exe) = std::env::current_exe() {
                let args: Vec<String> = std::env::args().skip(1).filter(|a| a.starts_with("--multistream")).collect();
                let _ = std::process::Command::new(exe).args(args).spawn();
            }
            crash::hard_exit(1);
        }
        eprintln!("crashed repeatedly ({e}). not respawning to avoid a boot loop.");
        crash::hard_exit(1);
    }
    app.on_closing();
}
