//! Native Win32 implementation for Slate Phase 1:
//! - Hidden message-loop controller window
//! - Global toggle hotkey (`RegisterHotKey` / `UnregisterHotKey`) with fallback
//! - System tray icon & context menu (Enter/Return, Recover, Exit)
//! - Dark desktop backdrop `HWND` strictly stacked below normal app windows,
//!   rendering SVG/PNG/JPEG wallpapers with solid-color fallback
//! - Persistent top bar `HWND` with optional reversible `SHAppBarMessage` work-area
//!   reservation, real clock, real battery status, accent switcher, and Return to Windows
//! - Floating bottom dock `HWND` rendered with `tiny-skia` + `UpdateLayeredWindow`

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;

use slate_core::{
    next_accent_preset, ColorRgb, DesktopMode, HotkeyKey, HotkeySpec, ModeController, SlateConfig,
    ThemePalette,
};
use slate_ui::{DockItem, DockLayout, TopBarAction, TopBarLayout};
use tracing::{error, info, warn};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_CENTER, DT_SINGLELINE, DT_VCENTER, FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FW_BOLD,
    HBITMAP, HGDIOBJ, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_F1, VK_RETURN,
    VK_SPACE, VK_TAB,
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
    UpdateLayeredWindow, CREATESTRUCTW, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HICON, HWND_BOTTOM,
    HWND_TOPMOST, IDC_ARROW, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_LOADFROMFILE,
    MF_SEPARATOR, MF_STRING, MSG, SM_CXSCREEN, SM_CYSCREEN, SPI_GETWORKAREA, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON,
    ULW_ALPHA, WINDOWPOS, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_ERASEBKGND, WM_HOTKEY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT,
    WM_RBUTTONUP, WM_TIMER, WM_WINDOWPOSCHANGING, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dock_render::render_dock_bgra;
use crate::wallpaper::render_wallpaper_bgra;
use crate::{Phase0Config, PlatformError};

const HOTKEY_ID_TOGGLE: i32 = 1;
const TRAY_ICON_ID: u32 = 1;
const TIMER_CLOCK_ID: usize = 1;
const WM_TRAYICON: u32 = WM_APP + 1;
const WM_SLATE_RETURN_WINDOWS: u32 = WM_APP + 2;
const WM_SLATE_CYCLE_ACCENT: u32 = WM_APP + 3;
const WM_MOUSELEAVE_CODE: u32 = 0x02A3;

const MENU_ID_TOGGLE: usize = 1001;
const MENU_ID_RECOVER: usize = 1002;
const MENU_ID_EXIT: usize = 1003;

const CONTROLLER_CLASS: PCWSTR = w!("SlateControllerWindow");
const BACKDROP_CLASS: PCWSTR = w!("SlateBackdropWindow");
const TOP_BAR_CLASS: PCWSTR = w!("SlateTopBarWindow");
const DOCK_CLASS: PCWSTR = w!("SlateDockWindow");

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
            // SAFETY: `bitmap` was created by `CreateDIBSection` and is owned here.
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
        // SAFETY: Official documented Windows AppBar registration on ABE_TOP.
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
                info!("Reserved top bar work area via SHAppBarMessage");
            } else {
                warn!("SHAppBarMessage(ABM_NEW) returned 0; using floating topmost top bar");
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
        // SAFETY: Removes our previously registered ABE_TOP appbar cleanly.
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
        self.appbar_registered = false;
        info!("Released top bar work area reservation");
    }

    fn show(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        let (screen_w, screen_h) = primary_screen_size();
        let bar_h = top_bar_height_for_screen(screen_h);
        self.layout = TopBarLayout::compute(screen_w, bar_h);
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
        // SAFETY: Standard double-buffered GDI paint inside BeginPaint/EndPaint.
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

        // Background fill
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

        // Subtle 1px bottom border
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

            // Left: Slate badge + accent dot
            let br = self.layout.brand_rect;
            let dot_brush = CreateSolidBrush(COLORREF(accent.to_colorref_bgr()));
            let dot_pen = CreatePen(PS_SOLID, 1, COLORREF(accent.to_colorref_bgr()));
            let prev_brush = SelectObject(hdc, HGDIOBJ::from(dot_brush));
            let prev_pen = SelectObject(hdc, HGDIOBJ::from(dot_pen));
            let cy = bar_h / 2;
            let _ = RoundRect(
                hdc,
                br.x + 2,
                cy - dot_r,
                br.x + 2 + dot_r * 2,
                cy + dot_r,
                dot_r * 2,
                dot_r * 2,
            );
            SelectObject(hdc, prev_brush);
            SelectObject(hdc, prev_pen);
            let _ = DeleteObject(HGDIOBJ::from(dot_brush));
            let _ = DeleteObject(HGDIOBJ::from(dot_pen));

            let mut brand_rc = RECT {
                left: br.x + dot_r * 2 + 10,
                top: 0,
                right: br.x + br.w,
                bottom: bar_h - 1,
            };
            SetTextColor(hdc, COLORREF(text_primary.to_colorref_bgr()));
            let mut brand_text: Vec<u16> = "Slate".encode_utf16().collect();
            let _ = DrawTextW(
                hdc,
                &mut brand_text,
                &mut brand_rc,
                DT_SINGLELINE | DT_VCENTER,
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

            // Right (left of accent button): Real battery indicator if present (bold)
            if let Some(battery_label) = read_battery_status() {
                SetTextColor(hdc, COLORREF(text_secondary.to_colorref_bgr()));
                let bat_w = (bar_h as f32 * 2.2).round().max(90.0) as i32;
                let mut bat_rc = RECT {
                    left: self.layout.accent_rect.x - bat_w - 10,
                    top: 0,
                    right: self.layout.accent_rect.x - 10,
                    bottom: bar_h - 1,
                };
                let mut bat_text: Vec<u16> = battery_label.encode_utf16().collect();
                let _ = DrawTextW(
                    hdc,
                    &mut bat_text,
                    &mut bat_rc,
                    DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                );
            }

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
    hwnd: HWND,
    items: Vec<DockItem>,
    layout: DockLayout,
    theme: ThemePalette,
    hovered: Option<usize>,
    tracking_mouse: bool,
}

impl DockState {
    fn show(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        self.reposition();
        self.render_layered();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    fn hide(&mut self) {
        if self.hwnd.is_invalid() {
            return;
        }
        self.hovered = None;
        self.tracking_mouse = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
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
        let mut work = RECT::default();
        // Float cleanly above the bottom work area (so the Windows taskbar never covers it).
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut work as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if ok.is_ok() {
            let x = work.left + ((work.right - work.left) - self.layout.width) / 2;
            let y = work.bottom - self.layout.height - 10;
            (x, y.max(work.top))
        } else {
            let (sw, sh) = primary_screen_size();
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

        // SAFETY: Layered update using premultiplied 32-bit BGRA bitmap.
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

    fn launch_item(&self, idx: usize) {
        let Some(item) = self.items.get(idx) else {
            return;
        };
        let wide: Vec<u16> = item.command.encode_utf16().chain(Some(0)).collect();
        info!(app = %item.label, command = %item.command, "Launching dock app");
        // SAFETY: Standard ShellExecuteW launch of a user-configured Windows app.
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
            warn!(app = %item.label, code = res.0 as isize, "ShellExecuteW failed to launch app");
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
    hotkey_registered: bool,
    tray_added: bool,
    tray_icon: HICON,
    owns_tray_icon: bool,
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
                if !self.top_bar.is_null() {
                    unsafe { &mut *self.top_bar }.show();
                }
                if !self.dock.is_null() {
                    unsafe { &mut *self.dock }.show();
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
        if !self.dock.is_null() {
            unsafe { &mut *self.dock }.hide();
        }
        if !self.top_bar.is_null() {
            unsafe { &mut *self.top_bar }.hide();
        }
        hide_backdrop(self.backdrop_hwnd);
    }

    fn recover_to_windows(&mut self) {
        self.hide_all_surfaces();
        self.mode.recover_to_windows();
        info!("Recovered safely to Windows mode");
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

        if let Some(path) = self.user_config_path.as_deref() {
            if let Err(err) = self.config.save_to_path(path) {
                warn!(path = %path.display(), %err, "Failed to persist accent preference");
            }
        }
    }

    fn show_tray_menu(&mut self) {
        // SAFETY: Win32 menu lifecycle calls are valid on the owning thread.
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
            if self.owns_tray_icon && !self.tray_icon.is_invalid() {
                let _ = DestroyIcon(self.tray_icon);
                self.tray_icon = HICON::default();
                self.owns_tray_icon = false;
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

    // SAFETY: `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` keeps the backdrop off Alt+Tab
    // and taskbar, and prevents it from stealing focus from real apps.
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
    });

    let dock_items = DockItem::defaults();
    let dock_layout = DockLayout::compute(dock_items.len());
    let mut dock_state = Box::new(DockState {
        hwnd: HWND::default(),
        items: dock_items,
        layout: dock_layout,
        theme: config.slate_config.theme.clone(),
        hovered: None,
        tracking_mouse: false,
    });

    let mut state = Box::new(ShellState {
        mode: ModeController::new(),
        config: config.slate_config,
        user_config_path: config.user_config_path,
        controller_hwnd: HWND::default(),
        backdrop_hwnd,
        top_bar: if top_bar_enabled(&top_bar_state) {
            &mut *top_bar_state
        } else {
            ptr::null_mut()
        },
        dock: &mut *dock_state,
        hotkey_registered: false,
        tray_added: false,
        tray_icon: HICON::default(),
        owns_tray_icon: false,
    });

    let state_ptr: *mut ShellState = &mut *state;

    // SAFETY: `controller_hwnd` is hidden and owns the message routing.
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
    top_bar_state.controller_hwnd = controller_hwnd;

    // Create persistent top bar (hidden until entering Slate mode).
    if state.config.top_bar.enabled {
        let tb_ptr: *mut TopBarState = &mut *top_bar_state;
        match unsafe {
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
            Ok(hwnd) => {
                top_bar_state.hwnd = hwnd;
                state.top_bar = tb_ptr;
            }
            Err(err) => {
                warn!(%err, "Failed to create top bar window");
                state.top_bar = ptr::null_mut();
            }
        }
    } else {
        state.top_bar = ptr::null_mut();
    }

    // Create floating bottom dock (per-pixel alpha layered window, hidden until Slate mode).
    if state.config.dock.enabled {
        let dk_ptr: *mut DockState = &mut *dock_state;
        let (dx, dy) = dock_state.centered_position();
        match unsafe {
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
            Ok(hwnd) => {
                dock_state.hwnd = hwnd;
                state.dock = dk_ptr;
            }
            Err(err) => {
                warn!(%err, "Failed to create dock window");
                state.dock = ptr::null_mut();
            }
        }
    } else {
        state.dock = ptr::null_mut();
    }

    // Register tray icon first so the user always has an exit/recovery control.
    match add_tray_icon(controller_hwnd, config.icon_path.as_deref()) {
        Ok((icon, owns_icon)) => {
            state.tray_added = true;
            state.tray_icon = icon;
            state.owns_tray_icon = owns_icon;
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
    backdrop_state.release_bitmap();
    unsafe {
        SetWindowLongPtrW(controller_hwnd, GWLP_USERDATA, 0);
        let _ = DestroyWindow(controller_hwnd);
    }

    info!("Slate exited cleanly; Windows Explorer untouched");
    Ok(())
}

fn top_bar_enabled(_state: &TopBarState) -> bool {
    true
}

fn format_local_clock() -> String {
    // SAFETY: `GetLocalTime` writes the current local system time into `st`.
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

fn read_battery_status() -> Option<String> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: Reads hardware power/battery status without elevation.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return None;
    }
    // 128 = no system battery; 255 = unknown
    if status.BatteryFlag == 128 || status.BatteryLifePercent == 255 {
        return None;
    }
    let prefix = if status.ACLineStatus == 1 { "AC " } else { "" };
    Some(format!("{prefix}{}%", status.BatteryLifePercent))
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
    // SAFETY: `CreateDIBSection` allocates a 32-bit BGRA bitmap and returns a
    // valid writable pointer in `bits` on success.
    let bmp = unsafe { CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
        .map_err(|err| format!("CreateDIBSection failed: {err}"))?;
    if bmp.is_invalid() || bits.is_null() {
        return Err("CreateDIBSection returned invalid bitmap".to_string());
    }

    // SAFETY: `bits` points to `expected` writable bytes allocated by GDI.
    unsafe {
        ptr::copy_nonoverlapping(bgra.as_ptr(), bits.cast::<u8>(), expected);
    }
    Ok(bmp)
}

fn get_module_instance() -> Result<HINSTANCE, PlatformError> {
    // SAFETY: Passing `None` returns the current executable's module handle.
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
                state.launch_item(idx);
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
