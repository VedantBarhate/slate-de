//! Slate-owned desktop UI models, layout math, and hit-testing (platform-agnostic).

use slate_core::{SlateConfig, ThemePalette};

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
    /// Visible over the empty desktop backdrop.
    #[default]
    VisibleOnDesktop,
    /// Hidden because one or more non-minimized application windows are visible.
    AutoHidden,
    /// Temporarily revealed via bottom-edge pointer hover.
    RevealedByEdge,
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
    pub dock_edge_reveal_px: u32,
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
            dock_edge_reveal_px: config.dock.edge_reveal_px,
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
            dock_edge_reveal_px: 4,
        }
    }
}

/// Interactive controls available on the persistent top bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopBarAction {
    CycleAccent,
    ReturnToWindows,
}

/// Geometry for the persistent top bar's interactive regions.
#[derive(Debug, Clone, Copy)]
pub struct TopBarLayout {
    pub width: i32,
    pub height: i32,
    pub brand_rect: UiRect,
    pub accent_rect: UiRect,
    pub return_rect: UiRect,
}

impl TopBarLayout {
    pub fn compute(width: i32, height: i32) -> Self {
        let pad_x = (height as f32 * 0.34).round().max(12.0) as i32;
        let btn_h = (height as f32 * 0.66).round().max(22.0) as i32;
        let btn_y = (height - btn_h) / 2;

        let brand_w = (height as f32 * 2.4).round().max(80.0) as i32;
        let brand_rect = UiRect::new(pad_x, btn_y, brand_w, btn_h);

        let return_w = (height as f32 * 3.8).round().max(140.0) as i32;
        let return_rect = UiRect::new(width - pad_x - return_w, btn_y, return_w, btn_h);

        let accent_w = btn_h;
        let gap = (height as f32 * 0.2).round().max(8.0) as i32;
        let accent_rect = UiRect::new(return_rect.x - gap - accent_w, btn_y, accent_w, btn_h);

        Self {
            width,
            height,
            brand_rect,
            accent_rect,
            return_rect,
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<TopBarAction> {
        if self.return_rect.contains(x, y) {
            Some(TopBarAction::ReturnToWindows)
        } else if self.accent_rect.contains(x, y) {
            Some(TopBarAction::CycleAccent)
        } else {
            None
        }
    }
}

/// Icon glyph style for Phase 1 built-in pinned dock apps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockGlyph {
    Files,
    Terminal,
    Notepad,
    Settings,
    Generic,
}

/// Entry displayed on the floating bottom dock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockItem {
    pub id: String,
    pub label: String,
    pub command: String,
    pub glyph: DockGlyph,
    pub running: bool,
}

impl DockItem {
    /// Real default Windows applications for the Phase 1 floating dock.
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                id: "files".to_string(),
                label: "File Explorer".to_string(),
                command: "explorer.exe".to_string(),
                glyph: DockGlyph::Files,
                running: false,
            },
            Self {
                id: "terminal".to_string(),
                label: "Terminal".to_string(),
                command: "powershell.exe".to_string(),
                glyph: DockGlyph::Terminal,
                running: false,
            },
            Self {
                id: "notepad".to_string(),
                label: "Notepad".to_string(),
                command: "notepad.exe".to_string(),
                glyph: DockGlyph::Notepad,
                running: false,
            },
            Self {
                id: "settings".to_string(),
                label: "Windows Settings".to_string(),
                command: "ms-settings:".to_string(),
                glyph: DockGlyph::Settings,
                running: false,
            },
        ]
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_bar_hit_test() {
        let layout = TopBarLayout::compute(1920, 32);
        assert_eq!(
            layout.hit_test(layout.return_rect.x + 10, layout.return_rect.y + 4),
            Some(TopBarAction::ReturnToWindows)
        );
        assert_eq!(
            layout.hit_test(layout.accent_rect.x + 4, layout.accent_rect.y + 4),
            Some(TopBarAction::CycleAccent)
        );
        assert_eq!(layout.hit_test(960, 16), None);
    }

    #[test]
    fn dock_layout_and_hit_test() {
        let layout = DockLayout::compute(4);
        assert!(layout.width > 0 && layout.height == 64);
        assert_eq!(layout.item_rects.len(), 4);
        assert_eq!(layout.hit_test(layout.item_rects[2].x + 5, 20), Some(2));
        assert_eq!(layout.hit_test(1, 1), None);
    }
}
