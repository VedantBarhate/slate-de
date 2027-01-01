//! Platform-agnostic core types for Slate: mode state machine, theme tokens,
//! configuration loading/saving, accent presets, hotkey parsing, and shared contracts.

use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Official accent presets proposed in `PROJECT.md`.
pub const ACCENT_PRESETS: &[(&str, &str)] = &[
    ("Violet", "#9B7CFA"),
    ("Electric Blue", "#479BFF"),
    ("Cyan", "#22D3EE"),
    ("Emerald", "#34D399"),
    ("Amber", "#F5B942"),
    ("Crimson", "#F05263"),
    ("Rose", "#F472B6"),
    ("Silver", "#C5CBD4"),
];

/// Return the next accent preset `(name, hex)` after `current_hex`, wrapping around.
pub fn next_accent_preset(current_hex: &str) -> (&'static str, &'static str) {
    let idx = ACCENT_PRESETS
        .iter()
        .position(|(_, hex)| hex.eq_ignore_ascii_case(current_hex.trim()))
        .map(|i| (i + 1) % ACCENT_PRESETS.len())
        .unwrap_or(0);
    ACCENT_PRESETS[idx]
}

/// Active desktop environment mode within the current Windows session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesktopMode {
    /// Standard Windows Explorer desktop; Slate UI surfaces are hidden.
    #[default]
    Windows,
    /// Slate-owned surfaces (backdrop, top bar, dock, launcher) are active.
    Slate,
    /// Mode switch is in progress; conflicting transitions are rejected.
    Transitioning,
}

/// Errors returned by [`ModeController`] transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeError {
    /// A mode transition is already in progress.
    TransitionInProgress,
}

/// Serializes transitions between Windows mode and Slate mode.
#[derive(Debug, Default)]
pub struct ModeController {
    mode: DesktopMode,
    pending_target: Option<DesktopMode>,
}

impl ModeController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mode(&self) -> DesktopMode {
        self.mode
    }

    /// Begin toggling between Windows and Slate mode.
    pub fn begin_toggle(&mut self) -> Result<DesktopMode, ModeError> {
        let target = match self.mode {
            DesktopMode::Windows => DesktopMode::Slate,
            DesktopMode::Slate => DesktopMode::Windows,
            DesktopMode::Transitioning => return Err(ModeError::TransitionInProgress),
        };
        self.mode = DesktopMode::Transitioning;
        self.pending_target = Some(target);
        Ok(target)
    }

    /// Begin transitioning to a specific target mode.
    pub fn begin_transition(&mut self, target: DesktopMode) -> Result<(), ModeError> {
        if self.mode == DesktopMode::Transitioning || target == DesktopMode::Transitioning {
            return Err(ModeError::TransitionInProgress);
        }
        self.mode = DesktopMode::Transitioning;
        self.pending_target = Some(target);
        Ok(())
    }

    /// Commit the pending transition.
    pub fn commit(&mut self) {
        if let Some(target) = self.pending_target.take() {
            self.mode = target;
        }
    }

    /// Roll back an incomplete transition and safely return to Windows mode.
    pub fn recover_to_windows(&mut self) {
        self.pending_target = None;
        self.mode = DesktopMode::Windows;
    }
}

/// Errors encountered while loading, saving, or validating Slate configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    Io(String),
    Parse(String),
    Serialize(String),
    InvalidColor(String),
    InvalidHotkey(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "config I/O error: {msg}"),
            Self::Parse(msg) => write!(f, "config parse error: {msg}"),
            Self::Serialize(msg) => write!(f, "config serialize error: {msg}"),
            Self::InvalidColor(val) => write!(f, "invalid hex color '{val}' (expected #RRGGBB)"),
            Self::InvalidHotkey(val) => write!(f, "invalid hotkey specification '{val}'"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// RGB color parsed from `#RRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorRgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl ColorRgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parse a `#RRGGBB` (or `RRGGBB`) hex string.
    pub fn parse_hex(input: &str) -> Result<Self, ConfigError> {
        let trimmed = input.trim();
        let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
        if hex.len() != 6 || !hex.is_ascii() {
            return Err(ConfigError::InvalidColor(trimmed.to_string()));
        }
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| ConfigError::InvalidColor(trimmed.to_string()))?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| ConfigError::InvalidColor(trimmed.to_string()))?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| ConfigError::InvalidColor(trimmed.to_string()))?;
        Ok(Self { r, g, b })
    }

    /// Convert to Windows GDI `COLORREF` (`0x00BBGGRR`).
    pub const fn to_colorref_bgr(self) -> u32 {
        ((self.b as u32) << 16) | ((self.g as u32) << 8) | (self.r as u32)
    }

    /// Approximate WCAG relative luminance in `[0.0, 1.0]`.
    pub fn relative_luminance(self) -> f32 {
        let lin = |c: u8| {
            let s = (c as f32) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(self.r) + 0.7152 * lin(self.g) + 0.0722 * lin(self.b)
    }

    /// WCAG contrast ratio (`>= 1.0`) between two colors.
    pub fn contrast_ratio(self, other: Self) -> f32 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }
}

/// Primary key component of a global hotkey binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyKey {
    Space,
    Enter,
    Escape,
    Tab,
    /// Uppercase ASCII letter (`A`–`Z`) or digit (`0`–`9`).
    Char(char),
    /// Function key `F1`–`F12`.
    Function(u8),
}

/// Parsed global hotkey specification (e.g. `"Ctrl+Alt+Space"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: HotkeyKey,
}

impl HotkeySpec {
    /// Default toggle shortcut: `Ctrl+Alt+Space`.
    pub const fn default_toggle() -> Self {
        Self {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key: HotkeyKey::Space,
        }
    }

    /// Parse a `+`-separated hotkey string such as `"Ctrl+Alt+Space"`.
    pub fn parse(input: &str) -> Result<Self, ConfigError> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut win = false;
        let mut key: Option<HotkeyKey> = None;

        for raw_part in input.split('+') {
            let part = raw_part.trim();
            if part.is_empty() {
                return Err(ConfigError::InvalidHotkey(input.to_string()));
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                "win" | "super" | "meta" => win = true,
                "space" => key = set_once(key, HotkeyKey::Space, input)?,
                "enter" | "return" => key = set_once(key, HotkeyKey::Enter, input)?,
                "esc" | "escape" => key = set_once(key, HotkeyKey::Escape, input)?,
                "tab" => key = set_once(key, HotkeyKey::Tab, input)?,
                other => {
                    if other.len() == 1 {
                        let ch = other.as_bytes()[0] as char;
                        if ch.is_ascii_alphanumeric() {
                            key = set_once(key, HotkeyKey::Char(ch.to_ascii_uppercase()), input)?;
                        } else {
                            return Err(ConfigError::InvalidHotkey(input.to_string()));
                        }
                    } else if let Some(num_str) = other.strip_prefix('f') {
                        let num = num_str
                            .parse::<u8>()
                            .map_err(|_| ConfigError::InvalidHotkey(input.to_string()))?;
                        if (1..=12).contains(&num) {
                            key = set_once(key, HotkeyKey::Function(num), input)?;
                        } else {
                            return Err(ConfigError::InvalidHotkey(input.to_string()));
                        }
                    } else {
                        return Err(ConfigError::InvalidHotkey(input.to_string()));
                    }
                }
            }
        }

        let key = key.ok_or_else(|| ConfigError::InvalidHotkey(input.to_string()))?;
        if !ctrl && !alt && !shift && !win {
            return Err(ConfigError::InvalidHotkey(input.to_string()));
        }

        Ok(Self {
            ctrl,
            alt,
            shift,
            win,
            key,
        })
    }
}

fn set_once(
    slot: Option<HotkeyKey>,
    value: HotkeyKey,
    raw: &str,
) -> Result<Option<HotkeyKey>, ConfigError> {
    if slot.is_some() {
        Err(ConfigError::InvalidHotkey(raw.to_string()))
    } else {
        Ok(Some(value))
    }
}

impl fmt::Display for HotkeySpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        if self.win {
            f.write_str("Win+")?;
        }
        match self.key {
            HotkeyKey::Space => f.write_str("Space"),
            HotkeyKey::Enter => f.write_str("Enter"),
            HotkeyKey::Escape => f.write_str("Escape"),
            HotkeyKey::Tab => f.write_str("Tab"),
            HotkeyKey::Char(c) => write!(f, "{c}"),
            HotkeyKey::Function(n) => write!(f, "F{n}"),
        }
    }
}

/// Top-level Slate configuration matching `config/defaults.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SlateConfig {
    pub general: GeneralConfig,
    pub theme: ThemePalette,
    pub top_bar: TopBarConfig,
    pub dock: DockConfig,
}

impl SlateConfig {
    pub fn from_toml_str(contents: &str) -> Result<Self, ConfigError> {
        toml::from_str(contents).map_err(|err| ConfigError::Parse(err.to_string()))
    }

    pub fn to_toml_string(&self) -> Result<String, ConfigError> {
        toml::to_string_pretty(self).map_err(|err| ConfigError::Serialize(err.to_string()))
    }

    pub fn load_from_path(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let contents =
            fs::read_to_string(path.as_ref()).map_err(|err| ConfigError::Io(err.to_string()))?;
        Self::from_toml_str(&contents)
    }

    pub fn save_to_path(&self, path: impl AsRef<Path>) -> Result<(), ConfigError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|err| ConfigError::Io(err.to_string()))?;
            }
        }
        let body = self.to_toml_string()?;
        fs::write(path, body).map_err(|err| ConfigError::Io(err.to_string()))
    }

    /// Load configuration from `path`, falling back to built-in defaults on error.
    pub fn load_or_default(path: impl AsRef<Path>) -> (Self, Option<ConfigError>) {
        match Self::load_from_path(path) {
            Ok(cfg) => (cfg, None),
            Err(err) => (Self::default(), Some(err)),
        }
    }

    /// Resolve the default per-user configuration override path (`%APPDATA%\Slate\config.toml`).
    pub fn user_config_path() -> Option<PathBuf> {
        env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|dir| dir.join("Slate").join("config.toml"))
    }
}

/// General behavior and shortcut settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct GeneralConfig {
    pub toggle_hotkey: String,
    pub start_at_login: bool,
    pub reduced_motion: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            toggle_hotkey: "Ctrl+Alt+Space".to_string(),
            start_at_login: false,
            reduced_motion: false,
        }
    }
}

/// Default dark theme tokens matching `config/defaults.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ThemePalette {
    pub mode: String,
    pub background: String,
    pub surface: String,
    pub raised_surface: String,
    pub border: String,
    pub text_primary: String,
    pub text_secondary: String,
    pub accent: String,
    pub wallpaper: Option<String>,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self {
            mode: "dark".to_string(),
            background: "#0B0D10".to_string(),
            surface: "#14171C".to_string(),
            raised_surface: "#1C2027".to_string(),
            border: "#2B313B".to_string(),
            text_primary: "#F0F2F5".to_string(),
            text_secondary: "#A0A8B5".to_string(),
            accent: "#9B7CFA".to_string(),
            wallpaper: Some("assets/wallpapers/default.svg".to_string()),
        }
    }
}

impl ThemePalette {
    pub fn background_rgb(&self) -> ColorRgb {
        ColorRgb::parse_hex(&self.background).unwrap_or(ColorRgb::new(0x0B, 0x0D, 0x10))
    }

    pub fn surface_rgb(&self) -> ColorRgb {
        ColorRgb::parse_hex(&self.surface).unwrap_or(ColorRgb::new(0x14, 0x17, 0x1C))
    }

    pub fn raised_surface_rgb(&self) -> ColorRgb {
        ColorRgb::parse_hex(&self.raised_surface).unwrap_or(ColorRgb::new(0x1C, 0x20, 0x27))
    }

    pub fn border_rgb(&self) -> ColorRgb {
        ColorRgb::parse_hex(&self.border).unwrap_or(ColorRgb::new(0x2B, 0x31, 0x3B))
    }

    pub fn text_primary_rgb(&self) -> ColorRgb {
        ColorRgb::parse_hex(&self.text_primary).unwrap_or(ColorRgb::new(0xF0, 0xF2, 0xF5))
    }

    pub fn text_secondary_rgb(&self) -> ColorRgb {
        ColorRgb::parse_hex(&self.text_secondary).unwrap_or(ColorRgb::new(0xA0, 0xA8, 0xB5))
    }

    pub fn accent_rgb(&self) -> ColorRgb {
        ColorRgb::parse_hex(&self.accent).unwrap_or(ColorRgb::new(0x9B, 0x7C, 0xFA))
    }
}

/// Persistent top bar configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TopBarConfig {
    pub enabled: bool,
    pub height_px: u32,
    pub reserve_work_area: bool,
    pub show_clock: bool,
    pub show_workspaces: bool,
    pub show_notifications: bool,
    pub show_system_tray: bool,
}

impl Default for TopBarConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            height_px: 32,
            reserve_work_area: true,
            show_clock: true,
            show_workspaces: true,
            show_notifications: true,
            show_system_tray: true,
        }
    }
}

/// Floating bottom application dock configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DockConfig {
    pub enabled: bool,
    pub floating: bool,
    pub hide_windows_taskbar: bool,
    pub alignment: String,
    pub auto_hide_when_apps_visible: bool,
    pub edge_reveal_px: u32,
    pub reveal_delay_ms: u32,
    pub hide_delay_ms: u32,
    pub pinned_apps: Vec<String>,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            floating: true,
            hide_windows_taskbar: true,
            alignment: "center".to_string(),
            auto_hide_when_apps_visible: true,
            edge_reveal_px: 4,
            reveal_delay_ms: 120,
            hide_delay_ms: 350,
            pinned_apps: Vec::new(),
        }
    }
}

/// Metadata for an eligible native top-level application window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub hwnd_raw: isize,
    pub title: String,
    /// Lowercase executable filename (e.g. `"notepad.exe"`).
    pub process_name: String,
    pub pid: u32,
    pub minimized: bool,
    pub maximized: bool,
    pub foreground: bool,
}

/// Discovered Windows application or Start Menu shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub name: String,
    /// Path to `.lnk` / `.exe` or shell URI.
    pub launch_target: String,
}

/// Filter discovered apps by case-insensitive substring match against `name`.
pub fn filter_apps<'a>(apps: &'a [AppEntry], query: &str) -> Vec<&'a AppEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return apps.iter().collect();
    }
    apps.iter()
        .filter(|app| app.name.to_ascii_lowercase().contains(&q))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_cycle_and_recovery() {
        let mut ctrl = ModeController::new();
        assert_eq!(ctrl.mode(), DesktopMode::Windows);

        assert_eq!(ctrl.begin_toggle(), Ok(DesktopMode::Slate));
        assert_eq!(ctrl.mode(), DesktopMode::Transitioning);
        assert_eq!(ctrl.begin_toggle(), Err(ModeError::TransitionInProgress));

        ctrl.commit();
        assert_eq!(ctrl.mode(), DesktopMode::Slate);

        ctrl.recover_to_windows();
        assert_eq!(ctrl.mode(), DesktopMode::Windows);
    }

    #[test]
    fn parses_repo_defaults_toml() {
        let raw = include_str!("../../../config/defaults.toml");
        let parsed = SlateConfig::from_toml_str(raw).expect("defaults.toml should parse");
        assert_eq!(parsed, SlateConfig::default());
    }

    #[test]
    fn config_round_trips_toml() {
        let mut cfg = SlateConfig::default();
        cfg.theme.accent = "#479BFF".to_string();
        let encoded = cfg.to_toml_string().expect("should serialize");
        let decoded = SlateConfig::from_toml_str(&encoded).expect("should deserialize");
        assert_eq!(decoded, cfg);
    }

    #[test]
    fn cycles_accent_presets() {
        let (name, hex) = next_accent_preset("#9B7CFA");
        assert_eq!(name, "Electric Blue");
        assert_eq!(hex, "#479BFF");

        let (wrap_name, wrap_hex) = next_accent_preset("#C5CBD4");
        assert_eq!(wrap_name, "Violet");
        assert_eq!(wrap_hex, "#9B7CFA");
    }

    #[test]
    fn parses_hex_and_converts_to_bgr() {
        let rgb = ColorRgb::parse_hex("#0B0D10").expect("valid hex");
        assert_eq!(rgb, ColorRgb::new(0x0B, 0x0D, 0x10));
        assert_eq!(rgb.to_colorref_bgr(), 0x0010_0D0B);
        assert!(ColorRgb::parse_hex("#XYZ").is_err());
    }

    #[test]
    fn parses_hotkeys() {
        let hk = HotkeySpec::parse("Ctrl+Alt+Space").expect("valid hotkey");
        assert_eq!(hk, HotkeySpec::default_toggle());
        assert_eq!(hk.to_string(), "Ctrl+Alt+Space");

        let fk = HotkeySpec::parse("ctrl + shift + f9").expect("valid function hotkey");
        assert!(fk.ctrl && fk.shift && !fk.alt && !fk.win);
        assert_eq!(fk.key, HotkeyKey::Function(9));

        assert!(HotkeySpec::parse("Space").is_err());
        assert!(HotkeySpec::parse("Ctrl+Alt").is_err());
        assert!(HotkeySpec::parse("Ctrl+A+B").is_err());
        assert!(HotkeySpec::parse("Ctrl+F13").is_err());
    }

    #[test]
    fn filters_apps_case_insensitively() {
        let apps = vec![
            AppEntry {
                name: "Notepad".to_string(),
                launch_target: "notepad.exe".to_string(),
            },
            AppEntry {
                name: "Visual Studio Code".to_string(),
                launch_target: "code.lnk".to_string(),
            },
        ];
        assert_eq!(filter_apps(&apps, "").len(), 2);
        let hits = filter_apps(&apps, "code");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Visual Studio Code");
    }

    #[test]
    fn validates_accent_contrast_against_dark_surface() {
        let surface = ThemePalette::default().surface_rgb();
        let violet = ThemePalette::default().accent_rgb();
        assert!(violet.contrast_ratio(surface) >= 4.5);
    }
}
