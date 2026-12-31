# Slate

**A switchable, Rust-powered desktop environment for Windows.**

Slate provides an alternative graphical desktop experience that runs alongside the original Windows desktop. It is inspired by GNOME's workflow and interaction model, with its own dark visual identity, configurable accent colours and native Windows integration.

The user can switch from the standard Windows interface to Slate and back without logging out, restarting the computer or restarting their applications.

**Status:** Project proposal / pre-implementation. This README describes the intended architecture and development plan. It does not represent an already working application.

## 1. Project objective

Build a native desktop shell that can coexist with Windows Explorer in the same interactive user session.

Slate should feel like switching desktop environments on Linux, while Windows continues to execute applications, render their windows, manage hardware and provide system services.

This is the successor concept to the earlier OBSIDIAN desktop project. The main change is the activation model: Slate is a switchable environment, rather than a fullscreen application that users must launch and close each time they want to change interfaces.

### Core principles

- Written primarily in Rust.
- Native Windows applications run as independent, ordinary Windows processes.
- Real application windows remain native top-level Windows windows.
- The existing Windows shell stays running and remains recoverable.
- Users can toggle desktop modes with a shortcut or tray control.
- No WSL, Linux distribution, guest OS, virtual machine or application emulation is required.
- No screen streaming, application embedding or forced window reparenting.
- No permanent Explorer replacement or login-shell modification in the initial version.
- Dark-first UI with customizable accent colours.
- Floating bottom application dock that hides during application use; persistent top bar for system controls and status.
- Keep resource overhead low and measure it on real hardware.

## 2. User experience

1. Install and start Slate on Windows 11.
2. Slate runs as a lightweight process in the user's interactive session. It may be configured to start automatically at login, but startup is opt-in.
3. Press a configurable shortcut (proposed: Ctrl+Alt+Space) or select **Enter Slate** from the tray.
4. Slate activates its own desktop backdrop, floating bottom dock, persistent top bar and application launcher. The dock hides whenever a normal application window is visible, and reveals when the cursor reaches the bottom edge.
5. Existing applications remain running. Their real windows are displayed and managed natively. New applications launch through normal Windows activation mechanisms.
6. Select **Return to Windows**, or press the shortcut again.
7. Slate removes its own surfaces and releases any reversible layout changes. The original Windows desktop is usable again, with open applications preserved.

The exact keyboard shortcut and taskbar treatment are implementation choices to validate on Windows. A failed shortcut registration must fall back to a tray control; the user must always have a way to exit Slate.

## 3. Architecture

```text
                         User
                           |
                   Desktop mode switch
                           |
             +-------------+-------------+
             |                           |
       Windows mode                 Slate mode
       Explorer desktop             Slate-owned UI
       Windows taskbar              Backdrop / dock / panel
       Start menu                   Launcher / overview
             |                           |
             |                    Slate Rust core
             |              Mode / windows / apps / config
             |                           |
             +-------------+-------------+
                           |
        Existing native Windows application windows
             Chrome / VS Code / Office / games
                           |
             Windows APIs + compositor (DWM)
                           |
       Windows kernel / services / filesystem / drivers
                           |
                        Hardware
```

Both modes use the same Windows installation, signed-in user and native applications. They are two interface modes within one ordinary Windows desktop/session, not separate Win32 desktop objects or separate operating systems. Applications on other Windows virtual desktops still follow their normal Windows workspace rules.

### 3.1 Chosen implementation: coexisting shell

Keep Explorer as the configured Windows shell. Slate manages its own desktop surfaces and coordinates available native windows through supported Windows APIs.

| Mode | Behavior |
|---|---|
| Windows mode | Slate's desktop UI is hidden; Windows behaves normally. Only the necessary resident process/tray/hotkey remains active. |
| Slate mode | Slate-owned desktop surfaces are displayed; dock, launcher and window-management actions are enabled. |
| Transition or recovery | The controller prevents conflicting changes, reverses any incomplete transition and returns to Windows when recovery is necessary. |

The backdrop must sit below regular application windows; panels and the overview are separate auxiliary surfaces with deliberate focus and stacking behavior. A permanently topmost fullscreen window would obstruct applications and is not the intended design.

Windows taskbar integration should be developed separately. Keep the original taskbar accessible in the prototype. If a documented, reliable, reversible approach for reducing redundant shell components is verified, introduce it as an optional enhancement. Do not kill Explorer or depend on undocumented shell manipulation for the MVP.

### 3.2 Native application handling

Slate does not draw the contents of Chrome, VS Code, Office or other programs inside its own application.

It discovers eligible top-level native windows, stores their metadata and requests supported window operations. The application and Windows Desktop Window Manager (DWM) continue to render the actual content. Windows also delivers input directly to the appropriate application.

```text
Native application
        |
        +--> Real HWND / top-level window --> Windows DWM --> Display
        |
        +--> Window metadata / events ------> Slate window service
                                              |
                                              +--> Dock / overview
                                              +--> Move / resize / switch
```

Thumbnails may be added for the overview if supported, but are never the primary method of interacting with an application.

This avoids the compatibility and latency problems associated with embedding unrelated application windows, intercepting their input or transmitting rendered frames. It does not guarantee that every window can be controlled by Slate: elevated windows, protected content, modal dialogs and exclusive fullscreen apps may require normal Windows interaction.

### 3.3 Approaches not selected

- **Embedding applications:** avoided because reparenting or capturing arbitrary windows adds rendering, input, DPI, focus and application-compatibility problems.
- **Creating a separate Win32 desktop object:** avoided because it separates application windows and makes sharing already-open windows difficult.
- **Replacing Explorer at sign-in:** deferred, because it increases recovery risk and removes parts of Windows' standard shell integration.
- **Separate Linux or virtualized environment:** outside project scope.

## 4. Main modules

| Module | Responsibility |
|---|---|
| Mode controller | Activate and deactivate Slate, serialize transitions and manage recovery. |
| Desktop shell | Desktop backdrop, top panel, dock, launcher and settings surfaces. |
| Windows platform layer | Safe Rust wrappers around Win32, WinRT and COM calls, with capability checks. |
| Window inventory | Enumerate eligible native windows and track title, icon, state, process and monitor. |
| Window manager | Request activation, minimize, restore, maximize, move, resize, snapping and graceful close. |
| Application service | Discover installed apps and shortcuts, launch them and manage favourites. |
| Activities overview | Display open windows, search applications and navigate between tasks; add previews when tested. |
| Workspace service | Native virtual-desktop capabilities where supported, otherwise defer or provide clearly described app-managed grouping. |
| System service | Clock, battery, audio, network status, resource monitoring and supported system controls. |
| Theme engine | Shared dark palette, accent tokens, wallpapers, component states and preferences. |
| Recovery / state | Track Slate-owned state and restore only changes made by Slate. |

## 5. Technology stack

| Category | Proposed choice |
|---|---|
| Main language | Rust |
| Build and dependencies | Cargo, Rust stable, MSVC Windows target |
| Windows integration | Microsoft `windows` crate (windows-rs) |
| Native UI surfaces | Win32 HWNDs owned by Slate |
| Rich UI toolkit | Slint (Rust integration), contingent on a window-handle, stacking and event-loop feasibility test |
| Compositing | Windows DWM for all native windows |
| State and events | Typed Rust structs/enums, channels and Windows message loop |
| Settings | Serde + TOML |
| Logging | `tracing`, local diagnostics with no unnecessary user content |
| Packaging | Standalone Windows executable and installer after the MVP |

Use the `windows` crate for Windows-specific integrations. Keep unsafe FFI small and contained behind a safe platform layer; validate pointers, handles, thread affinity, message-loop requirements and COM initialization.

For phase zero, create a minimal native Win32 controller and backdrop directly using Rust. Add Slint only after confirming that it can expose the native handles and window lifecycle needed for the dock and shell surfaces. A different Rust UI toolkit can be selected if that test fails; do not compromise native window behavior to preserve a toolkit choice.

No Electron, browser-based desktop, C# backend or Qt runtime is required by the proposed architecture.

### Key Windows interfaces

| API | Intended use |
|---|---|
| `RegisterHotKey` / `UnregisterHotKey` | Configurable mode switch and recovery shortcut |
| `EnumWindows` | Discover top-level windows |
| `GetWindowThreadProcessId` | Associate a discovered window with its owning process |
| `GetWindowRect` / `SetWindowPos` | Read and request native window placement |
| `ShowWindow` | Request minimize, maximize and restore |
| `SetForegroundWindow` | Best-effort activation, respecting Windows restrictions |
| `SetWinEventHook` (out-of-context) | Track window events without injecting code into target processes |
| Shell activation APIs | Discover and launch supported Windows applications and shortcuts |
| `IVirtualDesktopManager` | Investigate documented workspace membership and limited supported operations |
| DWM thumbnail APIs | Optional overview previews; do not use for app interaction |

These are candidates, not a promise that Windows permits every operation for every window. The virtual desktop API is limited and does not expose a complete public virtual-desktop creation/switching interface; do not rely on undocumented COM interfaces as a mandatory feature.

## 6. Interface and visual direction

Slate inherits the dark-first direction from OBSIDIAN, with its own branding. The desktop should feel restrained, technical and polished, with a GNOME-inspired workflow and an original visual identity.

### Default interface

- Dark wallpaper and clean desktop backdrop.
- Persistent top bar with clock, connectivity, battery, notifications, quick settings, workspace navigation and session controls.
- Compact floating bottom dock containing only pinned and running applications, with intelligent auto-hide behavior.
- Searchable app grid.
- Activities overview for eligible native windows.
- Quick settings and customizable preferences.
- Clear return-to-Windows action.
- Responsive keyboard navigation and visible focus indicators.

### Floating bottom dock

The bottom taskbar must be a floating application dock, centred horizontally by default with rounded corners, a small gap from the screen edge, dark styling and the selected accent for active application indicators.

- Display pinned and running applications, window counts or running indicators, and relevant app context actions.
- Keep clock, calendar, connectivity, volume, battery, notifications, system settings and workspace/session controls in the top bar rather than duplicating them in the dock.
- When no normal application windows are visible on the active desktop, keep the dock visible over the desktop backdrop.
- When one or more eligible application windows are visible, hide the dock completely by default. A minimized window alone must not trigger auto-hide.
- While an application is visible, reveal the dock only when the pointer reaches the bottom edge of the screen. Keep it visible while the pointer is in the dock or interacting with its menu. Hide it again shortly after the pointer leaves.
- Do not reserve a permanent bottom work area for the floating dock. A revealed dock overlays ordinary app windows temporarily without stealing keyboard focus until clicked.
- Use brief, smooth reveal/hide transitions, respect reduced-motion preferences and prevent repeated flicker near the trigger area.
- Implement dock visibility as an explicit state machine driven by native window events and pointer-edge detection. Avoid continuous high-frequency polling where practical.
- Initially target the primary display; later evaluate per-monitor edge detection, mixed DPI and multi-monitor operation.
- Respect exclusive fullscreen applications and protected Windows interfaces. Do not forcibly overlay a game, secure desktop or system window when Windows prevents safe interaction.
- When returning to the original Windows mode, close or hide the dock and disable its edge trigger immediately.

### Persistent top bar

The top bar contains the non-application system UI: Activities/app-grid access, workspace controls, clock/calendar, notification indicators, network, audio, battery, brightness and quick settings where supported, plus the return-to-Windows/session action. Keep it visually compact and accessible during normal desktop and app use.

- Do not duplicate system status controls in the bottom dock.
- Use a safe, documented work-area or layout strategy if validated, so ordinary maximized windows do not obscure the top bar. If desktop integration cannot guarantee this, use a tested fallback without altering Explorer or permanently modifying system settings.
- Respect fullscreen apps and Windows security surfaces.
- The top bar and dock are separate native shell surfaces. Both disappear in Windows mode.

### Proposed palette

| Role | Colour |
|---|---|
| Background | `#0B0D10` |
| Surface | `#14171C` |
| Raised surface | `#1C2027` |
| Border | `#2B313B` |
| Primary text | `#F0F2F5` |
| Secondary text | `#A0A8B5` |

Accent presets: violet `#9B7CFA`, electric blue `#479BFF`, cyan `#22D3EE`, emerald `#34D399`, amber `#F5B942`, crimson `#F05263`, rose `#F472B6` and silver `#C5CBD4`.

Violet is the suggested starting accent, not a finalized brand colour. Support presets and custom HEX values with immediate preview, contrast validation and persistence. Keep the neutral dark surfaces stable across accent changes. Do not change the user's system-wide Windows theme or force third-party apps to use Slate's palette.

## 7. Suggested repository structure

```text
slate/
├── Cargo.toml
├── Cargo.lock
├── README.md
├── crates/
│   ├── slate-app/          # Entry point and native message loop
│   ├── slate-core/         # Mode state, service contracts, shared models
│   ├── slate-win32/        # Windows bindings and safe platform wrappers
│   ├── slate-ui/           # Desktop surfaces and UI components
│   └── slate-recovery/     # Minimal recovery logic (separate process only if needed)
├── assets/
│   ├── icons/
│   └── wallpapers/
├── config/
│   └── defaults.toml
├── docs/
│   ├── architecture.md
│   ├── decisions/
│   └── known-limitations.md
└── packaging/
```

Start with the smallest practical Cargo workspace. Split additional services into separate crates when boundaries are useful; avoid premature complexity.

## 8. Development roadmap

| Phase | Deliverable |
|---|---|
| 0 — Feasibility | Native Rust controller, desktop backdrop, global toggle and safe return to Windows. Native applications work above the backdrop. |
| 1 — Core desktop | Stable mode switching, persistent top bar, floating bottom dock, theme preferences and recovery. |
| 2 — App integration | Discover, search, launch and track existing Windows applications; support native window actions and application-aware dock auto-hide with bottom-edge reveal. |
| 3 — Navigation | Activities overview, snapping, keyboard navigation and tested workspace functionality. |
| 4 — System controls | System status, supported settings, notifications and resource monitoring. |
| 5 — Customization | Expanded widgets, accent options, additional desktop features and optional file manager. |
| 6 — Reliability | Multi-monitor and DPI tests, recovery tests, profiling, packaging and documentation. |

### First engineering milestone

Prove the core idea before building the complete UI:

1. Run a Rust executable in a normal Windows session.
2. Open Notepad and another application in Windows mode.
3. Activate Slate using a registered hotkey.
4. Show the custom backdrop without embedding the existing application windows.
5. Confirm that native apps remain usable and can be launched, minimized, restored and arranged.
6. Return to Windows using the hotkey or tray action.
7. Verify that Explorer is still running and existing apps have not been closed.
8. Terminate the Slate prototype and verify that Windows remains usable.

A failure of this milestone must be investigated before adding decorative features or making extensive shell changes.

### MVP acceptance criteria

- Activate and deactivate the custom desktop without signing out or restarting.
- Preserve existing applications and allow new ones to launch normally.
- Existing app windows remain native Windows windows; no reparenting or capture-based interaction.
- Display a functional dark backdrop, launcher, persistent top bar, floating bottom dock and exit action.
- Dock is visible on the empty desktop; when any eligible application window is visible, it hides and reveals only when the cursor reaches the bottom edge.
- Revealed dock remains visible during interaction and hides when the pointer leaves, without resizing application windows.
- System indicators, quick settings, notification access and session controls belong to the top bar; the bottom dock is dedicated to app navigation.
- On returning to Windows mode, dock, top bar and pointer-edge detection are inactive.
- Correctly handle unavailable or denied window operations.
- Persist chosen accent and key preferences.
- Exit removes Slate-owned surfaces and restores any supported reversible changes.
- If Slate crashes, the original Explorer shell remains accessible.
- No administrator privileges needed for ordinary operation.
- No Linux, WSL, VM or separate Windows desktop-object dependency.

Full taskbar suppression, complete notification aggregation, arbitrary virtual workspace switching and universal app control are not MVP requirements.

## 9. Build and testing plan

**Target:** Windows 11 x64 on a normal desktop installation.

Install the stable Rust toolchain and the Visual Studio Build Tools C++ workload and Windows SDK required by the MSVC toolchain. The proposed repository is not scaffolded yet; the following are intended developer commands once the Cargo workspace exists:

```powershell
rustup default stable
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p slate-app
cargo build --release -p slate-app
```

Perform Windows integration tests on an actual Windows session. Test standard Win32 apps, packaged apps, Windows dialogs, elevated apps, different DPI settings, fullscreen games and multi-monitor configurations. Unsupported cases must preserve access to native Windows controls and must not block exit.

Profiling should measure cold startup, mode-switch latency, idle CPU/RAM/GPU use and sustained memory usage. Record measured results before claiming that Slate is lightweight.

## 10. Safety and implementation rules

- Never modify Winlogon shell configuration, disable DWM, terminate Explorer or intercept secure desktop input in the MVP.
- Do not use global input injection, hook DLL injection or arbitrary application window reparenting as the main integration mechanism.
- Do not force foreground activation when Windows denies it.
- Only apply documented, reversible layout changes; track them in a recoverable journal if necessary.
- Keep the default operating system taskbar accessible when its replacement or suppression cannot be implemented reliably.
- Keep Slate's native windows distinct from user application windows and exclude them from normal app inventory.
- Do not terminate user applications or discard unsaved work when switching or exiting.
- Run with the user's normal permissions. Respect Windows integrity boundaries, UAC and protected windows.
- Keep the resident controller minimal when Windows mode is active; release optional rendering and polling resources.
- Do not represent mock system data or unimplemented controls as operational features.
- Use original or appropriately licensed assets. Decide on the project's distribution licence before public release.

## 11. Related documentation

- [Microsoft Rust for Windows (windows-rs)](https://github.com/microsoft/windows-rs)
- [Windows Desktop Window Manager](https://learn.microsoft.com/windows/win32/dwm/dwm-overview)
- [RegisterHotKey](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-registerhotkey)
- [SetWinEventHook](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setwineventhook)
- [SetWindowPos](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setwindowpos)
- [SetForegroundWindow](https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setforegroundwindow)
- [IVirtualDesktopManager](https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-ivirtualdesktopmanager)
- [Slint UI Toolkit](https://slint.dev/)

---

Slate is the selected project name; trademark and repository availability have not been checked. The project intentionally keeps the original Windows desktop intact.

**Goal:** One Windows system. Two desktop experiences. Native applications throughout.
