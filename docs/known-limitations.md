# Known Limitations & Non-Goals

These constraints come from Windows' security model and documented public APIs (see [PROJECT.md](../PROJECT.md)):

- **Elevated & protected windows** — A non-elevated Slate process cannot move, resize, or activate elevated (admin) windows, UAC prompts, or secure desktop surfaces.
- **Exclusive fullscreen apps** — Games and fullscreen media apps may bypass or sit above Slate's top bar and dock; Slate does not force overlays over them.
- **Foreground activation restrictions** — Windows may deny `SetForegroundWindow`; Slate treats activation as best-effort and never forces focus.
- **Virtual desktops** — The documented `IVirtualDesktopManager` API does not expose full virtual desktop creation/switching. Undocumented COM interfaces are not required features.
- **Taskbar suppression** — Explorer's taskbar remains accessible during MVP until a documented, reliable, and reversible approach is validated.
- **Out of scope** — WSL/Linux guests, VMs, app reparenting/embedding, frame streaming, DLL injection, and permanent Winlogon shell replacement.
