//! YT2VM — Rust port of https://github.com/reallyiron/YT2VM (original by @Reallyiron).
#![recursion_limit = "512"]
#![allow(dead_code)]

mod app;
mod commands;
mod config;
mod encfilter;
mod executor;
mod keyboard;
mod logging;
mod modcmds;
mod paths;
mod pending;
mod queue;
mod state;
mod vbox;
mod vminput;
mod votes;

fn main() {
    paths::enter_appdir();
    logging::plog("INIT", format!("YT2VM {} (Rust) starting", paths::VERSION));
    let vms = vbox::init_default_vm();
    let res = config::load_settings(&vbox::vm_name(), &vbox::vbox_manage_cmd());
    logging::plog("INIT", format!("vms={vms:?} settings keys={}", res.config.0.len()));
    logging::out_flush(std::time::Duration::from_secs(2));
}
