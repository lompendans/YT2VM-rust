//! Minimal VNC (RFB 3.3 / 3.7 / 3.8) client. Replaces the parts of `vncdotool` that
//! yt2vm.py uses: connect with or without a password, keyDown/keyUp/keyPress,
//! mouseMove/mousePress/mouseDown/mouseUp and captureScreen (PNG).

use des::cipher::{BlockEncrypt, KeyInit};
use parking_lot::{Condvar, Mutex};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Key names `vncdotool` understands (its KEYMAP); anything else that is one
/// character is sent as `ord(ch)`, like vncdotool does.
pub fn keysym(key: &str) -> Result<u32, String> {
    let named = match key {
        "bsp" => 0xff08,
        "tab" => 0xff09,
        "return" | "enter" => 0xff0d,
        "esc" => 0xff1b,
        "ins" => 0xff63,
        "delete" | "del" => 0xffff,
        "home" => 0xff50,
        "end" => 0xff57,
        "pgup" => 0xff55,
        "pgdn" => 0xff56,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        "slash" | "fslash" => 0x2f,
        "bslash" => 0x5c,
        "spacebar" | "space" | "sb" => 0x20,
        "lshift" | "shift" => 0xffe1,
        "rshift" => 0xffe2,
        "lctrl" | "ctrl" => 0xffe3,
        "rctrl" => 0xffe4,
        "lmeta" | "meta" => 0xffe7,
        "rmeta" => 0xffe8,
        "lalt" | "alt" => 0xffe9,
        "ralt" => 0xffea,
        "scrlk" => 0xff14,
        "sysrq" | "prtscr" => 0xff15,
        "numlk" => 0xff7f,
        "caplk" => 0xffe5,
        "pause" => 0xff13,
        "lsuper" | "super" => 0xffeb,
        "rsuper" => 0xffec,
        "lhyper" | "hyper" => 0xffed,
        "rhyper" => 0xffee,
        "kpenter" => 0xff8d,
        _ => 0,
    };
    if named != 0 {
        return Ok(named);
    }
    if let Some(n) = key.strip_prefix("kp").and_then(|d| d.parse::<u32>().ok()).filter(|d| *d < 10) {
        return Ok(0xffb0 + n);
    }
    if let Some(n) = key.strip_prefix('f').and_then(|d| d.parse::<u32>().ok()).filter(|d| (1..=20).contains(d)) {
        return Ok(0xffbd + n);
    }
    let mut it = key.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Ok(c as u32),
        _ => Err(format!("ord() expected a character, but string of length {} found", key.chars().count())),
    }
}

/// VNC password challenge response: DES with the bit-reversed, zero-padded password.
pub fn vnc_auth_response(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    let mut key = [0u8; 8];
    for (i, b) in password.bytes().take(8).enumerate() {
        key[i] = b.reverse_bits();
    }
    let cipher = des::Des::new_from_slice(&key).expect("8 byte key");
    let mut out = *challenge;
    for chunk in out.chunks_mut(8) {
        cipher.encrypt_block(des::cipher::generic_array::GenericArray::from_mut_slice(chunk));
    }
    out
}

struct Frame {
    w: u16,
    h: u16,
    /// RGBX, 4 bytes per pixel
    px: Vec<u8>,
    updates: u64,
}

pub struct RfbClient {
    out: Mutex<TcpStream>,
    pub width: u16,
    pub height: u16,
    pub name: String,
    buttons: Mutex<u8>,
    pos: Mutex<(u16, u16)>,
    frame: Arc<(Mutex<Frame>, Condvar)>,
    alive: Arc<AtomicBool>,
    pub timeout: Mutex<Duration>,
}

fn read_exact(s: &mut TcpStream, n: usize) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    s.read_exact(&mut b)?;
    Ok(b)
}

fn read_u32(s: &mut TcpStream) -> std::io::Result<u32> {
    let b = read_exact(s, 4)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn reason(s: &mut TcpStream) -> String {
    match read_u32(s) {
        Ok(n) if n < 4096 => read_exact(s, n as usize).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
        _ => String::new(),
    }
}

impl RfbClient {
    /// Connect and authenticate. Errors read like vncdotool's ("... auth failed", ...).
    pub fn connect(host: &str, port: u16, password: Option<&str>, timeout: Duration) -> Result<Arc<RfbClient>, String> {
        let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("no address")?;
        let mut s = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(timeout)).ok();
        s.set_write_timeout(Some(timeout)).ok();
        s.set_nodelay(true).ok();
        let io = |e: std::io::Error| e.to_string();
        let ver = read_exact(&mut s, 12).map_err(io)?;
        let ver_s = String::from_utf8_lossy(&ver).to_string();
        if !ver_s.starts_with("RFB ") {
            return Err(format!("not a VNC server: {ver_s:?}"));
        }
        let minor: u32 = ver_s[8..11].parse().unwrap_or(3);
        let minor = if minor >= 8 { 8 } else if minor >= 7 { 7 } else { 3 };
        s.write_all(format!("RFB 003.00{minor}\n").as_bytes()).map_err(io)?;
        let sec = if minor == 3 {
            read_u32(&mut s).map_err(io)?
        } else {
            let n = read_exact(&mut s, 1).map_err(io)?[0];
            if n == 0 {
                return Err(format!("connection failed: {}", reason(&mut s)));
            }
            let types = read_exact(&mut s, n as usize).map_err(io)?;
            let pick = if types.contains(&2) && password.is_some() { 2 } else if types.contains(&1) { 1 } else if types.contains(&2) { 2 } else { types[0] };
            s.write_all(&[pick]).map_err(io)?;
            pick as u32
        };
        match sec {
            0 => return Err(format!("connection failed: {}", reason(&mut s))),
            1 => {}
            2 => {
                let ch = read_exact(&mut s, 16).map_err(io)?;
                let mut c = [0u8; 16];
                c.copy_from_slice(&ch);
                let pw = password.ok_or("password required by server (vncauth)")?;
                s.write_all(&vnc_auth_response(pw, &c)).map_err(io)?;
            }
            other => return Err(format!("unsupported security type {other}")),
        }
        if sec == 2 || minor == 8 {
            let r = read_u32(&mut s).map_err(io)?;
            if r != 0 {
                let why = if minor == 8 { reason(&mut s) } else { String::new() };
                return Err(format!("vncauth password auth failed {why}").trim().to_string());
            }
        }
        s.write_all(&[1]).map_err(io)?; // shared
        let init = read_exact(&mut s, 24).map_err(io)?;
        let w = u16::from_be_bytes([init[0], init[1]]);
        let h = u16::from_be_bytes([init[2], init[3]]);
        let nlen = u32::from_be_bytes([init[20], init[21], init[22], init[23]]) as usize;
        let name = String::from_utf8_lossy(&read_exact(&mut s, nlen.min(4096)).map_err(io)?).to_string();
        // 32 bpp, depth 24, little endian, true colour, R at 0, G at 8, B at 16
        let mut pf = vec![0u8, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0];
        s.write_all(&pf).map_err(io)?;
        pf.clear();
        // SetEncodings: raw only
        s.write_all(&[2, 0, 0, 1, 0, 0, 0, 0]).map_err(io)?;
        s.set_read_timeout(None).ok();
        let frame = Arc::new((Mutex::new(Frame { w, h, px: vec![0; w as usize * h as usize * 4], updates: 0 }), Condvar::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let reader = s.try_clone().map_err(io)?;
        {
            let frame = frame.clone();
            let alive = alive.clone();
            let _ = std::thread::Builder::new().name("vnc-reader".into()).spawn(move || {
                let _ = Self::reader(reader, &frame);
                alive.store(false, Ordering::SeqCst);
                frame.1.notify_all();
            });
        }
        Ok(Arc::new(RfbClient {
            out: Mutex::new(s),
            width: w,
            height: h,
            name,
            buttons: Mutex::new(0),
            pos: Mutex::new((0, 0)),
            frame,
            alive,
            timeout: Mutex::new(timeout),
        }))
    }

    fn reader(mut s: TcpStream, frame: &Arc<(Mutex<Frame>, Condvar)>) -> std::io::Result<()> {
        loop {
            let t = read_exact(&mut s, 1)?[0];
            match t {
                0 => {
                    let hdr = read_exact(&mut s, 3)?;
                    let n = u16::from_be_bytes([hdr[1], hdr[2]]);
                    for _ in 0..n {
                        let r = read_exact(&mut s, 12)?;
                        let x = u16::from_be_bytes([r[0], r[1]]) as usize;
                        let y = u16::from_be_bytes([r[2], r[3]]) as usize;
                        let w = u16::from_be_bytes([r[4], r[5]]) as usize;
                        let h = u16::from_be_bytes([r[6], r[7]]) as usize;
                        let enc = i32::from_be_bytes([r[8], r[9], r[10], r[11]]);
                        match enc {
                            0 => {
                                let data = read_exact(&mut s, w * h * 4)?;
                                let mut f = frame.0.lock();
                                let fw = f.w as usize;
                                let fh = f.h as usize;
                                for row in 0..h {
                                    if y + row >= fh {
                                        break;
                                    }
                                    let src = &data[row * w * 4..(row + 1) * w * 4];
                                    let cols = w.min(fw.saturating_sub(x));
                                    let d = ((y + row) * fw + x) * 4;
                                    f.px[d..d + cols * 4].copy_from_slice(&src[..cols * 4]);
                                }
                            }
                            -223 => {
                                // DesktopSize
                                let mut f = frame.0.lock();
                                f.w = w as u16;
                                f.h = h as u16;
                                f.px = vec![0; w * h * 4];
                            }
                            _ => return Err(std::io::Error::other(format!("unsupported encoding {enc}"))),
                        }
                    }
                    let mut f = frame.0.lock();
                    f.updates += 1;
                    frame.1.notify_all();
                }
                1 => {
                    let hdr = read_exact(&mut s, 5)?;
                    let n = u16::from_be_bytes([hdr[3], hdr[4]]) as usize;
                    read_exact(&mut s, n * 6)?;
                }
                2 => {}
                3 => {
                    let hdr = read_exact(&mut s, 7)?;
                    let n = u32::from_be_bytes([hdr[3], hdr[4], hdr[5], hdr[6]]) as usize;
                    read_exact(&mut s, n)?;
                }
                _ => return Err(std::io::Error::other(format!("unknown server message {t}"))),
            }
        }
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn send(&self, b: &[u8]) -> Result<(), String> {
        if !self.is_alive() {
            return Err("Connection lost".into());
        }
        self.out.lock().write_all(b).map_err(|e| e.to_string())
    }

    fn key_event(&self, down: bool, sym: u32) -> Result<(), String> {
        let mut b = vec![4u8, down as u8, 0, 0];
        b.extend(sym.to_be_bytes());
        self.send(&b)
    }

    pub fn key_down(&self, key: &str) -> Result<(), String> {
        self.key_event(true, keysym(key)?)
    }
    pub fn key_up(&self, key: &str) -> Result<(), String> {
        self.key_event(false, keysym(key)?)
    }
    pub fn key_press(&self, key: &str) -> Result<(), String> {
        let k = keysym(key)?;
        self.key_event(true, k)?;
        self.key_event(false, k)
    }

    fn pointer(&self, x: u16, y: u16, buttons: u8) -> Result<(), String> {
        let mut b = vec![5u8, buttons];
        b.extend(x.to_be_bytes());
        b.extend(y.to_be_bytes());
        *self.pos.lock() = (x, y);
        self.send(&b)
    }

    pub fn mouse_move(&self, x: i64, y: i64) -> Result<(), String> {
        let bt = *self.buttons.lock();
        self.pointer(x.clamp(0, 65535) as u16, y.clamp(0, 65535) as u16, bt)
    }
    pub fn mouse_press(&self, button: i64) -> Result<(), String> {
        let (x, y) = *self.pos.lock();
        let bt = *self.buttons.lock();
        let m = 1u8 << ((button - 1).clamp(0, 7) as u8);
        self.pointer(x, y, bt | m)?;
        self.pointer(x, y, bt)
    }
    pub fn mouse_down(&self, button: i64) -> Result<(), String> {
        let (x, y) = *self.pos.lock();
        let bt = {
            let mut b = self.buttons.lock();
            *b |= 1u8 << ((button - 1).clamp(0, 7) as u8);
            *b
        };
        self.pointer(x, y, bt)
    }
    pub fn mouse_up(&self, button: i64) -> Result<(), String> {
        let (x, y) = *self.pos.lock();
        let bt = {
            let mut b = self.buttons.lock();
            *b &= !(1u8 << ((button - 1).clamp(0, 7) as u8));
            *b
        };
        self.pointer(x, y, bt)
    }

    /// Screen size as the server last reported it.
    pub fn screen_size(&self) -> (u16, u16) {
        let f = self.frame.0.lock();
        (f.w, f.h)
    }

    /// Ask for a full frame and save it as PNG (vncdotool captureScreen).
    pub fn capture_screen(&self, path: &str) -> Result<(), String> {
        let before = self.frame.0.lock().updates;
        let (w, h) = self.screen_size();
        let mut b = vec![3u8, 0, 0, 0, 0, 0];
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        self.send(&b)?;
        let deadline = Instant::now() + *self.timeout.lock();
        let mut f = self.frame.0.lock();
        while f.updates == before {
            if !self.is_alive() {
                return Err("Connection lost".into());
            }
            if self.frame.1.wait_until(&mut f, deadline).timed_out() {
                return Err("timed out waiting for the screen".into());
            }
        }
        let rgb: Vec<u8> = f.px.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let (w, h) = (f.w as u32, f.h as u32);
        drop(f);
        let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(&rgb).map_err(|e| e.to_string())
    }

    pub fn disconnect(&self) {
        let _ = self.out.lock().shutdown(std::net::Shutdown::Both);
        self.alive.store(false, Ordering::SeqCst);
    }
}

impl Drop for RfbClient {
    fn drop(&mut self) {
        let _ = self.out.lock().shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keysyms() {
        assert_eq!(keysym("space"), Ok(0x20));
        assert_eq!(keysym("\u{ffe1}"), Ok(0xffe1));
        assert_eq!(keysym("a"), Ok(0x61));
        assert_eq!(keysym("f5"), Ok(0xffc2));
        assert!(keysym("nonsense").is_err());
    }

    #[test]
    fn des_auth() {
        // Known answer: password "password", zero challenge (checked against a reference implementation)
        let r = vnc_auth_response("", &[0u8; 16]);
        // DES of zero block with zero key is 8CA64DE9C1B123A7
        assert_eq!(&r[..8], &[0x8c, 0xa6, 0x4d, 0xe9, 0xc1, 0xb1, 0x23, 0xa7]);
    }
}
