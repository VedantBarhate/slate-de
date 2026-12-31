//! Safe Windows platform wrappers (Win32, DWM, WinRT, COM).
//!
//! Keep all `unsafe` FFI isolated behind safe, capability-checked functions in
//! this crate once `windows-rs` is wired up in Phase 0.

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
