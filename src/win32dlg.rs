//! Win32 side of _dismiss_crash_dialogs: find VirtualBox error dialogs (#32770 windows
//! owned by VirtualBox processes or WerFault) and press their OK button.
#![cfg(windows)]

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const VBOX_EXES: &[&str] = &["virtualboxvm.exe", "virtualbox.exe", "vboxsvc.exe", "vboxheadless.exe", "vboxmanage.exe", "vboxsds.exe"];
const PATTERNS: &[&str] = &["application error", "virtualbox - error", "virtualboxvm.exe", "vboxsvc.exe", "vboxheadless", "guru meditation"];

pub struct Dialog {
    pub hwnd: HWND,
    pub title: String,
    pub pid: u32,
    pub exe: String,
}

fn text(hwnd: HWND, max: usize) -> String {
    let mut buf = vec![0u16; max + 1];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn pid_exe(pid: u32) -> String {
    unsafe {
        let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if h.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 260];
        let mut sz = 260u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut sz);
        CloseHandle(h);
        if ok == 0 {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..sz as usize]);
        path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
    }
}

unsafe extern "system" fn enum_cb(hwnd: HWND, l: LPARAM) -> BOOL {
    let out = &mut *(l as *mut Vec<Dialog>);
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(hwnd, cls.as_mut_ptr(), 64);
    if String::from_utf16_lossy(&cls[..n.max(0) as usize]).to_lowercase() != "#32770" {
        return 1;
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return 1;
    }
    let title = text(hwnd, len as usize);
    let t = title.to_lowercase();
    if !PATTERNS.iter().any(|p| t.contains(p)) {
        return 1;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let exe = pid_exe(pid);
    if !exe.is_empty() && !VBOX_EXES.contains(&exe.as_str()) && exe != "werfault.exe" {
        return 1;
    }
    out.push(Dialog { hwnd, title, pid, exe });
    1
}

pub fn find_vbox_dialogs() -> Vec<Dialog> {
    let mut out: Vec<Dialog> = vec![];
    unsafe {
        EnumWindows(Some(enum_cb), &mut out as *mut _ as LPARAM);
    }
    out
}

unsafe extern "system" fn child_cb(child: HWND, l: LPARAM) -> BOOL {
    let clicked = &mut *(l as *mut bool);
    let label = text(child, 63).replace('&', "").trim().to_lowercase();
    if ["ok", "close", "terminate", "cancel"].contains(&label.as_str()) {
        SendMessageW(child, BM_CLICK, 0, 0);
        *clicked = true;
        return 0;
    }
    1
}

/// Press OK / Close / Terminate / Cancel; if there is no such button send IDOK, Enter, Space and WM_CLOSE.
pub fn click_ok(hwnd: HWND) -> bool {
    let mut clicked = false;
    unsafe {
        EnumChildWindows(hwnd, Some(child_cb), &mut clicked as *mut bool as LPARAM);
        if !clicked {
            const VK_RETURN: usize = 0x0D;
            const VK_SPACE: usize = 0x20;
            SendMessageW(hwnd, WM_COMMAND, IDOK as usize, 0);
            SetForegroundWindow(hwnd);
            for vk in [VK_RETURN, VK_SPACE] {
                PostMessageW(hwnd, WM_KEYDOWN, vk, 0);
                PostMessageW(hwnd, WM_KEYUP, vk, 0);
            }
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    clicked
}

pub fn is_window(hwnd: HWND) -> bool {
    unsafe { IsWindow(hwnd) != 0 }
}

pub fn close(hwnd: HWND) {
    unsafe {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
}
