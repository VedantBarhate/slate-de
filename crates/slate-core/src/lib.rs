//! Platform-agnostic core types for Slate: mode state machine, theme tokens,
//! and shared service contracts.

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

/// Default dark theme tokens matching `config/defaults.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemePalette {
    pub background: &'static str,
    pub surface: &'static str,
    pub raised_surface: &'static str,
    pub border: &'static str,
    pub text_primary: &'static str,
    pub text_secondary: &'static str,
    pub accent: &'static str,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self {
            background: "#0B0D10",
            surface: "#14171C",
            raised_surface: "#1C2027",
            border: "#2B313B",
            text_primary: "#F0F2F5",
            text_secondary: "#A0A8B5",
            accent: "#9B7CFA",
        }
    }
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
}
