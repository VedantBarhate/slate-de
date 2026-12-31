# Slate

**A switchable, Rust-powered desktop environment for Windows 11.**

Slate provides an alternative, GNOME-inspired graphical desktop experience that coexists with Windows Explorer in the same interactive user session. Switch between standard Windows and Slate without logging out, restarting, or closing your applications.

> **Status:** Early scaffolding / Phase 0 setup. See [PROJECT.md](PROJECT.md) for the full project proposal, architecture, and roadmap.

## Highlights

- **Coexisting shell model** — keeps Explorer running and recoverable; no permanent shell replacement or Winlogon modification.
- **Native Windows apps** — applications stay real, top-level Win32 windows rendered by DWM. No WSL, VM, embedding, or frame streaming.
- **Switchable modes** — toggle between Windows mode and Slate mode via a configurable hotkey (default: `Ctrl+Alt+Space`) or tray control.
- **Dark-first UI with custom accents** — persistent top bar for system controls and a floating bottom dock dedicated to apps with bottom-edge auto-hide.
- **Rust-powered & lightweight** — built with Rust (stable, MSVC x64) and Microsoft's `windows` crate (`windows-rs`).

## Repository Layout

```text
slate/
├── Cargo.toml
├── PROJECT.md              # Full proposal, architecture & roadmap
├── README.md
├── config/
│   └── defaults.toml       # Default theme, accent, hotkey & UI config
├── crates/
│   ├── slate-app/          # Binary entry point and native message loop
│   ├── slate-core/         # Mode state machine, theme tokens & config models
│   ├── slate-win32/        # Safe Win32/DWM wrappers (windows-rs)
│   └── slate-ui/           # Desktop backdrop, top bar, dock & launcher UI
├── docs/
│   ├── architecture.md
│   └── known-limitations.md
└── assets/
    ├── icons/
    └── wallpapers/
```

`slate-recovery` will be added as a separate crate only if a dedicated recovery process becomes necessary.

## Prerequisites

- Windows 11 (x64)
- Rust stable toolchain (`rustup default stable`)
- Visual Studio Build Tools with the **Desktop development with C++** workload and Windows SDK (for the MSVC target)

## Getting Started

```powershell
# Verify formatting
cargo fmt --all -- --check

# Lint workspace
cargo clippy --workspace --all-targets -- -D warnings

# Run tests
cargo test --workspace

# Run Slate (Phase 0 scaffold)
cargo run -p slate-app

# Release build
cargo build --release -p slate-app
```

## Roadmap

| Phase | Focus |
|---|---|
| **0 — Feasibility** | Native Rust controller, backdrop, global toggle hotkey, safe return to Windows |
| **1 — Core desktop** | Stable mode switching, persistent top bar, floating bottom dock, theme prefs, recovery |
| **2 — App integration** | App discovery/launch, native window tracking, actions, smart dock auto-hide |
| **3 — Navigation** | Activities overview, snapping, keyboard navigation, workspaces |
| **4 — System controls** | Status indicators, supported settings, notifications, resource monitoring |
| **5 — Customization** | Widgets, expanded accent/theme options, optional file manager |
| **6 — Reliability** | Multi-monitor/DPI testing, recovery drills, profiling, packaging |

## Safety Principles

- Never modify Winlogon shell settings, disable DWM, terminate Explorer, or intercept secure desktop input.
- No DLL injection, global input injection, or forced foreground activation.
- Only apply documented, reversible layout changes.
- Run with standard user permissions (no admin required for normal operation).
- Always guarantee a path back to the standard Windows desktop.

## Documentation

- [PROJECT.md](PROJECT.md) — Complete specification, visual palette, APIs, and acceptance criteria
- [docs/architecture.md](docs/architecture.md) — Coexisting shell architecture overview
- [docs/known-limitations.md](docs/known-limitations.md) — Known Windows API constraints and non-goals
