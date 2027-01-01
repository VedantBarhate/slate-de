//! Native Win32 implementation for Phase 0:
//! - Hidden message-loop controller window
//! - Global toggle hotkey (`RegisterHotKey` / `UnregisterHotKey`) with fallback
//! - System tray icon & context menu (Enter/Return, Recover, Exit)
//! - Dark desktop backdrop `HWND` strictly stacked below normal app windows

use slate_core::{DesktopMode, HotkeyKey, HotkeySpec, ModeController};
use tracing::{error, info, warn};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HGDIOBJ};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN, VK_ESCAPE, VK_F1, VK_RETURN, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, LoadCursorW,
    LoadIconW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage, CREATESTRUCTW, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HWND_BOTTOM, IDC_ARROW, IDI_APPLICATION, MF_SEPARATOR, MF_STRING,
    MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WINDOWPOS, WM_ACTIVATE,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_HOTKEY, WM_LBUTTONDBLCLK,
    WM_NCCREATE, WM_RBUTTONUP, WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_POPUP,
};

use crate::{Phase0Config, PlatformError};

const HOTKEY_ID_TOGGLE: i32 = 1;
const TRAY_ICON_ID: u32 = 1;
const WM_TRAYICON: u32 = WM_APP + 1;

const MENU_ID_TOGGLE: usize = 1001;
const MENU_ID_RECOVER: usize = 1002;
const MENU_ID_EXIT: usize = 1003;

const CONTROLLER_CLASS: PCWSTR = w!("SlatePhase0ControllerWindow");
const BACKDROP_CLASS: PCWSTR = w!("SlatePhase0BackdropWindow");

struct ShellState {
    mode: ModeController,
    controller_hwnd: HWND,
    backdrop_hwnd: HWND,
    hotkey_registered: bool,
    tray_added: bool,
}

impl ShellState {
    fn toggle_mode(&mut self) {
        let target = match self.mode.begin_toggle() {
            Ok(target) => target,
            Err(err) => {
                warn!(?err, "Ignoring conflicting mode transition");
                return;
            }
        };
        self.apply_mode(target);
    }

    fn apply_mode(&mut self, target: DesktopMode) {
        match target {
            DesktopMode::Slate => {
                show_backdrop_at_bottom(self.backdrop_hwnd);
                self.mode.commit();
                info!("Entered Slate mode");
            }
            DesktopMode::Windows => {
                hide_backdrop(self.backdrop_hwnd);
                self.mode.commit();
                info!("Returned to Windows mode");
            }
            DesktopMode::Transitioning => {
                self.recover_to_windows();
            }
        }
    }

    fn recover_to_windows(&mut self) {
        hide_backdrop(self.backdrop_hwnd);
        self.mode.recover_to_windows();
        info!("Recovered safely to Windows mode");
    }

    fn show_tray_menu(&mut self) {
        // SAFETY: Win32 menu lifecycle calls are valid on the thread that owns
        // `controller_hwnd`, and the menu is destroyed before returning.
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                error!("Failed to create tray context menu");
                return;
            };

            let toggle_label = match self.mode.mode() {
                DesktopMode::Slate => w!("Return to Windows"),
                DesktopMode::Windows | DesktopMode::Transitioning => w!("Enter Slate"),
            };

            let _ = AppendMenuW(menu, MF_STRING, MENU_ID_TOGGLE, toggle_label);
            let _ = AppendMenuW(menu, MF_STRING, MENU_ID_RECOVER, w!("Recover to Windows"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_ID_EXIT, w!("Exit Slate"));

            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                // Microsoft docs recommend setting foreground before TrackPopupMenu
                // so the menu dismisses properly when clicking outside.
                let _ = SetForegroundWindow(self.controller_hwnd);
                let _ = TrackPopupMenu(
                    menu,
                    TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
                    pt.x,
                    pt.y,
                    None,
                    self.controller_hwnd,
                    None,
                );
            }

            let _ = DestroyMenu(menu);
        }
    }

    fn cleanup(&mut self) {
        hide_backdrop(self.backdrop_hwnd);

        // SAFETY: Each resource is guarded by ownership flags and destroyed once.
        unsafe {
            if self.hotkey_registered {
                let _ = UnregisterHotKey(Some(self.controller_hwnd), HOTKEY_ID_TOGGLE);
                self.hotkey_registered = false;
                info!("Unregistered global toggle hotkey");
            }
            if self.tray_added {
                remove_tray_icon(self.controller_hwnd);
                self.tray_added = false;
                info!("Removed system tray icon");
            }
            if !self.backdrop_hwnd.is_invalid() {
                let _ = DestroyWindow(self.backdrop_hwnd);
                self.backdrop_hwnd = HWND::default();
            }
        }
    }
}

pub fn run_phase0_shell(config: Phase0Config) -> Result<(), PlatformError> {
    let instance = get_module_instance()?;
    register_window_classes(instance, config)?;

    let (width, height) = primary_screen_size();

    // SAFETY: `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` keeps the backdrop off the
    // taskbar/Alt+Tab and prevents it from stealing focus from real apps.
    let backdrop_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            BACKDROP_CLASS,
            w!("Slate Backdrop"),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )
    }
    .map_err(|err| PlatformError {
        message: format!("Failed to create backdrop window: {err}"),
    })?;

    let mut state = Box::new(ShellState {
        mode: ModeController::new(),
        controller_hwnd: HWND::default(),
        backdrop_hwnd,
        hotkey_registered: false,
        tray_added: false,
    });

    let state_ptr: *mut ShellState = &mut *state;

    // SAFETY: `controller_hwnd` is created hidden and receives `state_ptr` via
    // `lpParam`. `state` lives on this stack frame for the entire message loop.
    let controller_hwnd = match unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CONTROLLER_CLASS,
            w!("Slate Controller"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            Some(state_ptr.cast()),
        )
    } {
        Ok(hwnd) => hwnd,
        Err(err) => {
            state.cleanup();
            return Err(PlatformError {
                message: format!("Failed to create controller window: {err}"),
            });
        }
    };

    state.controller_hwnd = controller_hwnd;

    // Register tray icon first so the user always has an exit/recovery control.
    match add_tray_icon(controller_hwnd) {
        Ok(()) => {
            state.tray_added = true;
            info!("System tray icon ready");
        }
        Err(err) => {
            warn!(%err, "Failed to register system tray icon");
        }
    }

    // Register global hotkey; failure is non-fatal when tray control is available.
    match register_toggle_hotkey(controller_hwnd, config.toggle_hotkey) {
        Ok(()) => {
            state.hotkey_registered = true;
            info!(hotkey = %config.toggle_hotkey, "Registered global toggle hotkey");
        }
        Err(err) => {
            warn!(hotkey = %config.toggle_hotkey, %err, "Hotkey unavailable; falling back to tray menu");
        }
    }

    if !state.tray_added && !state.hotkey_registered {
        state.cleanup();
        unsafe {
            let _ = DestroyWindow(controller_hwnd);
        }
        return Err(PlatformError {
            message: "Neither tray icon nor toggle hotkey could be registered; aborting safely"
                .to_string(),
        });
    }

    if config.start_in_slate && state.mode.begin_transition(DesktopMode::Slate).is_ok() {
        state.apply_mode(DesktopMode::Slate);
    } else {
        info!("Slate started in Windows mode (use hotkey or tray icon to enter Slate)");
    }

    // SAFETY: Standard Win32 message loop for windows created on this thread.
    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 <= 0 {
            if ret.0 < 0 {
                error!("GetMessageW returned error; exiting safely");
            }
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Always restore state and release Slate-owned resources before exiting.
    state.cleanup();
    // Clear GWLP_USERDATA before `state` drops to avoid any dangling pointer.
    unsafe {
        SetWindowLongPtrW(controller_hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(controller_hwnd);
    }

    info!("Slate Phase 0 exited cleanly; Windows Explorer untouched");
    Ok(())
}

fn get_module_instance() -> Result<HINSTANCE, PlatformError> {
    // SAFETY: Passing `None` returns the current executable's module handle.
    let module = unsafe { GetModuleHandleW(None) }.map_err(|err| PlatformError {
        message: format!("GetModuleHandleW failed: {err}"),
    })?;
    Ok(HINSTANCE(module.0))
}

fn register_window_classes(instance: HINSTANCE, config: Phase0Config) -> Result<(), PlatformError> {
    let controller_class = WNDCLASSW {
        lpfnWndProc: Some(controller_wnd_proc),
        hInstance: instance,
        lpszClassName: CONTROLLER_CLASS,
        ..Default::default()
    };

    // SAFETY: `CONTROLLER_CLASS` is a static null-terminated UTF-16 string.
    let atom = unsafe { RegisterClassW(&controller_class) };
    if atom == 0 {
        return Err(PlatformError {
            message: "Failed to register controller window class".to_string(),
        });
    }

    // SAFETY: Standard arrow cursor and solid brush creation.
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let brush = unsafe { CreateSolidBrush(COLORREF(config.backdrop_color.to_colorref_bgr())) };
    if brush.is_invalid() {
        return Err(PlatformError {
            message: "Failed to create backdrop background brush".to_string(),
        });
    }

    let backdrop_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(backdrop_wnd_proc),
        hInstance: instance,
        hCursor: cursor,
        hbrBackground: brush,
        lpszClassName: BACKDROP_CLASS,
        ..Default::default()
    };

    // SAFETY: `BACKDROP_CLASS` is a static null-terminated UTF-16 string.
    let atom = unsafe { RegisterClassW(&backdrop_class) };
    if atom == 0 {
        unsafe {
            if !brush.is_invalid() {
                let _ = DeleteObject(HGDIOBJ::from(brush));
            }
        }
        return Err(PlatformError {
            message: "Failed to register backdrop window class".to_string(),
        });
    }

    Ok(())
}

fn primary_screen_size() -> (i32, i32) {
    // SAFETY: `GetSystemMetrics` has no preconditions and cannot fail fatally.
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    (width.max(1), height.max(1))
}

fn show_backdrop_at_bottom(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let (width, height) = primary_screen_size();
    // SAFETY: Positions the Slate-owned backdrop strictly at HWND_BOTTOM without
    // activating it or stealing focus from user applications.
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, width, height, SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

fn hide_backdrop(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    // SAFETY: Hides Slate's own backdrop window without affecting other apps.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn register_toggle_hotkey(hwnd: HWND, spec: HotkeySpec) -> Result<(), PlatformError> {
    let mut mods = MOD_NOREPEAT;
    if spec.ctrl {
        mods |= MOD_CONTROL;
    }
    if spec.alt {
        mods |= MOD_ALT;
    }
    if spec.shift {
        mods |= MOD_SHIFT;
    }
    if spec.win {
        mods |= MOD_WIN;
    }

    let vk = hotkey_key_to_vk(spec.key);
    let mods: HOT_KEY_MODIFIERS = mods;

    // SAFETY: Registers a single hotkey bound to `hwnd`; unregistered in cleanup.
    unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID_TOGGLE, mods, vk) }.map_err(|err| PlatformError {
        message: format!("RegisterHotKey failed: {err}"),
    })
}

fn hotkey_key_to_vk(key: HotkeyKey) -> u32 {
    match key {
        HotkeyKey::Space => u32::from(VK_SPACE.0),
        HotkeyKey::Enter => u32::from(VK_RETURN.0),
        HotkeyKey::Escape => u32::from(VK_ESCAPE.0),
        HotkeyKey::Tab => u32::from(VK_TAB.0),
        HotkeyKey::Char(c) => u32::from(c.to_ascii_uppercase() as u8),
        HotkeyKey::Function(n) => u32::from(VK_F1.0) + u32::from(n.saturating_sub(1)),
    }
}

fn add_tray_icon(hwnd: HWND) -> Result<(), PlatformError> {
    // SAFETY: Loads the standard system application icon (no leak for shared icons).
    let icon = unsafe { LoadIconW(None, IDI_APPLICATION) }.map_err(|err| PlatformError {
        message: format!("LoadIconW failed: {err}"),
    })?;

    let mut tip = [0u16; 128];
    let text: Vec<u16> = "Slate Desktop Environment".encode_utf16().collect();
    let len = text.len().min(tip.len() - 1);
    tip[..len].copy_from_slice(&text[..len]);

    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAYICON,
        hIcon: icon,
        szTip: tip,
        ..Default::default()
    };

    // SAFETY: `data` is fully initialized with accurate `cbSize`.
    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    if ok.as_bool() {
        Ok(())
    } else {
        Err(PlatformError {
            message: "Shell_NotifyIconW(NIM_ADD) returned false".to_string(),
        })
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    // SAFETY: Removes the tray icon previously registered with matching hWnd/uID.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: `lparam` points to a valid `CREATESTRUCTW` during `WM_NCCREATE`.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: Pointer was stored during `WM_NCCREATE` and cleared before `state` drops.
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ShellState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID_TOGGLE {
                state.toggle_mode();
            }
            LRESULT(0)
        }
        WM_TRAYICON => {
            let event = (lparam.0 as u32) & 0xFFFF;
            match event {
                WM_RBUTTONUP => state.show_tray_menu(),
                WM_LBUTTONDBLCLK => state.toggle_mode(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            match cmd {
                MENU_ID_TOGGLE => state.toggle_mode(),
                MENU_ID_RECOVER => state.recover_to_windows(),
                MENU_ID_EXIT => unsafe { PostQuitMessage(0) },
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // Ensure cleanup runs even if the window is destroyed externally.
            state.cleanup();
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn backdrop_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_WINDOWPOSCHANGING => {
            let pos = lparam.0 as *mut WINDOWPOS;
            if !pos.is_null() {
                // Keep the backdrop strictly below regular application windows.
                unsafe {
                    (*pos).hwndInsertAfter = HWND_BOTTOM;
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Re-assert bottom z-order defensively if Windows tries to activate it.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_BOTTOM),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            let (width, height) = primary_screen_size();
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, width, height, SWP_NOACTIVATE);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // Ignore Alt+F4 on the backdrop so the controller stays in sync.
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
