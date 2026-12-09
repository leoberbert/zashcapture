//! Linux platform layer with the same surface as `win.rs`.
//!
//! X11 (also XWayland) goes through `x11rb`; clipboard, printing, sound and screenshots on pure
//! Wayland sessions use the standard command-line tools of the desktop (`wl-copy`, `xclip`, `lp`,
//! the compositor screenshot service). What a session type cannot do is reported as an error or
//! left as a no-op that is documented in `FEATURE_PARITY.md`; nothing is faked.

// Same surface as `win.rs`; the Win32-only tools that use some of it are not built here.
#![allow(dead_code)]

use crate::img::Shot;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, LazyLock, Mutex};
use x11rb::connection::Connection;
use x11rb::cookie::VoidCookie;
use x11rb::errors::ConnectionError;
use x11rb::properties::WmSizeHints;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub type Rect4 = (i32, i32, i32, i32); // x, y, w, h

// ---------------------------------------------------------------- X11 connection

struct X {
    conn: RustConnection,
    root: u32,
    /// (bits per pixel, image byte order is LSB first) of the root depth.
    bpp: u8,
    lsb: bool,
}

static X_CONN: LazyLock<Option<X>> = LazyLock::new(|| {
    let (conn, num) = RustConnection::connect(None).ok()?;
    let setup = conn.setup();
    let screen = setup.roots.get(num)?;
    let bpp = setup
        .pixmap_formats
        .iter()
        .find(|f| f.depth == screen.root_depth)
        .map(|f| f.bits_per_pixel)
        .unwrap_or(32);
    let lsb = setup.image_byte_order == xproto::ImageOrder::LSB_FIRST;
    let root = screen.root;
    // XFixes must be negotiated before its requests are used (cursor image).
    let _ = conn.xfixes_query_version(5, 0).map(|c| c.reply());
    Some(X {
        conn,
        root,
        bpp,
        lsb,
    })
});

fn x() -> Option<&'static X> {
    X_CONN.as_ref()
}

fn done<C: x11rb::connection::RequestConnection>(
    r: Result<VoidCookie<'_, C>, ConnectionError>,
) -> bool {
    r.ok().and_then(|c| c.check().ok()).is_some()
}

static ATOMS: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn atom(name: &str) -> u32 {
    let cache = &*ATOMS;
    if let Some(a) = cache.lock().ok().and_then(|c| c.get(name).copied()) {
        return a;
    }
    let a = x()
        .and_then(|x| x.conn.intern_atom(false, name.as_bytes()).ok())
        .and_then(|c| c.reply().ok())
        .map(|r| r.atom)
        .unwrap_or(0);
    if let Ok(mut c) = cache.lock() {
        c.insert(name.to_string(), a);
    }
    a
}

fn prop32(win: u32, name: &str, ty: impl Into<u32>, max: u32) -> Vec<u32> {
    let Some(x) = x() else {
        return Vec::new();
    };
    x.conn
        .get_property(false, win, atom(name), ty, 0, max)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|v| v.collect()))
        .unwrap_or_default()
}

pub(crate) fn session_is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::env::var("XDG_SESSION_TYPE").map_or(true, |t| t != "x11")
}

fn on_path(tool: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(tool).is_file()))
}

// ---------------------------------------------------------------- time / paths

pub fn local_time_fields() -> [u16; 6] {
    // SAFETY: `localtime_r` fills the zeroed `tm` we own from a valid `time_t`.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        [
            (tm.tm_year + 1900) as u16,
            (tm.tm_mon + 1) as u16,
            tm.tm_mday as u16,
            tm.tm_hour as u16,
            tm.tm_min as u16,
            tm.tm_sec as u16,
        ]
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| ".".into())
}

/// Folder for pictures/videos/documents/desktop, honouring `~/.config/user-dirs.dirs`.
pub fn user_folder(sub: &str) -> PathBuf {
    let key = match sub {
        "Pictures" => "XDG_PICTURES_DIR",
        "Videos" => "XDG_VIDEOS_DIR",
        "Documents" => "XDG_DOCUMENTS_DIR",
        "Desktop" => "XDG_DESKTOP_DIR",
        _ => "",
    };
    let cfg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"));
    if !key.is_empty() {
        if let Ok(text) = std::fs::read_to_string(cfg.join("user-dirs.dirs")) {
            for line in text.lines() {
                if let Some(v) = line
                    .trim()
                    .strip_prefix(key)
                    .and_then(|r| r.strip_prefix('='))
                {
                    let v = v
                        .trim()
                        .trim_matches('"')
                        .replace("$HOME", &home().to_string_lossy());
                    if !v.is_empty() {
                        return PathBuf::from(v);
                    }
                }
            }
        }
    }
    home().join(sub)
}

pub fn app_data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("ZASHCAPTURE_HOME") {
        return PathBuf::from(p);
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("zashcapture")
}

pub fn open_with_shell(_verb: &str, path: &str) -> bool {
    Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

// ---------------------------------------------------------------- screen geometry

pub fn init_dpi() {
    start_focus_tracker();
}

/// UI scale factor from `Xft.dpi` (1.0 at 96 dpi).
pub fn dpi_scale() -> f32 {
    let Some(x) = x() else {
        return 1.0;
    };
    let text = x
        .conn
        .get_property(
            false,
            x.root,
            xproto::AtomEnum::RESOURCE_MANAGER,
            xproto::AtomEnum::STRING,
            0,
            65536,
        )
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
        .unwrap_or_default();
    text.lines()
        .find_map(|l| l.strip_prefix("Xft.dpi:"))
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|d| *d >= 48.0)
        .map_or(1.0, |d| d / 96.0)
}

/// (rect, primary) of every monitor; one entry for the whole screen when RandR says nothing.
fn monitors() -> Vec<(Rect4, bool)> {
    let Some(x) = x() else {
        return vec![((0, 0, 1280, 720), true)];
    };
    let mut out: Vec<(Rect4, bool)> = x
        .conn
        .randr_get_monitors(x.root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| {
            r.monitors
                .iter()
                .filter(|m| m.width > 0 && m.height > 0)
                .map(|m| {
                    (
                        (m.x as i32, m.y as i32, m.width as i32, m.height as i32),
                        m.primary,
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if out.is_empty() {
        let g = x
            .conn
            .get_geometry(x.root)
            .ok()
            .and_then(|c| c.reply().ok());
        let (w, h) = g.map_or((1280, 720), |g| (g.width as i32, g.height as i32));
        out.push(((0, 0, w, h), true));
    }
    out
}

pub fn virtual_screen() -> Rect4 {
    let m = monitors();
    let l = m.iter().map(|(r, _)| r.0).min().unwrap_or(0);
    let t = m.iter().map(|(r, _)| r.1).min().unwrap_or(0);
    let r = m.iter().map(|(r, _)| r.0 + r.2).max().unwrap_or(1280);
    let b = m.iter().map(|(r, _)| r.1 + r.3).max().unwrap_or(720);
    (l, t, r - l, b - t)
}

pub fn primary_screen() -> (i32, i32) {
    let m = monitors();
    let r = m.iter().find(|(_, p)| *p).unwrap_or(&m[0]).0;
    (r.2, r.3)
}

fn overlap(a: Rect4, b: Rect4) -> i64 {
    let w = (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0);
    let h = (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1);
    if w > 0 && h > 0 {
        w as i64 * h as i64
    } else {
        0
    }
}

fn distance(r: Rect4, p: (i32, i32)) -> i64 {
    let dx = (r.0 - p.0).max(0).max(p.0 - (r.0 + r.2));
    let dy = (r.1 - p.1).max(0).max(p.1 - (r.1 + r.3));
    dx as i64 * dx as i64 + dy as i64 * dy as i64
}

/// Monitor with the largest overlap with `rect` (nearest to its centre when none overlaps).
fn monitor_near(rect: Rect4) -> Rect4 {
    let m = monitors();
    let centre = (rect.0 + rect.2 / 2, rect.1 + rect.3 / 2);
    m.iter()
        .map(|(r, _)| *r)
        .max_by_key(|r| (overlap(*r, rect), -distance(*r, centre)))
        .unwrap_or((0, 0, 1280, 720))
}

fn intersect(a: Rect4, b: Rect4) -> Option<Rect4> {
    let l = a.0.max(b.0);
    let t = a.1.max(b.1);
    let r = (a.0 + a.2).min(b.0 + b.2);
    let btm = (a.1 + a.3).min(b.1 + b.3);
    (r > l && btm > t).then_some((l, t, r - l, btm - t))
}

/// Work area (monitor minus panels) of the monitor nearest to `rect`.
fn work_area_near(rect: Rect4) -> Rect4 {
    let mon = monitor_near(rect);
    let wa = x().map(|x| prop32(x.root, "_NET_WORKAREA", xproto::AtomEnum::CARDINAL, 4));
    match wa {
        Some(v) if v.len() >= 4 => {
            intersect(mon, (v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32)).unwrap_or(mon)
        }
        _ => mon,
    }
}

pub fn work_area() -> Rect4 {
    let (px, py) = cursor_pos();
    let _ = (px, py);
    let primary = monitors()
        .iter()
        .find(|(_, p)| *p)
        .map(|(r, _)| *r)
        .unwrap_or_else(virtual_screen);
    work_area_near(primary)
}

pub fn monitor_at_cursor() -> Rect4 {
    let (cx, cy) = cursor_pos();
    monitor_near((cx, cy, 1, 1))
}

/// Place a span of `size` starting at `pos` inside `[lo, hi)`; pin it to `lo` when it cannot fit.
fn fit_span(pos: i32, size: i32, lo: i32, hi: i32) -> i32 {
    if size >= hi - lo {
        lo
    } else {
        pos.clamp(lo, hi - size)
    }
}

// ---------------------------------------------------------------- own window

fn pid_of(win: u32) -> Option<u32> {
    prop32(win, "_NET_WM_PID", xproto::AtomEnum::CARDINAL, 1)
        .first()
        .copied()
}

/// Window class miniquad is told to use (`window_conf` in main.rs); miniquad sets no `_NET_WM_PID`.
pub const WM_CLASS: &str = "zashcapture";

fn has_our_class(win: u32) -> bool {
    x().and_then(|x| {
        x.conn
            .get_property(
                false,
                win,
                xproto::AtomEnum::WM_CLASS,
                xproto::AtomEnum::STRING,
                0,
                64,
            )
            .ok()?
            .reply()
            .ok()
    })
    .is_some_and(|r| r.value.split(|b| *b == 0).any(|c| c == WM_CLASS.as_bytes()))
}

/// Viewable windows (up to `depth` levels below `win`) that belong to this application.
fn own_candidates(win: u32, depth: u8, out: &mut Vec<u32>) {
    let Some(x) = x() else {
        return;
    };
    if (has_our_class(win) || pid_of(win) == Some(std::process::id())) && viewable(win) {
        out.push(win);
    }
    if depth == 0 {
        return;
    }
    if let Some(tree) = x.conn.query_tree(win).ok().and_then(|c| c.reply().ok()) {
        for c in tree.children {
            own_candidates(c, depth - 1, out);
        }
    }
}

/// X window of this process (0 until the window manager has mapped it).
pub fn own_window() -> isize {
    let Some(x) = x() else {
        return 0;
    };
    let mut found = Vec::new();
    own_candidates(x.root, 3, &mut found);
    // Several instances share the class: the one with our PID wins when the property exists.
    found
        .iter()
        .find(|w| pid_of(**w) == Some(std::process::id()))
        .or(found.first())
        .map_or(0, |w| *w as isize)
}

fn win(hwnd: isize) -> Option<u32> {
    (hwnd > 0).then_some(hwnd as u32)
}

fn viewable(w: u32) -> bool {
    x().and_then(|x| x.conn.get_window_attributes(w).ok())
        .and_then(|c| c.reply().ok())
        .is_some_and(|a| a.map_state == xproto::MapState::VIEWABLE)
}

/// Ask the window manager to change a `_NET_WM_STATE` flag (works while mapped); unmapped windows
/// get the property written directly.
fn set_net_state(w: u32, flag: &str, on: bool) {
    let Some(x) = x() else {
        return;
    };
    let (state, flag) = (atom("_NET_WM_STATE"), atom(flag));
    if viewable(w) {
        let ev = xproto::ClientMessageEvent::new(32, w, state, [on as u32, flag, 0, 1, 0]);
        let mask =
            xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY;
        done(x.conn.send_event(false, x.root, mask, ev));
    } else {
        let mut cur = prop32(w, "_NET_WM_STATE", xproto::AtomEnum::ATOM, 32);
        cur.retain(|a| *a != flag);
        if on {
            cur.push(flag);
        }
        done(x.conn.change_property32(
            xproto::PropMode::REPLACE,
            w,
            state,
            xproto::AtomEnum::ATOM,
            &cur,
        ));
    }
}

fn state_has(w: u32, flag: &str) -> bool {
    let f = atom(flag);
    prop32(w, "_NET_WM_STATE", xproto::AtomEnum::ATOM, 32).contains(&f)
}

fn set_borderless(w: u32) {
    if let Some(x) = x() {
        let hints: [u32; 5] = [2, 0, 0, 0, 0]; // MWM_HINTS_DECORATIONS, no decorations
        let a = atom("_MOTIF_WM_HINTS");
        done(
            x.conn
                .change_property32(xproto::PropMode::REPLACE, w, a, a, &hints),
        );
    }
}

fn configure(w: u32, pos: Option<(i32, i32)>, size: Option<(i32, i32)>) {
    let Some(x) = x() else {
        return;
    };
    let mut aux = xproto::ConfigureWindowAux::new();
    if let Some((px, py)) = pos {
        aux = aux.x(px).y(py);
    }
    if let Some((sw, sh)) = size {
        aux = aux.width(sw.max(1) as u32).height(sh.max(1) as u32);
    }
    done(x.conn.configure_window(w, &aux));
}

fn clear_shape(w: u32) {
    if let Some(x) = x() {
        done(
            x.conn
                .shape_mask(shape::SO::SET, shape::SK::BOUNDING, w, 0, 0, 0u32),
        );
    }
}

fn root_geometry(w: u32) -> Option<Rect4> {
    let x = x()?;
    let g = x.conn.get_geometry(w).ok()?.reply().ok()?;
    let t = x
        .conn
        .translate_coordinates(w, x.root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    Some((
        t.dst_x as i32,
        t.dst_y as i32,
        g.width as i32,
        g.height as i32,
    ))
}

pub fn hide_window(hwnd: isize) {
    if let (Some(w), Some(x)) = (win(hwnd), x()) {
        done(x.conn.unmap_window(w));
    }
}

pub fn show_window(hwnd: isize) {
    if let (Some(w), Some(x)) = (win(hwnd), x()) {
        done(x.conn.map_window(w));
    }
}

pub fn focus_window(hwnd: isize) {
    let (Some(w), Some(x)) = (win(hwnd), x()) else {
        return;
    };
    let ev = xproto::ClientMessageEvent::new(32, w, atom("_NET_ACTIVE_WINDOW"), [1, 0, 0, 0, 0]);
    let mask = xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY;
    done(x.conn.send_event(false, x.root, mask, ev));
    done(
        x.conn
            .set_input_focus(xproto::InputFocus::POINTER_ROOT, w, x11rb::CURRENT_TIME),
    );
}

pub fn is_foreground(hwnd: isize) -> bool {
    Some(hwnd) == foreground_top_level()
}

pub fn set_title(hwnd: isize, title: &str) {
    let (Some(w), Some(x)) = (win(hwnd), x()) else {
        return;
    };
    done(x.conn.change_property8(
        xproto::PropMode::REPLACE,
        w,
        atom("_NET_WM_NAME"),
        atom("UTF8_STRING"),
        title.as_bytes(),
    ));
    done(x.conn.change_property8(
        xproto::PropMode::REPLACE,
        w,
        xproto::AtomEnum::WM_NAME,
        xproto::AtomEnum::STRING,
        title.as_bytes(),
    ));
}

pub fn send_to_bottom(hwnd: isize) {
    if let (Some(w), Some(x)) = (win(hwnd), x()) {
        done(x.conn.configure_window(
            w,
            &xproto::ConfigureWindowAux::new().stack_mode(xproto::StackMode::BELOW),
        ));
    }
}

/// X11 has no per-window "exclude from capture"; callers hide the window before grabbing instead.
pub fn exclude_from_capture(_hwnd: isize, _exclude: bool) -> bool {
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// Fixed-size window without a title bar; the toolbar draws its own drag strip.
    Toolbar,
    /// Window without a native frame; the Rust title strip (chrome.rs) moves, resizes and closes it.
    Window,
}

/// Whether the compositor last saw our window as the fixed-size toolbar (overlays change the
/// hints but not the floating/tiled decision made at map time).
static LAST_KIND: Mutex<Option<bool>> = Mutex::new(None);

/// Smallest window size a resize grip may reach, in pixels.
const MIN_RESIZE: (i32, i32) = (360, 260);

fn apply_size_hints(w: u32, frame: Frame, cw: i32, ch: i32) {
    let Some(x) = x() else {
        return;
    };
    let mut h = WmSizeHints::new();
    match frame {
        Frame::Toolbar => {
            h.min_size = Some((cw, ch));
            h.max_size = Some((cw, ch));
        }
        Frame::Window => h.min_size = Some((1, 1)),
    }
    let _ = h.set_normal_hints(&x.conn, w).map(|c| c.check());
}

/// Turn the window into a borderless window with client size `cw` x `ch` at (x, y). A missing
/// coordinate keeps the current one; the result stays inside the work area of the nearest monitor.
/// Compositors that tile or place windows themselves (niri, sway) may ignore the position.
pub fn set_framed(
    hwnd: isize,
    frame: Frame,
    px: Option<i32>,
    py: Option<i32>,
    cw: i32,
    ch: i32,
    topmost: bool,
) {
    let Some(w) = win(hwnd) else {
        return;
    };
    // Tiling compositors (niri, sway) decide floating or tiled when a window is mapped, from its
    // size hints. A fixed-size toolbar becomes a floating window; the editor must be mapped again
    // with resizable hints to be placed and sized by the compositor instead of overflowing.
    let fixed = frame == Frame::Toolbar;
    let previous = LAST_KIND.lock().ok().and_then(|mut k| k.replace(fixed));
    let fixed_resize = fixed && session_is_wayland() && window_size(hwnd) != (cw, ch);
    let remap = (previous.is_some_and(|p| p != fixed) || fixed_resize) && viewable(w);
    let restore_focus = remap && fixed && is_foreground(hwnd);
    // XWayland compositors can retain the old fixed geometry while mapped,
    // even after the hints change (for example menu → About → toolbar).
    if remap {
        if let Some(x) = x() {
            done(x.conn.unmap_window(w));
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    }
    set_net_state(w, "_NET_WM_STATE_FULLSCREEN", false);
    set_borderless(w);
    set_net_state(w, "_NET_WM_STATE_ABOVE", topmost);
    set_net_state(w, "_NET_WM_STATE_SKIP_TASKBAR", frame == Frame::Toolbar);
    apply_size_hints(w, frame, cw, ch);
    clear_shape(w);
    let cur = root_geometry(w).unwrap_or((0, 0, cw, ch));
    let (x0, y0) = (px.unwrap_or(cur.0), py.unwrap_or(cur.1));
    let work = work_area_near((x0, y0, cw, ch));
    configure(
        w,
        Some((
            fit_span(x0, cw, work.0, work.0 + work.2),
            fit_span(y0, ch, work.1, work.1 + work.3),
        )),
        Some((cw, ch)),
    );
    show_window(hwnd);
    if restore_focus {
        focus_window(hwnd);
    }
}

/// Like `set_framed`, with the window centred in the work area of the monitor it is on now.
pub fn set_framed_centered(hwnd: isize, frame: Frame, cw: i32, ch: i32, topmost: bool) {
    let cur = win(hwnd)
        .and_then(root_geometry)
        .unwrap_or_else(|| (0, 0, cw, ch));
    let work = work_area_near(cur);
    let px = work.0 + (work.2 - cw) / 2;
    let py = work.1 + (work.3 - ch) / 2;
    set_framed(hwnd, frame, Some(px), Some(py), cw, ch, topmost);
}

/// Places a menu window whose main column stays at screen x `anchor_x` (`main_w` px wide), sized
/// `cw` x `ch`. When the menu does not fit to the right of the column, the window grows to the
/// left instead. Returns true for that left layout.
pub fn set_menu_framed(hwnd: isize, anchor_x: i32, y: i32, main_w: i32, cw: i32, ch: i32) -> bool {
    let work = work_area_near((anchor_x, y, cw, ch));
    let left = anchor_x + cw > work.0 + work.2;
    let px = if left {
        anchor_x + main_w - cw
    } else {
        anchor_x
    };
    set_framed(hwnd, Frame::Toolbar, Some(px), Some(y), cw, ch, true);
    left
}

/// Clips the window to the union of `rects` ([x, y, w, h] in window pixels) with the X Shape
/// extension, so the empty corner beside a shorter menu column shows what is behind it.
pub fn set_menu_region(hwnd: isize, rects: &[[i32; 4]]) {
    let (Some(w), Some(x)) = (win(hwnd), x()) else {
        return;
    };
    let list: Vec<xproto::Rectangle> = rects
        .iter()
        .map(|r| xproto::Rectangle {
            x: r[0] as i16,
            y: r[1] as i16,
            width: r[2].max(1) as u16,
            height: r[3].max(1) as u16,
        })
        .collect();
    done(x.conn.shape_rectangles(
        shape::SO::SET,
        shape::SK::BOUNDING,
        xproto::ClipOrdering::UNSORTED,
        w,
        0,
        0,
        &list,
    ));
}

pub fn set_toolbar_accessibility(_visible: bool) {}

pub fn install_toolbar_accessibility(_hwnd: isize) {}

/// Borderless, topmost window covering the rectangle (used for selection overlays). A rectangle
/// that is exactly one monitor becomes a fullscreen window, which compositors that do not honour
/// plain positioning still cover completely.
pub fn set_overlay(hwnd: isize, rect: Rect4) {
    let Some(w) = win(hwnd) else {
        return;
    };
    set_borderless(w);
    clear_shape(w);
    set_net_state(w, "_NET_WM_STATE_SKIP_TASKBAR", true);
    set_net_state(w, "_NET_WM_STATE_ABOVE", true);
    let mut h = WmSizeHints::new();
    h.min_size = Some((1, 1));
    if let Some(x) = x() {
        let _ = h.set_normal_hints(&x.conn, w).map(|c| c.check());
    }
    configure(w, Some((rect.0, rect.1)), Some((rect.2, rect.3)));
    let single = monitors().iter().any(|(m, _)| *m == rect);
    set_net_state(w, "_NET_WM_STATE_FULLSCREEN", single);
    show_window(hwnd);
    focus_window(hwnd);
}

/// Cursor over our window, set through miniquad (X11 and Wayland).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    Cross,
    Hand,
    SizeWE,
    SizeNS,
    SizeNWSE,
    SizeNESW,
}

pub fn set_cursor(_hwnd: isize, cursor: Cursor) {
    use macroquad::miniquad::{window::set_mouse_cursor, CursorIcon};
    set_mouse_cursor(match cursor {
        Cursor::Arrow => CursorIcon::Default,
        Cursor::Cross => CursorIcon::Crosshair,
        Cursor::Hand => CursorIcon::Pointer,
        Cursor::SizeWE => CursorIcon::EWResize,
        Cursor::SizeNS => CursorIcon::NSResize,
        Cursor::SizeNWSE => CursorIcon::NWSEResize,
        Cursor::SizeNESW => CursorIcon::NESWResize,
    });
}

pub fn window_pos(hwnd: isize) -> (i32, i32) {
    win(hwnd)
        .and_then(root_geometry)
        .map_or((0, 0), |g| (g.0, g.1))
}

pub fn window_size(hwnd: isize) -> (i32, i32) {
    win(hwnd)
        .and_then(root_geometry)
        .map_or((0, 0), |g| (g.2, g.3))
}

// ---------------------------------------------------------------- screen capture

/// Copy a screen rectangle (virtual-desktop coordinates). Optionally draws the mouse pointer.
pub fn capture_rect(px: i32, py: i32, w: i32, h: i32, with_cursor: bool) -> Result<Shot, String> {
    if w <= 0 || h <= 0 {
        return Err("Área de captura vazia".into());
    }
    if session_is_wayland() {
        match wayland_screenshot(with_cursor) {
            Ok(full) => return crop_scaled(&full, px, py, w, h),
            Err(e) => {
                // XWayland root grabs only show X clients, but are the last resort.
                return capture_x11(px, py, w, h, with_cursor).map_err(|x| format!("{e}; {x}"));
            }
        }
    }
    capture_x11(px, py, w, h, with_cursor)
}

/// Repeated captures (screen recording, scrolling capture) need a grab that is cheap and silent.
/// X11 offers it; Wayland compositors only hand out single screenshots (a PipeWire screencast
/// through the desktop portal would be required and is not implemented).
pub fn continuous_capture() -> Result<(), String> {
    if session_is_wayland() {
        Err("Esta função exige uma sessão X11: no Wayland a captura contínua de tela ainda não é suportada".into())
    } else {
        Ok(())
    }
}

pub fn capture_virtual(with_cursor: bool) -> Result<(Shot, Rect4), String> {
    let v = virtual_screen();
    capture_rect(v.0, v.1, v.2, v.3, with_cursor).map(|s| (s, v))
}

fn crop_scaled(full: &Shot, px: i32, py: i32, w: i32, h: i32) -> Result<Shot, String> {
    let v = virtual_screen();
    let s = full.w as f32 / v.2.max(1) as f32;
    let (cx, cy, cw, ch) = (
        ((px - v.0) as f32 * s).round() as i32,
        ((py - v.1) as f32 * s).round() as i32,
        (w as f32 * s).round() as i32,
        (h as f32 * s).round() as i32,
    );
    let part = full
        .crop(cx, cy, cw, ch)
        .ok_or_else(|| "Área de captura fora da tela".to_string())?;
    if (part.w as i32, part.h as i32) == (w, h) {
        Ok(part)
    } else {
        Ok(crate::edit_ops::resize_with(
            &part,
            w as u32,
            h as u32,
            crate::edit_ops::Resample::Bilinear,
        ))
    }
}

fn capture_x11(px: i32, py: i32, w: i32, h: i32, with_cursor: bool) -> Result<Shot, String> {
    let x = x().ok_or("Servidor X11 indisponível")?;
    if x.bpp != 32 {
        return Err(format!(
            "Formato de pixel X11 não suportado ({} bpp)",
            x.bpp
        ));
    }
    let v = virtual_screen();
    // Reads outside the root window are errors in X11; clamp and leave the rest transparent black.
    let (l, t) = (px.max(0), py.max(0));
    let (r, b) = (
        (px + w).min(v.0 + v.2).max(l),
        (py + h).min(v.1 + v.3).max(t),
    );
    let mut shot = Shot::filled(w as u32, h as u32, [0, 0, 0, 255]);
    let mut row = t;
    while row < b {
        let rows = (b - row).min(256);
        let img = x
            .conn
            .get_image(
                xproto::ImageFormat::Z_PIXMAP,
                x.root,
                l as i16,
                row as i16,
                (r - l) as u16,
                rows as u16,
                !0,
            )
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| format!("Falha ao capturar a tela: {e}"))?;
        for y in 0..rows as usize {
            for xx in 0..(r - l) as usize {
                let i = (y * (r - l) as usize + xx) * 4;
                let p = &img.data[i..i + 4];
                let (rr, gg, bb) = if x.lsb {
                    (p[2], p[1], p[0])
                } else {
                    (p[1], p[2], p[3])
                };
                shot.set(
                    (l - px) as u32 + xx as u32,
                    (row - py) as u32 + y as u32,
                    [rr, gg, bb, 255],
                );
            }
        }
        row += rows;
    }
    if with_cursor {
        draw_x11_cursor(&mut shot, px, py);
    }
    Ok(shot)
}

fn draw_x11_cursor(shot: &mut Shot, ox: i32, oy: i32) {
    let Some(x) = x() else {
        return;
    };
    let Some(c) = x
        .conn
        .xfixes_get_cursor_image()
        .ok()
        .and_then(|c| c.reply().ok())
    else {
        return;
    };
    let (cx, cy) = (
        c.x as i32 - c.xhot as i32 - ox,
        c.y as i32 - c.yhot as i32 - oy,
    );
    for (i, argb) in c.cursor_image.iter().enumerate() {
        let (dx, dy) = ((i % c.width as usize) as i32, (i / c.width as usize) as i32);
        let (tx, ty) = (cx + dx, cy + dy);
        if tx < 0 || ty < 0 || tx >= shot.w as i32 || ty >= shot.h as i32 {
            continue;
        }
        let a = (argb >> 24) as u32;
        if a == 0 {
            continue;
        }
        let (sr, sg, sb) = ((argb >> 16) & 255, (argb >> 8) & 255, argb & 255); // premultiplied
        let d = shot.px(tx as u32, ty as u32);
        let mix = |s: u32, d: u8| (s + d as u32 * (255 - a) / 255).min(255) as u8;
        shot.set(
            tx as u32,
            ty as u32,
            [mix(sr, d[0]), mix(sg, d[1]), mix(sb, d[2]), 255],
        );
    }
}

fn run_capture(cmd: &mut Command) -> Option<Vec<u8>> {
    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Whole-screen picture on a Wayland session, from whichever screenshot service is present.
fn wayland_screenshot(with_cursor: bool) -> Result<Shot, String> {
    let tmp = std::env::temp_dir().join(format!("zashcapture-{}.png", std::process::id()));
    let tmp_s = tmp.to_string_lossy().into_owned();
    let read_file = |path: &str| -> Option<Shot> {
        let bytes = std::fs::read(path).ok()?;
        crate::img::decode(&bytes).ok()
    };
    if on_path("gdbus") {
        // GNOME Shell and niri implement this interface (also what their portals call).
        let out = run_capture(Command::new("gdbus").args([
            "call",
            "--session",
            "--dest",
            "org.gnome.Shell.Screenshot",
            "--object-path",
            "/org/gnome/Shell/Screenshot",
            "--method",
            "org.gnome.Shell.Screenshot.Screenshot",
            if with_cursor { "true" } else { "false" },
            "false",
            &tmp_s,
        ]));
        if let Some(text) = out.and_then(|o| String::from_utf8(o).ok()) {
            if text.contains("true") {
                if let Some(path) = text.split('\'').nth(1) {
                    let shot = read_file(path);
                    let _ = std::fs::remove_file(path);
                    if let Some(s) = shot {
                        return Ok(s);
                    }
                }
            }
        }
    }
    if on_path("grim") {
        let mut c = Command::new("grim");
        if with_cursor {
            c.arg("-c");
        }
        if let Some(s) = run_capture(c.arg("-")).and_then(|b| crate::img::decode(&b).ok()) {
            return Ok(s);
        }
    }
    if on_path("spectacle") {
        let mut c = Command::new("spectacle");
        c.args(["-b", "-n", "-f", "-o", &tmp_s]);
        if with_cursor {
            c.arg("-p");
        }
        if run_capture(&mut c).is_some() {
            let shot = read_file(&tmp_s);
            let _ = std::fs::remove_file(&tmp);
            if let Some(s) = shot {
                return Ok(s);
            }
        }
    }
    if on_path("gnome-screenshot") {
        let mut c = Command::new("gnome-screenshot");
        c.args(["-f", &tmp_s]);
        if with_cursor {
            c.arg("-p");
        }
        if run_capture(&mut c).is_some() {
            let shot = read_file(&tmp_s);
            let _ = std::fs::remove_file(&tmp);
            if let Some(s) = shot {
                return Ok(s);
            }
        }
    }
    Err("Captura de tela no Wayland indisponível: instale grim (wlroots/sway), spectacle (KDE) ou use um compositor com org.gnome.Shell.Screenshot".into())
}

// ---------------------------------------------------------------- windows & objects

#[derive(Clone, Debug)]
pub struct WinInfo {
    pub rect: Rect4,
    pub top: usize,
    pub child: bool,
}

/// Visible frame of a top-level window including the window-manager decorations.
pub fn frame_rect(hwnd: isize) -> Option<Rect4> {
    let w = win(hwnd)?;
    let (gx, gy, gw, gh) = root_geometry(w)?;
    let e = prop32(w, "_NET_FRAME_EXTENTS", xproto::AtomEnum::CARDINAL, 4);
    if let [l, r, t, b] = e[..] {
        return Some((
            gx - l as i32,
            gy - t as i32,
            gw + (l + r) as i32,
            gh + (t + b) as i32,
        ));
    }
    Some((gx, gy, gw, gh))
}

/// Visible top-level windows in Z order (front first). X11 has no child-control tree comparable
/// to Win32, so `with_children` yields no extra entries.
pub fn list_windows(skip: isize, _with_children: bool) -> Vec<WinInfo> {
    let mut stack = prop32(
        x().map_or(0, |x| x.root),
        "_NET_CLIENT_LIST_STACKING",
        xproto::AtomEnum::WINDOW,
        4096,
    );
    stack.reverse();
    let mut out = Vec::new();
    for w in stack {
        if w as isize == skip || state_has(w, "_NET_WM_STATE_HIDDEN") || !viewable(w) {
            continue;
        }
        if let Some(rect) = frame_rect(w as isize).filter(|r| r.2 > 0 && r.3 > 0) {
            out.push(WinInfo {
                rect,
                top: out.len(),
                child: false,
            });
        }
    }
    out
}

/// The window or control under a screen point: front-most top-level, then its smallest child there.
pub fn pick_at(list: &[WinInfo], px: i32, py: i32, objects: bool) -> Option<&WinInfo> {
    let inside = |r: &Rect4| px >= r.0 && py >= r.1 && px < r.0 + r.2 && py < r.1 + r.3;
    let top = list.iter().find(|w| !w.child && inside(&w.rect))?;
    if !objects {
        return Some(top);
    }
    let top_idx = top.top;
    list.iter()
        .filter(|w| w.child && w.top == top_idx && inside(&w.rect))
        .min_by_key(|w| (w.rect.2 as i64) * (w.rect.3 as i64))
        .or(Some(top))
}

/// The top-level window that currently has the focus, if any.
pub fn foreground_top_level() -> Option<isize> {
    let x = x()?;
    prop32(x.root, "_NET_ACTIVE_WINDOW", xproto::AtomEnum::WINDOW, 1)
        .first()
        .copied()
        .filter(|w| *w != 0)
        .map(|w| w as isize)
}

/// Frame of a window worth capturing; minimised windows yield `None`.
pub fn capturable_rect(hwnd: isize) -> Option<Rect4> {
    let w = win(hwnd)?;
    if state_has(w, "_NET_WM_STATE_HIDDEN") || !viewable(w) {
        return None;
    }
    frame_rect(hwnd)
}

// ---------------------------------------------------------------- active window (compositors)

fn compositor_ipc() -> bool {
    (std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() && on_path("hyprctl"))
        || (std::env::var_os("SWAYSOCK").is_some() && on_path("swaymsg"))
}

fn json_from(cmd: &str, args: &[&str]) -> Option<serde_json::Value> {
    serde_json::from_slice(&read_from(cmd, args)?).ok()
}

pub(crate) fn is_niri() -> bool {
    session_is_wayland() && std::env::var_os("NIRI_SOCKET").is_some()
}

fn picked_niri_id(data: &[u8], own_pid: u32) -> Result<Option<u64>, String> {
    #[derive(serde::Deserialize)]
    struct PickedWindow {
        id: u64,
        app_id: Option<String>,
        pid: Option<u32>,
    }
    let window: Option<PickedWindow> = serde_json::from_slice(data)
        .map_err(|e| format!("Resposta inválida do seletor do Niri: {e}"))?;
    let Some(window) = window else {
        return Ok(None);
    };
    if window.pid == Some(own_pid)
        || window
            .app_id
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case(WM_CLASS))
    {
        return Err("Selecione uma janela diferente do ZashCapture".into());
    }
    Ok(Some(window.id))
}

/// Wait for the compositor's pointer grab to return the window actually clicked.
/// Niri reports cancellation as JSON null.
pub(crate) fn pick_niri_window(with_cursor: bool) -> Result<Option<Shot>, String> {
    let output = Command::new("niri")
        .args(["msg", "--json", "pick-window"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Não foi possível abrir o seletor do Niri: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "O seletor do Niri falhou. Use a captura por região. {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    picked_niri_id(&output.stdout, std::process::id())?
        .map(|id| niri_window_shot(id, with_cursor))
        .transpose()
}

fn sway_focused(node: &serde_json::Value) -> Option<(bool, Rect4)> {
    if node.get("focused").and_then(|f| f.as_bool()) == Some(true) && node.get("pid").is_some() {
        let r = node.get("rect")?;
        let n = |k: &str| r.get(k).and_then(|v| v.as_i64()).map(|v| v as i32);
        let app = node
            .get("app_id")
            .and_then(|a| a.as_str())
            .or_else(|| {
                node.pointer("/window_properties/class")
                    .and_then(|a| a.as_str())
            })
            .unwrap_or("");
        return Some((
            app == WM_CLASS,
            (n("x")?, n("y")?, n("width")?, n("height")?),
        ));
    }
    ["nodes", "floating_nodes"]
        .iter()
        .filter_map(|k| node.get(*k)?.as_array())
        .flatten()
        .find_map(sway_focused)
}

/// The window that has the focus right now and whether it is this application.
fn focused_now() -> Option<(bool, Rect4)> {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() && on_path("hyprctl") {
        let v = json_from("hyprctl", &["-j", "activewindow"])?;
        let pair = |k: &str| {
            let a = v.get(k)?.as_array()?;
            Some((a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32))
        };
        let (at, size) = (pair("at")?, pair("size")?);
        let class = v.get("class").and_then(|c| c.as_str()).unwrap_or("");
        return Some((class == WM_CLASS, (at.0, at.1, size.0, size.1)));
    }
    if std::env::var_os("SWAYSOCK").is_some() && on_path("swaymsg") {
        return sway_focused(&json_from("swaymsg", &["-t", "get_tree"])?);
    }
    None
}

static LAST_EXTERNAL: Mutex<Option<Rect4>> = Mutex::new(None);

/// Clicking our toolbar moves the focus to it, so the window to capture is the last other one
/// that was focused: poll the compositor and remember it.
fn start_focus_tracker() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if !compositor_ipc() {
            return;
        }
        std::thread::spawn(|| loop {
            if let Some((false, a)) = focused_now() {
                if let Ok(mut l) = LAST_EXTERNAL.lock() {
                    *l = Some(a);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        });
    });
}

/// niri renders the window itself (no screen grab, so it also works when it is off-screen).
fn niri_window_shot(id: u64, with_cursor: bool) -> Result<Shot, String> {
    let path = std::env::temp_dir().join(format!("zashcapture-window-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let ok = Command::new("niri")
        .args([
            "msg",
            "action",
            "screenshot-window",
            "--id",
            &id.to_string(),
            "--show-pointer",
            if with_cursor { "true" } else { "false" },
            "--path",
        ])
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err("O niri não conseguiu capturar a janela (ela pode ter sido fechada)".into());
    }
    // the file appears asynchronously; wait until it decodes
    let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let shot = loop {
        if let Some(s) = std::fs::read(&path)
            .ok()
            .and_then(|b| crate::img::decode(&b).ok())
        {
            break Ok(s);
        }
        if std::time::Instant::now() > end {
            break Err(
                "O niri não entregou a captura da janela (ela pode ter sido fechada)".to_string(),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let _ = std::fs::remove_file(&path);
    let shot = shot?;
    if shot.rgba.chunks_exact(4).all(|p| p[3] == 255) {
        return Ok(shot);
    }
    // Translucent window (blurred or see-through terminal): take it as it appears on screen,
    // background included, instead of a transparent image that editors draw as a checkerboard.
    Ok(capture_virtual(false)
        .ok()
        .and_then(|(screen, _)| window_as_on_screen(&shot, &screen))
        .unwrap_or(shot))
}

/// Find where a translucent window sits in a full-screen image. A screen pixel must equal
/// `window * a + background * (1 - a)` for some background in 0..=255, which bounds each channel;
/// the offset with the fewest violations over a sample of pixels wins.
fn locate_window(win: &Shot, screen: &Shot) -> Option<(u32, u32)> {
    if win.w > screen.w || win.h > screen.h {
        return None;
    }
    let step = ((win.w as usize * win.h as usize) / 600).max(1);
    // (pixel index, premultiplied colour, slack = 255 - alpha)
    let mut samples: Vec<(usize, [i32; 3], i32)> = Vec::new();
    for i in (0..win.w as usize * win.h as usize).step_by(step) {
        let p = &win.rgba[i * 4..i * 4 + 4];
        if p[3] < 64 {
            continue;
        }
        let a = p[3] as i32;
        let lo = |c: u8| c as i32 * a / 255;
        samples.push((i, [lo(p[0]), lo(p[1]), lo(p[2])], 255 - a));
    }
    if samples.len() < 20 {
        return None;
    }
    // the most opaque pixels reject wrong offsets fastest
    samples.sort_by_key(|s| s.2);
    let tol = 6;
    let mut best = samples.len() / 8 + 1;
    let mut found = None;
    for oy in 0..=(screen.h - win.h) {
        for ox in 0..=(screen.w - win.w) {
            let mut bad = 0;
            for (i, lo, slack) in &samples {
                let x = (*i % win.w as usize) as u32 + ox;
                let y = (*i / win.w as usize) as u32 + oy;
                let s = &screen.rgba[((y * screen.w + x) * 4) as usize..][..3];
                if (0..3).any(|c| {
                    let v = s[c] as i32;
                    v < lo[c] - tol || v > lo[c] + slack + tol
                }) {
                    bad += 1;
                    if bad >= best {
                        break;
                    }
                }
            }
            if bad < best {
                best = bad;
                found = Some((ox, oy));
            }
        }
    }
    found
}

/// The screen area a translucent window occupies: the window as composited, background included.
fn window_as_on_screen(win: &Shot, screen: &Shot) -> Option<Shot> {
    let (ox, oy) = locate_window(win, screen)?;
    screen.crop(ox as i32, oy as i32, win.w as i32, win.h as i32)
}

/// Capture the window the user was working in: compositor IPC on Hyprland and sway,
/// the X11 window manager otherwise. Niri uses the explicit window chooser instead.
pub fn capture_active_window(
    own: isize,
    last_external: isize,
    with_cursor: bool,
) -> Result<Shot, String> {
    if compositor_ipc() {
        let target = match focused_now() {
            Some((false, a)) => Some(a),
            _ => LAST_EXTERNAL.lock().ok().and_then(|l| *l),
        };
        if let Some(r) = target {
            return capture_rect(r.0, r.1, r.2, r.3, with_cursor);
        }
    }
    let target = foreground_top_level()
        .filter(|&h| h != own)
        .unwrap_or(last_external);
    capturable_rect(target)
        .ok_or_else(|| {
            "Nenhuma janela ativa encontrada (este compositor não informa a janela em foco)"
                .to_string()
        })
        .and_then(|r| capture_rect(r.0, r.1, r.2, r.3, with_cursor))
}

#[cfg(test)]
mod niri_window_tests {
    use super::picked_niri_id;

    #[test]
    fn picker_distinguishes_cancel_from_the_clicked_window() {
        assert_eq!(picked_niri_id(b"null\n", 42).unwrap(), None);
        assert_eq!(
            picked_niri_id(
                br#"{"id":18446744073709551615,"title":null,"app_id":null}"#,
                42
            )
            .unwrap(),
            Some(u64::MAX)
        );
    }

    #[test]
    fn picker_rejects_own_windows_and_invalid_targets() {
        for data in [
            br#"{"id":1,"app_id":"ZashCapture","pid":null}"#.as_slice(),
            br#"{"id":2,"app_id":null,"pid":42}"#.as_slice(),
            br#"{"title":"No id"}"#.as_slice(),
            br#"{"id":-1}"#.as_slice(),
        ] {
            assert!(picked_niri_id(data, 42).is_err());
        }
    }

    #[test]
    fn translucent_window_is_taken_as_composited_on_screen() {
        use super::window_as_on_screen;
        use crate::img::Shot;
        let mut screen = Shot::new(120, 90);
        for (i, p) in screen.rgba.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % 120, i / 120);
            p.copy_from_slice(&[(x * 2) as u8, (y * 2 + 10) as u8, ((x ^ y) * 3) as u8, 255]);
        }
        let mut win = Shot::new(40, 30);
        for (i, p) in win.rgba.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % 40, i / 40);
            p.copy_from_slice(&[(x * 5) as u8, (y * 7) as u8, 30, 200]);
        }
        // what the compositor shows: the window blended over the background at (37, 21)
        let background = screen.clone();
        for (i, p) in win.rgba.chunks_exact(4).enumerate() {
            let j = (((21 + i / 40) * 120 + 37 + i % 40) * 4) as usize;
            for c in 0..3 {
                screen.rgba[j + c] =
                    ((p[c] as u32 * 200 + background.rgba[j + c] as u32 * 55) / 255) as u8;
            }
        }
        let flat = window_as_on_screen(&win, &screen).expect("window located");
        for (i, p) in flat.rgba.chunks_exact(4).enumerate() {
            let j = (((21 + i / 40) * 120 + 37 + i % 40) * 4) as usize;
            for c in 0..3 {
                assert!((p[c] as i32 - screen.rgba[j + c] as i32).abs() <= 2);
            }
            assert_eq!(p[3], 255);
        }
        // a window that is not on screen (covered or elsewhere) is not matched
        let mut other = screen.clone();
        for p in other.rgba.chunks_exact_mut(4) {
            p[..3].copy_from_slice(&[250, 5, 250]);
        }
        assert!(window_as_on_screen(&win, &other).is_none());
    }
}

// ---------------------------------------------------------------- input

/// X keysyms that stand for a Windows virtual-key code (the codes used across the app).
fn vk_keysyms(vk: u32) -> Vec<u32> {
    match vk {
        0x08 => vec![0xFF08],
        0x09 => vec![0xFF09],
        0x0D => vec![0xFF0D, 0xFF8D],
        0x10 => vec![0xFFE1, 0xFFE2],
        0x11 => vec![0xFFE3, 0xFFE4],
        0x12 => vec![0xFFE9, 0xFFEA],
        0x13 => vec![0xFF13],
        0x1B => vec![0xFF1B],
        0x20 => vec![0x20],
        0x21 => vec![0xFF55],
        0x22 => vec![0xFF56],
        0x23 => vec![0xFF57],
        0x24 => vec![0xFF50],
        0x25..=0x28 => vec![0xFF51 + (vk - 0x25)],
        0x2C => vec![0xFF61],
        0x2D => vec![0xFF63],
        0x2E => vec![0xFFFF],
        0x30..=0x39 => vec![vk],
        0x41..=0x5A => vec![vk + 0x20, vk],
        0x6B => vec![0xFFAB],
        0x6D => vec![0xFFAD],
        0x70..=0x87 => vec![0xFFBE + (vk - 0x70)],
        _ => Vec::new(),
    }
}

/// keycode -> keysyms for every keycode of the server.
static KEYMAP: LazyLock<(u8, usize, Vec<u32>)> = LazyLock::new(|| {
    let Some(x) = x() else {
        return (8, 0, Vec::new());
    };
    let setup = x.conn.setup();
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    x.conn
        .get_keyboard_mapping(min, max - min + 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| (min, r.keysyms_per_keycode as usize, r.keysyms))
        .unwrap_or((min, 0, Vec::new()))
});

fn keycodes_for(vk: u32) -> Vec<u8> {
    let (min, per, syms) = &*KEYMAP;
    if *per == 0 {
        return Vec::new();
    }
    let wanted = vk_keysyms(vk);
    syms.chunks(*per)
        .enumerate()
        .filter(|(_, row)| row.iter().any(|s| wanted.contains(s)))
        .map(|(i, _)| min + i as u8)
        .collect()
}

pub fn key_down(vk: i32) -> bool {
    let Some(x) = x() else {
        return false;
    };
    let mask = match vk {
        1 => Some(xproto::KeyButMask::BUTTON1),
        2 => Some(xproto::KeyButMask::BUTTON3),
        4 => Some(xproto::KeyButMask::BUTTON2),
        _ => None,
    };
    if let Some(m) = mask {
        return pointer().is_some_and(|p| p.mask.contains(m));
    }
    let Some(keys) = x.conn.query_keymap().ok().and_then(|c| c.reply().ok()) else {
        return false;
    };
    keycodes_for(vk as u32)
        .iter()
        .any(|k| keys.keys[(*k / 8) as usize] & (1 << (*k % 8)) != 0)
}

struct Pointer {
    x: i32,
    y: i32,
    mask: xproto::KeyButMask,
}

fn pointer() -> Option<Pointer> {
    let x = x()?;
    let r = x.conn.query_pointer(x.root).ok()?.reply().ok()?;
    Some(Pointer {
        x: r.root_x as i32,
        y: r.root_y as i32,
        mask: xproto::KeyButMask::from(u16::from(r.mask)),
    })
}

pub fn left_button_down() -> bool {
    pointer().is_some_and(|p| p.mask.contains(xproto::KeyButMask::BUTTON1))
}

pub fn cursor_pos() -> (i32, i32) {
    pointer().map_or((0, 0), |p| (p.x, p.y))
}

pub fn set_cursor_pos(px: i32, py: i32) {
    if let Some(x) = x() {
        done(
            x.conn
                .warp_pointer(x11rb::NONE, x.root, 0, 0, 0, 0, px as i16, py as i16),
        );
    }
}

/// Synthetic wheel through XTest: positive `delta` scrolls up (Win32 convention), 120 per notch.
pub fn wheel(delta: i32) {
    let Some(x) = x() else {
        return;
    };
    let button = if delta > 0 { 4 } else { 5 };
    for _ in 0..(delta.abs() / 120).max(1) {
        for ev in [xproto::BUTTON_PRESS_EVENT, xproto::BUTTON_RELEASE_EVENT] {
            done(x.conn.xtest_fake_input(ev, button, 0, x.root, 0, 0, 0));
        }
    }
}

pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;

pub const VK_NAMES: &[(&str, u32)] = &[
    ("PrintScreen", 0x2C),
    ("Pause", 0x13),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Space", 0x20),
    ("F1", 0x70),
    ("F2", 0x71),
    ("F3", 0x72),
    ("F4", 0x73),
    ("F5", 0x74),
    ("F6", 0x75),
    ("F7", 0x76),
    ("F8", 0x77),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
];

pub fn vk_from_name(n: &str) -> Option<u32> {
    if let Some((_, v)) = VK_NAMES.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)) {
        return Some(*v);
    }
    let b = n.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_alphanumeric()) {
        return Some(b[0].to_ascii_uppercase() as u32);
    }
    None
}

pub fn vk_name(vk: u32) -> String {
    if let Some((k, _)) = VK_NAMES.iter().find(|(_, v)| *v == vk) {
        return k.to_string();
    }
    char::from_u32(vk)
        .map(|c| c.to_string())
        .unwrap_or_else(|| format!("0x{vk:X}"))
}

/// Parses one key and optional modifiers; rejects malformed or duplicate combinations.
pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    if s.trim().is_empty() {
        return None;
    }
    let mut mods = 0u32;
    let mut key = None;
    for part in s.split('+') {
        let token = part.trim();
        let flag = match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(MOD_CONTROL),
            "alt" => Some(MOD_ALT),
            "shift" => Some(MOD_SHIFT),
            _ => None,
        };
        if let Some(flag) = flag {
            if key.is_some() || mods & flag != 0 {
                return None;
            }
            mods |= flag;
        } else {
            if key.is_some() {
                return None;
            }
            key = Some(vk_from_name(token)?);
        }
    }
    key.map(|k| (mods, k))
}

pub fn format_hotkey(mods: u32, vk: u32) -> String {
    let mut v = Vec::new();
    if mods & MOD_CONTROL != 0 {
        v.push("Ctrl".to_string());
    }
    if mods & MOD_ALT != 0 {
        v.push("Alt".to_string());
    }
    if mods & MOD_SHIFT != 0 {
        v.push("Shift".to_string());
    }
    v.push(vk_name(vk));
    v.join("+")
}

/// Looks for a non-modifier key currently held (used to record a new hotkey). Returns (mods, vk).
pub fn poll_hotkey() -> Option<(u32, u32)> {
    let mut mods = 0;
    if key_down(0x11) {
        mods |= MOD_CONTROL;
    }
    if key_down(0x12) {
        mods |= MOD_ALT;
    }
    if key_down(0x10) {
        mods |= MOD_SHIFT;
    }
    for (_, vk) in VK_NAMES {
        if key_down(*vk as i32) {
            return Some((mods, *vk));
        }
    }
    for vk in (b'A' as u32..=b'Z' as u32).chain(b'0' as u32..=b'9' as u32) {
        if key_down(vk as i32) && mods != 0 {
            return Some((mods, vk));
        }
    }
    None
}

// ---------------------------------------------------------------- global hotkeys

/// Passive key grabs on the X root window (XGrabKey); presses arrive on a worker thread.
/// Wayland compositors do not allow clients to grab keys, so on pure Wayland sessions the grabs
/// only fire while an X11 (XWayland) window has the focus.
pub struct Hotkeys {
    conn: Arc<RustConnection>,
    root: u32,
    shared: Arc<Mutex<Vec<(i32, u32, u32)>>>,
    grabbed: Mutex<Vec<(u8, u16)>>,
}

const LOCK_VARIANTS: [u16; 4] = [0, 2, 16, 2 | 16]; // none, CapsLock, NumLock (Mod2), both

fn x_mods(mods: u32) -> u16 {
    let mut m = 0u16;
    if mods & MOD_CONTROL != 0 {
        m |= 4;
    }
    if mods & MOD_ALT != 0 {
        m |= 8;
    }
    if mods & MOD_SHIFT != 0 {
        m |= 1;
    }
    m
}

impl Hotkeys {
    pub fn start(tx: Sender<i32>) -> Hotkeys {
        let (conn, num) = RustConnection::connect(None).expect("X11 connection for hotkeys");
        let root = conn.setup().roots[num].root;
        let conn = Arc::new(conn);
        let shared: Arc<Mutex<Vec<(i32, u32, u32)>>> = Arc::new(Mutex::new(Vec::new()));
        let (c, sh) = (conn.clone(), shared.clone());
        std::thread::spawn(move || {
            while let Ok(ev) = c.wait_for_event() {
                if let Event::KeyPress(k) = ev {
                    let state = u16::from(k.state) & !(2 | 16);
                    let hit = sh.lock().ok().and_then(|list| {
                        list.iter()
                            .find(|(_, mods, vk)| {
                                x_mods(*mods) == state && keycodes_for(*vk).contains(&k.detail)
                            })
                            .map(|(id, _, _)| *id)
                    });
                    if let Some(id) = hit {
                        let _ = tx.send(id);
                    }
                }
            }
        });
        Hotkeys {
            conn,
            root,
            shared,
            grabbed: Mutex::new(Vec::new()),
        }
    }

    fn ungrab_all(&self) {
        if let Ok(mut g) = self.grabbed.lock() {
            for (code, mods) in g.drain(..) {
                done(
                    self.conn
                        .ungrab_key(code, self.root, xproto::ModMask::from(mods)),
                );
            }
        }
    }

    /// Replace the registered set: (id, modifiers, virtual key).
    pub fn set(&self, list: Vec<(i32, u32, u32)>) {
        self.ungrab_all();
        let mut grabbed = Vec::new();
        for (_, mods, vk) in &list {
            for code in keycodes_for(*vk) {
                for lock in LOCK_VARIANTS {
                    let m = x_mods(*mods) | lock;
                    let ok = done(self.conn.grab_key(
                        false,
                        self.root,
                        xproto::ModMask::from(m),
                        code,
                        xproto::GrabMode::ASYNC,
                        xproto::GrabMode::ASYNC,
                    ));
                    if ok {
                        grabbed.push((code, m));
                    }
                }
            }
        }
        if let Ok(mut g) = self.grabbed.lock() {
            *g = grabbed;
        }
        *self.shared.lock().unwrap() = list;
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.ungrab_all();
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::*;

    #[test]
    fn parses_shortcuts_and_rejects_ambiguous_input() {
        assert_eq!(
            parse_hotkey("Ctrl+Shift+F11"),
            Some((MOD_CONTROL | MOD_SHIFT, 0x7a))
        );
        assert_eq!(parse_hotkey("PrintScreen"), Some((0, 0x2c)));
        for invalid in [
            "",
            "Ctrl+",
            "Ctrl+Ctrl+F1",
            "F1+F2",
            "Ctrl+Unknown",
            "F1+Shift",
        ] {
            assert_eq!(parse_hotkey(invalid), None, "{invalid}");
        }
    }
}

// ---------------------------------------------------------------- clipboard

fn pipe_to(cmd: &str, args: &[&str], data: &[u8]) -> Result<(), String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(data).map_err(|e| format!("{cmd}: {e}"))?;
    }
    let st = child.wait().map_err(|e| format!("{cmd}: {e}"))?;
    st.success()
        .then_some(())
        .ok_or_else(|| format!("{cmd} falhou"))
}

fn read_from(cmd: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut buf = Vec::new();
    child.stdout.take()?.read_to_end(&mut buf).ok()?;
    child.wait().ok()?.success().then_some(buf)
}

/// Clipboard backends in preference order for this session.
fn clipboard_tool() -> Option<&'static str> {
    let order: [&str; 2] = if session_is_wayland() {
        ["wl-copy", "xclip"]
    } else {
        ["xclip", "wl-copy"]
    };
    order.into_iter().find(|t| on_path(t))
}

const NO_CLIPBOARD: &str =
    "Área de transferência indisponível: instale wl-clipboard (Wayland) ou xclip (X11)";

fn copy_mime(mime: &str, data: &[u8]) -> Result<(), String> {
    match clipboard_tool() {
        Some("wl-copy") => pipe_to("wl-copy", &["-t", mime], data),
        Some(_) => pipe_to(
            "xclip",
            &["-selection", "clipboard", "-t", mime, "-i"],
            data,
        ),
        None => Err(NO_CLIPBOARD.into()),
    }
}

pub fn clipboard_set_image(s: &Shot) -> Result<(), String> {
    let png = crate::img::encode(s, crate::img::Format::Png, 90)?;
    copy_mime("image/png", &png)
}

pub fn clipboard_get_image() -> Option<Shot> {
    let bytes = match clipboard_tool()? {
        "wl-copy" => read_from("wl-paste", &["--no-newline", "-t", "image/png"])?,
        _ => read_from(
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        )?,
    };
    crate::img::decode(&bytes).ok()
}

pub fn clipboard_has_image() -> bool {
    let types = match clipboard_tool() {
        Some("wl-copy") => read_from("wl-paste", &["-l"]),
        Some(_) => read_from("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"]),
        None => None,
    };
    types.is_some_and(|t| {
        String::from_utf8_lossy(&t)
            .lines()
            .any(|l| l.trim() == "image/png")
    })
}

/// Plain text on the clipboard, if any.
pub fn clipboard_get_text() -> Option<String> {
    let bytes = match clipboard_tool()? {
        "wl-copy" => read_from("wl-paste", &["--no-newline", "-t", "text/plain"])?,
        _ => read_from("xclip", &["-selection", "clipboard", "-o"])?,
    };
    String::from_utf8(bytes)
        .ok()
        .map(|t| t.chars().take(4096).collect())
}

pub fn clipboard_set_text(text: &str) -> Result<(), String> {
    copy_mime("text/plain;charset=utf-8", text.as_bytes())
}

// ---------------------------------------------------------------- status notice

/// The Win32 notice strip has no portable equivalent (a click-through, capture-excluded window);
/// scroll capture simply runs without it on Linux.
pub struct Notice;

impl Notice {
    pub fn show(_text: &str, _at: Rect4) -> Option<Notice> {
        None
    }
    pub fn set_text(&self, _text: &str) {}
    pub fn pump(&self) {}
}

// ---------------------------------------------------------------- popup menu model

/// One entry of a popup menu (checkmarks, disabled items, separators, submenus).
#[derive(Clone, Debug, Default)]
pub struct MenuItem {
    pub id: u32,
    pub label: String,
    pub checked: bool,
    pub enabled: bool,
    pub separator: bool,
    pub children: Vec<MenuItem>,
}

impl MenuItem {
    pub fn item(id: u32, label: &str) -> Self {
        Self {
            id,
            label: label.to_string(),
            enabled: true,
            ..Default::default()
        }
    }
    pub fn sep() -> Self {
        Self {
            separator: true,
            ..Default::default()
        }
    }
    pub fn sub(label: &str, children: Vec<MenuItem>) -> Self {
        Self {
            label: label.to_string(),
            enabled: true,
            children,
            ..Default::default()
        }
    }
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
}

// ---------------------------------------------------------------- sound / autostart / printing

/// Short confirmation sound when a capture is taken.
pub fn play_capture_sound() {
    let spawn = |cmd: &str, args: &[&str]| {
        Command::new(cmd)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    };
    if on_path("canberra-gtk-play") && spawn("canberra-gtk-play", &["-i", "camera-shutter"]) {
        return;
    }
    let file = "/usr/share/sounds/freedesktop/stereo/camera-shutter.oga";
    if std::path::Path::new(file).is_file() && on_path("paplay") {
        spawn("paplay", &[file]);
    }
}

fn autostart_file() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("autostart/zashcapture.desktop")
}

/// Start with the desktop session: an XDG autostart entry for this executable.
pub fn set_run_at_startup(enable: bool) -> Result<(), String> {
    let path = autostart_file();
    if !enable {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace(' ', "\\ ");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=ZashCapture\nExec={exe} --minimized\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    );
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, entry).map_err(|e| e.to_string())
}

/// Printers known to CUPS and the default one.
pub fn printers() -> (Vec<String>, Option<String>) {
    let list = read_from("lpstat", &["-e"])
        .map(|o| {
            String::from_utf8_lossy(&o)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();
    (list, default_printer())
}

pub fn default_printer() -> Option<String> {
    let out = read_from("lpstat", &["-d"])?;
    String::from_utf8_lossy(&out)
        .split(':')
        .nth(1)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Print a picture on the named printer (no dialog) through `lp`.
pub fn print_shot(s: &Shot, printer: &str) -> Result<(), String> {
    let png = crate::img::encode(s, crate::img::Format::Png, 90)?;
    let path = std::env::temp_dir().join(format!("zashcapture-print-{}.png", std::process::id()));
    std::fs::write(&path, png).map_err(|e| e.to_string())?;
    let st = Command::new("lp")
        .args(["-d", printer])
        .arg(&path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("lp: {e}"));
    let _ = std::fs::remove_file(&path);
    let st = st?;
    st.status
        .success()
        .then_some(())
        .ok_or_else(|| String::from_utf8_lossy(&st.stderr).trim().to_string())
}

// ---------------------------------------------------------------- caption text

/// Path of the best installed sans-serif face (Segoe UI/Arial equivalents first).
pub fn system_font_path(family: &str, style: &str) -> Option<PathBuf> {
    let pattern = format!("{family}:style={style}");
    let out = read_from("fc-match", &["-f", "%{family}|%{file}", &pattern])?;
    let text = String::from_utf8(out).ok()?;
    let (matched, file) = text.split_once('|')?;
    let matched = matched.split(',').next()?.trim().to_ascii_lowercase();
    let want = family.to_ascii_lowercase();
    let accepted = matched == want
        || (want == "sans-serif")
        || metric_alias(&want).is_some_and(|alias| matched.starts_with(alias));
    (accepted && std::path::Path::new(file).is_file()).then(|| PathBuf::from(file))
}

/// Free fonts that are metric-compatible with the common Windows families.
fn metric_alias(family: &str) -> Option<&'static str> {
    match family {
        "arial" => Some("liberation sans"),
        "times new roman" => Some("liberation serif"),
        "courier new" => Some("liberation mono"),
        _ => None,
    }
}

static CAPTION_FONT: LazyLock<Option<fontdue::Font>> = LazyLock::new(|| {
    ["Segoe UI", "Arial", "sans-serif"]
        .iter()
        .filter_map(|f| system_font_path(f, "Bold").or_else(|| system_font_path(f, "Regular")))
        .find_map(|p| {
            let bytes = std::fs::read(p).ok()?;
            fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
        })
});

/// Render single-line text into an RGBA picture (used for captions). `min_width` 0 sizes the
/// picture to the text plus `pad` on every side.
pub fn render_text(
    text: &str,
    font_px: i32,
    fg: [u8; 3],
    bg: [u8; 3],
    pad: i32,
    min_width: u32,
) -> Option<Shot> {
    let font = CAPTION_FONT.as_ref()?;
    let px = font_px.max(6) as f32;
    let lines = font.horizontal_line_metrics(px)?;
    let glyphs: Vec<_> = text.chars().map(|c| font.rasterize(c, px)).collect();
    let text_w: f32 = glyphs.iter().map(|(m, _)| m.advance_width).sum();
    let text_h = (lines.ascent - lines.descent).ceil() as i32;
    let w = ((text_w.ceil() as i32 + pad * 2).max(1) as u32).max(min_width);
    let h = (text_h + pad * 2).max(1);
    let mut shot = Shot::filled(w, h as u32, [bg[0], bg[1], bg[2], 255]);
    let baseline = pad + lines.ascent.round() as i32;
    let mut pen = ((w as i32 - text_w.ceil() as i32) / 2).max(pad) as f32;
    for (m, bitmap) in &glyphs {
        let gx = pen.round() as i32 + m.xmin;
        let gy = baseline - m.height as i32 - m.ymin;
        for row in 0..m.height {
            for col in 0..m.width {
                let a = bitmap[row * m.width + col] as u32;
                let (tx, ty) = (gx + col as i32, gy + row as i32);
                if a == 0 || tx < 0 || ty < 0 || tx >= w as i32 || ty >= h {
                    continue;
                }
                let d = shot.px(tx as u32, ty as u32);
                let mix = |f: u8, b: u8| ((f as u32 * a + b as u32 * (255 - a)) / 255) as u8;
                shot.set(
                    tx as u32,
                    ty as u32,
                    [mix(fg[0], d[0]), mix(fg[1], d[1]), mix(fg[2], d[2]), 255],
                );
            }
        }
        pen += m.advance_width;
    }
    Some(shot)
}

// ---------------------------------------------------------------- window dragging

/// Offset from the cursor to the window's top-left corner, taken when a drag starts.
pub fn drag_anchor(hwnd: isize) -> (i32, i32) {
    let (wx, wy) = window_pos(hwnd);
    let (cx, cy) = cursor_pos();
    (wx - cx, wy - cy)
}

/// Move the window so its top-left corner keeps `anchor` from the cursor, inside the work area.
pub fn drag_to_cursor(hwnd: isize, anchor: (i32, i32)) {
    let Some(w) = win(hwnd) else {
        return;
    };
    let Some((_, _, ww, wh)) = root_geometry(w) else {
        return;
    };
    let (cx, cy) = cursor_pos();
    let (px, py) = (cx + anchor.0, cy + anchor.1);
    let area = work_area_near((px, py, ww, wh));
    configure(
        w,
        Some((
            fit_span(px, ww, area.0, area.0 + area.2),
            fit_span(py, wh, area.1, area.1 + area.3),
        )),
        None,
    );
}

/// Minimise the window (ICCCM `WM_CHANGE_STATE` to iconic).
pub fn minimize(hwnd: isize) {
    let (Some(w), Some(x)) = (win(hwnd), x()) else {
        return;
    };
    let ev = xproto::ClientMessageEvent::new(32, w, atom("WM_CHANGE_STATE"), [3, 0, 0, 0, 0]);
    let mask = xproto::EventMask::SUBSTRUCTURE_REDIRECT | xproto::EventMask::SUBSTRUCTURE_NOTIFY;
    done(x.conn.send_event(false, x.root, mask, ev));
}

/// Edge bits for `resize_start`: which sides of the window a grip moves.
pub const EDGE_LEFT: u8 = 1;
pub const EDGE_TOP: u8 = 2;
pub const EDGE_RIGHT: u8 = 4;
pub const EDGE_BOTTOM: u8 = 8;

/// Window rectangle and cursor position taken when a resize grip is pressed.
pub struct ResizeGrab {
    cursor: (i32, i32),
    rect: Rect4,
    edges: u8,
}

impl ResizeGrab {
    /// The edge bits this grip moves.
    pub fn edges(&self) -> u8 {
        self.edges
    }
}

pub fn resize_start(hwnd: isize, edges: u8) -> ResizeGrab {
    let (px, py) = window_pos(hwnd);
    let (w, h) = window_size(hwnd);
    ResizeGrab {
        cursor: cursor_pos(),
        rect: (px, py, w, h),
        edges,
    }
}

/// Move the grabbed edges of the window with the cursor; the opposite edge stays put when a side
/// hits `MIN_RESIZE`.
pub fn resize_to_cursor(hwnd: isize, grab: &ResizeGrab) {
    let Some(w) = win(hwnd) else {
        return;
    };
    let (cx, cy) = cursor_pos();
    let (dx, dy) = (cx - grab.cursor.0, cy - grab.cursor.1);
    let e = grab.edges;
    let (mut l, mut t) = (grab.rect.0, grab.rect.1);
    let (mut r, mut b) = (l + grab.rect.2, t + grab.rect.3);
    if e & EDGE_LEFT != 0 {
        l += dx;
    }
    if e & EDGE_RIGHT != 0 {
        r += dx;
    }
    if e & EDGE_TOP != 0 {
        t += dy;
    }
    if e & EDGE_BOTTOM != 0 {
        b += dy;
    }
    if r - l < MIN_RESIZE.0 {
        if e & EDGE_LEFT != 0 {
            l = r - MIN_RESIZE.0;
        } else {
            r = l + MIN_RESIZE.0;
        }
    }
    if b - t < MIN_RESIZE.1 {
        if e & EDGE_TOP != 0 {
            t = b - MIN_RESIZE.1;
        } else {
            b = t + MIN_RESIZE.1;
        }
    }
    configure(w, Some((l, t)), Some((r - l, b - t)));
}

// ---------------------------------------------------------------- tray icon

/// What the notification-area icon reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// Left click on the icon: minimise/restore the toolbar.
    Toggle,
    /// Right click on the icon, at screen pixels (x, y); the host opens its menu there.
    Menu(i32, i32),
    /// An entry of the icon's menu, which the desktop draws itself, was chosen.
    Command(u32),
}

/// The application icon as RGBA, `n` x `n`: a dark rounded square with the toolbar mark, a peak
/// with a green and a red slope. Same drawing as `packaging/icons/.../zashcapture.svg`.
pub fn app_icon_rgba(n: usize) -> Vec<u8> {
    // distance from p to the segment a-b
    fn dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
        let (abx, aby) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / (abx * abx + aby * aby)).clamp(0.0, 1.0);
        ((p.0 - a.0 - t * abx).powi(2) + (p.1 - a.1 - t * aby).powi(2)).sqrt()
    }
    const SS: usize = 4; // supersampling per axis
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let mut acc = [0f32; 4]; // premultiplied r, g, b, a
            for sy in 0..SS {
                for sx in 0..SS {
                    let g = (
                        (x as f32 + (sx as f32 + 0.5) / SS as f32) * 24.0 / n as f32,
                        (y as f32 + (sy as f32 + 0.5) / SS as f32) * 24.0 / n as f32,
                    );
                    // rounded square, radius 5
                    let q = ((g.0 - 12.0).abs() - 7.0, (g.1 - 12.0).abs() - 7.0);
                    let outside = q.0.max(0.0).hypot(q.1.max(0.0)) + q.0.max(q.1).min(0.0) - 5.0;
                    if outside > 0.0 {
                        continue;
                    }
                    let mut c = [20.0, 26.0, 38.0];
                    let (left, right) = (
                        dist(g, (4.5, 18.5), (12.0, 5.5)),
                        dist(g, (12.0, 5.5), (19.5, 18.5)),
                    );
                    if left <= 1.6 && (left <= right || g.0 < 12.0) {
                        c = [10.0, 177.0, 94.0];
                    } else if right <= 1.6 {
                        c = [238.0, 45.0, 64.0];
                    }
                    for k in 0..3 {
                        acc[k] += c[k];
                    }
                    acc[3] += 255.0;
                }
            }
            let cnt = (SS * SS) as f32;
            let a = acc[3] / cnt;
            let i = (y * n + x) * 4;
            if a > 0.0 {
                for k in 0..3 {
                    out[i + k] = (acc[k] / (acc[3] / 255.0)).round() as u8;
                }
                out[i + 3] = a.round() as u8;
            }
        }
    }
    out
}

/// The icon as ARGB32 (network byte order), as StatusNotifierItem wants it.
fn tray_pixmap(n: i32) -> ksni::Icon {
    let rgba = app_icon_rgba(n as usize);
    let data = rgba
        .chunks_exact(4)
        .flat_map(|p| [p[3], p[0], p[1], p[2]])
        .collect();
    ksni::Icon {
        width: n,
        height: n,
        data,
    }
}

/// StatusNotifierItem: the icon and its menu live in the desktop's panel, which draws the menu.
struct Sni {
    tx: Sender<TrayEvent>,
    tip: String,
    menu: Vec<MenuItem>,
}

impl Sni {
    fn convert(&self, items: &[MenuItem]) -> Vec<ksni::MenuItem<Sni>> {
        use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
        items
            .iter()
            .map(|m| {
                if m.separator {
                    return ksni::MenuItem::Separator;
                }
                if !m.children.is_empty() {
                    return SubMenu {
                        label: m.label.clone(),
                        enabled: m.enabled,
                        submenu: self.convert(&m.children),
                        ..Default::default()
                    }
                    .into();
                }
                let (tx, id) = (self.tx.clone(), m.id);
                let activate: Box<dyn Fn(&mut Sni) + Send> = Box::new(move |_| {
                    let _ = tx.send(TrayEvent::Command(id));
                });
                if m.checked {
                    CheckmarkItem {
                        label: m.label.clone(),
                        enabled: m.enabled,
                        checked: true,
                        activate,
                        ..Default::default()
                    }
                    .into()
                } else {
                    StandardItem {
                        label: m.label.clone(),
                        enabled: m.enabled,
                        activate,
                        ..Default::default()
                    }
                    .into()
                }
            })
            .collect()
    }
}

impl ksni::Tray for Sni {
    fn id(&self) -> String {
        "zashcapture".into()
    }
    fn title(&self) -> String {
        self.tip.clone()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 22, 32, 48].map(tray_pixmap).to_vec()
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayEvent::Toggle);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        self.convert(&self.menu)
    }
}

/// Notification-area icon. It needs a StatusNotifierItem host (KDE, most panels, GNOME with the
/// AppIndicator extension); without one `start` returns `None` and the host window minimises
/// instead of hiding.
pub struct Tray {
    handle: ksni::blocking::Handle<Sni>,
}

impl Tray {
    pub fn start(tx: Sender<TrayEvent>, tip: &str) -> Option<Tray> {
        Self::start_with_menu(tx, tip, Vec::new())
    }

    pub fn start_with_menu(tx: Sender<TrayEvent>, tip: &str, menu: Vec<MenuItem>) -> Option<Tray> {
        use ksni::blocking::TrayMethods;
        let sni = Sni {
            tx,
            tip: tip.to_string(),
            menu,
        };
        sni.spawn().ok().map(|handle| Tray { handle })
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.handle.shutdown().wait();
    }
}

#[cfg(test)]
mod icon_tests {
    use super::*;

    #[test]
    fn icon_has_rounded_corners_and_both_slopes() {
        let n = 64;
        let px = |x: usize, y: usize| {
            let i = (y * n + x) * 4;
            app_icon_rgba(n)[i..i + 4].to_vec()
        };
        assert_eq!(px(0, 0)[3], 0, "corner is transparent");
        assert_eq!(px(32, 60)[3], 255, "body is opaque");
        // left slope is green, right slope red, near the middle of each stroke
        let g = px(17, 40);
        let r = px(47, 40);
        assert!(g[1] > g[0] && g[1] > 150, "{g:?}");
        assert!(r[0] > r[1] && r[0] > 200, "{r:?}");
    }
}
