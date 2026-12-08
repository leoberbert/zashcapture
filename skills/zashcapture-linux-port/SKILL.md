---
name: zashcapture-linux-port
description: Port ZashCapture (Rust + Macroquad screen capture/annotate/record utility, today Windows-only) to Linux. Use when asked to build, run, or create the Linux version, or to make any module of this repo compile on non-Windows targets.
---

# ZashCapture → Linux

Read this whole file before touching code. Then read `AGENTS.md`, `ARCHITECTURE.md`, `FEATURE_PARITY.md`, `ROADMAP.md`, `CONTRIBUTING.md` (Portuguese; project rules live there).

## What the project is

ZashCapture is an independent Rust rebuild of a Windows screen-capture utility (reference: FastStone Capture 8.2, observed only through its behavior). Never copy code, icons, brand or assets from the reference. Icons are drawn by the app itself (`src/ui.rs::Icon`, `src/editor_icons.rs`).

- Toolkit: **Macroquad 0.4** (immediate-mode UI written by hand in `src/ui.rs`). Do **not** replace it with egui/eframe/GTK/Qt without demonstrated need (`AGENTS.md`).
- Deps: `macroquad` (default-features = false), `image` 0.25 (png/jpeg/bmp/gif/tiff), `serde`, `serde_json`; `windows-sys` only under `[target.'cfg(windows)'.dependencies]`.
- UI language is Brazilian Portuguese. Keep user-visible strings in Portuguese; keep code comments in English.
- Preserve CLI flags: `--self-test <file.json>`, `--screenshot <file.png>`, `--screenshot-settings <file.png>`, `--minimized`.
- Tests: `cargo test --release` (≈203 pass, 1 ignored on Windows). Required before finishing: `cargo fmt`, `cargo build --release`, tests, `--self-test`, `--screenshot` plus visual inspection of the PNG.

## Current state: Linux builds and runs (X11/XWayland); see gaps below

Done: `src/win_linux.rs` mirrors `win.rs` (selected in `main.rs` by `cfg`), the Win32 tool overlays are `cfg(windows)` with unavailable stubs, fonts/paths/clipboard/printing/autostart/recorder audio are ported. Magnifier, colour picker, crosshair and ruler run on a frozen full-screen picture inside the main window (`snap` submodules, `snap_tools.rs`); the tray is a StatusNotifierItem (`ksni`). Still open: live (non-frozen) X11 overlays for the tools, Wayland portals/PipeWire (continuous capture, global shortcuts), window list on pure Wayland, HiDPI, packaging beyond the `.desktop` file. `win.rs` was left untouched, so its hotkey/VK table is duplicated in `win_linux.rs`; keep both in sync. The text below is the original plan and stays the reference for the open items; keep Windows building at every step (`#[cfg(windows)]` / `#[cfg(not(windows))]`).

### Platform surface to re-implement (everything the rest of the code calls via `win::`)

`main.rs` alone makes ~100 `win::` calls; `chrome.rs`, `workspace.rs`, `output.rs`, `scroll.rs`, `recorder*.rs`, `settings*.rs`, `modal.rs`, `editor_*.rs` use more. The functions, grouped:

| Area | `win.rs` functions | Linux direction |
|---|---|---|
| Screen geometry / DPI | `init_dpi, dpi_scale, virtual_screen, primary_screen, work_area, monitor_at_cursor` | X11 RandR / Wayland `wl_output`; read Xft.dpi or GDK-style scale |
| Screen capture | `capture_rect, capture_virtual` (GDI BitBlt, optional cursor), `exclude_from_capture` | X11: XGetImage/XShm (+XFixes for cursor). Wayland: `xdg-desktop-portal` Screenshot/ScreenCast (PipeWire); there is no silent grab |
| Window query | `list_windows, pick_at, frame_rect, capturable_rect, foreground_top_level, drag_anchor/drag_to_cursor, window_pos/size` | X11: `_NET_CLIENT_LIST_STACKING`, `_NET_ACTIVE_WINDOW`, `_NET_FRAME_EXTENTS`. Wayland: not available to clients; degrade to region/full-screen and say so in the UI |
| Own window control | `own_window, hide/show/focus_window, set_title, send_to_bottom, set_framed*, set_menu_framed, set_menu_region, set_overlay, minimize, resize_start/resize_to_cursor, set_cursor` | Macroquad/miniquad window + X11 properties (`_MOTIF_WM_HINTS` for frameless, `_NET_WM_STATE`). Borderless windows with the app-drawn title strip (`chrome.rs`) must still be draggable/resizable |
| Input | `key_down, left_button_down, cursor_pos, set_cursor_pos, wheel` | XQueryPointer/XTest or `uinput`; scroll capture needs synthetic wheel events (XTest on X11; not possible on plain Wayland) |
| Global hotkeys | `parse_hotkey, format_hotkey, vk_from_name, vk_name, poll_hotkey` (RegisterHotKey) | X11: `XGrabKey`. Wayland: `org.freedesktop.portal.GlobalShortcuts`. Key-name parsing/formatting is pure logic: keep tests, swap the VK table for X keysyms |
| Clipboard | `clipboard_set_image, clipboard_get_image, clipboard_has_image, clipboard_set_text` | X11 selections / `wl-clipboard` (`wl-copy -t image/png`); image MIME `image/png` |
| Files / shell | `open_with_shell, user_folder, app_data_dir, play_capture_sound, set_run_at_startup` | `xdg-open`; XDG dirs (`$XDG_CONFIG_HOME/zashcapture`, `$XDG_PICTURES_DIR`); autostart = `~/.config/autostart/*.desktop`; sound via `canberra-gtk-play` or skip |
| Printing | `printers, default_printer, print_shot` | CUPS (`lpstat -a`, `lp`) |
| Text rendering for masks | `render_text` (GDI) | Use Macroquad font rendering (already used by `editor_dialogs::render_mask`) |
| Tray, native popup menus, native file dialogs, accessibility hooks | in `win.rs`/`modal.rs`/`main.rs` | Tray: StatusNotifierItem (`ksni`/`tray-icon`). Menus: Macroquad-drawn (`modal.rs` already can). File dialogs: `rfd` crate or `xdg-desktop-portal` FileChooser |

### Separate native tools (own threads, pure Win32/GDI, no Macroquad)

`magnifier.rs`, `picker.rs` (colour picker), `crosshair.rs`, `ruler.rs`, hosted by `tools.rs`. They create topmost/layered Win32 windows and draw with GDI. On Linux re-implement them as Macroquad windows or small X11/Wayland overlay surfaces. Keep behavior: the picker freezes the screen, shows a 9x9 loupe, left click picks, Esc/right click cancels, then a dialog with HSV square, RGB read-outs and copy buttons.

### Recorder

`recorder.rs` + `avi.rs` write Motion-JPEG AVI from a fixed region at constant FPS, with optional mic audio via `waveIn` (PCM 16-bit mono 44.1 kHz). `avi.rs` and the timeline logic (pause time excluded, even dimensions) are portable and tested; only the frame source and audio input are Win32. Linux: frames from the capture backend above, audio from ALSA/PulseAudio/PipeWire (`cpal`). Keep the output container unless the user asks otherwise.

### Already portable (do not rewrite)

`img.rs` (Shot RGBA, codecs), `edit_ops.rs`, `fx.rs`, `selection.rs`, `editor.rs`, `textstyle.rs` (except font paths), `editor_menus.rs`, `editor_dialogs.rs`, `settings.rs` (except path + `%APPDATA%` in `win::app_data_dir`), `scroll.rs` stitching logic, `avi.rs`, most of `workspace.rs`/`ui.rs`.

### Hard-coded Windows assumptions to fix

- Fonts: `ui::load_system_font` reads `C:\Windows\Fonts\segoeui.ttf|arial.ttf|tahoma.ttf`; `textstyle.rs` (`FONT_DIR`, `FAMILIES` table, `installed()`) maps families to Windows `.ttf` file names. On Linux enumerate with `fc-list`/fontconfig (`fc-match "Arial"`), fall back to DejaVu Sans / Liberation (metric-compatible with Arial/Times/Courier). Do not bundle proprietary fonts; fonts shipped with the app must be freely licensed. Keep the family names shown in the text-style panel stable where an equivalent exists.
- Settings path: `win::app_data_dir()` → `%APPDATA%\ZashCapture\settings.json`. Linux: `$XDG_CONFIG_HOME/zashcapture/settings.json`. Add a migration-free default (do not read Windows paths).
- Window sizes include `chrome::TITLE_H`; the editor opens 1280x(760+title).
- Shortcuts in menus are shown as text (`Ctrl+...`); modifiers map 1:1 (`CTRL/SHIFT/ALT` in `editor_menus.rs`). Win key has no equivalent: pick Super or drop.
- Destination handlers in `output.rs` (Word/Excel/PowerPoint/FTP/e-mail were already removed; only Editor, Clipboard, File auto-save, Printer, File dialog remain).

## Wayland vs X11 decision (ask the user first if unclear)

Default plan: **X11 first** (XWayland also works for most of it), then a Wayland path through portals + PipeWire where X11 APIs do not exist. State clearly in the UI/README which features are unavailable under pure Wayland (window picking, global capture without a prompt, synthetic wheel for scroll capture, global hotkeys without the portal). Do not fake these.

## Feature checklist for parity (from `FEATURE_PARITY.md` — read it for evidence rules)

Capture: full screen, virtual desktop, active window, window/object picker, rectangle, freehand with transparency, fixed size, repeat last, border, delay (cancel with Esc), cursor. Scrolling capture (click a control; Esc or Space stops). Recorder. Tools: magnifier, colour picker, crosshair, ruler. Destinations: editor, clipboard, file (auto-save with template `$Y-$M-$D_$H$N$S` or `ScreenShot#####`), printer, save-as dialog. Editor: tabs, 10 menus, annotations (pen, line, arrow, rectangle, ellipse, highlight, text with the floating *Estilo do texto* panel, numbering, mosaic), crop/rotate/resize/canvas expand, effects, undo/redo, open/save/copy, zoom/fit. Settings window, themes (dark/light), global hotkeys with visual editor and conflict warnings.

Rule from `AGENTS.md`: do not claim parity by visual presence only; no fake buttons. If a feature cannot work on the Linux session type, hide or disable it with an explanation.

## Packaging

- Target triple `x86_64-unknown-linux-gnu`; also consider `aarch64`. Macroquad on Linux needs system libs at build/run time: X11 (`libx11`, `libxi`, `libxcursor`), OpenGL (`libgl`, `libegl`), ALSA headers only if audio crate is added. Verify with a clean container before listing the real package names.
- Provide a `.desktop` file and icon (draw/generate your own, no reference assets), AppImage or `.deb` as the user prefers. Binary name: `zashcapture`.
- `[profile.release]` already uses thin LTO + strip.

## Suggested work order

1. Add a `platform/` module (`mod.rs` + `windows.rs` + `linux.rs`) behind the existing `win::` function names; move the Windows code unchanged; make `cargo check` pass on Linux with stubs returning `Err("não suportado")` where honest.
2. Linux basics: paths, fonts (`ui.rs`, `textstyle.rs`), clipboard, screen capture on X11, geometry. Get `--self-test` and `--screenshot` working.
3. Window control + frameless chrome, then window picking, region/freehand selection overlays.
4. Hotkeys, tray, autostart, file dialogs, printing.
5. Tools (magnifier, picker, crosshair, ruler), scroll capture, recorder.
6. Wayland portals. Packaging.
7. Update `FEATURE_PARITY.md`, `ROADMAP.md`, `CHANGELOG.md`, `README.md` (build instructions for Linux) in the same change as each feature.

## Working rules

- Evidence over assumption: run it on a real Linux session (X11 and Wayland) and inspect screenshots; unit tests cannot prove capture or overlays work.
- Keep `unsafe`/FFI confined to the platform layer, small functions, release every handle on every path.
- New tests only for real edge cases; platform-independent logic (hotkey parse/format, stitching, AVI, template naming, editor ops) stays covered by the existing tests, which must pass on Linux unchanged.
- The Windows build must keep working; check `cargo check --target x86_64-pc-windows-gnu` or CI if available.
