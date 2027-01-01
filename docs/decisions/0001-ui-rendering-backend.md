# ADR 0001: Native Win32 + `tiny-skia` UI Rendering Backend (Deferred Slint)

## Context

`PROJECT.md` proposes evaluating **Slint** only after confirming it exposes the native window handles (`HWND`), stacking order, non-activating focus behavior, and event-loop integration required for Slate's persistent top bar and floating bottom dock.

## Evaluation

- Slate's shell surfaces require:
  - `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST` (and `HWND_BOTTOM` for the backdrop).
  - Full control over `WM_WINDOWPOSCHANGING`, `WM_DISPLAYCHANGE`, `WM_HOTKEY`, `WM_TRAYICON`, and `SHAppBarMessage`.
  - Per-pixel alpha rounded floating dock via `UpdateLayeredWindow`.
  - Low cold-start latency, minimal RAM/CPU overhead, and a single unified Win32 message loop.
- Slint on Windows delegates window creation and event pumping to `winit`, which does not directly expose non-activating rounded layered shell surfaces or coexisting `HWND_BOTTOM` lifecycle hooks without workarounds, and adds significant compile-time and binary dependencies.

## Decision

For **Phase 1**, build Slate's shell surfaces directly on **native Win32 `HWND`s**, using:
- **GDI (`CreateFontW` / `DrawTextW`)** with double-buffered DIBs for crisp native Segoe UI text on the persistent top bar.
- **`tiny-skia` + `UpdateLayeredWindow`** (already present via `resvg`) for per-pixel alpha rounded floating dock rendering with crisp vector icons.

## Consequences

- Zero heavy UI runtime overhead and fast compile times.
- Full, predictable control over Windows stacking, focus, work-area reservation, and clean exit/recovery.
- Revisit Slint (or another toolkit) in later phases only if rich settings/launcher views benefit from it and can run as ordinary auxiliary windows without compromising shell surface behavior.
