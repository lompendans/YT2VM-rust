# YT2VM-rust

A Rust port of [YT2VM](https://github.com/reallyiron/YT2VM) by **@Reallyiron**. All credit for YT2VM, its features and its design goes to @Reallyiron; this fork rewrites the same program in Rust.

> **Work in progress.** The port is not usable as a replacement yet. See the status page for exactly what is done.

## Status

[![Port status](status/status.svg)](status/index.html)

Every square is one function in the original `yt2vm.py`. Green = ported, grey = still Python only, striped = left out for now. The interactive version (hover a square to see the function and the Rust code that replaces it) is [`status/index.html`](status/index.html).

## Goal

The goal is a 1:1 port of `yt2vm.py` (2.5.0): same commands, same settings file, same overlays, same behaviour. The window is rebuilt with a native Rust GUI, because PyQt6 can't be used from Rust.

Left out for now:

- **Plugins and the Plugin Market.** Plugins are Python code.

The original `yt2vm.py` stays in this repo as the reference for the port, and the status page is generated from it. The original README is in [README.python.md](README.python.md).

## What's ported so far

| Rust module | Replaces in `yt2vm.py` | Checked by |
| --- | --- | --- |
| `src/paths.rs` | instance id / `--multistream`, file names, `_appdir` | |
| `src/logging.rs` | `plog` + log pump, `_trace`, `log_crash`, `dbg`, `dbg_run`, JSON logs, `console_log` | |
| `src/config.rs` | `load_settings` (with `.bak` fallback), `save_settings`, `_sanitize_config` | unit test |
| `src/vbox.rs` | VBoxManage / vmrun discovery, `run_vbox`, VM and snapshot listing | |
| `src/encfilter.rs` | the encoding filter (`_enc_scan` and helpers), `OffenderList`, `_RecentIds` | **5,608 messages give the same result and reason as the Python filter** |
| `src/keyboard.rs` | scancode tables (`keycodes.json`), `get_typed_codes`, dead keys, `!wait` parsing, `payload_is_dangerous` | unit test |
| `src/queue.rs` | `FairCommandQueue` | unit test |
| `src/state.rs` | chat history, avatars, overlay icons, VM status, stats, live overlay values | unit test |
| `src/app.rs` | app state, `log`, `trigger_command` / chains, VM list, OS-vote aliases | |
| `src/commands.rs` | `parse_command`, `_split_chain` (macros), security gate, command power, encoding-filter policy | unit test |
| `src/vminput.rs` | keyboard input to the VM through VBoxManage (`_vb_type`, `_tap`, ...) | unit test |
| `src/executor.rs` | `executor_loop`, `run_cmd_worker`, `_run_watched`, `_vm_is_running` | unit test |
| `src/votes.rs` | `process_vote`, `_vote_run`, `_vote_say`, vote expiry | unit test |
| `src/modcmds.rs` | `_handle_mod_command` (ban, timeout, lockdown, ...), `send_flash` | unit test |

Settings files are read and written in the same format, so a `settings.json` from the Python version keeps working.

## Building

You need [Rust](https://rustup.rs) (stable).

```
cargo build --release
cargo test
```

## Releases and updates

The app updates itself from the [releases of this repo](https://github.com/lompendans/YT2VM-rust/releases), the way `yt2vm.py` follows the `main` branch of the original. On start (and on the interval picked on the Updates page) it takes the highest version that has a build for the system it runs on, and installs it when that version is the same or higher than its own and the file differs. The old build is kept as `yt2vm.exe.bak-<version>`, and if a new build fails to start three times, the old one is put back.

To publish an update:

1. Raise `VERSION` in `src/paths.rs` (and `version` in `Cargo.toml`).
2. Build the Windows exe (`cargo build --release`) and the Linux build (`cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31`, packed as `yt2vm/yt2vm` in `yt2vm-linux-x86_64.tar.gz`).
3. Create a release tagged `v<version>-rust` with `yt2vm.exe` and `yt2vm-linux-x86_64.tar.gz` attached.

The updater looks for an asset ending in `.exe` on Windows and one with `linux` in its name ending in `.tar.gz` on Linux. `YT2VM_UPDATE_REPO=owner/repo` points it at another repo for testing.

## Updating the status page

After porting a function, add it to `status/ported.json` (Python name, Rust item, date), then run:

```
python tools/status.py
```

This rewrites both `status/index.html` and `status/status.svg`.

To regenerate the encoding-filter test cases from the original Python filter (`tests/enc_parity.json`), extract the `_enc_*` block of `yt2vm.py` into `encfilter_py.py` and run `python tests/gen_enc_parity.py <its folder> tests/enc_parity.json`.

## Credit

YT2VM© is made by [@Reallyiron](https://github.com/reallyiron). Please credit them for this project. This Rust port is made with their permission.
