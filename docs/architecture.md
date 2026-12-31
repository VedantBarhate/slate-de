# Slate Architecture Overview

Slate is a **coexisting Windows shell** that runs in the user's normal interactive session alongside Windows Explorer.

## Modes

- **Windows mode** — Slate's UI surfaces are hidden. Only the minimal resident controller, hotkey registration, and tray control remain active.
- **Slate mode** — Slate displays its backdrop (stacked below regular application windows), persistent top bar, floating bottom dock, and launcher/overview surfaces.
- **Transition / Recovery** — Serializes mode changes, rolls back incomplete transitions, and returns safely to Windows when errors occur.

## Crate Boundaries

| Crate | Responsibility |
|---|---|
| `slate-core` | Platform-agnostic mode state machine, config models, theme tokens, and service traits. |
| `slate-win32` | Thin, safe Rust wrappers over Win32/WinRT/COM/DWM APIs (`windows-rs`). Keeps `unsafe` isolated. |
| `slate-ui` | Slate-owned native UI surfaces (backdrop, top bar, dock, launcher, overview). |
| `slate-app` | Application entry point, message loop, lifecycle, hotkey/tray wiring, and recovery coordination. |

For the complete design rationale, API candidates, and rejected alternatives, see [PROJECT.md](../PROJECT.md).
