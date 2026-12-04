//! VirtualBox keyboard input. Port of _cli_put_string, _vb_type, _cli_put_scancodes,
//! _press, _release, _tap, _break, _release_all_mods and _type_char.
//!
//! Not ported yet: the COM path of _send_scancodes (IKeyboard.PutScancodes with the
//! retry / slow-down logic) and the mouse. Until the COM module exists, all keys go
//! through `VBoxManage controlvm <vm> keyboardputscancode`, which is what yt2vm.py
//! falls back to when its COM bindings break (cli_input mode).

use crate::app::App;
use crate::keyboard::{get_typed_codes, is_dead_key};
use crate::logging::{plog, plog_verbose, run_capture};
use crate::vbox;
use std::time::{Duration, Instant};

/// Release (break) codes: set bit 7, except the 0xE0 / 0xE1 prefixes.
pub fn break_codes(seq: &[u32]) -> Vec<u32> {
    seq.iter().map(|&b| if matches!(b, 0xE0 | 0xE1) { b } else { b | 0x80 }).collect()
}

/// Shift, Ctrl, right Ctrl, Alt, AltGr released.
pub const RELEASE_ALL_MODS: &[u32] = &[0xAA, 0xB6, 0x9D, 0xE0, 0x9D, 0xB8, 0xE0, 0xB8];

/// Full press/release sequence for one typed character on `layout`.
pub fn char_sequence(ch: char, layout: &str) -> Vec<u32> {
    let (mods, codes) = get_typed_codes(ch, layout);
    let mut seq: Vec<u32> = mods.iter().flatten().copied().collect();
    seq.extend(&codes);
    seq.extend(break_codes(&codes));
    for m in mods.iter().rev() {
        seq.extend(break_codes(m));
    }
    if is_dead_key(ch, layout) {
        seq.extend([0x39, 0xB9]); // space after a dead key types the accent itself
    }
    seq
}

impl App {
    pub fn cli_put_scancodes(&self, seq: &[u32]) {
        if seq.is_empty() {
            return;
        }
        let mut cmd = vec![vbox::vbox_manage_cmd(), "controlvm".into(), vbox::vm_name(), "keyboardputscancode".into()];
        cmd.extend(seq.iter().map(|b| format!("{:02x}", b & 0xFF)));
        let _ = run_capture(&cmd, Duration::from_secs(6));
    }

    /// Type text with `keyboardputstring`, 100 characters per call. Returns how many were typed.
    pub fn cli_put_string(&self, text: &str) -> usize {
        let chars: Vec<char> = text.chars().take(4000).collect();
        let total = chars.len();
        let mut done = 0;
        for (n, chunk) in chars.chunks(100).enumerate() {
            let s: String = chunk.iter().collect();
            let to = 8.0 + chunk.len() as f64 * 0.15;
            let t0 = Instant::now();
            let cmd: Vec<String> = std::iter::once(vbox::vbox_manage_cmd())
                .chain(["controlvm".to_string(), vbox::vm_name(), "keyboardputstring".to_string(), s])
                .collect();
            match run_capture(&cmd, Duration::from_secs_f64(to)) {
                None => {
                    plog("TYPE", format!("keyboardputstring chunk {} timed out after {to:.0}s - {} chars left", n + 1, total - done));
                    return done;
                }
                Some(r) if r.code != 0 => {
                    plog("TYPE", format!("keyboardputstring rc={}: {}", r.code, r.stderr.trim().chars().take(160).collect::<String>()));
                    return done;
                }
                Some(_) => {}
            }
            done += chunk.len();
            self.executor_tick();
            plog_verbose("TYPE", format!("cli typed {done}/{total} chars ({:.0}ms)", t0.elapsed().as_secs_f64() * 1000.0));
        }
        done
    }

    /// Send scancodes to the VM (COM keyboard, or VBoxManage in cli_input mode).
    /// Errors are flagged for the watchdog; callers that need them use send_scancodes_com.
    pub fn send_scancodes(&self, seq: &[u32]) {
        if let Err(e) = self.send_scancodes_com(seq) {
            crate::logging::trace("ChatPlaysApp._send_scancodes", &e);
        }
    }

    pub fn press(&self, seq: &[u32]) {
        self.send_scancodes(seq);
    }

    pub fn release(&self, seq: &[u32]) {
        self.send_scancodes(&break_codes(seq));
    }

    pub fn tap(&self, seq: &[u32]) {
        self.press(seq);
        self.release(seq);
    }

    pub fn release_all_mods(&self) {
        self.send_scancodes(RELEASE_ALL_MODS);
    }

    pub fn type_char(&self, ch: char) {
        self.send_scancodes(&char_sequence(ch, &vbox::keyboard_layout()));
    }

    /// Type text: `keyboardputstring` first when in CLI mode, scancodes for the rest.
    pub fn vb_type(&self, text: &str, td: f64) {
        if text.is_empty() {
            return;
        }
        let total = text.chars().count();
        let mut start = 0;
        if self.cli_input() {
            start = self.cli_put_string(text);
            if start >= total {
                return;
            }
            if start > 0 {
                plog("TYPE", format!("falling back to scancodes for the last {} chars", total - start));
            }
        }
        self.release_all_mods();
        for (i, ch) in text.chars().skip(start).enumerate() {
            self.type_char(ch);
            std::thread::sleep(Duration::from_secs_f64(td.max(0.0)));
            if i % 40 == 0 {
                self.executor_tick();
            }
        }
        self.release_all_mods();
        self.executor_tick();
        if total > 60 {
            plog("TYPE", format!("typed {total} chars"));
        }
    }

    /// yt2vm.py `self.cli_input`: true when keys go through VBoxManage instead of COM.
    pub fn cli_input(&self) -> bool {
        crate::vbcom::cli_input()
    }

    /// yt2vm.py `self.executor_tick = time.time()` (the executor watchdog heartbeat).
    pub fn executor_tick(&self) {
        self.st.lock().executor_tick = crate::state::now_f();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequences() {
        assert_eq!(break_codes(&[0xE0, 0x48]), vec![0xE0, 0xC8]);
        // 'A' on US: shift down, a down, a up, shift up
        assert_eq!(char_sequence('A', "US"), vec![0x2A, 30, 30 | 0x80, 0xAA]);
        // '@' on German needs AltGr (E0 38)
        assert_eq!(char_sequence('@', "GERMAN"), vec![0xE0, 0x38, 16, 0x90, 0xE0, 0xB8]);
        // dead key '^' on German is followed by space
        assert_eq!(char_sequence('^', "GERMAN"), vec![41, 41 | 0x80, 0x39, 0xB9]);
    }
}
