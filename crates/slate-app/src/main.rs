//! Slate desktop environment entry point (Phase 1 core desktop shell).

use std::env;
use std::path::PathBuf;

use slate_core::{HotkeySpec, SlateConfig};
use slate_ui::ShellConfig;
use slate_win32::{run_phase0_shell, Phase0Config, PlatformCapabilities};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn resolve_asset_path(raw: &str) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() || candidate.exists() {
        return candidate;
    }
    if let Ok(exe_path) = env::current_exe() {
        if let Some(dir) = exe_path.parent() {
            let beside_exe = dir.join(&candidate);
            if beside_exe.exists() {
                return beside_exe;
            }
        }
    }
    candidate
}

fn find_default_config_path() -> PathBuf {
    resolve_asset_path("config/defaults.toml")
}

fn load_config_with_user_override() -> (SlateConfig, Option<PathBuf>) {
    let defaults_path = find_default_config_path();
    let (mut config, load_err) = SlateConfig::load_or_default(&defaults_path);
    if let Some(err) = load_err {
        warn!(path = %defaults_path.display(), %err, "Using built-in default configuration");
    } else {
        info!(path = %defaults_path.display(), "Loaded default configuration");
    }

    let user_path = SlateConfig::user_config_path();
    if let Some(path) = user_path.as_deref() {
        if path.exists() {
            match SlateConfig::load_from_path(path) {
                Ok(user_cfg) => {
                    config = user_cfg;
                    info!(path = %path.display(), "Loaded user configuration override");
                }
                Err(err) => {
                    warn!(path = %path.display(), %err, "Ignoring invalid user config override");
                }
            }
        }
    }

    (config, user_path)
}

fn main() {
    init_logging();

    let args: Vec<String> = env::args().skip(1).collect();
    let print_config = args.iter().any(|a| a == "--print-config");
    let start_in_slate = args.iter().any(|a| a == "--start-in-slate");

    let caps = PlatformCapabilities::detect();
    let (config, user_config_path) = load_config_with_user_override();

    let toggle_hotkey = match HotkeySpec::parse(&config.general.toggle_hotkey) {
        Ok(spec) => spec,
        Err(err) => {
            warn!(%err, "Falling back to default toggle hotkey Ctrl+Alt+Space");
            HotkeySpec::default_toggle()
        }
    };

    let shell = ShellConfig::from_slate_config(&config);
    let wallpaper_path = shell
        .theme
        .wallpaper
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(resolve_asset_path);

    let icon_path = {
        let resolved = resolve_asset_path("assets/icons/slate.ico");
        resolved.exists().then_some(resolved)
    };

    if print_config {
        println!(
            "Slate v{} (Phase 1) — windows={} hotkey={} backdrop={} wallpaper={} accent={} top_bar={} dock={} start_in_slate={}",
            env!("CARGO_PKG_VERSION"),
            caps.is_windows,
            toggle_hotkey,
            shell.theme.background,
            wallpaper_path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "none".to_string()),
            shell.theme.accent,
            shell.top_bar_enabled,
            shell.dock_enabled,
            start_in_slate,
        );
        return;
    }

    info!(
        version = env!("CARGO_PKG_VERSION"),
        windows = caps.is_windows,
        hotkey = %toggle_hotkey,
        backdrop = %shell.theme.background,
        wallpaper = ?wallpaper_path,
        accent = %shell.theme.accent,
        top_bar = shell.top_bar_enabled,
        dock = shell.dock_enabled,
        "Starting Slate Phase 1 shell"
    );

    let phase0 = Phase0Config {
        slate_config: config,
        toggle_hotkey,
        wallpaper_path,
        icon_path,
        user_config_path,
        start_in_slate,
    };

    if let Err(err) = run_phase0_shell(phase0) {
        error!(%err, "Slate shell failed");
        std::process::exit(1);
    }
}
