//! Slate-owned desktop UI surfaces (backdrop, top bar, floating dock, launcher).

use slate_core::{SlateConfig, ThemePalette};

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
    pub top_bar_height_px: u32,
    pub dock_edge_reveal_px: u32,
}

impl ShellConfig {
    pub fn from_slate_config(config: &SlateConfig) -> Self {
        Self {
            theme: config.theme.clone(),
            top_bar_height_px: config.top_bar.height_px,
            dock_edge_reveal_px: config.dock.edge_reveal_px,
        }
    }
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            theme: ThemePalette::default(),
            top_bar_height_px: 32,
            dock_edge_reveal_px: 4,
        }
    }
}
