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
    logging::plog("INIT", format!("YT2VM {} (Rust) starting", paths::VERSION));
    let vms = vbox::init_default_vm();
    let res = config::load_settings(&vbox::vm_name(), &vbox::vbox_manage_cmd());
    logging::plog("INIT", format!("vms={vms:?} settings keys={}", res.config.0.len()));
    logging::out_flush(std::time::Duration::from_secs(2));
}
