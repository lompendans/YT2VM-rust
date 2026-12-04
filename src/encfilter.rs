//! Encoding filter: port of `_enc_scan` and its helpers (yt2vm.py ~6694-7068),
//! plus `OffenderList`, `_RecentIds`, `_KNOWN_CMDS`, `_TEXT_CMDS`, `normalize_payload`.

use base64::alphabet;
use base64::engine::{general_purpose::GeneralPurpose, DecodePaddingMode, GeneralPurposeConfig};
use base64::Engine;
use once_cell::sync::Lazy;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

fn rx(p: &str) -> Regex {
    RegexBuilder::new(p).size_limit(64 << 20).dfa_size_limit(64 << 20).build().unwrap_or_else(|e| panic!("bad regex {p}: {e}"))
}
fn full(p: &str) -> Regex {
    rx(&format!("^(?:{p})$"))
}

pub static KNOWN_CMDS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    "abs alert allowshell altgr announce autoclose backend ban bans blacklist blockword c changevm clear
clearvotes click closedialog cmd coinflip combo cooldown d dismiss drag enablechat enablecv errors fixscript fixvm flash
forcefixvm k kd key keydown keyup kill killglobal killsvc killtightvnc killvnc ku lc lockdown lowpower m makesnapshot
mclick modhelp move music mute nuke pardon pausechat pausesong pin ping protect purge queue ratelimit rc rclick rebuild
remake2 replay restartnow restartvm resumesong revert revertnow roll run s say scene scroll send settle shout shutdown
skip skipsong slowmode snapshotnow startvm stats stopsong strikes swichsnapshot switchsnapshot t testanticopyright
timeout title trace type unban unlock unlockall unmute uptime vmstatus vmswitch volumedown volumeup votedrop voterandom
votereplay voteshuffle votestop w wait warn whois lclick tob64 eb64 unblock unb64 plugins plugin
help lock screen screenshot teach ai aitask aistart aistop"
        .split_whitespace()
        .collect()
});
pub static TEXT_CMDS: Lazy<HashSet<&'static str>> =
    Lazy::new(|| "say announce flash shout alert pin warn title teach ai aitask".split_whitespace().collect());

static ZW: Lazy<Regex> = Lazy::new(|| {
    rx("[\u{00ad}\u{034f}\u{061c}\u{115f}\u{1160}\u{17b4}\u{17b5}\u{180e}\u{200b}-\u{200f}\u{202a}-\u{202e}\u{2060}-\u{206f}\u{3164}\u{fe00}-\u{fe0f}\u{feff}\u{ffa0}]")
});
static URL: Lazy<Regex> = Lazy::new(|| rx(r"(?i)(?:https?://|www\.)\S+"));
static PS_HOST: Lazy<Regex> = Lazy::new(|| rx(r"\b(powershell|pwsh)(\.exe)?\b"));
static PS_ENC: Lazy<Regex> = Lazy::new(|| {
    rx(r"(?:^|\s)[-/](?:e|ec|en|enc|enco|encod|encode|encoded|encodedc|encodedco|encodedcom|encodedcomm|encodedcomma|encodedcomman|encodedcommand|encodedarguments|ea)\s+[a-z0-9+/]{8,}={0,2}")
});
static SQUASH1: Lazy<Regex> = Lazy::new(|| rx(r#"\s*([.+(),'"&|;\[\]{}$:=])\s*"#));
static SQUASH2: Lazy<Regex> = Lazy::new(|| rx(r#"['"+(),&{}\[\]$;|]"#));

static DECODERS: Lazy<Vec<(Regex, &'static str)>> = Lazy::new(|| {
    vec![
        (rx(r"frombase64|fromhexstring|frombase32"), "FromBase64 / FromHex decode"),
        (rx(r"(?:b64|b32|b32hex|b16|b85|a85|z85|b58|b91|b62|b36|b45)decode|urlsafe_b64decode|standard_b64decode|b58decode_check"), "base-N decode call"),
        (rx(r"a2b_(?:base64|hex|uu|qp|hqx|base32)|unhexlify|decodebytes|decodestring|bytes\W{0,3}fromhex|bytearray\W{0,3}fromhex|\.fromhex\W{0,3}\("), "binascii / fromhex decode"),
        (rx(r#"import\W{1,4}(?:base64|base58|base91|base45|base62|base36|binascii)\b|from\W{1,4}(?:base64|base58|base91|base45|binascii|codecs)\W{1,4}import|__import__\W{0,4}['"]?(?:base64|binascii|codecs|zlib|marshal)"#), "decoder import"),
        (rx(r#"codecs\W{0,4}(?:decode|getdecoder|lookup)|['"](?:base_?64|base_?32|hex|hex_codec|rot_?13|uu|uu_codec|zlib|bz2|quopri|base64_codec)['"]\W{0,6}\)\W{0,4}\.?decode|\.decode\W{0,3}['"](?:base_?64|hex|rot_?13|uu|zlib|bz2|quopri)['"]"#), "codecs decode"),
        (rx(r"(?:zlib|gzip|lzma|bz2)\W{0,3}decompress|marshal\W{0,3}loads|pickle\W{0,3}loads"), "compressed / marshalled payload"),
        (rx(r"certutil(?:\.exe)?\W{0,4}[-/](?:decode|decodehex|urlcache|encode)"), "certutil decode"),
        (rx(r"\b(?:base64|base32|basenc|base58|base91|base45)\b\W{0,4}(?:-[a-z]*d[a-z]*\b|--decode|--base\w*)"), "base-N --decode"),
        (rx(r"\bxxd\b[^|&;]{0,20}-r|\buudecode\b|\bbasenc\b"), "xxd / uudecode / basenc"),
        (rx(r"openssl\s+(?:enc\s+)?(?:-a\s+)?(?:-d\s+)?(?:-?base64|-a\b)|openssl\s+enc\s+-d"), "openssl decode"),
        (rx(r"data:[a-z0-9.+-]+/[a-z0-9.+-]+;base64,"), "base64 data URI"),
        (rx(r#"\batob\s*\(|buffer\W{0,3}from\W.{0,200}['"](?:base64|base64url|hex|latin1|binary)['"]|fromcharcode|\bunescape\s*\(|decodeuricomponent\s*\(\s*['"]%"#), "javascript decode"),
        (rx(r"convert\W{0,4}::\W{0,4}from|text\W{0,3}encoding\W{0,4}::|\.getstring\s*\(|\[char\[\]\]|-bxor\b|\[byte\[\]\]\s*\(?\s*0x"), "PowerShell decode"),
        (rx(r"(?:\[char\]\s*\(?\s*(?:0x)?[0-9a-f]{1,3}\s*\)?\W{0,6}){3,}|(?:char\(\s*\d{2,3}\s*\)\W{0,4}){4,}|(?:chr\(\s*\d{2,3}\s*\)\W{0,4}){4,}"), "char-code payload"),
        (rx(r"(?:^|\s)begin\s+[0-7]{3,4}\s+\S+"), "uuencode block"),
        (rx(r"<~[\s\S]{8,}?~>"), "ascii85 block"),
    ]
});

static SEQS: Lazy<Vec<(Regex, &'static str)>> = Lazy::new(|| {
    vec![
        (rx(r"(?:\\x[0-9a-f]{2}[\s,;]*){6,}"), "\\x hex escapes"),
        (rx(r"(?:\\u\{?[0-9a-f]{4,6}\}?[\s,;]*){4,}"), "\\u unicode escapes"),
        (rx(r"(?:\\[0-7]{3}[\s,;]*){6,}"), "octal escapes"),
        (rx(r"(?:%[0-9a-f]{2}){8,}"), "percent-encoded bytes"),
        (rx(r"(?:&#x?[0-9a-f]{2,6};){6,}"), "html character codes"),
        (rx(r"(?:\b0x[0-9a-f]{1,4}\b[\s,;]*){6,}"), "0x byte list"),
        (rx(r"(?:\b(?:3[2-9]|[4-9]\d|1[01]\d|12[0-6])\b\s*[,;]\s*){9,}\b\d{2,3}\b"), "decimal char codes"),
        (rx(r"(?:\b[01]{8}\b[\s,]*){6,}|\b[01]{48,}\b"), "binary (base2)"),
        (rx(r"(?:\b[0-7]{3}\b[\s,]+){9,}\b[0-7]{3}\b"), "octal bytes"),
    ]
});
static HEXPAIRS: Lazy<Regex> = Lazy::new(|| rx(r"(?:\b[0-9a-f]{2}\b[\s:,.-]+){11,}\b[0-9a-f]{2}\b"));
static TOKEN: Lazy<Regex> = Lazy::new(|| rx(r"[A-Za-z0-9+/=_-]{16,}"));
static PRINT_TOKEN: Lazy<Regex> = Lazy::new(|| rx(r"[\x21-\x7e]{20,}"));
static SPLIT: Lazy<Regex> = Lazy::new(|| rx(r"(?:[A-Za-z0-9+/_-]{3,}={0,2}(?:\s+|$)){3,}"));
static WORD: Lazy<Regex> = Lazy::new(|| full(r"[A-Z]?[a-z]+\d{0,4}|[A-Z]{2,}\d{0,4}|\d+|[a-z]{0,12}(?:[A-Z][a-z]{2,})+[A-Z]?\d{0,4}"));
static NATRUN: Lazy<fancy_regex::Regex> = Lazy::new(|| {
    fancy_regex::Regex::new(r"^(?:\d+|[a-z]+\d*|[A-Z]+\d*|[A-Z]?[a-z]+(?:[A-Z][a-z]+|[A-Z]{2,}(?![a-z]))*[A-Z]?\d*|[A-Z]{2,}[a-z]+[A-Z]?\d*|[a-z]+(?:[A-Z]+[a-z]*)+\d*)$").unwrap()
});

static RE_ALPHA_DIG: Lazy<Regex> = Lazy::new(|| full(r"[A-Za-z]+\d{0,4}"));
static RE_ALNUM: Lazy<Regex> = Lazy::new(|| full(r"[A-Za-z0-9]+"));
static RE_DIGIT: Lazy<Regex> = Lazy::new(|| rx(r"\d"));
static RE_LOWER_RUN: Lazy<Regex> = Lazy::new(|| rx(r"[a-z]+"));
static RE_SEG_SPLIT: Lazy<Regex> = Lazy::new(|| rx(r"[_/+.-]"));
static RE_HEX_ONECASE: Lazy<Regex> = Lazy::new(|| full(r"[0-9a-f]+|[0-9A-F]+"));
static RE_B32: Lazy<Regex> = Lazy::new(|| full(r"[A-Z2-7]+|[a-z2-7]+"));
static RE_B64CH: Lazy<Regex> = Lazy::new(|| full(r"[A-Za-z0-9+/_-]+"));
static RE_B36: Lazy<Regex> = Lazy::new(|| full(r"[a-z0-9]+|[A-Z0-9]+"));
static RE_ALNUM_RUN: Lazy<Regex> = Lazy::new(|| rx(r"[A-Za-z0-9]+"));
static RE_SIX_CASE: Lazy<Regex> = Lazy::new(|| rx(r"[a-z]{6,}|[A-Z]{6,}"));
static RE_WORDS: Lazy<Regex> = Lazy::new(|| rx(r"[^\W\d_]{2,}"));
static RE_B32CH: Lazy<Regex> = Lazy::new(|| full(r"[A-Za-z2-7]+"));
static RE_HEXCH: Lazy<Regex> = Lazy::new(|| full(r"[0-9a-fA-F]+"));
static RE_AF: Lazy<Regex> = Lazy::new(|| rx(r"[a-f]"));
static RE_LETTER: Lazy<Regex> = Lazy::new(|| rx(r"[A-Za-z]"));
static RE_ODD: Lazy<Regex> = Lazy::new(|| rx(r"[a-z][A-Z]|[+/]|=$"));

fn clen(s: &str) -> usize {
    s.chars().count()
}

fn py_isdigit(c: char) -> bool {
    c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric() && c.to_digit(10).is_some())
}

/// Python `str.isprintable` for one character (approximation of the Unicode categories).
fn py_printable(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    if c.is_control() || c.is_whitespace() {
        return false;
    }
    let u = c as u32;
    // Cf format characters, private use, unassigned specials
    !matches!(u, 0xad | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f | 0x180e | 0x200b..=0x200f | 0x202a..=0x202e
        | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb | 0xe000..=0xf8ff | 0xfffe | 0xffff)
}

fn enc_wordy(t: &str, digits: bool) -> bool {
    if !RE_ALPHA_DIG.is_match(t) {
        let ndig = t.chars().filter(|c| py_isdigit(*c)).count();
        if !digits || !RE_ALNUM.is_match(t) || ndig as f64 > 0.3 * clen(t) as f64 {
            return false;
        }
    }
    let letters = RE_DIGIT.replace_all(t, "").into_owned();
    let runs: Vec<&str> = RE_LOWER_RUN.find_iter(&letters).map(|m| m.as_str()).collect();
    if runs.is_empty() {
        return false;
    }
    let ups = letters.chars().filter(|c| c.is_uppercase()).count();
    let total: usize = runs.iter().map(|r| r.len()).sum();
    ups as f64 <= 0.5 * clen(&letters) as f64
        && total as f64 / runs.len() as f64 >= 2.5
        && runs.iter().filter(|r| r.len() == 1).count() <= 1
}

/// (upper, lower, digit, flip ratio, unique chars)
fn enc_shape(t: &str) -> (usize, usize, usize, f64, usize) {
    let (mut up, mut lo, mut dg, mut sw) = (0, 0, 0, 0);
    let mut prev = 0u8;
    let n = clen(t);
    for c in t.chars() {
        let k = if c.is_uppercase() { 1 } else if c.is_lowercase() { 2 } else if py_isdigit(c) { 3 } else { 4 };
        match k {
            1 => up += 1,
            2 => lo += 1,
            3 => dg += 1,
            _ => {}
        }
        if prev != 0 && k != prev {
            sw += 1;
        }
        prev = k;
    }
    let uniq = t.chars().collect::<HashSet<_>>().len();
    (up, lo, dg, sw as f64 / (n.saturating_sub(1)).max(1) as f64, uniq)
}

fn enc_blob(tok: &str, short: usize) -> Option<String> {
    let t = tok.trim_end_matches('=');
    let n = clen(t);
    if n < short.min(24) {
        return None;
    }
    let parts: Vec<&str> = t.split('-').collect();
    if parts.len() >= 4 && parts.iter().all(|g| (4..=12).contains(&clen(g))) {
        return None;
    }
    if enc_wordy(t, false) {
        return None;
    }
    let segs: Vec<&str> = RE_SEG_SPLIT.split(t).filter(|g| !g.is_empty()).collect();
    if !segs.is_empty() && segs.iter().all(|g| clen(g) <= 6 || WORD.is_match(g) || enc_wordy(g, segs.len() > 1)) {
        return None;
    }
    let (up, lo, dg, flip, uniq) = enc_shape(&t.replace(['_', '-'], ""));
    let need = 16.min(10.max((n as f64 * 0.55) as usize));
    if n >= short && RE_HEX_ONECASE.is_match(t) && dg >= 4 && up + lo >= 2 {
        return Some(format!("{n}-character hex (base16) blob"));
    }
    if RE_B32.is_match(t)
        && t.chars().filter(|c| "234567".contains(*c)).count() >= 3
        && uniq >= 10.min(need)
        && (n >= short.max(24) || tok.ends_with('='))
    {
        return Some(format!("{n}-character base32 blob"));
    }
    if n >= short
        && RE_B64CH.is_match(t)
        && uniq >= need
        && ((up >= 3 && lo >= 3 && flip >= 0.3) || (dg >= 3 && up + lo >= 8 && flip >= 0.4))
    {
        return Some(format!("{n}-character base64 / base58 / base62 blob"));
    }
    if n >= short && RE_B36.is_match(t) && dg >= 4 && up + lo >= 8 && uniq >= 14.min(need) && flip >= 0.33 {
        return Some(format!("{n}-character base36 blob"));
    }
    None
}

fn enc_codey(tok: &str) -> bool {
    let runs: Vec<&str> = RE_ALNUM_RUN.find_iter(tok).map(|m| m.as_str()).filter(|r| r.len() >= 3).collect();
    if runs.len() < 2 {
        return false;
    }
    let nat: Vec<&&str> = runs.iter().filter(|r| NATRUN.is_match(r).unwrap_or(false)).collect();
    let nl: usize = nat.iter().map(|r| r.len()).sum();
    let rl: usize = runs.iter().map(|r| r.len()).sum();
    nat.len() >= 2 && nl as f64 >= 0.85 * rl as f64
}

fn enc_b85(tok: &str, short: usize) -> Option<String> {
    let n = clen(tok);
    if n < short || enc_codey(tok) {
        return None;
    }
    if n < 40 && RE_SIX_CASE.is_match(tok) {
        return None;
    }
    let (up, lo, dg, flip, uniq) = enc_shape(tok);
    let punct: HashSet<char> = tok.chars().filter(|c| !c.is_alphanumeric()).collect();
    let ok = if n >= 40 {
        uniq >= 24 && up >= 3 && lo >= 3 && dg >= 3 && punct.len() >= 4 && flip >= 0.45
    } else {
        uniq >= 12.max((n as f64 * 0.6) as usize) && up >= 2 && lo >= 2 && dg >= 1 && punct.len() >= 3 && flip >= 0.55
    };
    ok.then(|| format!("{n}-character base85 blob"))
}

const MAGIC: &[(&[u8], &str)] = &[
    (b"\x89PNG", "a PNG image"), (b"\xff\xd8\xff", "a JPEG image"), (b"GIF8", "a GIF image"), (b"BM", "a BMP image"),
    (b"RIFF", "a RIFF/WEBP/WAV file"), (b"MZ", "a Windows program"), (b"\x7fELF", "a Linux program"), (b"PK\x03\x04", "a zip file"),
    (b"%PDF", "a PDF"), (b"\x1f\x8b", "gzip data"), (b"7z\xbc\xaf", "a 7z archive"), (b"Rar!", "a rar archive"),
    (b"BZh", "bzip2 data"), (b"\xfd7zXZ", "xz data"), (b"\x00\x00\x01\x00", "an icon"), (b"#!", "a script"),
    (b"\xca\xfe\xba\xbe", "a Java class"), (b"\x00asm", "WebAssembly"), (b"{\\rtf", "an RTF document"),
];

fn enc_texty(s: &str, min_len: usize) -> bool {
    let n = clen(s);
    if n < min_len {
        return false;
    }
    let printable = s.chars().filter(|c| py_printable(*c) || matches!(c, '\r' | '\n' | '\t')).count();
    let letters = s.chars().filter(|c| c.is_alphabetic()).count();
    if (printable as f64) < 0.92 * n as f64 || (letters as f64) < 3f64.max(0.3 * n as f64) {
        return false;
    }
    let words: Vec<&str> = RE_WORDS.find_iter(s).map(|m| m.as_str()).collect();
    !words.is_empty() && words.iter().map(|w| clen(w)).sum::<usize>() as f64 >= 0.3 * n as f64
}

fn zlib_ok(b: &[u8]) -> bool {
    let mut d = flate2::Decompress::new(true);
    let mut out = [0u8; 64];
    d.decompress(b, &mut out, flate2::FlushDecompress::None).is_ok()
}

fn enc_meaning(b: &[u8], min_text: usize) -> Option<&'static str> {
    if b.len() < 4 {
        return None;
    }
    for (sig, what) in MAGIC {
        if b.starts_with(sig) && (sig.len() >= 3 || b.len() >= 16) {
            return Some(what);
        }
    }
    if b.len() >= 6 && b[0] == 0x78 && matches!(b[1], 0x01 | 0x5e | 0x9c | 0xda) && zlib_ok(b) {
        return Some("zlib data");
    }
    if let Ok(txt) = std::str::from_utf8(b) {
        if enc_texty(txt, min_text) {
            return Some("text");
        }
    }
    if b.len() % 2 == 0 {
        let zeros = b.iter().skip(1).step_by(2).filter(|x| **x == 0).count();
        if zeros as f64 >= 0.6 * (b.len() / 2) as f64 {
            let u: Vec<u16> = b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            if let Ok(txt) = String::from_utf16(&u) {
                if enc_texty(&txt, min_text) {
                    return Some("UTF-16 text");
                }
            }
        }
    }
    None
}

static B64: Lazy<GeneralPurpose> = Lazy::new(|| {
    GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(DecodePaddingMode::Indifferent),
    )
});

fn b32decode(s: &str) -> Option<Vec<u8>> {
    // s is uppercase, padded to a multiple of 8 with '='
    let core = s.trim_end_matches('=');
    let pad = s.len() - core.len();
    if s.len() % 8 != 0 || !matches!(pad, 0 | 1 | 3 | 4 | 6) {
        return None;
    }
    let mut bits: u64 = 0;
    let mut nb = 0;
    let mut out = Vec::new();
    for c in core.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'2'..=b'7' => c - b'2' + 26,
            _ => return None,
        } as u64;
        bits = (bits << 5) | v;
        nb += 5;
        if nb >= 8 {
            nb -= 8;
            out.push((bits >> nb) as u8);
            bits &= (1 << nb) - 1;
        }
    }
    Some(out)
}

const B85_ALPHA: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!#$%&()*+-;<=>?@^_`{|}~";

fn b85decode(s: &str) -> Option<Vec<u8>> {
    let mut idx = [255u8; 256];
    for (i, c) in B85_ALPHA.iter().enumerate() {
        idx[*c as usize] = i as u8;
    }
    let b = s.as_bytes();
    let padding = (5 - b.len() % 5) % 5;
    let mut data = b.to_vec();
    data.extend(std::iter::repeat(b'~').take(padding));
    let mut out = Vec::new();
    for chunk in data.chunks(5) {
        let mut acc: u64 = 0;
        for c in chunk {
            let v = idx[*c as usize];
            if v == 255 {
                return None;
            }
            acc = acc * 85 + v as u64;
        }
        if acc > u32::MAX as u64 {
            return None;
        }
        out.extend_from_slice(&(acc as u32).to_be_bytes());
    }
    out.truncate(out.len() - padding);
    Some(out)
}

fn a85decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut cur: Vec<u8> = Vec::new();
    for c in s.bytes() {
        if (b'!'..=b'u').contains(&c) {
            cur.push(c);
            if cur.len() == 5 {
                let mut acc: u64 = 0;
                for x in &cur {
                    acc = acc * 85 + (x - 33) as u64;
                }
                if acc > u32::MAX as u64 {
                    return None;
                }
                out.extend_from_slice(&(acc as u32).to_be_bytes());
                cur.clear();
            }
        } else if c == b'z' {
            if !cur.is_empty() {
                return None;
            }
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else if b" \t\n\r\x0b".contains(&c) {
            continue;
        } else {
            return None;
        }
    }
    if !cur.is_empty() {
        let padding = 5 - cur.len();
        cur.extend(std::iter::repeat(b'u').take(padding));
        let mut acc: u64 = 0;
        for x in &cur {
            acc = acc * 85 + (x - 33) as u64;
        }
        if acc > u32::MAX as u64 {
            return None;
        }
        out.extend_from_slice(&(acc as u32).to_be_bytes()[..4 - padding]);
    }
    Some(out)
}

/// Big-integer base conversion (Python `int` -> `to_bytes`).
fn enc_int_bytes(tok: &str, alphabet: &str) -> Option<Vec<u8>> {
    let base = alphabet.len() as u32;
    let mut n: Vec<u8> = Vec::new(); // big-endian, no leading zeros
    for ch in tok.chars() {
        let i = alphabet.find(ch)? as u32;
        let mut carry = i;
        for byte in n.iter_mut().rev() {
            let v = *byte as u32 * base + carry;
            *byte = (v & 0xff) as u8;
            carry = v >> 8;
        }
        while carry > 0 {
            n.insert(0, (carry & 0xff) as u8);
            carry >>= 8;
        }
    }
    Some(n)
}

const B58: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const B62: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn py_isupper(s: &str) -> bool {
    s.chars().any(|c| c.is_uppercase() || c.is_lowercase()) && !s.chars().any(|c| c.is_lowercase())
}
fn py_islower(s: &str) -> bool {
    s.chars().any(|c| c.is_uppercase() || c.is_lowercase()) && !s.chars().any(|c| c.is_uppercase())
}

fn enc_decodings(tok: &str) -> Vec<(&'static str, Vec<u8>)> {
    let t = tok.trim();
    let core = t.trim_end_matches('=');
    let mut out = Vec::new();
    if clen(core) < 8 {
        return out;
    }
    if RE_B64CH.is_match(core) && core.len() % 4 != 1 {
        let s = core.replace('-', "+").replace('_', "/");
        let padded = format!("{s}{}", "=".repeat((4 - s.len() % 4) % 4));
        if let Ok(b) = B64.decode(padded) {
            out.push(("base64", b));
        }
    }
    if RE_B32CH.is_match(core) && (py_isupper(core) || py_islower(core)) {
        let s = core.to_uppercase();
        let padded = format!("{s}{}", "=".repeat((8 - s.len() % 8) % 8));
        if let Some(b) = b32decode(&padded) {
            out.push(("base32", b));
        }
    }
    if RE_HEXCH.is_match(core) && core.len() % 2 == 0 {
        let b: Vec<u8> = (0..core.len()).step_by(2).map(|i| u8::from_str_radix(&core[i..i + 2], 16).unwrap()).collect();
        out.push(("hex", b));
    }
    if t.is_ascii() {
        if let Some(b) = b85decode(t) {
            out.push(("base85", b));
        }
        if let Some(b) = a85decode(t.trim_matches(|c| c == '<' || c == '~' || c == '>')) {
            out.push(("ascii85", b));
        }
    }
    if clen(core) >= 11 {
        for (name, alpha) in [("base58", B58), ("base62", B62)] {
            if let Some(b) = enc_int_bytes(core, alpha) {
                if !b.is_empty() {
                    out.push((name, b));
                }
            }
        }
        if RE_B36.is_match(core) {
            if let Some(b) = enc_int_bytes(&core.to_lowercase(), "0123456789abcdefghijklmnopqrstuvwxyz") {
                if !b.is_empty() {
                    out.push(("base36", b));
                }
            }
        }
    }
    out
}

fn enc_confirm(tok: &str, why: &str) -> Option<String> {
    let weak = ["base58", "base62", "base36"];
    for (name, b) in enc_decodings(tok) {
        let w = weak.contains(&name);
        if let Some(m) = enc_meaning(&b, if w { 10 } else { 6 }) {
            if !(w && m == "text" && b.len() < 10) {
                return Some(format!("{why} that decodes ({name}) to {m}"));
            }
        }
    }
    let n = clen(tok);
    (n >= 200).then(|| format!("{why} ({n} characters of raw data)"))
}

static SEQ_X: Lazy<Regex> = Lazy::new(|| rx(r"\\x([0-9a-f]{2})"));
static SEQ_U: Lazy<Regex> = Lazy::new(|| rx(r"\\u\{?([0-9a-f]{4,6})"));
static SEQ_O: Lazy<Regex> = Lazy::new(|| rx(r"\\([0-7]{3})"));
static SEQ_0X: Lazy<Regex> = Lazy::new(|| rx(r"0x([0-9a-f]{1,4})"));
static SEQ_DEC: Lazy<Regex> = Lazy::new(|| rx(r"\d{2,3}"));
static SEQ_O3: Lazy<Regex> = Lazy::new(|| rx(r"[0-7]{3}"));
static SEQ_H2: Lazy<Regex> = Lazy::new(|| rx(r"[0-9a-f]{2}"));

fn unquote_to_bytes(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
            let v = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap(), 16).unwrap();
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn enc_seq_bytes(kind: &str, text: &str) -> Vec<u8> {
    let caps = |r: &Regex| -> Vec<String> { r.captures_iter(text).map(|c| c[1].to_string()).collect() };
    if kind.starts_with("\\x") {
        return caps(&SEQ_X).iter().map(|h| u8::from_str_radix(h, 16).unwrap()).collect();
    }
    if kind.starts_with("\\u") {
        let mut s = String::new();
        for h in caps(&SEQ_U) {
            let v = u32::from_str_radix(&h, 16).unwrap();
            if v > 0x10FFFF {
                return vec![];
            }
            s.push(char::from_u32(v).unwrap_or('?'));
        }
        return s.into_bytes();
    }
    match kind {
        "octal escapes" => caps(&SEQ_O).iter().map(|o| (u32::from_str_radix(o, 8).unwrap() & 0xff) as u8).collect(),
        "percent-encoded bytes" => {
            let b = unquote_to_bytes(text);
            let ascii = b.iter().filter(|x| **x < 0x80).count();
            if ascii as f64 >= 0.6 * b.len() as f64 { b } else { vec![] }
        }
        "html character codes" => html_escape::decode_html_entities(text).into_owned().into_bytes(),
        "0x byte list" => {
            let vals: Vec<u32> = caps(&SEQ_0X).iter().map(|h| u32::from_str_radix(h, 16).unwrap()).collect();
            if vals.iter().all(|v| *v < 256) { vals.into_iter().map(|v| v as u8).collect() } else { vec![] }
        }
        "decimal char codes" => SEQ_DEC
            .find_iter(text)
            .filter_map(|m| m.as_str().parse::<u32>().ok())
            .filter(|v| *v < 256)
            .map(|v| v as u8)
            .collect(),
        k if k.starts_with("binary") => {
            let bits: String = text.chars().filter(|c| *c == '0' || *c == '1').collect();
            let n = bits.len();
            if n < 8 {
                return vec![];
            }
            (0..n - 7).step_by(8).map(|i| u8::from_str_radix(&bits[i..i + 8], 2).unwrap()).collect()
        }
        "octal bytes" => SEQ_O3.find_iter(text).map(|m| (u32::from_str_radix(m.as_str(), 8).unwrap() & 0xff) as u8).collect(),
        "spaced hex bytes" => SEQ_H2.find_iter(text).map(|m| u8::from_str_radix(m.as_str(), 16).unwrap()).collect(),
        _ => vec![],
    }
}

/// Why `text` looks like an encoded payload, or `None`. Port of `_enc_scan`.
pub fn enc_scan(text: &str, chat: bool) -> Option<String> {
    if clen(text) < 8 {
        return None;
    }
    let norm: String = text.nfkc().collect();
    let keep = ZW.replace_all(&norm, "").into_owned();
    let norm = keep.replace(['^', '`'], "");
    let low = norm.to_lowercase();
    let squash = SQUASH2.replace_all(&SQUASH1.replace_all(&low, "$1"), "").into_owned();
    if PS_HOST.is_match(&low) || PS_HOST.is_match(&squash) {
        let unq = format!(" {}", low.replace(['\'', '"'], ""));
        if PS_ENC.is_match(&unq) {
            return Some("PowerShell -EncodedCommand".into());
        }
    }
    for (r, why) in DECODERS.iter() {
        if r.is_match(&low) || r.is_match(&squash) {
            return Some(why.to_string());
        }
    }
    let body = if chat { URL.replace_all(&norm, " ").into_owned() } else { norm.clone() };
    let blow = body.to_lowercase();
    for (r, why) in SEQS.iter() {
        for m in r.find_iter(&blow) {
            if let Some(what) = enc_meaning(&enc_seq_bytes(why, m.as_str()), 5) {
                return Some(format!("{why} that decode to {what}"));
            }
        }
    }
    if let Some(m) = HEXPAIRS.find(&blow) {
        let s = m.as_str();
        if s.chars().filter(|c| c.is_ascii_digit()).count() >= 6 && RE_AF.is_match(s) {
            if let Some(what) = enc_meaning(&enc_seq_bytes("spaced hex bytes", s), 5) {
                return Some(format!("spaced hex bytes that decode to {what}"));
            }
        }
    }
    let cmd = !chat && norm.trim_start().starts_with(['!', '/', '.']);
    let short = if cmd { 16 } else { 32 };
    let urls: Vec<&str> = URL.find_iter(&body).map(|m| m.as_str()).collect();
    let parts = [(URL.replace_all(&body, " ").into_owned(), short), (urls.join(" "), 32)];
    for (part, lim) in &parts {
        for m in TOKEN.find_iter(part) {
            let a = m.as_str();
            let b = a.trim_matches(|c| c == '_' || c == '-');
            let toks: Vec<&str> = if a == b { vec![a] } else { vec![a, b] };
            for tok in toks {
                let why = enc_blob(tok, *lim).or_else(|| if clen(tok) >= 12 { enc_blob(tok, 8) } else { None });
                if let Some(w) = why {
                    if let Some(c) = enc_confirm(tok, &w) {
                        return Some(c);
                    }
                }
            }
        }
    }
    let keep_nourl = URL.replace_all(&keep, " ").into_owned();
    for m in PRINT_TOKEN.find_iter(&keep_nourl) {
        let tok = m.as_str();
        if cmd && tok.starts_with('!') && tok[1..].chars().all(|c| c.is_alphanumeric()) && tok.len() > 1 {
            continue;
        }
        if let Some(w) = enc_b85(tok, if cmd { 20 } else { 40 }) {
            if let Some(c) = enc_confirm(tok, &w) {
                return Some(c);
            }
        }
    }
    for m in SPLIT.find_iter(&body) {
        let toks: Vec<&str> = m.as_str().split_whitespace().collect();
        let odd = toks
            .iter()
            .filter(|tk| (RE_DIGIT.is_match(tk) && RE_LETTER.is_match(tk)) || RE_ODD.is_match(tk))
            .count();
        if odd * 10 >= toks.len() * 6 {
            let end = 3.min(1.max(toks.len() as isize - 2) as usize);
            for start in 0..end {
                let joined: String = toks[start.min(toks.len())..].concat();
                if let Some(w) = enc_blob(&joined, short.max(24)) {
                    if let Some(c) = enc_confirm(&joined, &w.replace("blob", "blob split with spaces")) {
                        return Some(c);
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------- offenders
fn now_f() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Offense {
    #[serde(default)]
    pub t: f64,
    #[serde(default)]
    pub until: f64,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub msg: String,
}

/// Port of `OffenderList(dict)`: users blocked by the encoding filter.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OffenderList(pub HashMap<String, Offense>);

impl OffenderList {
    pub fn add(&mut self, user: &str, why: &str, msg: &str, minutes: f64) {
        let now = now_f();
        self.0.insert(
            user.to_lowercase(),
            Offense {
                t: now,
                until: if minutes != 0.0 { now + minutes * 60.0 } else { 0.0 },
                why: why.chars().take(200).collect(),
                msg: msg.chars().take(400).collect(),
            },
        );
    }
    pub fn discard(&mut self, user: &str) {
        self.0.remove(&user.to_lowercase());
    }
    pub fn blocked(&mut self, user: &str) -> bool {
        let k = user.to_lowercase();
        match self.0.get(&k) {
            None => false,
            Some(e) if e.until != 0.0 && now_f() >= e.until => {
                self.0.remove(&k);
                false
            }
            Some(_) => true,
        }
    }
    pub fn expire(&mut self) -> Vec<String> {
        let users: Vec<String> = self.0.keys().cloned().collect();
        users.into_iter().filter(|u| !self.blocked(u)).collect()
    }
}

/// Port of `_RecentIds`: a bounded set of recently seen message ids.
pub struct RecentIds {
    set: HashSet<String>,
    order: VecDeque<String>,
    cap: usize,
}

impl RecentIds {
    pub fn new(cap: usize) -> Self {
        Self { set: HashSet::new(), order: VecDeque::new(), cap }
    }
    pub fn add(&mut self, x: &str) {
        if self.set.contains(x) {
            return;
        }
        self.set.insert(x.to_string());
        self.order.push_back(x.to_string());
        while self.order.len() > self.cap {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
    }
    pub fn contains(&self, x: &str) -> bool {
        self.set.contains(x)
    }
    pub fn len(&self) -> usize {
        self.set.len()
    }
    pub fn clear(&mut self) {
        self.set.clear();
        self.order.clear();
    }
}

/// Port of `normalize_payload`: lowercase, undo leetspeak, keep a-z, squash repeats.
pub fn normalize_payload(text: &str) -> String {
    let mut res = String::new();
    let mut last: Option<char> = None;
    for ch in text.to_lowercase().chars() {
        let ch = match ch {
            '0' => 'o', '1' => 'i', '2' => 'z', '3' => 'e', '4' => 'a', '5' => 's', '6' => 'g', '7' => 't', '8' => 'b',
            '9' => 'g', '@' => 'a', '$' => 's', '!' => 'i', '|' => 'i', '+' => 't',
            c => c,
        };
        if ch.is_ascii_lowercase() && last != Some(ch) {
            res.push(ch);
            last = Some(ch);
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        assert_eq!(enc_scan("hello world this is a normal message", false), None);
        assert_eq!(
            enc_scan("!type aGVsbG8gd29ybGQgdGhpcyBpcyBhIHRlc3Q=", false).as_deref(),
            Some("35-character base64 / base58 / base62 blob that decodes (base64) to text")
        );
        assert_eq!(normalize_payload("Sh00tDown"), "shotdown");
    }

    /// Compares against outputs produced by the original Python filter
    /// (tests/enc_parity.json, generated by tests/gen_enc_parity.py).
    #[test]
    fn python_parity() {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/enc_parity.json");
        let Ok(s) = std::fs::read_to_string(p) else { return };
        let cases: Vec<(String, bool, Option<String>)> = serde_json::from_str(&s).unwrap();
        let mut bad = Vec::new();
        for (text, chat, want) in &cases {
            let got = enc_scan(text, *chat);
            if got != *want {
                bad.push(format!("{text:?} chat={chat}: want {want:?} got {got:?}"));
            }
        }
        assert!(bad.is_empty(), "{} of {} differ:\n{}", bad.len(), cases.len(), bad.join("\n"));
    }
}
