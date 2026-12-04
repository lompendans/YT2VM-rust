//! Saved secrets (Discord bot token, VM guest password) and file-drop helpers.
//! Port of the "Secrets" block of yt2vm.py: on Windows the values are DPAPI-encrypted.

use crate::logging::plog;
use base64::Engine;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

fn stem_of(path: &str) -> String {
    match path.rfind('.') {
        Some(i) if !path[i..].contains(['/', '\\']) => path[..i].to_string(),
        _ => path.to_string(),
    }
}

pub fn token_file() -> String {
    stem_of(&crate::paths::settings_file()) + "_discord_token.json"
}

pub fn guest_login_file() -> String {
    stem_of(&crate::paths::settings_file()) + "_guest_login.json"
}

/// CryptProtectData / CryptUnprotectData with CRYPTPROTECT_UI_FORBIDDEN.
#[cfg(windows)]
pub fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let mut buf = data.to_vec();
    let blob_in = CRYPT_INTEGER_BLOB { cbData: buf.len() as u32, pbData: buf.as_mut_ptr() };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: both blobs are valid for the call; the output buffer is freed with LocalFree below.
    let ok = unsafe {
        if protect {
            CryptProtectData(&blob_in, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0x01, &mut out)
        } else {
            CryptUnprotectData(&blob_in, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0x01, &mut out)
        }
    };
    if ok == 0 {
        let e = unsafe { GetLastError() };
        return Err(format!("DPAPI {} failed ({e})", if protect { "protect" } else { "unprotect" }));
    }
    // SAFETY: out.pbData points at out.cbData bytes allocated by DPAPI.
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe { LocalFree(out.pbData as _) };
    Ok(v)
}

#[cfg(not(windows))]
pub fn dpapi(_data: &[u8], _protect: bool) -> Result<Vec<u8>, String> {
    Err("DPAPI is Windows only".into())
}

pub fn clean_token(token: &str) -> String {
    let mut t = token.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
    if t.to_lowercase().starts_with("bot ") {
        t = t[4..].trim().to_string();
    }
    t
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// Writes {"v":1, "dpapi"|"plain": ...} atomically. Returns true when DPAPI was used.
fn save_secret(path: &str, value: &str, tag: &str, what: &str) -> bool {
    let mut doc = json!({"v": 1});
    if !value.is_empty() {
        if cfg!(windows) {
            match dpapi(value.as_bytes(), true) {
                Ok(enc) => doc["dpapi"] = json!(b64().encode(enc)),
                Err(e) => {
                    plog(tag, format!("DPAPI unavailable ({e}) - {what} stored without encryption"));
                    doc["plain"] = json!(value);
                }
            }
        } else {
            doc["plain"] = json!(value);
        }
    }
    let tmp = format!("{path}.tmp");
    if std::fs::write(&tmp, serde_json::to_string(&doc).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    doc.get("dpapi").is_some()
}

fn load_secret(path: &str, tag: &str, fail_msg: &str) -> String {
    let Some(doc) = std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
        return String::new();
    };
    if let Some(enc) = doc.get("dpapi").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let r = b64().decode(enc).map_err(|e| e.to_string()).and_then(|raw| dpapi(&raw, false));
        return match r.and_then(|v| String::from_utf8(v).map_err(|e| e.to_string())) {
            Ok(s) => s,
            Err(e) => {
                plog(tag, format!("{fail_msg} ({e}) - {}", if tag == "DISCORD" { "paste it again" } else { "enter it again" }));
                String::new()
            }
        };
    }
    match doc.get("plain") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}

pub fn discord_token_save(token: &str) -> bool {
    save_secret(&token_file(), &clean_token(token), "DISCORD", "token")
}

pub fn discord_token_load() -> String {
    load_secret(&token_file(), "DISCORD", "saved token could not be decrypted")
}

pub fn guest_password_save(pw: &str) {
    save_secret(&guest_login_file(), pw, "SENDFILE", "VM password");
}

pub fn guest_password_load() -> String {
    load_secret(&guest_login_file(), "SENDFILE", "saved VM password could not be decrypted")
}

static CTRL: Lazy<Regex> = Lazy::new(|| Regex::new(r#"[\x00-\x1f\x7f<>:"|?*]"#).unwrap());
static INVIS: Lazy<Regex> = Lazy::new(|| Regex::new("[\u{200b}-\u{200f}\u{202a}-\u{202e}\u{2066}-\u{2069}\u{feff}]").unwrap());

fn win_reserved(s: &str) -> bool {
    matches!(s, "con" | "prn" | "aux" | "nul")
        || (s.len() == 4 && (s.starts_with("com") || s.starts_with("lpt")) && matches!(s.as_bytes()[3], b'1'..=b'9'))
}

/// os.path.splitext on a bare file name.
fn splitext(n: &str) -> (String, String) {
    let lead = n.len() - n.trim_start_matches('.').len();
    match n[lead..].rfind('.') {
        Some(i) => (n[..lead + i].to_string(), n[lead + i..].to_string()),
        None => (n.to_string(), String::new()),
    }
}

pub fn safe_guest_filename(name: &str) -> String {
    let n: String = name.nfc().collect();
    let n = n.replace('\\', "/");
    let n = n.rsplit('/').next().unwrap_or("").to_string();
    let n = CTRL.replace_all(&n, "_");
    let n = INVIS.replace_all(&n, "");
    let mut n = n.trim().trim_end_matches(['.', ' ']).to_string();
    if n.is_empty() || n == "." || n == ".." {
        n = "file".into();
    }
    let (mut stem, ext) = splitext(&n);
    if win_reserved(stem.to_lowercase().split('.').next().unwrap_or("")) {
        stem = format!("_{stem}");
    }
    let ext: String = ext.chars().take(20).collect();
    let keep = 120usize.saturating_sub(ext.chars().count()).max(1);
    let stem: String = stem.chars().take(keep).collect();
    let out = stem + &ext;
    if out.is_empty() { "file".into() } else { out }
}

pub fn fmt_bytes(n: f64) -> String {
    let mut n = n;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 || unit == "GB" {
            return if unit == "B" { format!("{} B", n as i64) } else { format!("{n:.1} {unit}") };
        }
        n /= 1024.0;
    }
    unreachable!()
}

pub fn guest_copy_error(text: &str, dest: &str) -> String {
    let t = text.to_lowercase();
    let any = |ks: &[&str]| ks.iter().any(|k| t.contains(k));
    if any(&["is restricted and can't be used to logon", "is restricted and cannot be used to logon", "account restriction",
        "user account restriction", "limitblankpassworduse"]) {
        return "Windows in the VM blocks remote logins for users with no password. Give the VM user a password, \
or inside the VM run (as admin): reg add HKLM\\SYSTEM\\CurrentControlSet\\Control\\Lsa /v LimitBlankPasswordUse \
/t REG_DWORD /d 0 /f   then take a new snapshot".into();
    }
    if t.contains("password has expired") || t.contains("must change") {
        return "the VM user's password has expired - log in inside the VM and set a new one".into();
    }
    if t.contains("account is disabled") || t.contains("account is currently disabled") {
        return "that user account is disabled inside the VM".into();
    }
    if t.contains("locked out") {
        return "that VM user is locked out after too many wrong passwords - wait or unlock it inside the VM".into();
    }
    if any(&["authentication", "verr_authentication_failure", "logon failure", "invalid user name or password",
        "the specified guest user must be logged in", "unknown user name or bad password"]) {
        return "wrong VM login - check the VM username and password under File drop on the Discord page".into();
    }
    if t.contains("vmware tools") {
        return "VMware Tools aren't running in the VM - install them inside the VM".into();
    }
    if any(&["guest additions", "guest execution service", "guest control", "no guest session", "verr_not_supported",
        "is not ready", "service is not ready"]) {
        return "VirtualBox Guest Additions aren't running in the VM - install them inside the VM".into();
    }
    if any(&["not running", "is not currently running", "machine is not running", "invalid machine state", "powered off", "not powered on"]) {
        return "the VM isn't running".into();
    }
    if any(&["verr_path_not_found", "path not found", "cannot find the path", "directory not found", "the system cannot find the path"]) {
        return format!("the folder doesn't exist in the VM: {dest}");
    }
    if any(&["no such file", "verr_file_not_found", "cannot find the file"]) {
        return "the file vanished on this PC before it was sent (antivirus may have removed it)".into();
    }
    if any(&["disk full", "verr_disk_full", "not enough space"]) {
        return "the VM's disk is full".into();
    }
    if any(&["access denied", "verr_access_denied", "permission denied"]) {
        return format!("the VM user can't write to {dest}");
    }
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let line: String = line.chars().take(180).collect();
    if line.is_empty() { "copy failed".into() } else { line }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames() {
        assert_eq!(safe_guest_filename("C:\\x\\con.txt"), "_con.txt");
        assert_eq!(safe_guest_filename("../../a<b>.exe"), "a_b_.exe");
        assert_eq!(safe_guest_filename(".."), "file");
        assert_eq!(safe_guest_filename("evil\u{202e}gpj.exe"), "evilgpj.exe");
        assert_eq!(safe_guest_filename(".bashrc"), ".bashrc");
        assert_eq!(safe_guest_filename("name. . "), "name");
    }

    #[test]
    fn misc() {
        assert_eq!(clean_token(" \"Bot abc\" "), "abc");
        assert_eq!(fmt_bytes(512.0), "512 B");
        assert_eq!(fmt_bytes(2048.0), "2.0 KB");
        assert_eq!(guest_copy_error("VERR_DISK_FULL", ""), "the VM's disk is full");
        assert_eq!(guest_copy_error("\n  weird thing\nmore", ""), "weird thing");
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip() {
        let enc = dpapi(b"secret", true).unwrap();
        assert_eq!(dpapi(&enc, false).unwrap(), b"secret");
    }
}
