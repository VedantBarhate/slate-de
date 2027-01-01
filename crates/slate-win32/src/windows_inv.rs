//! Native Win32 window inventory and safe window-control actions.
//!
//! Uses `EnumWindows`, `DwmGetWindowAttribute` (`DWMWA_CLOAKED`), and
//! `QueryFullProcessImageNameW` without DLL injection or forced activation.

use std::ffi::c_void;
use std::path::Path;

use slate_core::WindowInfo;
use slate_ui::SnapTarget;
use windows::core::{w, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, IsZoomed, PostMessageW, SetForegroundWindow, SetWindowPos,
    ShowWindow, GWL_EXSTYLE, GW_OWNER, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOW, WM_CLOSE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

struct EnumContext {
    self_pid: u32,
    foreground_hwnd: HWND,
    results: Vec<WindowInfo>,
}

/// Enumerate eligible top-level user application windows on the active desktop.
pub fn enumerate_app_windows() -> Vec<WindowInfo> {
    // SAFETY: `GetCurrentProcessId` and `GetForegroundWindow` have no preconditions.
    let self_pid = unsafe { GetCurrentProcessId() };
    let foreground_hwnd = unsafe { GetForegroundWindow() };

    let mut ctx = EnumContext {
        self_pid,
        foreground_hwnd,
        results: Vec::new(),
    };

    // SAFETY: `EnumWindows` synchronously invokes `enum_window_proc` with `ctx`.
    unsafe {
        let _ = EnumWindows(
            Some(enum_window_proc),
            LPARAM((&mut ctx as *mut EnumContext) as isize),
        );
    }

    ctx.results
}

/// Returns `true` if the current foreground window is an exclusive fullscreen
/// non-Slate window covering the entire monitor.
pub fn is_foreground_fullscreen() -> bool {
    // SAFETY: Inspects foreground window geometry vs monitor bounds.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return false;
        }
        let class = read_window_class(fg);
        if is_ignored_shell_class(&class) {
            return false;
        }
        let mut win_rc = RECT::default();
        if GetWindowRect(fg, &mut win_rc).is_err() {
            return false;
        }
        let monitor = MonitorFromWindow(fg, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
            return false;
        }
        win_rc.left <= mi.rcMonitor.left
            && win_rc.top <= mi.rcMonitor.top
            && win_rc.right >= mi.rcMonitor.right
            && win_rc.bottom >= mi.rcMonitor.bottom
    }
}

/// Focus or restore a native window (best-effort; respects Windows foreground rules).
pub fn focus_or_restore_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if hwnd.is_invalid() {
        return;
    }
    // SAFETY: Standard Win32 window state & best-effort foreground request.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn minimize_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if !hwnd.is_invalid() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
    }
}

pub fn maximize_window(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if !hwnd.is_invalid() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
}

pub fn close_window_gracefully(hwnd_raw: isize) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if !hwnd.is_invalid() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Snap a native window to a target region on its current monitor's work area.
pub fn snap_window(hwnd_raw: isize, target: SnapTarget) {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    if hwnd.is_invalid() {
        return;
    }
    unsafe {
        match target {
            SnapTarget::Maximize => {
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                let _ = SetForegroundWindow(hwnd);
            }
            SnapTarget::Restore => {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            SnapTarget::LeftHalf | SnapTarget::RightHalf => {
                if IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut mi).as_bool() {
                    let work = mi.rcWork;
                    let half_w = (work.right - work.left) / 2;
                    let h = work.bottom - work.top;
                    let x = if target == SnapTarget::LeftHalf {
                        work.left
                    } else {
                        work.left + half_w
                    };
                    let _ = SetWindowPos(hwnd, None, x, work.top, half_w, h, SWP_NOZORDER);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
        }
    }
}

unsafe extern "system" fn enum_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumContext) };

    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.self_pid {
            return BOOL(1);
        }

        // Skip owned/tool/no-activate helper windows.
        if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
            if !owner.is_invalid() {
                return BOOL(1);
            }
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 || (ex_style & WS_EX_NOACTIVATE.0) != 0 {
            return BOOL(1);
        }

        // Skip cloaked UWP/other-virtual-desktop windows.
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return BOOL(1);
        }

        let class = read_window_class(hwnd);
        if is_ignored_shell_class(&class) {
            return BOOL(1);
        }

        let title = read_window_title(hwnd);
        if title.is_empty() {
            return BOOL(1);
        }

        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return BOOL(1);
        }
        if (rc.right - rc.left) <= 0 || (rc.bottom - rc.top) <= 0 {
            return BOOL(1);
        }

        let process_name = read_process_filename(pid).unwrap_or_default();
        let minimized = IsIconic(hwnd).as_bool();
        let maximized = IsZoomed(hwnd).as_bool();

        ctx.results.push(WindowInfo {
            hwnd_raw: hwnd.0 as isize,
            title,
            process_name,
            pid,
            minimized,
            maximized,
            foreground: hwnd == ctx.foreground_hwnd,
        });
    }

    BOOL(1)
}

fn is_ignored_shell_class(class: &str) -> bool {
    matches!(
        class,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "ApplicationFrameInputSinkWindow"
    )
}

unsafe fn read_window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

unsafe fn read_window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize])
}

unsafe fn read_process_filename(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    ok.ok()?;
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&full)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
}

/// Show or hide the native Windows taskbar (`Shell_TrayWnd` and secondary taskbars).
/// Always call with `visible = true` when returning to Windows mode or exiting.
pub fn set_windows_taskbar_visible(visible: bool) {
    let cmd = if visible { SW_SHOW } else { SW_HIDE };
    unsafe {
        if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            if !primary.is_invalid() {
                let _ = ShowWindow(primary, cmd);
            }
        }
        let mut prev = HWND::default();
        while let Ok(sec) = FindWindowExW(
            None,
            Some(prev),
            w!("Shell_SecondaryTrayWnd"),
            PCWSTR::null(),
        ) {
            if sec.is_invalid() {
                break;
            }
            let _ = ShowWindow(sec, cmd);
            prev = sec;
        }
    }
}

/// Show or hide the native Windows desktop icons (`SHELLDLL_DefView` inside
/// `Progman` or `WorkerW`). Always call with `visible = true` on exit/return.
pub fn set_windows_desktop_icons_visible(visible: bool) {
    let cmd = if visible { SW_SHOW } else { SW_HIDE };
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            if !progman.is_invalid() {
                if let Ok(def_view) =
                    FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null())
                {
                    if !def_view.is_invalid() {
                        let _ = ShowWindow(def_view, cmd);
                        return;
                    }
                }
            }
        }
        let mut worker = HWND::default();
        while let Ok(w) = FindWindowExW(None, Some(worker), w!("WorkerW"), PCWSTR::null()) {
            if w.is_invalid() {
                break;
            }
            if let Ok(def_view) =
                FindWindowExW(Some(w), None, w!("SHELLDLL_DefView"), PCWSTR::null())
            {
                if !def_view.is_invalid() {
                    let _ = ShowWindow(def_view, cmd);
                    break;
                }
            }
            worker = w;
        }
    }
}
