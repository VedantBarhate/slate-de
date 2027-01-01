//! Safe Windows platform wrappers (Win32, DWM, WinRT, COM).
//!
//! All `unsafe` FFI in Slate is isolated inside this crate behind safe,
//! capability-checked functions.

use std::path::PathBuf;

use slate_core::HotkeySpec;
use slate_core::SlateConfig;

/// Describes whether the current host supports native Windows shell operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlatformCapabilities {
    pub is_windows: bool,
}

impl PlatformCapabilities {
    pub fn detect() -> Self {
        Self {
            is_windows: cfg!(target_os = "windows"),
        }
    }
}

/// Configuration for the native Win32 shell controller.
#[derive(Debug, Clone)]
pub struct Phase0Config {
    pub slate_config: SlateConfig,
    pub toggle_hotkey: HotkeySpec,
    pub wallpaper_path: Option<PathBuf>,
    pub icon_path: Option<PathBuf>,
    pub user_config_path: Option<PathBuf>,
    pub start_in_slate: bool,
}

impl Default for Phase0Config {
    fn default() -> Self {
        Self {
            slate_config: SlateConfig::default(),
            toggle_hotkey: HotkeySpec::default_toggle(),
            wallpaper_path: None,
            icon_path: None,
            user_config_path: None,
            start_in_slate: false,
        }
    }
}

/// Errors returned by the native Win32 Phase 0 controller.
#[derive(Debug)]
pub struct PlatformError {
    pub message: String,
}

impl std::fmt::Display for PlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PlatformError {}

mod apps;
mod dock_render;
#[cfg(target_os = "windows")]
mod imp;
#[cfg(target_os = "windows")]
mod sys_info;
mod wallpaper;
mod windows_inv;

/// Run the Phase 0 coexisting-shell event loop (controller window, global
/// toggle hotkey, system tray menu, and non-activating dark backdrop stacked
/// below normal application windows).
///
/// Always cleans up Slate-owned surfaces, tray icon, and hotkey registration
/// before returning.
#[cfg(target_os = "windows")]
pub fn run_phase0_shell(config: Phase0Config) -> Result<(), PlatformError> {
    imp::run_phase0_shell(config)
}

#[cfg(not(target_os = "windows"))]
pub fn run_phase0_shell(_config: Phase0Config) -> Result<(), PlatformError> {
    Err(PlatformError {
        message: "Slate Win32 shell requires Windows".to_string(),
    })
}
