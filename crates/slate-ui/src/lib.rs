//! Slate-owned desktop UI models, layout math, dock state machine, and hit-testing.

use slate_core::{SlateConfig, ThemePalette, WindowInfo};

/// Simple integer rectangle in physical/surface pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl UiRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// Visibility state machine for the floating bottom application dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DockVisibility {
    /// Visible over the empty desktop backdrop (or when all app windows are minimized).
    #[default]
    VisibleOnDesktop,
    /// Hidden because one or more non-minimized application windows are visible.
    AutoHidden,
    /// Temporarily revealed via bottom-edge pointer hover.
    RevealedByEdge,
}

/// Compute the next [`DockVisibility`] state given current window and pointer state.
pub fn next_dock_visibility(
    current: DockVisibility,
    auto_hide_enabled: bool,
    has_visible_app_windows: bool,
    pointer_at_bottom_edge: bool,
    pointer_in_dock: bool,
    context_menu_open: bool,
) -> DockVisibility {
    if !auto_hide_enabled || !has_visible_app_windows {
        return DockVisibility::VisibleOnDesktop;
    }

    match current {
        DockVisibility::VisibleOnDesktop | DockVisibility::AutoHidden => {
            if pointer_at_bottom_edge || context_menu_open {
                DockVisibility::RevealedByEdge
            } else {
                DockVisibility::AutoHidden
            }
        }
        DockVisibility::RevealedByEdge => {
            if pointer_at_bottom_edge || pointer_in_dock || context_menu_open {
                DockVisibility::RevealedByEdge
            } else {
                DockVisibility::AutoHidden
            }
        }
    }
}

/// Top-level shell surface configuration.
#[derive(Debug, Clone)]
pub struct ShellConfig {
    pub theme: ThemePalette,
    pub top_bar_enabled: bool,
    pub top_bar_height_px: u32,
    pub top_bar_reserve_work_area: bool,
    pub top_bar_show_clock: bool,
    pub dock_enabled: bool,
    pub dock_auto_hide: bool,
    pub dock_edge_reveal_px: u32,
    pub dock_reveal_delay_ms: u32,
    pub dock_hide_delay_ms: u32,
}

impl ShellConfig {
    pub fn from_slate_config(config: &SlateConfig) -> Self {
        Self {
            theme: config.theme.clone(),
            top_bar_enabled: config.top_bar.enabled,
            top_bar_height_px: config.top_bar.height_px.max(24),
            top_bar_reserve_work_area: config.top_bar.reserve_work_area,
            top_bar_show_clock: config.top_bar.show_clock,
            dock_enabled: config.dock.enabled,
            dock_auto_hide: config.dock.auto_hide_when_apps_visible,
            dock_edge_reveal_px: config.dock.edge_reveal_px.max(2),
            dock_reveal_delay_ms: config.dock.reveal_delay_ms,
            dock_hide_delay_ms: config.dock.hide_delay_ms,
        }
    }
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            theme: ThemePalette::default(),
            top_bar_enabled: true,
            top_bar_height_px: 32,
            top_bar_reserve_work_area: true,
            top_bar_show_clock: true,
            dock_enabled: true,
            dock_auto_hide: true,
            dock_edge_reveal_px: 4,
            dock_reveal_delay_ms: 120,
            dock_hide_delay_ms: 350,
        }
    }
}

/// Interactive controls available on the persistent top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopBarAction {
    ToggleOverview,
    ToggleLauncher,
    ToggleQuickSettings,
    CycleAccent,
    ReturnToWindows,
}

/// Geometry for the persistent top bar's interactive regions.
#[derive(Debug, Clone, Copy)]
pub struct TopBarLayout {
    pub width: i32,
    pub height: i32,
    pub overview_rect: UiRect,
    pub brand_rect: UiRect,
    pub status_rect: UiRect,
    pub accent_rect: UiRect,
    pub return_rect: UiRect,
}

impl TopBarLayout {
    pub fn compute(width: i32, height: i32) -> Self {
        let pad_x = (height as f32 * 0.34).round().max(12.0) as i32;
        let btn_h = (height as f32 * 0.66).round().max(22.0) as i32;
        let btn_y = (height - btn_h) / 2;
        let gap = (height as f32 * 0.2).round().max(8.0) as i32;

        let overview_w = (height as f32 * 2.7).round().max(104.0) as i32;
        let overview_rect = UiRect::new(pad_x, btn_y, overview_w, btn_h);

        let brand_w = (height as f32 * 2.0).round().max(76.0) as i32;
        let brand_rect = UiRect::new(overview_rect.x + overview_w + gap, btn_y, brand_w, btn_h);

        let return_w = (height as f32 * 3.8).round().max(140.0) as i32;
        let return_rect = UiRect::new(width - pad_x - return_w, btn_y, return_w, btn_h);

        let accent_w = btn_h;
        let accent_rect = UiRect::new(return_rect.x - gap - accent_w, btn_y, accent_w, btn_h);

        let status_w = (height as f32 * 4.2).round().max(150.0) as i32;
        let status_rect = UiRect::new(accent_rect.x - gap - status_w, btn_y, status_w, btn_h);

        Self {
            width,
            height,
            overview_rect,
            brand_rect,
            status_rect,
            accent_rect,
            return_rect,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<TopBarAction> {
        if self.return_rect.contains(x, y) {
            Some(TopBarAction::ReturnToWindows)
        } else if self.accent_rect.contains(x, y) {
            Some(TopBarAction::CycleAccent)
        } else if self.status_rect.contains(x, y) {
            Some(TopBarAction::ToggleQuickSettings)
        } else if self.overview_rect.contains(x, y) {
            Some(TopBarAction::ToggleOverview)
        } else if self.brand_rect.contains(x, y) {
            Some(TopBarAction::ToggleLauncher)
        } else {
            None
        }
    }
}

/// Icon glyph style for floating dock apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockGlyph {
    Files,
    Terminal,
    Notepad,
    Settings,
    Launcher,
    Generic(char),
}

/// Entry displayed on the floating bottom dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockItem {
    pub id: String,
    pub label: String,
    pub command: String,
    pub process_names: Vec<String>,
    pub glyph: DockGlyph,
    pub running: bool,
    pub active: bool,
    pub window_count: usize,
    pub hwnds: Vec<isize>,
    pub is_launcher: bool,
}

impl DockItem {
    /// Default pinned Windows applications for the floating dock.
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                id: "files".to_string(),
                label: "File Explorer".to_string(),
                command: "explorer.exe".to_string(),
                process_names: vec!["explorer.exe".to_string()],
                glyph: DockGlyph::Files,
                running: false,
                active: false,
                window_count: 0,
                hwnds: Vec::new(),
                is_launcher: false,
            },
            Self {
                id: "terminal".to_string(),
                label: "Terminal".to_string(),
                command: "powershell.exe".to_string(),
                process_names: vec![
                    "windowsterminal.exe".to_string(),
                    "powershell.exe".to_string(),
                    "pwsh.exe".to_string(),
                    "cmd.exe".to_string(),
                ],
                glyph: DockGlyph::Terminal,
                running: false,
                active: false,
                window_count: 0,
                hwnds: Vec::new(),
                is_launcher: false,
            },
            Self {
                id: "notepad".to_string(),
                label: "Notepad".to_string(),
                command: "notepad.exe".to_string(),
                process_names: vec!["notepad.exe".to_string()],
                glyph: DockGlyph::Notepad,
                running: false,
                active: false,
                window_count: 0,
                hwnds: Vec::new(),
                is_launcher: false,
            },
            Self {
                id: "settings".to_string(),
                label: "Windows Settings".to_string(),
                command: "ms-settings:".to_string(),
                process_names: vec!["systemsettings.exe".to_string()],
                glyph: DockGlyph::Settings,
                running: false,
                active: false,
                window_count: 0,
                hwnds: Vec::new(),
                is_launcher: false,
            },
            Self {
                id: "apps".to_string(),
                label: "Applications".to_string(),
                command: String::new(),
                process_names: Vec::new(),
                glyph: DockGlyph::Launcher,
                running: false,
                active: false,
                window_count: 0,
                hwnds: Vec::new(),
                is_launcher: true,
            },
        ]
    }
}

/// Build the live dock item list by matching open native windows to pinned apps
/// and appending any additional running applications.
pub fn build_dock_items(windows: &[WindowInfo]) -> Vec<DockItem> {
    build_dock_items_with_pins(windows, &[])
}

/// Build the live dock item list including user-configured `pinned_apps`
/// (executable names or commands).
pub fn build_dock_items_with_pins(windows: &[WindowInfo], pinned_apps: &[String]) -> Vec<DockItem> {
    let mut items = DockItem::defaults();

    // Insert user-pinned apps before the launcher button if not already present.
    let launcher_pos = items
        .iter()
        .position(|it| it.is_launcher)
        .unwrap_or(items.len());
    let mut custom_pins = Vec::new();
    for pin in pinned_apps {
        let trimmed = pin.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if items.iter().any(|it| {
            it.id.eq_ignore_ascii_case(&lower)
                || it.command.eq_ignore_ascii_case(&lower)
                || it
                    .process_names
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&lower))
        }) {
            continue;
        }
        let label = lower.strip_suffix(".exe").unwrap_or(&lower).to_string();
        let initial = label
            .chars()
            .next()
            .map(|c| c.to_ascii_uppercase())
            .unwrap_or('A');
        custom_pins.push(DockItem {
            id: lower.clone(),
            label,
            command: trimmed.to_string(),
            process_names: vec![lower],
            glyph: DockGlyph::Generic(initial),
            running: false,
            active: false,
            window_count: 0,
            hwnds: Vec::new(),
            is_launcher: false,
        });
    }
    items.splice(launcher_pos..launcher_pos, custom_pins);

    let mut matched_processes: Vec<String> = Vec::new();

    for item in &mut items {
        if item.is_launcher {
            continue;
        }
        for win in windows {
            if item
                .process_names
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&win.process_name))
            {
                item.running = true;
                item.window_count += 1;
                if win.foreground {
                    item.active = true;
                }
                item.hwnds.push(win.hwnd_raw);
                if !matched_processes
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(&win.process_name))
                {
                    matched_processes.push(win.process_name.clone());
                }
            }
        }
    }

    // Group remaining non-pinned running windows by process name.
    let mut extra_items: Vec<DockItem> = Vec::new();
    for win in windows {
        if win.process_name.is_empty()
            || matched_processes
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&win.process_name))
        {
            continue;
        }

        if let Some(existing) = extra_items
            .iter_mut()
            .find(|it| it.id.eq_ignore_ascii_case(&win.process_name))
        {
            existing.window_count += 1;
            if win.foreground {
                existing.active = true;
            }
            existing.hwnds.push(win.hwnd_raw);
        } else {
            let label = win
                .process_name
                .strip_suffix(".exe")
                .unwrap_or(&win.process_name)
                .to_string();
            let initial = label
                .chars()
                .next()
                .map(|c| c.to_ascii_uppercase())
                .unwrap_or('A');
            extra_items.push(DockItem {
                id: win.process_name.clone(),
                label,
                command: win.process_name.clone(),
                process_names: vec![win.process_name.clone()],
                glyph: DockGlyph::Generic(initial),
                running: true,
                active: win.foreground,
                window_count: 1,
                hwnds: vec![win.hwnd_raw],
                is_launcher: false,
            });
        }
    }

    // Insert dynamic running apps right before the launcher button.
    let launcher_pos = items
        .iter()
        .position(|it| it.is_launcher)
        .unwrap_or(items.len());
    items.splice(launcher_pos..launcher_pos, extra_items);
    items
}

/// Geometry for the floating bottom application dock.
#[derive(Debug, Clone)]
pub struct DockLayout {
    pub width: i32,
    pub height: i32,
    pub item_size: i32,
    pub gap: i32,
    pub pad_x: i32,
    pub pad_y: i32,
    pub corner_radius: f32,
    pub item_rects: Vec<UiRect>,
}

impl DockLayout {
    pub fn compute(item_count: usize) -> Self {
        let item_size = 44;
        let gap = 10;
        let pad_x = 14;
        let pad_y = 10;
        let count = item_count.max(1) as i32;
        let width = pad_x * 2 + count * item_size + (count - 1) * gap;
        let height = pad_y * 2 + item_size;

        let mut item_rects = Vec::with_capacity(item_count);
        for i in 0..item_count {
            let x = pad_x + (i as i32) * (item_size + gap);
            item_rects.push(UiRect::new(x, pad_y, item_size, item_size));
        }

        Self {
            width,
            height,
            item_size,
            gap,
            pad_x,
            pad_y,
            corner_radius: 16.0,
            item_rects,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<usize> {
        self.item_rects.iter().position(|r| r.contains(x, y))
    }
}

/// Snap target for native window placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapTarget {
    LeftHalf,
    RightHalf,
    Maximize,
    Restore,
}

/// Grid layout for the Activities overview window cards.
#[derive(Debug, Clone)]
pub struct OverviewLayout {
    pub width: i32,
    pub height: i32,
    pub card_rects: Vec<UiRect>,
}

impl OverviewLayout {
    pub fn compute(width: i32, height: i32, item_count: usize) -> Self {
        if item_count == 0 {
            return Self {
                width,
                height,
                card_rects: Vec::new(),
            };
        }
        let cols = if item_count <= 2 {
            item_count as i32
        } else if item_count <= 6 {
            3
        } else {
            4
        };
        let rows = ((item_count as i32) + cols - 1) / cols;
        let pad_x = 48;
        let pad_top = 84;
        let pad_bottom = 48;
        let gap = 20;

        let avail_w = (width - pad_x * 2 - gap * (cols - 1)).max(200);
        let avail_h = (height - pad_top - pad_bottom - gap * (rows - 1)).max(160);
        let card_w = (avail_w / cols).min(420);
        let card_h = (avail_h / rows).min(260);

        let total_w = cols * card_w + (cols - 1) * gap;
        let start_x = (width - total_w) / 2;

        let mut card_rects = Vec::with_capacity(item_count);
        for i in 0..item_count {
            let r = (i as i32) / cols;
            let c = (i as i32) % cols;
            let x = start_x + c * (card_w + gap);
            let y = pad_top + r * (card_h + gap);
            card_rects.push(UiRect::new(x, y, card_w, card_h));
        }

        Self {
            width,
            height,
            card_rects,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<usize> {
        self.card_rects.iter().position(|r| r.contains(x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_bar_hit_test() {
        let layout = TopBarLayout::compute(1920, 54);
        assert_eq!(
            layout.hit_test(layout.return_rect.x + 10, layout.return_rect.y + 4),
            Some(TopBarAction::ReturnToWindows)
        );
        assert_eq!(
            layout.hit_test(layout.accent_rect.x + 4, layout.accent_rect.y + 4),
            Some(TopBarAction::CycleAccent)
        );
        assert_eq!(
            layout.hit_test(layout.overview_rect.x + 6, layout.overview_rect.y + 4),
            Some(TopBarAction::ToggleOverview)
        );
        assert_eq!(
            layout.hit_test(layout.brand_rect.x + 6, layout.brand_rect.y + 4),
            Some(TopBarAction::ToggleLauncher)
        );
        assert_eq!(
            layout.hit_test(layout.status_rect.x + 6, layout.status_rect.y + 4),
            Some(TopBarAction::ToggleQuickSettings)
        );
        assert_eq!(layout.hit_test(960, 27), None);
    }

    #[test]
    fn dock_layout_and_hit_test() {
        let layout = DockLayout::compute(5);
        assert!(layout.width > 0 && layout.height == 64);
        assert_eq!(layout.item_rects.len(), 5);
        assert_eq!(layout.hit_test(layout.item_rects[2].x + 5, 20), Some(2));
        assert_eq!(layout.hit_test(1, 1), None);
    }

    #[test]
    fn dock_visibility_state_machine() {
        // Empty desktop -> always visible
        assert_eq!(
            next_dock_visibility(DockVisibility::AutoHidden, true, false, false, false, false),
            DockVisibility::VisibleOnDesktop
        );
        // Visible app window -> auto-hide
        assert_eq!(
            next_dock_visibility(
                DockVisibility::VisibleOnDesktop,
                true,
                true,
                false,
                false,
                false
            ),
            DockVisibility::AutoHidden
        );
        // Bottom edge hover -> reveal
        assert_eq!(
            next_dock_visibility(DockVisibility::AutoHidden, true, true, true, false, false),
            DockVisibility::RevealedByEdge
        );
        // Stay revealed while pointer is in dock
        assert_eq!(
            next_dock_visibility(
                DockVisibility::RevealedByEdge,
                true,
                true,
                false,
                true,
                false
            ),
            DockVisibility::RevealedByEdge
        );
        // Hide once pointer leaves both edge and dock
        assert_eq!(
            next_dock_visibility(
                DockVisibility::RevealedByEdge,
                true,
                true,
                false,
                false,
                false
            ),
            DockVisibility::AutoHidden
        );
    }

    #[test]
    fn builds_dock_items_with_running_counts() {
        let windows = vec![
            WindowInfo {
                hwnd_raw: 101,
                title: "Untitled - Notepad".to_string(),
                process_name: "notepad.exe".to_string(),
                pid: 1,
                minimized: false,
                maximized: false,
                foreground: true,
            },
            WindowInfo {
                hwnd_raw: 202,
                title: "Visual Studio Code".to_string(),
                process_name: "code.exe".to_string(),
                pid: 2,
                minimized: false,
                maximized: true,
                foreground: false,
            },
        ];
        let items = build_dock_items(&windows);
        let notepad = items.iter().find(|it| it.id == "notepad").unwrap();
        assert!(notepad.running && notepad.active && notepad.window_count == 1);
        let code = items.iter().find(|it| it.id == "code.exe").unwrap();
        assert!(code.running && !code.active && code.window_count == 1);
        assert!(items.last().unwrap().is_launcher);
    }
}
