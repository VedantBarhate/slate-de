//! Slate desktop environment entry point (Phase 0 scaffold).

use slate_core::ModeController;
use slate_ui::ShellConfig;
use slate_win32::PlatformCapabilities;

fn main() {
    let caps = PlatformCapabilities::detect();
    let shell = ShellConfig::default();
    let mut controller = ModeController::new();

    println!(
        "Slate v{} (Phase 0 scaffold) — windows={} accent={}",
        env!("CARGO_PKG_VERSION"),
        caps.is_windows,
        shell.theme.accent
    );

    if let Ok(target) = controller.begin_toggle() {
        println!("Simulated transition to {:?}", target);
        controller.commit();
        controller.recover_to_windows();
        println!("Recovered to {:?}", controller.mode());
    }
}
