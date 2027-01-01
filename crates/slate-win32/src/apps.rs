//! Start Menu application discovery for the Slate launcher.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use slate_core::AppEntry;

/// Discover installed applications from the user and machine Start Menu
/// `Programs` directories, sorted alphabetically and deduplicated by display name.
pub fn discover_installed_apps() -> Vec<AppEntry> {
    let mut by_name: BTreeMap<String, AppEntry> = BTreeMap::new();

    for root in start_menu_roots() {
        scan_dir_recursive(&root, 0, &mut by_name);
    }

    // Ensure essential built-in tools are always available even on minimal setups.
    for (name, cmd) in [
        ("File Explorer", "explorer.exe"),
        ("Notepad", "notepad.exe"),
        ("PowerShell", "powershell.exe"),
        ("Windows Settings", "ms-settings:"),
    ] {
        by_name
            .entry(name.to_ascii_lowercase())
            .or_insert_with(|| AppEntry {
                name: name.to_string(),
                launch_target: cmd.to_string(),
            });
    }

    let mut apps: Vec<AppEntry> = by_name.into_values().collect();
    apps.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
    });
    apps
}

fn start_menu_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(appdata) = env::var_os("APPDATA") {
        roots.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Some(progdata) = env::var_os("ProgramData") {
        roots.push(
            PathBuf::from(progdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    roots
}

fn scan_dir_recursive(dir: &Path, depth: usize, out: &mut BTreeMap<String, AppEntry>) {
    if depth > 4 || !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_dir_recursive(&path, depth + 1, out);
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("lnk") && !ext.eq_ignore_ascii_case("exe") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = stem.to_ascii_lowercase();
        // Skip noisy uninstaller / readme shortcuts.
        if lower.contains("uninstall") || lower.contains("readme") {
            continue;
        }
        out.entry(lower).or_insert_with(|| AppEntry {
            name: stem.to_string(),
            launch_target: path.to_string_lossy().into_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_apps_without_panicking() {
        let apps = discover_installed_apps();
        assert!(!apps.is_empty());
    }
}
