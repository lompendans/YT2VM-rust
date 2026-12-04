//! VirtualBox keyboard + mouse through VirtualBox's COM API. Port of _wincom_connect,
//! _ensure_com_session, _teardown_com_session, _raw_put, _send_scancodes (COM path),
//! _mouse_api, _mouse_flag, _mouse_caps, _vb_screen, _mouse_pos, _mouse_reconnect,
//! _mouse_unavailable, _mouse_send, _mouse_event, _mouse_abs, _mouse_click, _mouse_drag.
//!
//! yt2vm.py tries pywin32 (native COM) first and falls back to the pyvbox / vboxapi
//! Python bindings, then to VBoxManage. The Rust port talks native COM directly on
//! Windows (late-bound IDispatch, same calls as win32com.client.Dispatch). Elsewhere
//! there are no COM bindings, so input goes through VBoxManage (cli_input mode) and
//! the mouse is unavailable, like yt2vm.py when its bindings are missing.

use crate::app::App;
use crate::logging::{console_log, dbg, dbg_err, plog, trace};
use crate::state::now_f;
use crate::vbox;
use once_cell::sync::Lazy;
use parking_lot::ReentrantMutex;
use std::time::Duration;

#[cfg(windows)]
mod disp {
    //! Minimal late-bound IDispatch helper (what win32com.client.Dispatch does).
    use windows::core::{BSTR, GUID, PCWSTR, VARIANT};
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Ole::*;
    use windows::Win32::System::Variant::*;

    pub struct Disp(pub IDispatch);
    // VirtualBox objects are out-of-process proxies in the MTA; they can be used from any MTA thread.
    unsafe impl Send for Disp {}
    unsafe impl Sync for Disp {}

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct RawVariant {
        vt: u16,
        r1: u16,
        r2: u16,
        r3: u16,
        val: u64,
        #[cfg(target_pointer_width = "64")]
        extra: u64,
    }

    thread_local!(static INIT: () = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    });

    pub fn init() {
        INIT.with(|_| {});
    }

    fn raw(v: &VARIANT) -> RawVariant {
        unsafe { *(v as *const VARIANT as *const RawVariant) }
    }

    fn from_raw(r: RawVariant) -> VARIANT {
        assert_eq!(std::mem::size_of::<RawVariant>(), std::mem::size_of::<VARIANT>());
        unsafe { std::mem::transmute::<RawVariant, VARIANT>(r) }
    }

    /// A VT_ARRAY|VT_I4 variant (the SAFEARRAY of LONG that PutScancodes wants).
    pub fn i32_array(vals: &[i32]) -> VARIANT {
        unsafe {
            let sa = SafeArrayCreateVector(VT_I4, 0, vals.len() as u32);
            let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
            if SafeArrayAccessData(sa, &mut p).is_ok() {
                std::ptr::copy_nonoverlapping(vals.as_ptr(), p as *mut i32, vals.len());
                let _ = SafeArrayUnaccessData(sa);
            }
            from_raw(RawVariant { vt: (VT_ARRAY.0 | VT_I4.0) as u16, r1: 0, r2: 0, r3: 0, val: sa as u64, #[cfg(target_pointer_width = "64")] extra: 0 })
        }
    }

    /// A VT_BYREF|VT_I4 out parameter pointing at `slot`.
    pub fn i32_out(slot: &mut i32) -> VARIANT {
        from_raw(RawVariant { vt: (VT_BYREF.0 | VT_I4.0) as u16, r1: 0, r2: 0, r3: 0, val: slot as *mut i32 as u64, #[cfg(target_pointer_width = "64")] extra: 0 })
    }

    pub fn to_disp(v: &VARIANT) -> Option<Disp> {
        let r = raw(v);
        if (r.vt == VT_DISPATCH.0 || r.vt == VT_UNKNOWN.0) && r.val != 0 {
            unsafe {
                let unk: &windows::core::IUnknown = std::mem::transmute(&(r.val as *mut core::ffi::c_void));
                return windows::core::Interface::cast::<IDispatch>(unk).ok().map(Disp);
            }
        }
        None
    }

    pub fn to_bool(v: &VARIANT) -> Option<bool> {
        bool::try_from(v).ok()
    }

    fn com_err(e: windows::core::Error, ex: &EXCEPINFO) -> String {
        let desc = ex.bstrDescription.to_string();
        let code = e.code().0;
        if desc.is_empty() {
            format!("({code}, '{}')", e.message())
        } else {
            format!("({code}, 'OLE error {:#x}', {desc})", code as u32)
        }
    }

    impl Disp {
        pub fn create(progid: &str) -> Result<Disp, String> {
            init();
            unsafe {
                let w: Vec<u16> = progid.encode_utf16().chain(std::iter::once(0)).collect();
                let clsid: GUID = CLSIDFromProgID(PCWSTR(w.as_ptr())).map_err(|e| format!("Invalid class string ({}): {}", e.code().0, e.message()))?;
                let d: IDispatch = CoCreateInstance(&clsid, None, CLSCTX_ALL).map_err(|e| format!("({}, '{}')", e.code().0, e.message()))?;
                Ok(Disp(d))
            }
        }

        fn id(&self, name: &str) -> Result<i32, String> {
            let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let names = [PCWSTR(w.as_ptr())];
            let mut id = 0i32;
            unsafe { self.0.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0, &mut id) }.map_err(|e| format!("<unknown>.{name}: no attribute ({})", e.message()))?;
            Ok(id)
        }

        fn invoke(&self, name: &str, flags: DISPATCH_FLAGS, args: Vec<VARIANT>) -> Result<VARIANT, String> {
            init();
            let id = self.id(name)?;
            // IDispatch wants arguments in reverse order
            let mut args: Vec<VARIANT> = args.into_iter().rev().collect();
            let mut named = DISPID_PROPERTYPUT;
            let put = flags == DISPATCH_PROPERTYPUT;
            let params = DISPPARAMS {
                rgvarg: if args.is_empty() { std::ptr::null_mut() } else { args.as_mut_ptr() },
                rgdispidNamedArgs: if put { &mut named } else { std::ptr::null_mut() },
                cArgs: args.len() as u32,
                cNamedArgs: put as u32,
            };
            let mut result = VARIANT::default();
            let mut ex = EXCEPINFO::default();
            let r = unsafe { self.0.Invoke(id, &GUID::zeroed(), 0, flags, &params, Some(&mut result), Some(&mut ex), None) };
            r.map_err(|e| com_err(e, &ex))?;
            Ok(result)
        }

        pub fn get(&self, name: &str) -> Result<VARIANT, String> {
            self.invoke(name, DISPATCH_PROPERTYGET, vec![])
        }

        pub fn get_disp(&self, name: &str) -> Result<Option<Disp>, String> {
            Ok(to_disp(&self.get(name)?))
        }

        pub fn call(&self, name: &str, args: Vec<VARIANT>) -> Result<VARIANT, String> {
            self.invoke(name, DISPATCH_METHOD, args)
        }

        pub fn as_variant(&self) -> VARIANT {
            VARIANT::from(windows::core::Interface::cast::<windows::core::IUnknown>(&self.0).unwrap())
        }
    }

    pub fn bstr(s: &str) -> VARIANT {
        VARIANT::from(BSTR::from(s))
    }
}

/// The live COM objects (Python: win_vbox, win_session, shared_kb, shared_mouse, com_mode).
#[derive(Default)]
pub struct ComState {
    #[cfg(windows)]
    vbox: Option<disp::Disp>,
    #[cfg(windows)]
    session: Option<disp::Disp>,
    #[cfg(windows)]
    kb: Option<disp::Disp>,
    #[cfg(windows)]
    mouse: Option<disp::Disp>,
    pub com_mode: String,
    pub cli_input: bool,
    pub binding_broken: bool,
    pub com_input_fails: u32,
    pub wincom_announced: bool,
    pub wincom_warned: bool,
    pub last_wincom_err_t: f64,
    pub last_com_err_t: f64,
    pub lock_recovering: bool,
    pub mouse_caps: Option<(f64, Option<bool>, Option<bool>)>,
    pub screen: Option<(f64, (i64, i64))>,
    pub mpos: Option<(i64, i64)>,
    pub mouse_reconnect_t: f64,
    pub mouse_warn_t: f64,
    pub mouse_ok_t: f64,
    pub queue_drops: u32,
    pub last_qwarn: f64,
}

/// Python `self.input_lock` (an RLock) plus the state it guards.
pub static COM: Lazy<ReentrantMutex<std::cell::RefCell<ComState>>> =
    Lazy::new(|| ReentrantMutex::new(std::cell::RefCell::new(ComState { cli_input: !cfg!(windows), ..Default::default() })));

fn with<R>(f: impl FnOnce(&mut ComState) -> R) -> R {
    let g = COM.lock();
    let mut s = g.borrow_mut();
    f(&mut s)
}

/// Unlock the session and drop keyboard/mouse (Python _teardown_com_session).
pub fn teardown() {
    let g = COM.lock();
    #[cfg(windows)]
    {
        let sess = {
            let mut s = g.borrow_mut();
            s.kb = None;
            s.mouse = None;
            s.session.take()
        };
        if let Some(sess) = sess {
            if let Err(e) = sess.call("UnlockMachine", vec![]) {
                trace("ChatPlaysApp._teardown_com_session", &e);
            }
            g.borrow_mut().com_mode.clear();
        }
    }
    drop(g);
}

/// Python `self.vbox = virtualbox.VirtualBox()` after VBoxSVC was killed.
pub fn reconnect_global() -> Result<(), String> {
    #[cfg(windows)]
    {
        let v = disp::Disp::create("VirtualBox.VirtualBox")?;
        with(|s| s.vbox = Some(v));
    }
    Ok(())
}

pub fn has_keyboard() -> bool {
    #[cfg(windows)]
    {
        return with(|s| s.kb.is_some());
    }
    #[allow(unreachable_code)]
    false
}

pub fn cli_input() -> bool {
    with(|s| s.cli_input)
}

/// Forget cached mouse capabilities / screen size / pointer position (switch_backend).
pub fn reset_mouse_cache() {
    with(|s| {
        s.mouse_caps = None;
        s.mpos = None;
        s.screen = None;
    });
}

fn queue_full(e: &str) -> bool {
    let l = e.to_lowercase();
    l.contains("verr_pdm_no_queue_items") || l.contains("no_queue") || l.contains("could not send all scan codes") || l.contains("-2135228411")
}

/// Mouse send outcome (Python raises _MouseNeedsAbsolute for one case).
enum MouseErr {
    NeedsAbsolute,
    Other(String),
}

impl App {
    /// Connect keyboard + mouse through VirtualBox's native COM API.
    pub fn wincom_connect(&self) -> bool {
        #[cfg(not(windows))]
        {
            false
        }
        #[cfg(windows)]
        {
            let _g = COM.lock();
            if let Some(old) = with(|s| s.session.take()) {
                if let Err(e) = old.call("UnlockMachine", vec![]) {
                    trace("ChatPlaysApp._wincom_connect", &e);
                }
            }
            let r = (|| -> Result<(), String> {
                let vbox = disp::Disp::create("VirtualBox.VirtualBox")?;
                let session = disp::Disp::create("VirtualBox.Session")?;
                let machine = disp::to_disp(&vbox.call("FindMachine", vec![disp::bstr(&vbox::vm_name())])?).ok_or("FindMachine returned nothing")?;
                with(|s| s.session = None);
                machine.call("LockMachine", vec![session.as_variant(), windows::core::VARIANT::from(1i32)])?;
                let console = session.get_disp("Console").map_err(|e| format!("console not ready {e}"))?.ok_or("console not ready")?;
                let kb = console.get_disp("Keyboard")?;
                let mouse = console.get_disp("Mouse")?;
                let (Some(kb), Some(mouse)) = (kb, mouse) else {
                    let _ = session.call("UnlockMachine", vec![]);
                    return Err("keyboard/mouse not ready".into());
                };
                let announce = with(|s| {
                    s.vbox = Some(vbox);
                    s.session = Some(session);
                    s.kb = Some(kb);
                    s.mouse = Some(mouse);
                    s.com_mode = "wincom".into();
                    s.cli_input = false;
                    s.binding_broken = false;
                    s.com_input_fails = 0;
                    let a = !s.wincom_announced;
                    s.wincom_announced = true;
                    a
                });
                {
                    let mut st = self.st.lock();
                    st.efail_count = 0;
                    st.last_com_rebuild_time = now_f();
                }
                dbg("com", "native COM connected (keyboard+mouse live)");
                if announce {
                    console_log("SYSTEM", "using VirtualBox native COM - always matches your installed VirtualBox.");
                    self.log("[system]", "connected via virtualbox native com. keyboard + mouse active.", "sysmsg");
                }
                Ok(())
            })();
            match r {
                Ok(()) => true,
                Err(e) => {
                    if let Some(s) = with(|s| s.session.take()) {
                        let _ = s.call("UnlockMachine", vec![]);
                    }
                    let l = e.to_lowercase();
                    if !(l.contains("not ready") || l.contains("0x80bb0007") || l.contains("invalid") || l.contains("locked")) {
                        let show = with(|s| {
                            if now_f() - s.last_wincom_err_t > 10.0 {
                                s.last_wincom_err_t = now_f();
                                true
                            } else {
                                false
                            }
                        });
                        if show {
                            console_log("ERROR", &format!("native com connect failed: {e}"));
                        }
                    }
                    // No VirtualBox COM server at all (class not registered): use VBoxManage like
                    // yt2vm.py does when its bindings are missing.
                    if l.contains("invalid class string") || l.contains("-2147221005") || l.contains("-2147221164") {
                        let first = with(|s| {
                            let f = !s.cli_input;
                            s.cli_input = true;
                            s.binding_broken = true;
                            f
                        });
                        if first {
                            console_log("SYSTEM", "VirtualBox COM is not available - falling back to VBoxManage CLI for keyboard (mouse needs the COM API).");
                        }
                    }
                    false
                }
            }
        }
    }

    /// Make sure the COM keyboard + mouse session exists (rebuilds when force_session_refresh is set).
    pub fn ensure_com_session(&self) -> bool {
        let _g = COM.lock();
        let refresh = self.st.lock().force_session_refresh;
        #[cfg(windows)]
        if with(|s| s.kb.is_some() && s.mouse.is_some()) && !refresh {
            return true;
        }
        if self.st.lock().backend == "vmware" {
            return false;
        }
        dbg("com", "building input session");
        self.st.lock().force_session_refresh = false;
        let _ = refresh;
        if cfg!(windows) && self.wincom_connect() {
            return true;
        }
        // The Python fallbacks (pyvbox, vboxapi) don't exist in Rust; report why and use CLI.
        if !self.vm_is_running() {
            return false;
        }
        let first = with(|s| {
            let f = !s.cli_input && s.binding_broken;
            f
        });
        if first {
            with(|s| s.cli_input = true);
        }
        false
    }

    /// Python _send_scancodes: COM PutScancodes in chunks of 12 with back-off, or VBoxManage.
    pub fn send_scancodes_com(&self, seq: &[u32]) -> Result<(), String> {
        if seq.is_empty() {
            return Ok(());
        }
        if cli_input() {
            self.cli_put_scancodes(seq);
            return Ok(());
        }
        #[cfg(not(windows))]
        {
            self.cli_put_scancodes(seq);
            Ok(())
        }
        #[cfg(windows)]
        {
            let _g = COM.lock();
            let has_kb = with(|s| s.kb.is_some());
            if !has_kb {
                if with(|s| s.binding_broken) {
                    self.cli_put_scancodes(seq);
                }
                return Ok(());
            }
            let seq: Vec<i32> = seq.iter().map(|b| *b as i32).collect();
            let mut chunk_n = 12usize;
            let mut i = 0;
            let r = (|| -> Result<(), String> {
                while i < seq.len() {
                    let mut chunk: Vec<i32> = seq[i..(i + chunk_n).min(seq.len())].to_vec();
                    let mut sent = false;
                    for attempt in 0..14 {
                        let res = with(|s| s.kb.as_ref().map(|kb| kb.call("PutScancodes", vec![disp::i32_array(&chunk)])));
                        match res {
                            None => return Err("'NoneType' object has no attribute 'PutScancodes'".into()),
                            Some(Ok(_)) => {
                                sent = true;
                                break;
                            }
                            Some(Err(e)) if queue_full(&e) => {
                                std::thread::sleep(Duration::from_secs_f64(0.04 + attempt as f64 * 0.03));
                                if attempt >= 6 && chunk_n > 4 {
                                    chunk_n = 4;
                                    chunk.truncate(4);
                                }
                            }
                            Some(Err(e)) => return Err(e),
                        }
                    }
                    if !sent {
                        let warn = with(|s| {
                            s.queue_drops += 1;
                            if now_f() - s.last_qwarn > 10.0 {
                                s.last_qwarn = now_f();
                                true
                            } else {
                                false
                            }
                        });
                        if warn {
                            self.log("[system]", "[warn] vm keyboard buffer is saturated - slowing typing down.", "sysmsg");
                        }
                        let ts = self.cfg.read().f64("typing_speed", 0.015);
                        self.cfg.write().set("typing_speed", (ts + 0.01).min(0.08));
                        break;
                    }
                    i += chunk.len();
                    if seq.len() > chunk_n {
                        std::thread::sleep(Duration::from_millis(12));
                    }
                }
                Ok(())
            })();
            match r {
                Ok(()) => {
                    with(|s| s.com_input_fails = 0);
                    Ok(())
                }
                Err(e) => {
                    if queue_full(&e) {
                        return Ok(());
                    }
                    let l = e.to_lowercase();
                    if l.contains("subscriptable") || l.contains("nonetype") || l.contains("no attribute") || l.contains("attribute") {
                        let fails = with(|s| {
                            s.com_input_fails += 1;
                            s.com_input_fails
                        });
                        if fails >= 2 && !cli_input() {
                            with(|s| {
                                s.cli_input = true;
                                s.binding_broken = true;
                                s.kb = None;
                            });
                            console_log("SYSTEM", "COM keyboard is broken - switching to VBoxManage CLI keyboard.");
                            self.log("[system]", "[warn] switched to CLI keyboard (COM keyboard broken). mouse needs the COM API.", "err");
                        }
                        self.cli_put_scancodes(&seq.iter().map(|b| *b as u32).collect::<Vec<_>>());
                        return Ok(());
                    }
                    self.flag_com_error(&e);
                    Err(e)
                }
            }
        }
    }

    fn mouse_caps(&self) -> (Option<bool>, Option<bool>) {
        #[cfg(windows)]
        {
            if let Some((t, a, r)) = with(|s| s.mouse_caps) {
                if now_f() - t < 5.0 {
                    return (a, r);
                }
            }
            let (a, r) = with(|s| match &s.mouse {
                Some(m) => (
                    m.get("AbsoluteSupported").ok().and_then(|v| disp::to_bool(&v)),
                    m.get("RelativeSupported").ok().and_then(|v| disp::to_bool(&v)),
                ),
                None => (None, None),
            });
            with(|s| s.mouse_caps = Some((now_f(), a, r)));
            (a, r)
        }
        #[cfg(not(windows))]
        (None, None)
    }

    /// Guest screen size (cached 10 s).
    pub fn vb_screen(&self) -> (i64, i64) {
        if let Some((t, sz)) = with(|s| s.screen) {
            if now_f() - t < 10.0 {
                return sz;
            }
        }
        #[allow(unused_mut, unused_assignments)]
        let mut size: Option<(i64, i64)> = None;
        #[cfg(windows)]
        {
            size = with(|s| {
                let sess = s.session.as_ref()?;
                let console = sess.get_disp("Console").ok()??;
                let display = console.get_disp("Display").ok()??;
                let (mut w, mut h, mut bpp, mut xo, mut yo, mut st) = (0i32, 0i32, 0i32, 0i32, 0i32, 0i32);
                display
                    .call(
                        "GetScreenResolution",
                        vec![
                            windows::core::VARIANT::from(0i32),
                            disp::i32_out(&mut w),
                            disp::i32_out(&mut h),
                            disp::i32_out(&mut bpp),
                            disp::i32_out(&mut xo),
                            disp::i32_out(&mut yo),
                            disp::i32_out(&mut st),
                        ],
                    )
                    .ok()?;
                let (w, h) = (w as i64, h as i64);
                ((100..=16384).contains(&w) && (100..=16384).contains(&h)).then_some((w, h))
            });
        }
        let size = size.unwrap_or_else(|| with(|s| s.screen.map(|x| x.1)).unwrap_or((1024, 768)));
        with(|s| s.screen = Some((now_f(), size)));
        size
    }

    fn mouse_pos(&self) -> (i64, i64) {
        let (w, h) = self.vb_screen();
        let (x, y) = with(|s| s.mpos).unwrap_or((w / 2, h / 2));
        (x.clamp(0, w - 1), y.clamp(0, h - 1))
    }

    fn mouse_reconnect(&self) -> bool {
        let now = now_f();
        if now - with(|s| s.mouse_reconnect_t) < 10.0 {
            return false;
        }
        with(|s| s.mouse_reconnect_t = now);
        if self.st.lock().backend == "vmware" {
            return false;
        }
        if cfg!(windows) {
            let ok = {
                let _g = COM.lock();
                self.wincom_connect()
            };
            if ok {
                plog("MOUSE", "mouse reconnected through VirtualBox's native COM interface");
                return true;
            }
        }
        self.st.lock().force_session_refresh = true;
        self.ensure_com_session() && self.has_mouse()
    }

    fn has_mouse(&self) -> bool {
        #[cfg(windows)]
        {
            return with(|s| s.mouse.is_some());
        }
        #[allow(unreachable_code)]
        false
    }

    fn mouse_unavailable(&self, why: &str) {
        if now_f() - with(|s| s.mouse_warn_t) < 60.0 {
            return;
        }
        with(|s| s.mouse_warn_t = now_f());
        let hint = if cfg!(windows) {
            "make sure VirtualBox is installed for this user so YT2VM can use its COM interface"
        } else {
            "the mouse needs VirtualBox's COM API, which this build only has on Windows"
        };
        self.log("[system]", &format!("[warn] mouse commands can't reach the VM ({}). Keyboard still works - {hint}.", why.chars().take(120).collect::<String>()), "err");
        console_log("ERROR", &format!("mouse unavailable: {why}"));
    }

    fn mouse_send(&self, absolute: bool, a: i64, b: i64, dz: i64, buttons: i64) -> Result<bool, MouseErr> {
        for attempt in 0..2 {
            if !self.has_mouse() {
                if attempt == 0 && self.mouse_reconnect() {
                    continue;
                }
                self.mouse_unavailable(&format!("no mouse connection to the VM{}", if cli_input() { " (keyboard-only fallback is active)" } else { "" }));
                return Ok(false);
            }
            #[cfg(windows)]
            {
                let _g = COM.lock();
                let v = |n: i64| windows::core::VARIANT::from(n as i32);
                let r = with(|s| {
                    let m = s.mouse.as_ref().unwrap();
                    let name = if absolute { "PutMouseEventAbsolute" } else { "PutMouseEvent" };
                    m.call(name, vec![v(a), v(b), v(dz), v(0), v(buttons)])
                });
                match r {
                    Ok(_) => {
                        with(|s| s.mouse_ok_t = now_f());
                        return Ok(true);
                    }
                    Err(e) => {
                        let low = e.to_lowercase();
                        if low.contains("no attribute") || low.contains("nonetype") {
                            self.mouse_unavailable(&e);
                            return Ok(false);
                        }
                        if attempt == 0 && (low.contains("mouse") || low.contains("0x80bb")) && !absolute {
                            with(|s| s.mouse_caps = None);
                            return Err(MouseErr::NeedsAbsolute);
                        }
                        self.flag_com_error(&e);
                        return Err(MouseErr::Other(e));
                    }
                }
            }
        }
        let _ = (absolute, a, b, dz, buttons);
        Ok(false)
    }

    fn abs_from_rel(&self, dx: i64, dy: i64, dz: i64, buttons: i64) -> Result<bool, String> {
        let (x, y) = self.mouse_pos();
        let (w, h) = self.vb_screen();
        let (nx, ny) = ((x + dx).clamp(0, w - 1), (y + dy).clamp(0, h - 1));
        with(|s| s.mpos = Some((nx, ny)));
        self.mouse_send(true, nx + 1, ny + 1, dz, buttons).map_err(|e| match e {
            MouseErr::NeedsAbsolute => "mouse needs absolute".to_string(),
            MouseErr::Other(s) => s,
        })
    }

    /// Relative mouse move / wheel / buttons. Uses absolute positioning when the guest wants it.
    pub fn mouse_event(&self, dx: i64, dy: i64, dz: i64, buttons: i64) -> Result<(), String> {
        let ok = if !self.has_mouse() {
            match self.mouse_send(false, dx, dy, dz, buttons) {
                Ok(ok) => ok,
                Err(MouseErr::NeedsAbsolute) => self.abs_from_rel(dx, dy, dz, buttons)?,
                Err(MouseErr::Other(e)) => return Err(e),
            }
        } else {
            let (ab, _rel) = self.mouse_caps();
            if ab == Some(true) {
                self.abs_from_rel(dx, dy, dz, buttons)?
            } else {
                match self.mouse_send(false, dx, dy, dz, buttons) {
                    Ok(ok) => {
                        if ok {
                            let (x, y) = self.mouse_pos();
                            with(|s| s.mpos = Some((x + dx, y + dy)));
                        }
                        ok
                    }
                    Err(MouseErr::NeedsAbsolute) => self.abs_from_rel(dx, dy, dz, buttons)?,
                    Err(MouseErr::Other(e)) => return Err(e),
                }
            }
        };
        let _ = ok;
        Ok(())
    }

    fn mouse_event_ok(&self, dx: i64, dy: i64, dz: i64, buttons: i64) -> Result<bool, String> {
        // like mouse_event, but tells whether the event reached the VM
        if !self.has_mouse() && !self.mouse_reconnect() {
            self.mouse_unavailable("no mouse connection to the VM");
            return Ok(false);
        }
        self.mouse_event(dx, dy, dz, buttons)?;
        Ok(self.has_mouse())
    }

    pub fn mouse_abs(&self, x: i64, y: i64, buttons: i64) -> Result<(), String> {
        let (w, h) = self.vb_screen();
        let (x, y) = (x.clamp(0, w - 1), y.clamp(0, h - 1));
        let (ab, rel) = if self.has_mouse() { self.mouse_caps() } else { (None, None) };
        let ok = if ab == Some(false) && rel == Some(true) {
            let r = self.mouse_send(false, -w * 2, -h * 2, 0, 0).and_then(|_| self.mouse_send(false, x, y, 0, buttons));
            match r {
                Ok(ok) => ok,
                Err(MouseErr::NeedsAbsolute) => self.mouse_send(true, x + 1, y + 1, 0, buttons).map_err(|e| match e {
                    MouseErr::NeedsAbsolute => "mouse needs absolute".to_string(),
                    MouseErr::Other(s) => s,
                })?,
                Err(MouseErr::Other(e)) => return Err(e),
            }
        } else {
            self.mouse_send(true, x + 1, y + 1, 0, buttons).map_err(|e| match e {
                MouseErr::NeedsAbsolute => "mouse needs absolute".to_string(),
                MouseErr::Other(s) => s,
            })?
        };
        if ok {
            with(|s| s.mpos = Some((x, y)));
        }
        Ok(())
    }

    pub fn mouse_click(&self, buttons: i64, count: i64) -> Result<(), String> {
        for i in 0..count.clamp(1, 20) {
            if !self.mouse_event_ok(0, 0, 0, buttons)? {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(30));
            self.mouse_event(0, 0, 0, 0)?;
            if i + 1 < count {
                let md = self.cfg.read().f64("mouse_delay", 0.005);
                std::thread::sleep(Duration::from_secs_f64(md.clamp(0.05, 2.0).max(0.05)));
            }
        }
        Ok(())
    }

    pub fn mouse_drag(&self, dx: i64, dy: i64) -> Result<(), String> {
        if !self.mouse_event_ok(0, 0, 0, 1)? {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
        let steps = 10;
        let (mut done_x, mut done_y) = (0i64, 0i64);
        for i in 1..=steps {
            let (tx, ty) = ((dx * i).div_euclid(steps), (dy * i).div_euclid(steps));
            self.mouse_event(tx - done_x, ty - done_y, 0, 1)?;
            done_x = tx;
            done_y = ty;
            std::thread::sleep(Duration::from_millis(15));
        }
        self.mouse_event(0, 0, 0, 0)
    }
}

#[allow(unused)]
fn _keep() {
    let _ = dbg_err;
}
