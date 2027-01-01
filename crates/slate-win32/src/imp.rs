//! Native Win32 implementation for Slate Phase 2:
//! - Hidden message-loop controller window
//! - Global toggle hotkey (`RegisterHotKey` / `UnregisterHotKey`) with fallback
//! - System tray icon & context menu (Enter/Return, Recover, Exit)
//! - Dark desktop backdrop `HWND` strictly stacked below normal app windows
//! - Persistent 5%-height bold top bar `HWND` with reversible `SHAppBarMessage`
//! - Floating bottom dock `HWND` with live window tracking, window actions,
//!   and application-aware bottom-edge auto-hide
//! - Searchable App Launcher `HWND` backed by Start Menu app discovery

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Instant;

use slate_core::{
    filter_apps, next_accent_preset, AppEntry, ColorRgb, DesktopMode, HotkeyKey, HotkeySpec,
    ModeController, SlateConfig, ThemePalette, WindowInfo,
};
use slate_ui::{
    build_dock_items_with_pins, next_dock_visibility, DockItem, DockLayout, DockVisibility,
    OverviewLayout, SnapTarget, TopBarAction, TopBarLayout,
};
use tracing::{error, info, warn};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
    DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FONT_CLIP_PRECISION,
    FONT_OUTPUT_PRECISION, FW_BOLD, FW_MEDIUM, HBITMAP, HGDIOBJ, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_DELETE, VK_DOWN,
    VK_ESCAPE, VK_F1, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ShellExecuteW, Shell_NotifyIconW, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE,
    ABM_SETPOS, APPBARDATA, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, KillTimer, LoadCursorW, LoadIconW, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, SystemParametersInfoW, TrackPopupMenu, TranslateMessage,
    UpdateLayeredWindow, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, EVENT_OBJECT_CREATE,
    EVENT_OBJECT_HIDE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, GWLP_USERDATA, HICON,
    HWND_BOTTOM, HWND_TOPMOST, IDC_ARROW, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE,
    LR_LOADFROMFILE, MF_SEPARATOR, MF_STRING, MSG, OBJID_WINDOW, SM_CXSCREEN, SM_CYSCREEN,
    SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
    SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA, WINDOWPOS, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_COMMAND, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT, WM_RBUTTONUP, WM_TIMER,
    WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::apps::discover_installed_apps;
use crate::dock_render::render_dock_bgra;
use crate::sys_info::{read_battery_status, SystemMonitor, SystemSnapshot};
use crate::wallpaper::render_wallpaper_bgra;
use crate::windows_inv::{
    close_window_gracefully, enumerate_app_windows, focus_or_restore_window,
    is_foreground_fullscreen, maximize_window, minimize_window, set_windows_desktop_icons_visible,
    set_windows_taskbar_visible, snap_window,
};
use crate::{Phase0Config, PlatformError};

const HOTKEY_ID_TOGGLE: i32 = 1;
const TRAY_ICON_ID: u32 = 1;
const TIMER_CLOCK_ID: usize = 1;
const TIMER_DOCK_EDGE_ID: usize = 2;

const WM_TRAYICON: u32 = WM_APP + 1;
const WM_SLATE_RETURN_WINDOWS: u32 = WM_APP + 2;
const WM_SLATE_CYCLE_ACCENT: u32 = WM_APP + 3;
const WM_SLATE_TOGGLE_LAUNCHER: u32 = WM_APP + 4;
const WM_SLATE_REFRESH_WINDOWS: u32 = WM_APP + 5;
const WM_SLATE_TOGGLE_OVERVIEW: u32 = WM_APP + 6;
const WM_SLATE_TOGGLE_QUICK_SETTINGS: u32 = WM_APP + 7;
const WM_SLATE_TOGGLE_DOCK_AUTOHIDE: u32 = WM_APP + 8;
const WM_SLATE_TOGGLE_CLOCK: u32 = WM_APP + 9;
const WM_SLATE_OPEN_CONFIG: u32 = WM_APP + 10;
const WM_MOUSELEAVE_CODE: u32 = 0x02A3;

const MENU_ID_TOGGLE: usize = 1001;
const MENU_ID_RECOVER: usize = 1002;
const MENU_ID_EXIT: usize = 1003;

const DOCK_MENU_FOCUS: u32 = 2001;
const DOCK_MENU_MINIMIZE: u32 = 2002;
const DOCK_MENU_MAXIMIZE: u32 = 2003;
const DOCK_MENU_SNAP_LEFT: u32 = 2004;
const DOCK_MENU_SNAP_RIGHT: u32 = 2005;
const DOCK_MENU_CLOSE: u32 = 2006;
const DOCK_MENU_NEW: u32 = 2007;
const DOCK_MENU_PIN: u32 = 2008;

const CONTROLLER_CLASS: PCWSTR = w!("SlateControllerWindow");
const BACKDROP_CLASS: PCWSTR = w!("SlateBackdropWindow");
const TOP_BAR_CLASS: PCWSTR = w!("SlateTopBarWindow");
const DOCK_CLASS: PCWSTR = w!("SlateDockWindow");
const LAUNCHER_CLASS: PCWSTR = w!("SlateLauncherWindow");
const OVERVIEW_CLASS: PCWSTR = w!("SlateOverviewWindow");
const QUICK_SETTINGS_CLASS: PCWSTR = w!("SlateQuickSettingsWindow");

static mut GLOBAL_CONTROLLER_HWND: isize = 0;

struct BackdropState {
    wallpaper_path: Option<PathBuf>,
    fallback_color: ColorRgb,
    bitmap: HBITMAP,
    width: i32,
    height: i32,
}

impl BackdropState {
    fn rebuild_bitmap(&mut self, width: i32, height: i32) {
        self.release_bitmap();
        self.width = width;
        self.height = height;

        let Some(path) = self.wallpaper_path.as_deref() else {
            return;
        };
        if width <= 0 || height <= 0 {
            return;
        }

        let pixels =
            match render_wallpaper_bgra(path, width as u32, height as u32, self.fallback_color) {
                Ok(px) => px,
                Err(err) => {
                    warn!(path = %path.display(), %err, "Falling back to solid backdrop color");
                    return;
                }
            };

        match create_dib_bitmap(&pixels, width, height) {
            Ok(bmp) => {
                self.bitmap = bmp;
                info!(
                    path = %path.display(),
                    width,
                    height,
                    "Rendered Slate wallpaper"
                );
            }
            Err(err) => {
                warn!(%err, "Failed to create wallpaper DIB; using solid backdrop color");
            }
        }
    }

    fn release_bitmap(&mut self) {
        if !self.bitmap.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ::from(self.bitmap));
            }
            self.bitmap = HBITMAP::default();
        }
    }
}

struct TopBarState {
    controller_hwnd: HWND,
    hwnd: HWND,
    layout: TopBarLayout,
    theme: ThemePalette,
    show_clock: bool,
    reserve_work_area: bool,
    appbar_registered: bool,
    hover: Option<TopBarAction>,
    tracking_mouse: bool,
    monitor: SystemMonitor,
    snapshot: SystemSnapshot,
    tick_count: u32,
}

impl TopBarState {
    fn register_appbar(&mut self) {
        if !self.reserve_work_area || self.appbar_registered || self.hwnd.is_invalid() {
            return;
        }
        let (screen_w, _) = primary_screen_size();
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            uEdge: ABE_TOP,
            rc: RECT {
                left: 0,
                top: 0,
                right: screen_w,
                bottom: self.layout.height,
            },
            ..Default::default()
        };
        unsafe {
            if SHAppBarMessage(ABM_NEW, &mut abd) != 0 {
                self.appbar_registered = true;
                SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                abd.rc.bottom = abd.rc.top + self.layout.height;
                SHAppBarMessage(ABM_SETPOS, &mut abd);
                self.layout = TopBarLayout::compute(abd.rc.right - abd.rc.left, self.layout.height);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    abd.rc.left,
                    abd.rc.top,
                    abd.rc.right - abd.rc.left,
                    self.layout.height,
                    SWP_NOACTIVATE,
                );
            }
        }
    }

    fn unregister_appbar(&mut self) {
        if !self.appbar_registered || self.hwnd.is_invalid() {
            return;
        }
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: self.hwnd,
            ..Default::default()
        };
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
        self.appbar_registered = false;
    }

    fn show(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        let (screen_w, screen_h) = primary_screen_size();
        let bar_h = top_bar_height_for_screen(screen_h);
        self.layout = TopBarLayout::compute(screen_w, bar_h);
        self.snapshot = self.monitor.sample();
        self.tick_count = 0;
        self.register_appbar();
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                self.layout.width,
                self.layout.height,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetTimer(Some(self.hwnd), TIMER_CLOCK_ID, 1000, None);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn hide(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_CLOCK_ID);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.unregister_appbar();
        self.hover = None;
        self.tracking_mouse = false;
    }

    fn paint(&self) {
        if self.hwnd.is_invalid() {
            return;
        }
        let w = self.layout.width;
        let h = self.layout.height;
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);

            let mem_dc = CreateCompatibleDC(Some(hdc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = ptr::null_mut();
            let dib = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .unwrap_or_default();
            let draw_dc = if !mem_dc.is_invalid() && !dib.is_invalid() {
                let prev = SelectObject(mem_dc, HGDIOBJ::from(dib));
                self.draw_contents(mem_dc);
                let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);
                SelectObject(mem_dc, prev);
                true
            } else {
                false
            };
            if !draw_dc {
                self.draw_contents(hdc);
            }
            if !dib.is_invalid() {
                let _ = DeleteObject(HGDIOBJ::from(dib));
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    unsafe fn draw_contents(&self, hdc: windows::Win32::Graphics::Gdi::HDC) {
        let surface = self.theme.surface_rgb();
        let raised = self.theme.raised_surface_rgb();
        let border = self.theme.border_rgb();
        let text_primary = self.theme.text_primary_rgb();
        let text_secondary = self.theme.text_secondary_rgb();
        let accent = self.theme.accent_rgb();

        let bg_brush = unsafe { CreateSolidBrush(COLORREF(surface.to_colorref_bgr())) };
        let full = RECT {
            left: 0,
            top: 0,
            right: self.layout.width,
            bottom: self.layout.height,
        };
        unsafe {
            let _ = FillRect(hdc, &full, bg_brush);
            let _ = DeleteObject(HGDIOBJ::from(bg_brush));
        }

        let border_brush = unsafe { CreateSolidBrush(COLORREF(border.to_colorref_bgr())) };
        let border_rc = RECT {
            left: 0,
            top: self.layout.height - 1,
            right: self.layout.width,
            bottom: self.layout.height,
        };
        unsafe {
            let _ = FillRect(hdc, &border_rc, border_brush);
            let _ = DeleteObject(HGDIOBJ::from(border_brush));
        }

        let bar_h = self.layout.height;
        let font_px = -((bar_h as f32 * 0.36).round().max(13.0) as i32);
        let corner = (bar_h as f32 * 0.22).round().max(8.0) as i32;
        let dot_r = (bar_h as f32 * 0.11).round().max(4.0) as i32;
        let swatch_r = (bar_h as f32 * 0.14).round().max(5.0) as i32;

        let font_bold = unsafe {
            CreateFontW(
                font_px,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };

        unsafe {
            let _ = SetBkMode(hdc, TRANSPARENT);
            let old_font = SelectObject(hdc, HGDIOBJ::from(font_bold));

            // Left: Activities overview button
            let ov = self.layout.overview_rect;
            if self.hover == Some(TopBarAction::ToggleOverview) {
                let hover_brush = CreateSolidBrush(COLORREF(raised.to_colorref_bgr()));
                let hover_pen = CreatePen(PS_SOLID, 1, COLORREF(border.to_colorref_bgr()));
                let ob = SelectObject(hdc, HGDIOBJ::from(hover_brush));
                let op = SelectObject(hdc, HGDIOBJ::from(hover_pen));
                let _ = RoundRect(hdc, ov.x, ov.y, ov.x + ov.w, ov.y + ov.h, corner, corner);
                SelectObject(hdc, ob);
                SelectObject(hdc, op);
                let _ = DeleteObject(HGDIOBJ::from(hover_brush));
                let _ = DeleteObject(HGDIOBJ::from(hover_pen));
            }

            let dot_brush = CreateSolidBrush(COLORREF(accent.to_colorref_bgr()));
            let dot_pen = CreatePen(PS_SOLID, 1, COLORREF(accent.to_colorref_bgr()));
            let prev_brush = SelectObject(hdc, HGDIOBJ::from(dot_brush));
            let prev_pen = SelectObject(hdc, HGDIOBJ::from(dot_pen));
            let cy = bar_h / 2;
            let _ = RoundRect(
                hdc,
                ov.x + 8,
                cy - dot_r,
                ov.x + 8 + dot_r * 2,
                cy + dot_r,
                dot_r * 2,
                dot_r * 2,
            );
            SelectObject(hdc, prev_brush);
            SelectObject(hdc, prev_pen);
            let _ = DeleteObject(HGDIOBJ::from(dot_brush));
            let _ = DeleteObject(HGDIOBJ::from(dot_pen));

            let mut ov_rc = RECT {
                left: ov.x + dot_r * 2 + 16,
                top: 0,
                right: ov.x + ov.w,
                bottom: bar_h - 1,
            };
            SetTextColor(hdc, COLORREF(text_primary.to_colorref_bgr()));
            let mut ov_text: Vec<u16> = "Activities".encode_utf16().collect();
            let _ = DrawTextW(hdc, &mut ov_text, &mut ov_rc, DT_SINGLELINE | DT_VCENTER);

            // Apps launcher button
            let br = self.layout.brand_rect;
            if self.hover == Some(TopBarAction::ToggleLauncher) {
                let hover_brush = CreateSolidBrush(COLORREF(raised.to_colorref_bgr()));
                let hover_pen = CreatePen(PS_SOLID, 1, COLORREF(border.to_colorref_bgr()));
                let ob = SelectObject(hdc, HGDIOBJ::from(hover_brush));
                let op = SelectObject(hdc, HGDIOBJ::from(hover_pen));
                let _ = RoundRect(hdc, br.x, br.y, br.x + br.w, br.y + br.h, corner, corner);
                SelectObject(hdc, ob);
                SelectObject(hdc, op);
                let _ = DeleteObject(HGDIOBJ::from(hover_brush));
                let _ = DeleteObject(HGDIOBJ::from(hover_pen));
            }
            let mut brand_rc = RECT {
                left: br.x,
                top: 0,
                right: br.x + br.w,
                bottom: bar_h - 1,
            };
            SetTextColor(hdc, COLORREF(text_secondary.to_colorref_bgr()));
            let mut brand_text: Vec<u16> = "Apps".encode_utf16().collect();
            let _ = DrawTextW(
                hdc,
                &mut brand_text,
                &mut brand_rc,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER,
            );

            // Center: Real live system clock (bold)
            if self.show_clock {
                let mut clock_rc = RECT {
                    left: 0,
                    top: 0,
                    right: self.layout.width,
                    bottom: bar_h - 1,
                };
                let mut clock_text: Vec<u16> = format_local_clock().encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut clock_text,
                    &mut clock_rc,
                    DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                );
            }

            // Right: Live CPU / RAM / Battery status pill (opens Quick Settings)
            let sr = self.layout.status_rect;
            if self.hover == Some(TopBarAction::ToggleQuickSettings) {
                let s_brush = CreateSolidBrush(COLORREF(raised.to_colorref_bgr()));
                let s_pen = CreatePen(PS_SOLID, 1, COLORREF(border.to_colorref_bgr()));
                let ob = SelectObject(hdc, HGDIOBJ::from(s_brush));
                let op = SelectObject(hdc, HGDIOBJ::from(s_pen));
                let _ = RoundRect(hdc, sr.x, sr.y, sr.x + sr.w, sr.y + sr.h, corner, corner);
                SelectObject(hdc, ob);
                SelectObject(hdc, op);
                let _ = DeleteObject(HGDIOBJ::from(s_brush));
                let _ = DeleteObject(HGDIOBJ::from(s_pen));
            }
            SetTextColor(hdc, COLORREF(text_secondary.to_colorref_bgr()));
            let mut status_rc = RECT {
                left: sr.x + 6,
                top: 0,
                right: sr.x + sr.w - 6,
                bottom: bar_h - 1,
            };
            let status_label = if let Some(bat) = read_battery_status() {
                format!(
                    "CPU {}%  •  RAM {}%  •  {bat}",
                    self.snapshot.cpu_percent, self.snapshot.ram_percent
                )
            } else {
                format!(
                    "CPU {}%  •  RAM {}%",
                    self.snapshot.cpu_percent, self.snapshot.ram_percent
                )
            };
            let mut status_u16: Vec<u16> = status_label.encode_utf16().collect();
            let _ = DrawTextW(
                hdc,
                &mut status_u16,
                &mut status_rc,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS,
            );

            // Accent preset cycler button
            let ar = self.layout.accent_rect;
            let accent_bg = if self.hover == Some(TopBarAction::CycleAccent) {
                raised
            } else {
                surface
            };
            let btn_brush = CreateSolidBrush(COLORREF(accent_bg.to_colorref_bgr()));
            let btn_pen = CreatePen(PS_SOLID, 1, COLORREF(border.to_colorref_bgr()));
            let old_b = SelectObject(hdc, HGDIOBJ::from(btn_brush));
            let old_p = SelectObject(hdc, HGDIOBJ::from(btn_pen));
            let _ = RoundRect(hdc, ar.x, ar.y, ar.x + ar.w, ar.y + ar.h, corner, corner);
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(HGDIOBJ::from(btn_brush));
            let _ = DeleteObject(HGDIOBJ::from(btn_pen));

            let swatch_brush = CreateSolidBrush(COLORREF(accent.to_colorref_bgr()));
            let swatch_pen = CreatePen(PS_SOLID, 1, COLORREF(accent.to_colorref_bgr()));
            let old_b = SelectObject(hdc, HGDIOBJ::from(swatch_brush));
            let old_p = SelectObject(hdc, HGDIOBJ::from(swatch_pen));
            let acx = ar.x + ar.w / 2;
            let acy = ar.y + ar.h / 2;
            let _ = RoundRect(
                hdc,
                acx - swatch_r,
                acy - swatch_r,
                acx + swatch_r,
                acy + swatch_r,
                swatch_r * 2,
                swatch_r * 2,
            );
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(HGDIOBJ::from(swatch_brush));
            let _ = DeleteObject(HGDIOBJ::from(swatch_pen));

            // Return to Windows button
            let rr = self.layout.return_rect;
            let ret_hovered = self.hover == Some(TopBarAction::ReturnToWindows);
            let ret_bg = if ret_hovered { accent } else { raised };
            let ret_fg = if ret_hovered {
                ColorRgb::new(0x0B, 0x0D, 0x10)
            } else {
                text_primary
            };
            let ret_brush = CreateSolidBrush(COLORREF(ret_bg.to_colorref_bgr()));
            let ret_pen = CreatePen(
                PS_SOLID,
                1,
                COLORREF(if ret_hovered {
                    accent.to_colorref_bgr()
                } else {
                    border.to_colorref_bgr()
                }),
            );
            let old_b = SelectObject(hdc, HGDIOBJ::from(ret_brush));
            let old_p = SelectObject(hdc, HGDIOBJ::from(ret_pen));
            let _ = RoundRect(hdc, rr.x, rr.y, rr.x + rr.w, rr.y + rr.h, corner, corner);
            SelectObject(hdc, old_b);
            SelectObject(hdc, old_p);
            let _ = DeleteObject(HGDIOBJ::from(ret_brush));
            let _ = DeleteObject(HGDIOBJ::from(ret_pen));

            SetTextColor(hdc, COLORREF(ret_fg.to_colorref_bgr()));
            let mut ret_rc = RECT {
                left: rr.x,
                top: rr.y,
                right: rr.x + rr.w,
                bottom: rr.y + rr.h,
            };
            let mut ret_text: Vec<u16> = "Return to Windows".encode_utf16().collect();
            let _ = DrawTextW(
                hdc,
                &mut ret_text,
                &mut ret_rc,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER,
            );

            SelectObject(hdc, old_font);
            let _ = DeleteObject(HGDIOBJ::from(font_bold));
        }
    }
}

struct DockState {
    controller_hwnd: HWND,
    hwnd: HWND,
    items: Vec<DockItem>,
    pinned_apps: Vec<String>,
    hide_windows_taskbar: bool,
    align_left: bool,
    layout: DockLayout,
    theme: ThemePalette,
    hovered: Option<usize>,
    tracking_mouse: bool,
    visibility: DockVisibility,
    auto_hide_enabled: bool,
    edge_reveal_px: i32,
    reveal_delay_ms: u32,
    hide_delay_ms: u32,
    has_visible_windows: bool,
    context_menu_open: bool,
    edge_hover_since: Option<Instant>,
    leave_since: Option<Instant>,
}

impl DockState {
    fn sync_windows(&mut self, windows: &[WindowInfo]) {
        self.items = build_dock_items_with_pins(windows, &self.pinned_apps);
        self.layout = DockLayout::compute(self.items.len());
        self.has_visible_windows = windows.iter().any(|w| !w.minimized);
        self.update_visibility_now(false);
        if self.visibility != DockVisibility::AutoHidden {
            self.reposition();
            self.render_layered();
        }
    }

    fn show_for_slate_mode(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        self.visibility = if self.auto_hide_enabled && self.has_visible_windows {
            DockVisibility::AutoHidden
        } else {
            DockVisibility::VisibleOnDesktop
        };
        if self.visibility == DockVisibility::AutoHidden {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        } else {
            self.reposition();
            self.render_layered();
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    fn hide_for_windows_mode(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        self.hovered = None;
        self.tracking_mouse = false;
        self.edge_hover_since = None;
        self.leave_since = None;
        self.visibility = DockVisibility::AutoHidden;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn update_visibility_now(&mut self, check_delays: bool) {
        if self.hwnd.is_invalid() {
            return;
        }

        let mut pt = POINT::default();
        let cursor_ok = unsafe { GetCursorPos(&mut pt) }.is_ok();
        let (_, screen_h) = primary_screen_size();
        let (dx, dy) = self.centered_position();

        let pointer_at_edge =
            cursor_ok && pt.y >= screen_h - self.edge_reveal_px && !is_foreground_fullscreen();
        let pointer_in_dock = cursor_ok
            && pt.x >= dx
            && pt.x < dx + self.layout.width
            && pt.y >= dy
            && pt.y < dy + self.layout.height;

        let desired = next_dock_visibility(
            self.visibility,
            self.auto_hide_enabled,
            self.has_visible_windows,
            pointer_at_edge,
            pointer_in_dock,
            self.context_menu_open,
        );

        let now = Instant::now();
        let next = if !check_delays {
            self.edge_hover_since = None;
            self.leave_since = None;
            desired
        } else {
            match (self.visibility, desired) {
                (DockVisibility::AutoHidden, DockVisibility::RevealedByEdge) => {
                    self.leave_since = None;
                    let start = self.edge_hover_since.get_or_insert(now);
                    if now.duration_since(*start).as_millis() >= u128::from(self.reveal_delay_ms) {
                        self.edge_hover_since = None;
                        DockVisibility::RevealedByEdge
                    } else {
                        DockVisibility::AutoHidden
                    }
                }
                (DockVisibility::RevealedByEdge, DockVisibility::AutoHidden) => {
                    self.edge_hover_since = None;
                    let start = self.leave_since.get_or_insert(now);
                    if now.duration_since(*start).as_millis() >= u128::from(self.hide_delay_ms) {
                        self.leave_since = None;
                        DockVisibility::AutoHidden
                    } else {
                        DockVisibility::RevealedByEdge
                    }
                }
                _ => {
                    self.edge_hover_since = None;
                    self.leave_since = None;
                    desired
                }
            }
        };

        if next != self.visibility {
            self.visibility = next;
            match self.visibility {
                DockVisibility::AutoHidden => unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                },
                DockVisibility::VisibleOnDesktop | DockVisibility::RevealedByEdge => {
                    self.reposition();
                    self.render_layered();
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    }
                }
            }
        }
    }

    fn reposition(&self) {
        let (x, y) = self.centered_position();
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                self.layout.width,
                self.layout.height,
                SWP_NOACTIVATE,
            );
        }
    }

    fn centered_position(&self) -> (i32, i32) {
        let (sw, sh) = primary_screen_size();
        if self.hide_windows_taskbar {
            let x = if self.align_left {
                14
            } else {
                (sw - self.layout.width) / 2
            };
            let y = sh - self.layout.height - 12;
            return (x, y.max(48));
        }

        let mut work = RECT::default();
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut work as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if ok.is_ok() {
            let x = if self.align_left {
                work.left + 14
            } else {
                work.left + ((work.right - work.left) - self.layout.width) / 2
            };
            let y = work.bottom - self.layout.height - 10;
            (x, y.max(work.top))
        } else {
            ((sw - self.layout.width) / 2, sh - self.layout.height - 58)
        }
    }

    fn render_layered(&self) {
        if self.hwnd.is_invalid() {
            return;
        }
        let Some(bgra) = render_dock_bgra(&self.layout, &self.items, &self.theme, self.hovered)
        else {
            return;
        };
        let Ok(bmp) = create_dib_bitmap(&bgra, self.layout.width, self.layout.height) else {
            return;
        };
        let (x, y) = self.centered_position();
        let pt_dst = POINT { x, y };
        let size = SIZE {
            cx: self.layout.width,
            cy: self.layout.height,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if !mem_dc.is_invalid() {
                let prev = SelectObject(mem_dc, HGDIOBJ::from(bmp));
                let _ = UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    Some(&pt_dst),
                    Some(&size),
                    Some(mem_dc),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(mem_dc, prev);
                let _ = DeleteDC(mem_dc);
            }
            let _ = DeleteObject(HGDIOBJ::from(bmp));
        }
    }

    fn handle_left_click(&self, idx: usize) {
        let Some(item) = self.items.get(idx) else {
            return;
        };
        if item.is_launcher {
            unsafe {
                let _ = PostMessageW(
                    Some(self.controller_hwnd),
                    WM_SLATE_TOGGLE_LAUNCHER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            return;
        }

        if let Some(&hwnd_raw) = item.hwnds.first() {
            if item.active && item.hwnds.len() == 1 {
                minimize_window(hwnd_raw);
            } else {
                focus_or_restore_window(hwnd_raw);
            }
            unsafe {
                let _ = PostMessageW(
                    Some(self.controller_hwnd),
                    WM_SLATE_REFRESH_WINDOWS,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            return;
        }

        launch_shell_target(&item.command, &item.label);
    }

    fn handle_right_click(&mut self, idx: usize) {
        let Some(item) = self.items.get(idx).cloned() else {
            return;
        };
        if item.is_launcher {
            return;
        }

        self.context_menu_open = true;
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                self.context_menu_open = false;
                return;
            };

            if !item.hwnds.is_empty() {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    DOCK_MENU_FOCUS as usize,
                    w!("Focus / Restore"),
                );
                let _ = AppendMenuW(menu, MF_STRING, DOCK_MENU_MINIMIZE as usize, w!("Minimize"));
                let _ = AppendMenuW(menu, MF_STRING, DOCK_MENU_MAXIMIZE as usize, w!("Maximize"));
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    DOCK_MENU_SNAP_LEFT as usize,
                    w!("Snap Left"),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    DOCK_MENU_SNAP_RIGHT as usize,
                    w!("Snap Right"),
                );
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    DOCK_MENU_CLOSE as usize,
                    w!("Close Window"),
                );
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let _ = AppendMenuW(menu, MF_STRING, DOCK_MENU_NEW as usize, w!("New Window"));
            let is_pinned = self
                .pinned_apps
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&item.command) || p.eq_ignore_ascii_case(&item.id));
            let pin_label = if is_pinned {
                w!("Unpin from Dock")
            } else {
                w!("Pin to Dock")
            };
            let _ = AppendMenuW(menu, MF_STRING, DOCK_MENU_PIN as usize, pin_label);

            let mut pt = POINT::default();
            let chosen = if GetCursorPos(&mut pt).is_ok() {
                let _ = SetForegroundWindow(self.hwnd);
                TrackPopupMenu(
                    menu,
                    TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN | TPM_RETURNCMD,
                    pt.x,
                    pt.y,
                    None,
                    self.hwnd,
                    None,
                )
                .0 as u32
            } else {
                0
            };
            let _ = DestroyMenu(menu);

            if let Some(&hwnd_raw) = item.hwnds.first() {
                match chosen {
                    DOCK_MENU_FOCUS => focus_or_restore_window(hwnd_raw),
                    DOCK_MENU_MINIMIZE => minimize_window(hwnd_raw),
                    DOCK_MENU_MAXIMIZE => maximize_window(hwnd_raw),
                    DOCK_MENU_SNAP_LEFT => snap_window(hwnd_raw, SnapTarget::LeftHalf),
                    DOCK_MENU_SNAP_RIGHT => snap_window(hwnd_raw, SnapTarget::RightHalf),
                    DOCK_MENU_CLOSE => close_window_gracefully(hwnd_raw),
                    DOCK_MENU_NEW => launch_shell_target(&item.command, &item.label),
                    DOCK_MENU_PIN => self.toggle_pin(&item),
                    _ => {}
                }
            } else if chosen == DOCK_MENU_NEW {
                launch_shell_target(&item.command, &item.label);
            } else if chosen == DOCK_MENU_PIN {
                self.toggle_pin(&item);
            }
        }
        self.context_menu_open = false;
        unsafe {
            let _ = PostMessageW(
                Some(self.controller_hwnd),
                WM_SLATE_REFRESH_WINDOWS,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn toggle_pin(&mut self, item: &DockItem) {
        let target = if item.command.is_empty() {
            item.id.clone()
        } else {
            item.command.clone()
        };
        if let Some(pos) = self
            .pinned_apps
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&target) || p.eq_ignore_ascii_case(&item.id))
        {
            self.pinned_apps.remove(pos);
            info!(app = %item.label, "Unpinned app from dock");
        } else {
            self.pinned_apps.push(target);
            info!(app = %item.label, "Pinned app to dock");
        }
    }
}

struct LauncherState {
    hwnd: HWND,
    theme: ThemePalette,
    apps: Vec<AppEntry>,
    query: String,
    selected: usize,
    visible: bool,
    width: i32,
    height: i32,
}

impl LauncherState {
    fn toggle(&mut self) {
        if self.visible {
            self.hide();
        } else {
            self.show();
        }
    }

    fn show(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        if self.apps.is_empty() {
            self.apps = discover_installed_apps();
        }
        self.query.clear();
        self.selected = 0;
        self.visible = true;

        let (sw, sh) = primary_screen_size();
        let x = (sw - self.width) / 2;
        let y = ((sh - self.height) / 2).max(48);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                self.width,
                self.height,
                SWP_NOSIZE,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn hide(&mut self) {
        if self.hwnd.is_invalid() || !self.visible {
            return;
        }
        self.visible = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn filtered(&self) -> Vec<&AppEntry> {
        filter_apps(&self.apps, &self.query)
    }

    fn launch_selected(&mut self) {
        let matches = self.filtered();
        if let Some(app) = matches.get(self.selected) {
            let target = app.launch_target.clone();
            let name = app.name.clone();
            self.hide();
            launch_shell_target(&target, &name);
        }
    }

    fn paint(&self) {
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let mem_dc = CreateCompatibleDC(Some(hdc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.width,
                    biHeight: -self.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = ptr::null_mut();
            let dib = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .unwrap_or_default();
            if !mem_dc.is_invalid() && !dib.is_invalid() {
                let prev = SelectObject(mem_dc, HGDIOBJ::from(dib));
                self.draw_contents(mem_dc);
                let _ = BitBlt(
                    hdc,
                    0,
                    0,
                    self.width,
                    self.height,
                    Some(mem_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                SelectObject(mem_dc, prev);
            } else {
                self.draw_contents(hdc);
            }
            if !dib.is_invalid() {
                let _ = DeleteObject(HGDIOBJ::from(dib));
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    unsafe fn draw_contents(&self, hdc: windows::Win32::Graphics::Gdi::HDC) {
        let surface = self.theme.surface_rgb();
        let raised = self.theme.raised_surface_rgb();
        let border = self.theme.border_rgb();
        let text_primary = self.theme.text_primary_rgb();
        let text_secondary = self.theme.text_secondary_rgb();
        let accent = self.theme.accent_rgb();

        let bg_brush = unsafe { CreateSolidBrush(COLORREF(surface.to_colorref_bgr())) };
        let full = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        unsafe {
            let _ = FillRect(hdc, &full, bg_brush);
            let _ = DeleteObject(HGDIOBJ::from(bg_brush));
        }

        // Outer border
        let border_pen = unsafe { CreatePen(PS_SOLID, 1, COLORREF(border.to_colorref_bgr())) };
        let hollow_brush = unsafe { CreateSolidBrush(COLORREF(surface.to_colorref_bgr())) };
        unsafe {
            let op = SelectObject(hdc, HGDIOBJ::from(border_pen));
            let ob = SelectObject(hdc, HGDIOBJ::from(hollow_brush));
            let _ = RoundRect(hdc, 0, 0, self.width, self.height, 14, 14);
            SelectObject(hdc, op);
            SelectObject(hdc, ob);
            let _ = DeleteObject(HGDIOBJ::from(border_pen));
            let _ = DeleteObject(HGDIOBJ::from(hollow_brush));
        }

        // Search box
        let search_rc = RECT {
            left: 16,
            top: 16,
            right: self.width - 16,
            bottom: 58,
        };
        let search_brush = unsafe { CreateSolidBrush(COLORREF(raised.to_colorref_bgr())) };
        let accent_pen = unsafe { CreatePen(PS_SOLID, 1, COLORREF(accent.to_colorref_bgr())) };
        unsafe {
            let ob = SelectObject(hdc, HGDIOBJ::from(search_brush));
            let op = SelectObject(hdc, HGDIOBJ::from(accent_pen));
            let _ = RoundRect(
                hdc,
                search_rc.left,
                search_rc.top,
                search_rc.right,
                search_rc.bottom,
                10,
                10,
            );
            SelectObject(hdc, ob);
            SelectObject(hdc, op);
            let _ = DeleteObject(HGDIOBJ::from(search_brush));
            let _ = DeleteObject(HGDIOBJ::from(accent_pen));
        }

        let font_bold = unsafe {
            CreateFontW(
                -16,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };
        let font_item = unsafe {
            CreateFontW(
                -15,
                0,
                0,
                0,
                FW_MEDIUM.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };

        unsafe {
            let _ = SetBkMode(hdc, TRANSPARENT);
            let old_font = SelectObject(hdc, HGDIOBJ::from(font_bold));

            let mut text_rc = RECT {
                left: search_rc.left + 14,
                top: search_rc.top,
                right: search_rc.right - 14,
                bottom: search_rc.bottom,
            };
            let display_query = if self.query.is_empty() {
                SetTextColor(hdc, COLORREF(text_secondary.to_colorref_bgr()));
                "Search applications...".to_string()
            } else {
                SetTextColor(hdc, COLORREF(text_primary.to_colorref_bgr()));
                format!("{}|", self.query)
            };
            let mut q_u16: Vec<u16> = display_query.encode_utf16().collect();
            let _ = DrawTextW(
                hdc,
                &mut q_u16,
                &mut text_rc,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS,
            );

            // Result rows (up to 9)
            SelectObject(hdc, HGDIOBJ::from(font_item));
            let matches = self.filtered();
            let row_h = 40;
            let start_y = 72;
            for (idx, app) in matches.iter().take(9).enumerate() {
                let y = start_y + (idx as i32) * row_h;
                let is_sel = idx == self.selected;
                if is_sel {
                    let row_brush = CreateSolidBrush(COLORREF(raised.to_colorref_bgr()));
                    let row_pen = CreatePen(PS_SOLID, 1, COLORREF(accent.to_colorref_bgr()));
                    let ob = SelectObject(hdc, HGDIOBJ::from(row_brush));
                    let op = SelectObject(hdc, HGDIOBJ::from(row_pen));
                    let _ = RoundRect(hdc, 16, y, self.width - 16, y + row_h - 4, 8, 8);
                    SelectObject(hdc, ob);
                    SelectObject(hdc, op);
                    let _ = DeleteObject(HGDIOBJ::from(row_brush));
                    let _ = DeleteObject(HGDIOBJ::from(row_pen));
                    SetTextColor(hdc, COLORREF(accent.to_colorref_bgr()));
                } else {
                    SetTextColor(hdc, COLORREF(text_primary.to_colorref_bgr()));
                }

                let mut row_rc = RECT {
                    left: 28,
                    top: y,
                    right: self.width - 28,
                    bottom: y + row_h - 4,
                };
                let mut label_u16: Vec<u16> = app.name.encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut label_u16,
                    &mut row_rc,
                    DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS,
                );
            }

            SelectObject(hdc, old_font);
            let _ = DeleteObject(HGDIOBJ::from(font_bold));
            let _ = DeleteObject(HGDIOBJ::from(font_item));
        }
    }
}

struct OverviewState {
    controller_hwnd: HWND,
    hwnd: HWND,
    theme: ThemePalette,
    windows: Vec<WindowInfo>,
    layout: OverviewLayout,
    selected: usize,
    visible: bool,
    thumbnails: Vec<isize>,
    width: i32,
    height: i32,
    top_offset: i32,
}

impl OverviewState {
    fn toggle(&mut self) {
        if self.visible {
            self.hide();
        } else {
            self.show();
        }
    }

    fn show(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        let (sw, sh) = primary_screen_size();
        let top_bar_h = top_bar_height_for_screen(sh);
        self.top_offset = top_bar_h;
        self.width = sw;
        self.height = (sh - top_bar_h).max(200);
        self.windows = enumerate_app_windows();
        self.layout = OverviewLayout::compute(self.width, self.height, self.windows.len());
        self.selected = 0;
        self.visible = true;

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                self.top_offset,
                self.width,
                self.height,
                windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0),
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.rebuild_thumbnails();
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn hide(&mut self) {
        self.clear_thumbnails();
        if self.hwnd.is_invalid() || !self.visible {
            return;
        }
        self.visible = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn clear_thumbnails(&mut self) {
        for thumb in self.thumbnails.drain(..) {
            if thumb != 0 {
                unsafe {
                    let _ = DwmUnregisterThumbnail(thumb);
                }
            }
        }
    }

    fn rebuild_thumbnails(&mut self) {
        self.clear_thumbnails();
        if !self.visible || self.hwnd.is_invalid() {
            return;
        }
        for (win, rect) in self.windows.iter().zip(self.layout.card_rects.iter()) {
            if win.minimized {
                continue;
            }
            let src = HWND(win.hwnd_raw as *mut core::ffi::c_void);
            if let Ok(thumb) = unsafe { DwmRegisterThumbnail(self.hwnd, src) } {
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION
                        | DWM_TNP_VISIBLE
                        | DWM_TNP_OPACITY
                        | DWM_TNP_SOURCECLIENTAREAONLY,
                    rcDestination: RECT {
                        left: rect.x + 10,
                        top: rect.y + 38,
                        right: rect.x + rect.w - 10,
                        bottom: rect.y + rect.h - 10,
                    },
                    opacity: 255,
                    fVisible: true.into(),
                    fSourceClientAreaOnly: false.into(),
                    ..Default::default()
                };
                unsafe {
                    let _ = DwmUpdateThumbnailProperties(thumb, &props);
                }
                self.thumbnails.push(thumb);
            }
        }
    }

    fn focus_selected(&mut self) {
        if let Some(win) = self.windows.get(self.selected) {
            let hwnd_raw = win.hwnd_raw;
            self.hide();
            focus_or_restore_window(hwnd_raw);
        }
    }

    fn snap_selected(&mut self, target: SnapTarget) {
        if let Some(win) = self.windows.get(self.selected) {
            let hwnd_raw = win.hwnd_raw;
            self.hide();
            snap_window(hwnd_raw, target);
        }
    }

    fn close_selected(&mut self) {
        if let Some(win) = self.windows.get(self.selected) {
            close_window_gracefully(win.hwnd_raw);
            unsafe {
                let _ = PostMessageW(
                    Some(self.controller_hwnd),
                    WM_SLATE_REFRESH_WINDOWS,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn paint(&self) {
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let mem_dc = CreateCompatibleDC(Some(hdc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.width,
                    biHeight: -self.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = ptr::null_mut();
            let dib = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .unwrap_or_default();
            if !mem_dc.is_invalid() && !dib.is_invalid() {
                let prev = SelectObject(mem_dc, HGDIOBJ::from(dib));
                self.draw_contents(mem_dc);
                let _ = BitBlt(
                    hdc,
                    0,
                    0,
                    self.width,
                    self.height,
                    Some(mem_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                SelectObject(mem_dc, prev);
            } else {
                self.draw_contents(hdc);
            }
            if !dib.is_invalid() {
                let _ = DeleteObject(HGDIOBJ::from(dib));
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    unsafe fn draw_contents(&self, hdc: windows::Win32::Graphics::Gdi::HDC) {
        let bg = self.theme.background_rgb();
        let surface = self.theme.surface_rgb();
        let raised = self.theme.raised_surface_rgb();
        let border = self.theme.border_rgb();
        let text_primary = self.theme.text_primary_rgb();
        let text_secondary = self.theme.text_secondary_rgb();
        let accent = self.theme.accent_rgb();

        let bg_brush = unsafe { CreateSolidBrush(COLORREF(bg.to_colorref_bgr())) };
        let full = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        unsafe {
            let _ = FillRect(hdc, &full, bg_brush);
            let _ = DeleteObject(HGDIOBJ::from(bg_brush));
        }

        let font_title = unsafe {
            CreateFontW(
                -18,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };
        let font_card = unsafe {
            CreateFontW(
                -14,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };

        unsafe {
            let _ = SetBkMode(hdc, TRANSPARENT);
            let old_font = SelectObject(hdc, HGDIOBJ::from(font_title));

            SetTextColor(hdc, COLORREF(text_primary.to_colorref_bgr()));
            let mut hdr_rc = RECT {
                left: 48,
                top: 24,
                right: self.width - 48,
                bottom: 62,
            };
            let header = if self.windows.is_empty() {
                "Activities Overview — No open windows".to_string()
            } else {
                format!(
                    "Activities Overview ({} windows) — Arrows: select  •  Enter: focus  •  L/R/M: snap  •  Del: close",
                    self.windows.len()
                )
            };
            let mut hdr_u16: Vec<u16> = header.encode_utf16().collect();
            let _ = DrawTextW(
                hdc,
                &mut hdr_u16,
                &mut hdr_rc,
                DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS,
            );

            SelectObject(hdc, HGDIOBJ::from(font_card));
            for (idx, (win, rect)) in self
                .windows
                .iter()
                .zip(self.layout.card_rects.iter())
                .enumerate()
            {
                let is_sel = idx == self.selected;
                let card_bg = if is_sel { raised } else { surface };
                let card_border = if is_sel { accent } else { border };
                let c_brush = CreateSolidBrush(COLORREF(card_bg.to_colorref_bgr()));
                let c_pen = CreatePen(
                    PS_SOLID,
                    if is_sel { 2 } else { 1 },
                    COLORREF(card_border.to_colorref_bgr()),
                );
                let ob = SelectObject(hdc, HGDIOBJ::from(c_brush));
                let op = SelectObject(hdc, HGDIOBJ::from(c_pen));
                let _ = RoundRect(
                    hdc,
                    rect.x,
                    rect.y,
                    rect.x + rect.w,
                    rect.y + rect.h,
                    12,
                    12,
                );
                SelectObject(hdc, ob);
                SelectObject(hdc, op);
                let _ = DeleteObject(HGDIOBJ::from(c_brush));
                let _ = DeleteObject(HGDIOBJ::from(c_pen));

                SetTextColor(
                    hdc,
                    COLORREF(if is_sel {
                        accent.to_colorref_bgr()
                    } else {
                        text_primary.to_colorref_bgr()
                    }),
                );
                let mut title_rc = RECT {
                    left: rect.x + 12,
                    top: rect.y + 8,
                    right: rect.x + rect.w - 12,
                    bottom: rect.y + 32,
                };
                let mut title_u16: Vec<u16> = win.title.encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut title_u16,
                    &mut title_rc,
                    DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS,
                );

                if win.minimized {
                    SetTextColor(hdc, COLORREF(text_secondary.to_colorref_bgr()));
                    let mut min_rc = RECT {
                        left: rect.x + 12,
                        top: rect.y + 40,
                        right: rect.x + rect.w - 12,
                        bottom: rect.y + rect.h - 12,
                    };
                    let mut min_u16: Vec<u16> = "Minimized".encode_utf16().collect();
                    let _ = DrawTextW(
                        hdc,
                        &mut min_u16,
                        &mut min_rc,
                        DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                    );
                }
            }

            SelectObject(hdc, old_font);
            let _ = DeleteObject(HGDIOBJ::from(font_title));
            let _ = DeleteObject(HGDIOBJ::from(font_card));
        }
    }
}

struct QuickSettingsState {
    controller_hwnd: HWND,
    hwnd: HWND,
    theme: ThemePalette,
    auto_hide_enabled: bool,
    show_clock: bool,
    snapshot: SystemSnapshot,
    hovered_row: Option<usize>,
    visible: bool,
    width: i32,
    height: i32,
}

impl QuickSettingsState {
    fn toggle(&mut self, snapshot: SystemSnapshot, anchor_right_x: i32, top_y: i32) {
        if self.visible {
            self.hide();
        } else {
            self.show(snapshot, anchor_right_x, top_y);
        }
    }

    fn show(&mut self, snapshot: SystemSnapshot, anchor_right_x: i32, top_y: i32) {
        if self.hwnd.is_invalid() {
            return;
        }
        self.snapshot = snapshot;
        self.hovered_row = None;
        self.visible = true;
        let x = (anchor_right_x - self.width).max(12);
        let y = top_y + 6;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                self.width,
                self.height,
                windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0),
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn hide(&mut self) {
        if self.hwnd.is_invalid() || !self.visible {
            return;
        }
        self.visible = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn row_labels(&self) -> [String; 7] {
        [
            format!("Accent Color: {}", self.theme.accent),
            format!(
                "Dock Auto-hide: {}",
                if self.auto_hide_enabled { "On" } else { "Off" }
            ),
            format!(
                "Top Bar Clock: {}",
                if self.show_clock { "On" } else { "Off" }
            ),
            "Open Config File".to_string(),
            "Display Settings".to_string(),
            "Network & Wi-Fi Settings".to_string(),
            "Sound Settings".to_string(),
        ]
    }

    fn activate_row(&mut self, idx: usize) {
        match idx {
            0 => unsafe {
                let _ = PostMessageW(
                    Some(self.controller_hwnd),
                    WM_SLATE_CYCLE_ACCENT,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
            1 => unsafe {
                let _ = PostMessageW(
                    Some(self.controller_hwnd),
                    WM_SLATE_TOGGLE_DOCK_AUTOHIDE,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
            2 => unsafe {
                let _ = PostMessageW(
                    Some(self.controller_hwnd),
                    WM_SLATE_TOGGLE_CLOCK,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
            3 => {
                self.hide();
                unsafe {
                    let _ = PostMessageW(
                        Some(self.controller_hwnd),
                        WM_SLATE_OPEN_CONFIG,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            4 => {
                self.hide();
                launch_shell_target("ms-settings:display", "Display Settings");
            }
            5 => {
                self.hide();
                launch_shell_target("ms-settings:network", "Network Settings");
            }
            6 => {
                self.hide();
                launch_shell_target("ms-settings:sound", "Sound Settings");
            }
            _ => {}
        }
    }

    fn paint(&self) {
        if self.hwnd.is_invalid() {
            return;
        }
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let mem_dc = CreateCompatibleDC(Some(hdc));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.width,
                    biHeight: -self.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = ptr::null_mut();
            let dib = CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .unwrap_or_default();
            if !mem_dc.is_invalid() && !dib.is_invalid() {
                let prev = SelectObject(mem_dc, HGDIOBJ::from(dib));
                self.draw_contents(mem_dc);
                let _ = BitBlt(
                    hdc,
                    0,
                    0,
                    self.width,
                    self.height,
                    Some(mem_dc),
                    0,
                    0,
                    SRCCOPY,
                );
                SelectObject(mem_dc, prev);
            } else {
                self.draw_contents(hdc);
            }
            if !dib.is_invalid() {
                let _ = DeleteObject(HGDIOBJ::from(dib));
            }
            if !mem_dc.is_invalid() {
                let _ = DeleteDC(mem_dc);
            }
            let _ = EndPaint(self.hwnd, &ps);
        }
    }

    unsafe fn draw_contents(&self, hdc: windows::Win32::Graphics::Gdi::HDC) {
        let surface = self.theme.surface_rgb();
        let raised = self.theme.raised_surface_rgb();
        let border = self.theme.border_rgb();
        let text_primary = self.theme.text_primary_rgb();
        let text_secondary = self.theme.text_secondary_rgb();
        let accent = self.theme.accent_rgb();

        let bg_brush = unsafe { CreateSolidBrush(COLORREF(surface.to_colorref_bgr())) };
        let full = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        unsafe {
            let _ = FillRect(hdc, &full, bg_brush);
            let _ = DeleteObject(HGDIOBJ::from(bg_brush));
        }

        let border_pen = unsafe { CreatePen(PS_SOLID, 1, COLORREF(border.to_colorref_bgr())) };
        let hollow_brush = unsafe { CreateSolidBrush(COLORREF(surface.to_colorref_bgr())) };
        unsafe {
            let op = SelectObject(hdc, HGDIOBJ::from(border_pen));
            let ob = SelectObject(hdc, HGDIOBJ::from(hollow_brush));
            let _ = RoundRect(hdc, 0, 0, self.width, self.height, 12, 12);
            SelectObject(hdc, op);
            SelectObject(hdc, ob);
            let _ = DeleteObject(HGDIOBJ::from(border_pen));
            let _ = DeleteObject(HGDIOBJ::from(hollow_brush));
        }

        let font_bold = unsafe {
            CreateFontW(
                -15,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };
        let font_item = unsafe {
            CreateFontW(
                -14,
                0,
                0,
                0,
                FW_MEDIUM.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };

        unsafe {
            let _ = SetBkMode(hdc, TRANSPARENT);
            let old_font = SelectObject(hdc, HGDIOBJ::from(font_bold));

            SetTextColor(hdc, COLORREF(text_primary.to_colorref_bgr()));
            let mut hdr_rc = RECT {
                left: 16,
                top: 12,
                right: self.width - 16,
                bottom: 36,
            };
            let mut hdr_u16: Vec<u16> = "Quick Settings".encode_utf16().collect();
            let _ = DrawTextW(hdc, &mut hdr_u16, &mut hdr_rc, DT_SINGLELINE | DT_VCENTER);

            SelectObject(hdc, HGDIOBJ::from(font_item));
            SetTextColor(hdc, COLORREF(text_secondary.to_colorref_bgr()));
            let bat = read_battery_status().unwrap_or_else(|| "AC".to_string());
            let stats = format!(
                "CPU {}%  •  RAM {:.1}/{:.1} GB  •  {bat}",
                self.snapshot.cpu_percent, self.snapshot.ram_used_gb, self.snapshot.ram_total_gb
            );
            let mut stats_rc = RECT {
                left: 16,
                top: 38,
                right: self.width - 16,
                bottom: 62,
            };
            let mut stats_u16: Vec<u16> = stats.encode_utf16().collect();
            let _ = DrawTextW(
                hdc,
                &mut stats_u16,
                &mut stats_rc,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );

            let start_y = 74;
            let row_h = 38;
            for (idx, label) in self.row_labels().iter().enumerate() {
                let y = start_y + (idx as i32) * row_h;
                let hovered = self.hovered_row == Some(idx);
                let row_brush = CreateSolidBrush(COLORREF(if hovered {
                    raised.to_colorref_bgr()
                } else {
                    surface.to_colorref_bgr()
                }));
                let row_pen = CreatePen(
                    PS_SOLID,
                    1,
                    COLORREF(if hovered {
                        accent.to_colorref_bgr()
                    } else {
                        border.to_colorref_bgr()
                    }),
                );
                let ob = SelectObject(hdc, HGDIOBJ::from(row_brush));
                let op = SelectObject(hdc, HGDIOBJ::from(row_pen));
                let _ = RoundRect(hdc, 14, y, self.width - 14, y + row_h - 4, 8, 8);
                SelectObject(hdc, ob);
                SelectObject(hdc, op);
                let _ = DeleteObject(HGDIOBJ::from(row_brush));
                let _ = DeleteObject(HGDIOBJ::from(row_pen));

                SetTextColor(
                    hdc,
                    COLORREF(if hovered {
                        accent.to_colorref_bgr()
                    } else {
                        text_primary.to_colorref_bgr()
                    }),
                );
                let mut rc = RECT {
                    left: 26,
                    top: y,
                    right: self.width - 26,
                    bottom: y + row_h - 4,
                };
                let mut lbl_u16: Vec<u16> = label.encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut lbl_u16,
                    &mut rc,
                    DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS,
                );
            }

            SelectObject(hdc, old_font);
            let _ = DeleteObject(HGDIOBJ::from(font_bold));
            let _ = DeleteObject(HGDIOBJ::from(font_item));
        }
    }
}

struct ShellState {
    mode: ModeController,
    config: SlateConfig,
    user_config_path: Option<PathBuf>,
    controller_hwnd: HWND,
    backdrop_hwnd: HWND,
    top_bar: *mut TopBarState,
    dock: *mut DockState,
    launcher: *mut LauncherState,
    overview: *mut OverviewState,
    quick_settings: *mut QuickSettingsState,
    hotkey_registered: bool,
    tray_added: bool,
    tray_icon: HICON,
    owns_tray_icon: bool,
    taskbar_hidden: bool,
    win_event_hook_fg: HWINEVENTHOOK,
    win_event_hook_obj: HWINEVENTHOOK,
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
                if self.config.dock.hide_windows_taskbar {
                    set_windows_taskbar_visible(false);
                    set_windows_desktop_icons_visible(false);
                    self.taskbar_hidden = true;
                }
                show_backdrop_at_bottom(self.backdrop_hwnd);
                if !self.top_bar.is_null() {
                    unsafe { &mut *self.top_bar }.show();
                }
                self.install_window_hooks();
                self.refresh_windows();
                if !self.dock.is_null() {
                    unsafe { &mut *self.dock }.show_for_slate_mode();
                }
                unsafe {
                    let _ = SetTimer(Some(self.controller_hwnd), TIMER_DOCK_EDGE_ID, 100, None);
                }
                self.mode.commit();
                info!("Entered Slate mode");
            }
            DesktopMode::Windows => {
                self.hide_all_surfaces();
                self.mode.commit();
                info!("Returned to Windows mode");
            }
            DesktopMode::Transitioning => {
                self.recover_to_windows();
            }
        }
    }

    fn hide_all_surfaces(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.controller_hwnd), TIMER_DOCK_EDGE_ID);
        }
        self.remove_window_hooks();
        if !self.launcher.is_null() {
            unsafe { &mut *self.launcher }.hide();
        }
        if !self.overview.is_null() {
            unsafe { &mut *self.overview }.hide();
        }
        if !self.quick_settings.is_null() {
            unsafe { &mut *self.quick_settings }.hide();
        }
        if !self.dock.is_null() {
            unsafe { &mut *self.dock }.hide_for_windows_mode();
        }
        if !self.top_bar.is_null() {
            unsafe { &mut *self.top_bar }.hide();
        }
        hide_backdrop(self.backdrop_hwnd);
        if self.taskbar_hidden {
            set_windows_desktop_icons_visible(true);
            set_windows_taskbar_visible(true);
            self.taskbar_hidden = false;
        }
    }

    fn recover_to_windows(&mut self) {
        self.hide_all_surfaces();
        self.mode.recover_to_windows();
        info!("Recovered safely to Windows mode");
    }

    fn refresh_windows(&mut self) {
        if self.mode.mode() != DesktopMode::Slate && self.mode.mode() != DesktopMode::Transitioning
        {
            return;
        }
        let windows = enumerate_app_windows();
        if !self.dock.is_null() {
            unsafe { &mut *self.dock }.sync_windows(&windows);
        }
    }

    fn install_window_hooks(&mut self) {
        if !self.win_event_hook_fg.is_invalid() {
            return;
        }
        unsafe {
            self.win_event_hook_fg = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_MINIMIZEEND,
                None,
                Some(win_event_callback),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
            self.win_event_hook_obj = SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_HIDE,
                None,
                Some(win_event_callback),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }
    }

    fn remove_window_hooks(&mut self) {
        unsafe {
            if !self.win_event_hook_fg.is_invalid() {
                let _ = UnhookWinEvent(self.win_event_hook_fg);
                self.win_event_hook_fg = HWINEVENTHOOK::default();
            }
            if !self.win_event_hook_obj.is_invalid() {
                let _ = UnhookWinEvent(self.win_event_hook_obj);
                self.win_event_hook_obj = HWINEVENTHOOK::default();
            }
        }
    }

    fn cycle_accent(&mut self) {
        let (name, hex) = next_accent_preset(&self.config.theme.accent);
        self.config.theme.accent = hex.to_string();
        info!(accent = name, hex, "Switched Slate accent color");

        if !self.top_bar.is_null() {
            let tb = unsafe { &mut *self.top_bar };
            tb.theme = self.config.theme.clone();
            unsafe {
                let _ = InvalidateRect(Some(tb.hwnd), None, false);
            }
        }
        if !self.dock.is_null() {
            let dk = unsafe { &mut *self.dock };
            dk.theme = self.config.theme.clone();
            dk.render_layered();
        }
        if !self.launcher.is_null() {
            let ln = unsafe { &mut *self.launcher };
            ln.theme = self.config.theme.clone();
            if ln.visible {
                unsafe {
                    let _ = InvalidateRect(Some(ln.hwnd), None, false);
                }
            }
        }
        if !self.overview.is_null() {
            let ov = unsafe { &mut *self.overview };
            ov.theme = self.config.theme.clone();
            if ov.visible {
                unsafe {
                    let _ = InvalidateRect(Some(ov.hwnd), None, false);
                }
            }
        }
        if !self.quick_settings.is_null() {
            let qs = unsafe { &mut *self.quick_settings };
            qs.theme = self.config.theme.clone();
            if qs.visible {
                unsafe {
                    let _ = InvalidateRect(Some(qs.hwnd), None, false);
                }
            }
        }

        if let Some(path) = self.user_config_path.as_deref() {
            if let Err(err) = self.config.save_to_path(path) {
                warn!(path = %path.display(), %err, "Failed to persist accent preference");
            }
        }
    }

    fn toggle_dock_autohide(&mut self) {
        self.config.dock.auto_hide_when_apps_visible =
            !self.config.dock.auto_hide_when_apps_visible;
        let enabled = self.config.dock.auto_hide_when_apps_visible;
        if !self.dock.is_null() {
            let dk = unsafe { &mut *self.dock };
            dk.auto_hide_enabled = enabled;
            dk.update_visibility_now(false);
        }
        if !self.quick_settings.is_null() {
            let qs = unsafe { &mut *self.quick_settings };
            qs.auto_hide_enabled = enabled;
            if qs.visible {
                unsafe {
                    let _ = InvalidateRect(Some(qs.hwnd), None, false);
                }
            }
        }
        if let Some(path) = self.user_config_path.as_deref() {
            if let Err(err) = self.config.save_to_path(path) {
                warn!(path = %path.display(), %err, "Failed to persist dock auto-hide setting");
            }
        }
    }

    fn toggle_clock(&mut self) {
        self.config.top_bar.show_clock = !self.config.top_bar.show_clock;
        let show = self.config.top_bar.show_clock;
        if !self.top_bar.is_null() {
            let tb = unsafe { &mut *self.top_bar };
            tb.show_clock = show;
            unsafe {
                let _ = InvalidateRect(Some(tb.hwnd), None, false);
            }
        }
        if !self.quick_settings.is_null() {
            let qs = unsafe { &mut *self.quick_settings };
            qs.show_clock = show;
            if qs.visible {
                unsafe {
                    let _ = InvalidateRect(Some(qs.hwnd), None, false);
                }
            }
        }
        if let Some(path) = self.user_config_path.as_deref() {
            let _ = self.config.save_to_path(path);
        }
    }

    fn open_user_config(&self) {
        if let Some(path) = self.user_config_path.as_deref() {
            if !path.exists() {
                let _ = self.config.save_to_path(path);
            }
            let target = path.to_string_lossy().into_owned();
            launch_shell_target(&target, "Slate Config");
        }
    }

    fn show_tray_menu(&mut self) {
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
        self.hide_all_surfaces();

        unsafe {
            GLOBAL_CONTROLLER_HWND = 0;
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
            if self.owns_tray_icon && !self.tray_icon.is_invalid() {
                let _ = DestroyIcon(self.tray_icon);
                self.tray_icon = HICON::default();
                self.owns_tray_icon = false;
            }
            if !self.quick_settings.is_null() {
                let hwnd = (*self.quick_settings).hwnd;
                if !hwnd.is_invalid() {
                    let _ = DestroyWindow(hwnd);
                    (*self.quick_settings).hwnd = HWND::default();
                }
            }
            if !self.overview.is_null() {
                (*self.overview).clear_thumbnails();
                let hwnd = (*self.overview).hwnd;
                if !hwnd.is_invalid() {
                    let _ = DestroyWindow(hwnd);
                    (*self.overview).hwnd = HWND::default();
                }
            }
            if !self.launcher.is_null() {
                let hwnd = (*self.launcher).hwnd;
                if !hwnd.is_invalid() {
                    let _ = DestroyWindow(hwnd);
                    (*self.launcher).hwnd = HWND::default();
                }
            }
            if !self.dock.is_null() {
                let hwnd = (*self.dock).hwnd;
                if !hwnd.is_invalid() {
                    let _ = DestroyWindow(hwnd);
                    (*self.dock).hwnd = HWND::default();
                }
            }
            if !self.top_bar.is_null() {
                let hwnd = (*self.top_bar).hwnd;
                if !hwnd.is_invalid() {
                    let _ = DestroyWindow(hwnd);
                    (*self.top_bar).hwnd = HWND::default();
                }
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
    let backdrop_color = config.slate_config.theme.background_rgb();
    register_window_classes(instance, backdrop_color)?;

    let (width, height) = primary_screen_size();

    let mut backdrop_state = Box::new(BackdropState {
        wallpaper_path: config.wallpaper_path,
        fallback_color: backdrop_color,
        bitmap: HBITMAP::default(),
        width,
        height,
    });
    backdrop_state.rebuild_bitmap(width, height);
    let backdrop_state_ptr: *mut BackdropState = &mut *backdrop_state;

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
            Some(backdrop_state_ptr.cast()),
        )
    }
    .map_err(|err| {
        backdrop_state.release_bitmap();
        PlatformError {
            message: format!("Failed to create backdrop window: {err}"),
        }
    })?;

    let top_bar_height = top_bar_height_for_screen(height);
    let mut top_bar_state = Box::new(TopBarState {
        controller_hwnd: HWND::default(),
        hwnd: HWND::default(),
        layout: TopBarLayout::compute(width, top_bar_height),
        theme: config.slate_config.theme.clone(),
        show_clock: config.slate_config.top_bar.show_clock,
        reserve_work_area: config.slate_config.top_bar.reserve_work_area,
        appbar_registered: false,
        hover: None,
        tracking_mouse: false,
        monitor: SystemMonitor::new(),
        snapshot: SystemSnapshot::default(),
        tick_count: 0,
    });

    let dock_items = build_dock_items_with_pins(&[], &config.slate_config.dock.pinned_apps);
    let dock_layout = DockLayout::compute(dock_items.len());
    let mut dock_state = Box::new(DockState {
        controller_hwnd: HWND::default(),
        hwnd: HWND::default(),
        items: dock_items,
        pinned_apps: config.slate_config.dock.pinned_apps.clone(),
        hide_windows_taskbar: config.slate_config.dock.hide_windows_taskbar,
        align_left: config
            .slate_config
            .dock
            .alignment
            .eq_ignore_ascii_case("left"),
        layout: dock_layout,
        theme: config.slate_config.theme.clone(),
        hovered: None,
        tracking_mouse: false,
        visibility: DockVisibility::VisibleOnDesktop,
        auto_hide_enabled: config.slate_config.dock.auto_hide_when_apps_visible,
        edge_reveal_px: config.slate_config.dock.edge_reveal_px.max(2) as i32,
        reveal_delay_ms: config.slate_config.dock.reveal_delay_ms,
        hide_delay_ms: config.slate_config.dock.hide_delay_ms,
        has_visible_windows: false,
        context_menu_open: false,
        edge_hover_since: None,
        leave_since: None,
    });

    let mut launcher_state = Box::new(LauncherState {
        hwnd: HWND::default(),
        theme: config.slate_config.theme.clone(),
        apps: Vec::new(),
        query: String::new(),
        selected: 0,
        visible: false,
        width: 560,
        height: 450,
    });

    let mut overview_state = Box::new(OverviewState {
        controller_hwnd: HWND::default(),
        hwnd: HWND::default(),
        theme: config.slate_config.theme.clone(),
        windows: Vec::new(),
        layout: OverviewLayout::compute(width, height, 0),
        selected: 0,
        visible: false,
        thumbnails: Vec::new(),
        width,
        height: (height - top_bar_height).max(200),
        top_offset: top_bar_height,
    });

    let mut quick_settings_state = Box::new(QuickSettingsState {
        controller_hwnd: HWND::default(),
        hwnd: HWND::default(),
        theme: config.slate_config.theme.clone(),
        auto_hide_enabled: config.slate_config.dock.auto_hide_when_apps_visible,
        show_clock: config.slate_config.top_bar.show_clock,
        snapshot: SystemSnapshot::default(),
        hovered_row: None,
        visible: false,
        width: 340,
        height: 354,
    });

    let mut state = Box::new(ShellState {
        mode: ModeController::new(),
        config: config.slate_config,
        user_config_path: config.user_config_path,
        controller_hwnd: HWND::default(),
        backdrop_hwnd,
        top_bar: ptr::null_mut(),
        dock: ptr::null_mut(),
        launcher: &mut *launcher_state,
        overview: &mut *overview_state,
        quick_settings: &mut *quick_settings_state,
        hotkey_registered: false,
        tray_added: false,
        tray_icon: HICON::default(),
        owns_tray_icon: false,
        taskbar_hidden: false,
        win_event_hook_fg: HWINEVENTHOOK::default(),
        win_event_hook_obj: HWINEVENTHOOK::default(),
    });

    let state_ptr: *mut ShellState = &mut *state;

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
            backdrop_state.release_bitmap();
            return Err(PlatformError {
                message: format!("Failed to create controller window: {err}"),
            });
        }
    };
    state.controller_hwnd = controller_hwnd;
    unsafe {
        GLOBAL_CONTROLLER_HWND = controller_hwnd.0 as isize;
    }
    top_bar_state.controller_hwnd = controller_hwnd;
    dock_state.controller_hwnd = controller_hwnd;
    overview_state.controller_hwnd = controller_hwnd;
    quick_settings_state.controller_hwnd = controller_hwnd;

    if state.config.top_bar.enabled {
        let tb_ptr: *mut TopBarState = &mut *top_bar_state;
        if let Ok(hwnd) = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                TOP_BAR_CLASS,
                w!("Slate Top Bar"),
                WS_POPUP,
                0,
                0,
                width,
                top_bar_height,
                None,
                None,
                Some(instance),
                Some(tb_ptr.cast()),
            )
        } {
            top_bar_state.hwnd = hwnd;
            state.top_bar = tb_ptr;
        }
    }

    if state.config.dock.enabled {
        let dk_ptr: *mut DockState = &mut *dock_state;
        let (dx, dy) = dock_state.centered_position();
        if let Ok(hwnd) = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                DOCK_CLASS,
                w!("Slate Dock"),
                WS_POPUP,
                dx,
                dy,
                dock_state.layout.width,
                dock_state.layout.height,
                None,
                None,
                Some(instance),
                Some(dk_ptr.cast()),
            )
        } {
            dock_state.hwnd = hwnd;
            state.dock = dk_ptr;
        }
    }

    let ln_ptr: *mut LauncherState = &mut *launcher_state;
    if let Ok(hwnd) = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            LAUNCHER_CLASS,
            w!("Slate Launcher"),
            WS_POPUP,
            0,
            0,
            launcher_state.width,
            launcher_state.height,
            None,
            None,
            Some(instance),
            Some(ln_ptr.cast()),
        )
    } {
        launcher_state.hwnd = hwnd;
        state.launcher = ln_ptr;
    } else {
        state.launcher = ptr::null_mut();
    }

    let ov_ptr: *mut OverviewState = &mut *overview_state;
    if let Ok(hwnd) = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            OVERVIEW_CLASS,
            w!("Slate Activities Overview"),
            WS_POPUP,
            0,
            top_bar_height,
            width,
            overview_state.height,
            None,
            None,
            Some(instance),
            Some(ov_ptr.cast()),
        )
    } {
        overview_state.hwnd = hwnd;
        state.overview = ov_ptr;
    } else {
        state.overview = ptr::null_mut();
    }

    let qs_ptr: *mut QuickSettingsState = &mut *quick_settings_state;
    if let Ok(hwnd) = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            QUICK_SETTINGS_CLASS,
            w!("Slate Quick Settings"),
            WS_POPUP,
            0,
            0,
            quick_settings_state.width,
            quick_settings_state.height,
            None,
            None,
            Some(instance),
            Some(qs_ptr.cast()),
        )
    } {
        quick_settings_state.hwnd = hwnd;
        state.quick_settings = qs_ptr;
    } else {
        state.quick_settings = ptr::null_mut();
    }

    match add_tray_icon(controller_hwnd, config.icon_path.as_deref()) {
        Ok((icon, owns_icon)) => {
            state.tray_added = true;
            state.tray_icon = icon;
            state.owns_tray_icon = owns_icon;
            info!("System tray icon ready");
        }
        Err(err) => warn!(%err, "Failed to register system tray icon"),
    }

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
        backdrop_state.release_bitmap();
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

    state.cleanup();
    backdrop_state.release_bitmap();
    unsafe {
        SetWindowLongPtrW(controller_hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(controller_hwnd);
    }

    info!("Slate exited cleanly; Windows Explorer untouched");
    Ok(())
}

fn launch_shell_target(command: &str, label: &str) {
    let wide: Vec<u16> = command.encode_utf16().chain(Some(0)).collect();
    info!(app = label, command, "Launching application");
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        warn!(app = label, code = res.0 as isize, "ShellExecuteW failed");
    }
}

fn format_local_clock() -> String {
    let st = unsafe { GetLocalTime() };
    let weekday = match st.wDayOfWeek {
        0 => "Sun",
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        6 => "Sat",
        _ => "",
    };
    let month = match st.wMonth {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    };
    format!(
        "{weekday} {} {month}  {:02}:{:02}",
        st.wDay, st.wHour, st.wMinute
    )
}

fn create_dib_bitmap(bgra: &[u8], width: i32, height: i32) -> Result<HBITMAP, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "bitmap buffer size overflow".to_string())?;
    if bgra.len() != expected {
        return Err("bitmap pixel buffer size mismatch".to_string());
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut core::ffi::c_void = ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
        .map_err(|err| format!("CreateDIBSection failed: {err}"))?;
    if bmp.is_invalid() || bits.is_null() {
        return Err("CreateDIBSection returned invalid bitmap".to_string());
    }

    unsafe {
        ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), expected);
    }
    Ok(bmp)
}

fn get_module_instance() -> Result<HINSTANCE, PlatformError> {
    let module = unsafe { GetModuleHandleW(None) }.map_err(|err| PlatformError {
        message: format!("GetModuleHandleW failed: {err}"),
    })?;
    Ok(HINSTANCE(module.0))
}

fn register_window_classes(
    instance: HINSTANCE,
    backdrop_color: ColorRgb,
) -> Result<(), PlatformError> {
    let controller_class = WNDCLASSW {
        lpfnWndProc: Some(controller_wnd_proc),
        hInstance: instance,
        lpszClassName: CONTROLLER_CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&controller_class) } == 0 {
        return Err(PlatformError {
            message: "Failed to register controller window class".to_string(),
        });
    }

    let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
    let brush = unsafe { CreateSolidBrush(COLORREF(backdrop_color.to_colorref_bgr())) };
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
    if unsafe { RegisterClassW(&backdrop_class) } == 0 {
        unsafe {
            let _ = DeleteObject(HGDIOBJ::from(brush));
        }
        return Err(PlatformError {
            message: "Failed to register backdrop window class".to_string(),
        });
    }

    let top_bar_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(top_bar_wnd_proc),
        hInstance: instance,
        hCursor: cursor,
        lpszClassName: TOP_BAR_CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&top_bar_class) } == 0 {
        return Err(PlatformError {
            message: "Failed to register top bar window class".to_string(),
        });
    }

    let dock_class = WNDCLASSW {
        lpfnWndProc: Some(dock_wnd_proc),
        hInstance: instance,
        hCursor: cursor,
        lpszClassName: DOCK_CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&dock_class) } == 0 {
        return Err(PlatformError {
            message: "Failed to register dock window class".to_string(),
        });
    }

    let launcher_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(launcher_wnd_proc),
        hInstance: instance,
        hCursor: cursor,
        lpszClassName: LAUNCHER_CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&launcher_class) } == 0 {
        return Err(PlatformError {
            message: "Failed to register launcher window class".to_string(),
        });
    }

    let overview_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(overview_wnd_proc),
        hInstance: instance,
        hCursor: cursor,
        lpszClassName: OVERVIEW_CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&overview_class) } == 0 {
        return Err(PlatformError {
            message: "Failed to register overview window class".to_string(),
        });
    }

    let qs_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(quick_settings_wnd_proc),
        hInstance: instance,
        hCursor: cursor,
        lpszClassName: QUICK_SETTINGS_CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassW(&qs_class) } == 0 {
        return Err(PlatformError {
            message: "Failed to register quick settings window class".to_string(),
        });
    }

    Ok(())
}

fn primary_screen_size() -> (i32, i32) {
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    (width.max(1), height.max(1))
}

fn top_bar_height_for_screen(screen_height: i32) -> i32 {
    ((screen_height as f32) * 0.05).round().max(36.0) as i32
}

fn show_backdrop_at_bottom(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let (width, height) = primary_screen_size();
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, width, height, SWP_NOACTIVATE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

fn hide_backdrop(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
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

fn add_tray_icon(hwnd: HWND, icon_path: Option<&Path>) -> Result<(HICON, bool), PlatformError> {
    let mut owns_icon = false;
    let icon = if let Some(path) = icon_path {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        match unsafe {
            LoadImageW(
                None,
                PCWSTR(wide.as_ptr()),
                IMAGE_ICON,
                0,
                0,
                LR_LOADFROMFILE | LR_DEFAULTSIZE,
            )
        } {
            Ok(handle) if !handle.is_invalid() => {
                owns_icon = true;
                info!(path = %path.display(), "Loaded custom Slate tray icon");
                HICON(handle.0)
            }
            Ok(_) | Err(_) => {
                warn!(path = %path.display(), "Failed to load custom tray icon; using default");
                unsafe { LoadIconW(None, IDI_APPLICATION) }.map_err(|err| PlatformError {
                    message: format!("LoadIconW failed: {err}"),
                })?
            }
        }
    } else {
        unsafe { LoadIconW(None, IDI_APPLICATION) }.map_err(|err| PlatformError {
            message: format!("LoadIconW failed: {err}"),
        })?
    };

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

    let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    if ok.as_bool() {
        Ok((icon, owns_icon))
    } else {
        if owns_icon {
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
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
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

fn track_mouse_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe {
        let _ = TrackMouseEvent(&mut tme);
    }
}

fn unpack_lparam_point(lparam: LPARAM) -> (i32, i32) {
    let raw = lparam.0 as u32;
    let x = (raw & 0xFFFF) as i16 as i32;
    let y = ((raw >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

unsafe extern "system" fn win_event_callback(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if id_object != OBJID_WINDOW.0 {
        return;
    }
    let raw = unsafe { GLOBAL_CONTROLLER_HWND };
    if raw != 0 {
        let controller = HWND(raw as *mut core::ffi::c_void);
        unsafe {
            let _ = PostMessageW(
                Some(controller),
                WM_SLATE_REFRESH_WINDOWS,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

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
        WM_SLATE_RETURN_WINDOWS => {
            if state.mode.mode() == DesktopMode::Slate {
                state.toggle_mode();
            } else {
                state.recover_to_windows();
            }
            LRESULT(0)
        }
        WM_SLATE_CYCLE_ACCENT => {
            state.cycle_accent();
            LRESULT(0)
        }
        WM_SLATE_TOGGLE_LAUNCHER => {
            if !state.overview.is_null() {
                unsafe { &mut *state.overview }.hide();
            }
            if !state.launcher.is_null() {
                unsafe { &mut *state.launcher }.toggle();
            }
            LRESULT(0)
        }
        WM_SLATE_TOGGLE_OVERVIEW => {
            if !state.launcher.is_null() {
                unsafe { &mut *state.launcher }.hide();
            }
            if !state.quick_settings.is_null() {
                unsafe { &mut *state.quick_settings }.hide();
            }
            if !state.overview.is_null() {
                unsafe { &mut *state.overview }.toggle();
            }
            LRESULT(0)
        }
        WM_SLATE_TOGGLE_QUICK_SETTINGS => {
            if !state.launcher.is_null() {
                unsafe { &mut *state.launcher }.hide();
            }
            if !state.overview.is_null() {
                unsafe { &mut *state.overview }.hide();
            }
            if !state.quick_settings.is_null() && !state.top_bar.is_null() {
                let tb = unsafe { &*state.top_bar };
                let anchor_x = tb.layout.status_rect.x + tb.layout.status_rect.w;
                let top_y = tb.layout.height;
                unsafe { &mut *state.quick_settings }.toggle(tb.snapshot, anchor_x, top_y);
            }
            LRESULT(0)
        }
        WM_SLATE_TOGGLE_DOCK_AUTOHIDE => {
            state.toggle_dock_autohide();
            LRESULT(0)
        }
        WM_SLATE_TOGGLE_CLOCK => {
            state.toggle_clock();
            LRESULT(0)
        }
        WM_SLATE_OPEN_CONFIG => {
            state.open_user_config();
            LRESULT(0)
        }
        WM_SLATE_REFRESH_WINDOWS => {
            state.refresh_windows();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_DOCK_EDGE_ID
                && state.mode.mode() == DesktopMode::Slate
                && !state.dock.is_null()
            {
                unsafe { &mut *state.dock }.update_visibility_now(true);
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
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BackdropState };

    match msg {
        WM_WINDOWPOSCHANGING => {
            let pos = lparam.0 as *mut WINDOWPOS;
            if !pos.is_null() {
                unsafe {
                    (*pos).hwndInsertAfter = HWND_BOTTOM;
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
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
        WM_ERASEBKGND => {
            if !state_ptr.is_null() && !unsafe { &*state_ptr }.bitmap.is_invalid() {
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_PAINT => {
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                if !state_ptr.is_null() {
                    let state = &*state_ptr;
                    if !state.bitmap.is_invalid() {
                        let mem_dc = CreateCompatibleDC(Some(hdc));
                        if !mem_dc.is_invalid() {
                            let prev = SelectObject(mem_dc, HGDIOBJ::from(state.bitmap));
                            let _ = BitBlt(
                                hdc,
                                0,
                                0,
                                state.width,
                                state.height,
                                Some(mem_dc),
                                0,
                                0,
                                SRCCOPY,
                            );
                            SelectObject(mem_dc, prev);
                            let _ = DeleteDC(mem_dc);
                        }
                    }
                }
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            let (width, height) = primary_screen_size();
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                state.rebuild_bitmap(width, height);
            }
            unsafe {
                let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, width, height, SWP_NOACTIVATE);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if !state_ptr.is_null() {
                let state = unsafe { &mut *state_ptr };
                state.release_bitmap();
            }
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn top_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TopBarState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            state.paint();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_CLOCK_ID {
                state.tick_count = state.tick_count.wrapping_add(1);
                if state.tick_count % 2 == 0 {
                    state.snapshot = state.monitor.sample();
                }
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !state.tracking_mouse {
                track_mouse_leave(hwnd);
                state.tracking_mouse = true;
            }
            let (x, y) = unpack_lparam_point(lparam);
            let next_hover = state.layout.hit_test(x, y);
            if next_hover != state.hover {
                state.hover = next_hover;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_CODE => {
            state.tracking_mouse = false;
            if state.hover.is_some() {
                state.hover = None;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = unpack_lparam_point(lparam);
            match state.layout.hit_test(x, y) {
                Some(TopBarAction::ToggleOverview) => unsafe {
                    let _ = PostMessageW(
                        Some(state.controller_hwnd),
                        WM_SLATE_TOGGLE_OVERVIEW,
                        WPARAM(0),
                        LPARAM(0),
                    );
                },
                Some(TopBarAction::ToggleLauncher) => unsafe {
                    let _ = PostMessageW(
                        Some(state.controller_hwnd),
                        WM_SLATE_TOGGLE_LAUNCHER,
                        WPARAM(0),
                        LPARAM(0),
                    );
                },
                Some(TopBarAction::ToggleQuickSettings) => unsafe {
                    let _ = PostMessageW(
                        Some(state.controller_hwnd),
                        WM_SLATE_TOGGLE_QUICK_SETTINGS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                },
                Some(TopBarAction::ReturnToWindows) => unsafe {
                    let _ = PostMessageW(
                        Some(state.controller_hwnd),
                        WM_SLATE_RETURN_WINDOWS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                },
                Some(TopBarAction::CycleAccent) => unsafe {
                    let _ = PostMessageW(
                        Some(state.controller_hwnd),
                        WM_SLATE_CYCLE_ACCENT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                },
                None => {}
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            let (screen_w, screen_h) = primary_screen_size();
            let bar_h = top_bar_height_for_screen(screen_h);
            state.layout = TopBarLayout::compute(screen_w, bar_h);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    state.layout.width,
                    state.layout.height,
                    SWP_NOACTIVATE,
                );
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_CLOCK_ID);
            }
            state.unregister_appbar();
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn dock_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DockState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_MOUSEMOVE => {
            if !state.tracking_mouse {
                track_mouse_leave(hwnd);
                state.tracking_mouse = true;
            }
            let (x, y) = unpack_lparam_point(lparam);
            let next = state.layout.hit_test(x, y);
            if next != state.hovered {
                state.hovered = next;
                state.render_layered();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_CODE => {
            state.tracking_mouse = false;
            if state.hovered.is_some() {
                state.hovered = None;
                state.render_layered();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = unpack_lparam_point(lparam);
            if let Some(idx) = state.layout.hit_test(x, y) {
                state.handle_left_click(idx);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = unpack_lparam_point(lparam);
            if let Some(idx) = state.layout.hit_test(x, y) {
                state.handle_right_click(idx);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            state.reposition();
            state.render_layered();
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn launcher_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LauncherState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            state.paint();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            state.hide();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let count = state.filtered().len().min(9);
            if vk == VK_ESCAPE.0 {
                state.hide();
            } else if vk == VK_RETURN.0 {
                state.launch_selected();
            } else if vk == VK_BACK.0 {
                state.query.pop();
                state.selected = 0;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if vk == VK_DOWN.0 && count > 0 {
                state.selected = (state.selected + 1) % count;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if vk == VK_UP.0 && count > 0 {
                state.selected = if state.selected == 0 {
                    count - 1
                } else {
                    state.selected - 1
                };
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let code = wparam.0 as u32;
            if let Some(ch) = char::from_u32(code) {
                if !ch.is_control() {
                    state.query.push(ch);
                    state.selected = 0;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (_, y) = unpack_lparam_point(lparam);
            if y >= 72 {
                let idx = ((y - 72) / 40) as usize;
                let count = state.filtered().len().min(9);
                if idx < count && idx != state.selected {
                    state.selected = idx;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (_, y) = unpack_lparam_point(lparam);
            if y >= 72 {
                let idx = ((y - 72) / 40) as usize;
                let count = state.filtered().len().min(9);
                if idx < count {
                    state.selected = idx;
                    state.launch_selected();
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            state.hide();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn overview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OverviewState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            state.paint();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            state.hide();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            let count = state.windows.len();
            if vk == VK_ESCAPE.0 {
                state.hide();
            } else if vk == VK_RETURN.0 && count > 0 {
                state.focus_selected();
            } else if vk == VK_DELETE.0 && count > 0 {
                state.close_selected();
            } else if (vk == b'L' as u16) && count > 0 {
                state.snap_selected(SnapTarget::LeftHalf);
            } else if (vk == b'R' as u16) && count > 0 {
                state.snap_selected(SnapTarget::RightHalf);
            } else if (vk == b'M' as u16) && count > 0 {
                state.snap_selected(SnapTarget::Maximize);
            } else if (vk == VK_RIGHT.0 || vk == VK_DOWN.0) && count > 0 {
                state.selected = (state.selected + 1) % count;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if (vk == VK_LEFT.0 || vk == VK_UP.0) && count > 0 {
                state.selected = if state.selected == 0 {
                    count - 1
                } else {
                    state.selected - 1
                };
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = unpack_lparam_point(lparam);
            if let Some(idx) = state.layout.hit_test(x, y) {
                if idx != state.selected {
                    state.selected = idx;
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = unpack_lparam_point(lparam);
            if let Some(idx) = state.layout.hit_test(x, y) {
                state.selected = idx;
                state.focus_selected();
            } else {
                state.hide();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            state.clear_thumbnails();
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            state.hide();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn quick_settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
        }
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut QuickSettingsState };
    if state_ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let state = unsafe { &mut *state_ptr };

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            state.paint();
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            state.hide();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                state.hide();
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (_, y) = unpack_lparam_point(lparam);
            let next = if y >= 74 {
                let idx = ((y - 74) / 38) as usize;
                (idx < 7).then_some(idx)
            } else {
                None
            };
            if next != state.hovered_row {
                state.hovered_row = next;
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (_, y) = unpack_lparam_point(lparam);
            if y >= 74 {
                let idx = ((y - 74) / 38) as usize;
                if idx < 7 {
                    state.activate_row(idx);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            state.hide();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
