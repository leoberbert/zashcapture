//! Screen Magnifier: a self-contained native Win32 tool that lives on its own thread.
//!
//! It shows a live magnified view of the screen around the mouse pointer, either as a
//! click-through window covering the whole virtual screen (`size == 0`) or as a lens of
//! fixed size that follows the pointer. Esc or any left/right mouse button press closes it.
//! The window is excluded from screen capture, so the screen DC always shows what lies
//! beneath it and the magnified picture never feeds back into itself.

// Win32 overlays: on other systems only the portable model/config helpers are used.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_ESCAPE, VK_LBUTTON, VK_LEFT, VK_RBUTTON, VK_RIGHT, VK_UP,
};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type Rect = (i32, i32, i32, i32); // x, y, w, h

/// Distance between the pointer and the lens so the lens does not cover the pointer area.
const CURSOR_GAP: i32 = 24;
/// Thickness of the lens border.
const BORDER_PX: i32 = 3;
/// Arrow-key auto-repeat: delay before repeating and interval between repeats.
pub const REPEAT_DELAY_MS: u64 = 400;
pub const REPEAT_RATE_MS: u64 = 30;
/// Length of each crosshair arm in `Full` mode (the lens crosshair spans the whole lens).
const FULL_CROSS_ARM: i32 = 28;
const FRAME_MS: u64 = 16;
const ACCENT: u32 = 0x00D7_7800; // COLORREF (0x00BBGGRR) of RGB(0,120,215)

// ------------------------------------------------------------------ config

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct MagnifierConfig {
    /// Magnification factor, 1.5 ..= 16.
    pub zoom: f32,
    /// 0 = `Full`; otherwise lens width in pixels (100 ..= 1200), height is 4:3 of it.
    pub size: u32,
    /// 0 = rounded rectangle, 1 = rectangle, 2 = ellipse (lens only).
    pub style: u8,
    /// Halftone (smooth) stretching instead of nearest-colour.
    pub smooth: bool,
    /// Invert colours.
    pub negative: bool,
    /// 3-px accent border around the lens (lens only).
    pub border: bool,
    /// Thin crosshair (lens centre; at the pointer in `Full` mode).
    pub crosshair: bool,
    /// Halve the lens height (lens only).
    pub half_height: bool,
    /// Arrow keys move the pointer one pixel at a time while the magnifier runs.
    pub arrow_keys: bool,
    /// Freeze the magnified area at the pointer position where the tool started.
    pub select_area: bool,
}

impl Default for MagnifierConfig {
    fn default() -> Self {
        Self {
            zoom: 2.0,
            size: 0,
            style: 0,
            smooth: true,
            negative: false,
            border: false,
            crosshair: false,
            half_height: false,
            arrow_keys: false,
            select_area: false,
        }
    }
}

impl MagnifierConfig {
    pub fn sanitize(&mut self) {
        self.zoom = if self.zoom.is_finite() {
            self.zoom.clamp(1.5, 16.0)
        } else {
            2.0
        };
        if self.size != 0 {
            self.size = self.size.clamp(100, 1200);
        }
        if self.style > 2 {
            self.style = 0;
        }
    }
}

// ------------------------------------------------------------------ pure helpers

/// Lens window size for the configuration (`Full` = the whole bounds). Never larger than `bounds`.
pub fn lens_size(cfg: &MagnifierConfig, bounds: Rect) -> (i32, i32) {
    if cfg.size == 0 {
        return (bounds.2.max(1), bounds.3.max(1));
    }
    let w = (cfg.size.clamp(100, 1200) as i32).min(bounds.2.max(1));
    let mut h = (cfg.size.clamp(100, 1200) as i32) * 3 / 4;
    if cfg.half_height {
        h /= 2;
    }
    (w, h.clamp(1, bounds.3.max(1)))
}

fn clamp_axis(v: i32, lo: i32, len: i32, total: i32) -> i32 {
    // Keep [v, v+len) inside [lo, lo+total); if it cannot fit, align to `lo`.
    v.min(lo + total - len).max(lo)
}

/// Region of the screen shown in the lens: lens size divided by zoom, centred on `cursor`
/// and shifted so it stays inside `bounds`.
pub fn source_rect(cursor: (i32, i32), lens: (i32, i32), zoom: f32, bounds: Rect) -> Rect {
    let z = if zoom.is_finite() && zoom >= 1.0 {
        zoom
    } else {
        1.0
    };
    let w = ((lens.0 as f32 / z).round() as i32).clamp(1, bounds.2.max(1));
    let h = ((lens.1 as f32 / z).round() as i32).clamp(1, bounds.3.max(1));
    let x = clamp_axis(cursor.0 - w / 2, bounds.0, w, bounds.2);
    let y = clamp_axis(cursor.1 - h / 2, bounds.1, h, bounds.3);
    (x, y, w, h)
}

/// Lens placement following the pointer: below-right of it, flipping to the left / above
/// when it would leave `bounds`; always fully inside `bounds`.
pub fn lens_rect(cursor: (i32, i32), size: (i32, i32), bounds: Rect) -> Rect {
    let mut x = cursor.0 + CURSOR_GAP;
    if x + size.0 > bounds.0 + bounds.2 {
        x = cursor.0 - CURSOR_GAP - size.0;
    }
    let mut y = cursor.1 + CURSOR_GAP;
    if y + size.1 > bounds.1 + bounds.3 {
        y = cursor.1 - CURSOR_GAP - size.1;
    }
    (
        clamp_axis(x, bounds.0, size.0, bounds.2),
        clamp_axis(y, bounds.1, size.1, bounds.3),
        size.0,
        size.1,
    )
}

/// Lens placement used with "select area": centred on the frozen point, kept inside `bounds`.
pub fn lens_rect_centered(anchor: (i32, i32), size: (i32, i32), bounds: Rect) -> Rect {
    (
        clamp_axis(anchor.0 - size.0 / 2, bounds.0, size.0, bounds.2),
        clamp_axis(anchor.1 - size.1 / 2, bounds.1, size.1, bounds.3),
        size.0,
        size.1,
    )
}

/// Maps a screen point into lens coordinates; `None` when it lies outside the source region.
pub fn map_point(p: (i32, i32), src: Rect, lens: (i32, i32)) -> Option<(i32, i32)> {
    if p.0 < src.0 || p.1 < src.1 || p.0 >= src.0 + src.2 || p.1 >= src.1 + src.3 {
        return None;
    }
    // Centre of the source pixel in lens space.
    let x = ((p.0 - src.0) as f32 + 0.5) * lens.0 as f32 / src.2 as f32;
    let y = ((p.1 - src.1) as f32 + 0.5) * lens.1 as f32 / src.3 as f32;
    Some((x as i32, y as i32))
}

/// Crosshair line rectangles (horizontal, vertical) for a lens of `size` centred at `c`.
/// `arm = None` spans the whole lens, `Some(n)` draws arms of `n` pixels each side. Clipped.
pub fn cross_rects(c: (i32, i32), size: (i32, i32), arm: Option<i32>) -> [Rect; 2] {
    let (x0, x1, y0, y1) = match arm {
        Some(n) => (c.0 - n, c.0 + n + 1, c.1 - n, c.1 + n + 1),
        None => (0, size.0, 0, size.1),
    };
    let hx0 = x0.max(0);
    let hx1 = x1.min(size.0);
    let vy0 = y0.max(0);
    let vy1 = y1.min(size.1);
    [
        (hx0, c.1, (hx1 - hx0).max(0), 1),
        (c.0, vy0, 1, (vy1 - vy0).max(0)),
    ]
}

/// Arrow-key auto-repeat state: pointer nudges fire at once on press, then after
/// [`REPEAT_DELAY_MS`], then every [`REPEAT_RATE_MS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RepeatState {
    dir: (i32, i32),
    next_ms: u64,
}

/// `keys` = [left, right, up, down] currently held. Returns the pointer delta for this tick.
pub fn nudge(keys: [bool; 4], now_ms: u64, st: &mut RepeatState) -> (i32, i32) {
    let dir = (
        keys[1] as i32 - keys[0] as i32,
        keys[3] as i32 - keys[2] as i32,
    );
    if dir == (0, 0) {
        st.dir = dir;
        return (0, 0);
    }
    if dir != st.dir {
        st.dir = dir;
        st.next_ms = now_ms + REPEAT_DELAY_MS;
        return dir;
    }
    if now_ms >= st.next_ms {
        let n = st.next_ms + REPEAT_RATE_MS;
        // After a stall, restart the interval instead of firing a burst.
        st.next_ms = if n <= now_ms {
            now_ms + REPEAT_RATE_MS
        } else {
            n
        };
        return dir;
    }
    (0, 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Rounded,
    Rect,
    Ellipse,
}

impl Shape {
    fn from_style(s: u8) -> Shape {
        match s {
            1 => Shape::Rect,
            2 => Shape::Ellipse,
            _ => Shape::Rounded,
        }
    }
}

fn corner_diameter(size: (i32, i32)) -> i32 {
    (size.0.min(size.1) / 5).max(8)
}

// ------------------------------------------------------------------ handle

pub struct MagnifierHandle {
    stop: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl MagnifierHandle {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Asks the thread to close its window and exit. Idempotent.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for MagnifierHandle {
    fn drop(&mut self) {
        self.stop();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Clears the `running` flag when the worker exits, however it exits.
struct RunningGuard(Arc<AtomicBool>);
impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(windows)]
pub fn start(mut cfg: MagnifierConfig) -> Result<MagnifierHandle, String> {
    cfg.sanitize();
    let stop = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(true));
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let (t_stop, t_run) = (stop.clone(), running.clone());
    let join = std::thread::Builder::new()
        .name("zash-magnifier".into())
        .spawn(move || {
            let _guard = RunningGuard(t_run);
            // SAFETY: all Win32 objects are created, used and destroyed on this thread.
            match unsafe { Lens::create(&cfg) } {
                Ok(lens) => {
                    let _ = tx.send(Ok(()));
                    unsafe { run_loop(lens, &cfg, &t_stop) };
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        })
        .map_err(|e| format!("Não foi possível iniciar a lupa: {e}"))?;
    match rx.recv() {
        Ok(Ok(())) => Ok(MagnifierHandle {
            stop,
            running,
            join: Some(join),
        }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            let _ = join.join();
            Err("A lupa terminou inesperadamente".into())
        }
    }
}

// ------------------------------------------------------------------ window

#[cfg(windows)]
const CLASS_NAME: &str = "ZashMagnifier";
#[cfg(windows)]
static CLASS: Once = Once::new();

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
unsafe extern "system" fn lens_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_PAINT => {
            // SAFETY: valid hwnd handed to us by the system; the frame loop does all drawing.
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            BeginPaint(hwnd, &mut ps);
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(windows)]
struct Lens {
    hwnd: HWND,
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    size: (i32, i32),
    bounds: Rect,
    full: bool,
    shape: Shape,
    pos: (i32, i32),
}

#[cfg(windows)]
impl Lens {
    /// SAFETY: must be called on the thread that will run the message loop.
    unsafe fn create(cfg: &MagnifierConfig) -> Result<Lens, String> {
        let inst = GetModuleHandleW(std::ptr::null());
        let name = wide(CLASS_NAME);
        CLASS.call_once(|| {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(lens_proc);
            wc.hInstance = inst;
            wc.lpszClassName = name.as_ptr();
            // Failure here (e.g. class already registered by a sibling copy) is tolerated:
            // CreateWindowExW below reports the real problem.
            RegisterClassW(&wc);
        });
        let bounds = crate::win::virtual_screen();
        let size = lens_size(cfg, bounds);
        let full = cfg.size == 0;
        let cursor = crate::win::cursor_pos();
        let (x, y) = if full {
            (bounds.0, bounds.1)
        } else if cfg.select_area {
            let r = lens_rect_centered(cursor, size, bounds);
            (r.0, r.1)
        } else {
            let r = lens_rect(cursor, size, bounds);
            (r.0, r.1)
        };
        let title = wide("");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            size.0,
            size.1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("Não foi possível criar a janela da lupa".into());
        }
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        if !crate::win::exclude_from_capture(hwnd as isize, true) {
            DestroyWindow(hwnd);
            return Err(
                "A lupa precisa do Windows 10 (2004 ou superior) para ficar fora da captura".into(),
            );
        }
        let shape = Shape::from_style(cfg.style);
        if !full {
            let rgn = match shape {
                Shape::Rounded => {
                    let d = corner_diameter(size);
                    CreateRoundRectRgn(0, 0, size.0 + 1, size.1 + 1, d, d)
                }
                Shape::Rect => CreateRectRgn(0, 0, size.0, size.1),
                Shape::Ellipse => CreateEllipticRgn(0, 0, size.0 + 1, size.1 + 1),
            };
            if !rgn.is_null() {
                // The system owns the region after a successful call.
                if SetWindowRgn(hwnd, rgn, 0) == 0 {
                    DeleteObject(rgn);
                }
            }
        }
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, size.0, size.1);
        if screen.is_null() || mem.is_null() || bmp.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            if !screen.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
            }
            DestroyWindow(hwnd);
            return Err("Não foi possível criar o buffer da lupa".into());
        }
        let old_bmp = SelectObject(mem, bmp);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Ok(Lens {
            hwnd,
            screen,
            mem,
            bmp,
            old_bmp,
            size,
            bounds,
            full,
            shape,
            pos: (x, y),
        })
    }

    /// Renders one frame. `focus` is the point the source region is centred on,
    /// `cursor` the live pointer position.
    unsafe fn frame(&mut self, cfg: &MagnifierConfig, focus: (i32, i32), cursor: (i32, i32)) {
        let (lw, lh) = self.size;
        let want = if self.full {
            (self.bounds.0, self.bounds.1)
        } else if cfg.select_area {
            let r = lens_rect_centered(focus, self.size, self.bounds);
            (r.0, r.1)
        } else {
            let r = lens_rect(cursor, self.size, self.bounds);
            (r.0, r.1)
        };
        if want != self.pos {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                want.0,
                want.1,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
            self.pos = want;
        }

        let src = source_rect(focus, self.size, cfg.zoom, self.bounds);
        SetStretchBltMode(self.mem, if cfg.smooth { HALFTONE } else { COLORONCOLOR });
        if cfg.smooth {
            // Required after selecting HALFTONE.
            SetBrushOrgEx(self.mem, 0, 0, std::ptr::null_mut());
        }
        let rop = if cfg.negative { NOTSRCCOPY } else { SRCCOPY } | CAPTUREBLT;
        StretchBlt(
            self.mem,
            0,
            0,
            lw,
            lh,
            self.screen,
            src.0,
            src.1,
            src.2,
            src.3,
            rop,
        );

        if cfg.crosshair {
            let (mark, arm) = if self.full {
                (map_point(cursor, src, self.size), Some(FULL_CROSS_ARM))
            } else {
                (map_point(focus, src, self.size), None)
            };
            if let Some(c) = mark {
                for r in cross_rects(c, self.size, arm) {
                    if r.2 > 0 && r.3 > 0 {
                        PatBlt(self.mem, r.0, r.1, r.2, r.3, DSTINVERT);
                    }
                }
            }
        }
        if cfg.border && !self.full {
            self.draw_border();
        }

        let dc = GetDC(self.hwnd);
        if !dc.is_null() {
            BitBlt(dc, 0, 0, lw, lh, self.mem, 0, 0, SRCCOPY);
            ReleaseDC(self.hwnd, dc);
        }
    }

    unsafe fn draw_border(&self) {
        let (w, h) = self.size;
        let pen = CreatePen(PS_INSIDEFRAME, BORDER_PX, ACCENT);
        let old_pen = SelectObject(self.mem, pen);
        let old_brush = SelectObject(self.mem, GetStockObject(NULL_BRUSH));
        match self.shape {
            Shape::Rect => {
                Rectangle(self.mem, 0, 0, w, h);
            }
            Shape::Rounded => {
                let d = corner_diameter(self.size);
                RoundRect(self.mem, 0, 0, w, h, d, d);
            }
            Shape::Ellipse => {
                Ellipse(self.mem, 0, 0, w, h);
            }
        }
        SelectObject(self.mem, old_brush);
        SelectObject(self.mem, old_pen);
        DeleteObject(pen);
    }
}

#[cfg(windows)]
impl Drop for Lens {
    fn drop(&mut self) {
        // SAFETY: handles were created by `create` on this same thread and are released once.
        unsafe {
            SelectObject(self.mem, self.old_bmp);
            DeleteObject(self.bmp);
            DeleteDC(self.mem);
            ReleaseDC(std::ptr::null_mut(), self.screen);
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(windows)]
/// SAFETY: runs on the thread that owns `lens`.
unsafe fn run_loop(mut lens: Lens, cfg: &MagnifierConfig, stop: &AtomicBool) {
    let t0 = Instant::now();
    let mut repeat = RepeatState::default();
    // Edge detection: a button/key already held at start (e.g. the click that launched us)
    // must not close the tool.
    let mut prev = [
        crate::win::key_down(VK_LBUTTON as i32),
        crate::win::key_down(VK_RBUTTON as i32),
        crate::win::key_down(VK_ESCAPE as i32),
    ];
    let anchor = crate::win::cursor_pos();
    loop {
        let frame_start = Instant::now();
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let now = [
            crate::win::key_down(VK_LBUTTON as i32),
            crate::win::key_down(VK_RBUTTON as i32),
            crate::win::key_down(VK_ESCAPE as i32),
        ];
        let pressed = (0..3).any(|i| now[i] && !prev[i]);
        prev = now;
        if pressed {
            break;
        }
        if cfg.arrow_keys {
            let keys = [
                crate::win::key_down(VK_LEFT as i32),
                crate::win::key_down(VK_RIGHT as i32),
                crate::win::key_down(VK_UP as i32),
                crate::win::key_down(VK_DOWN as i32),
            ];
            let (dx, dy) = nudge(keys, t0.elapsed().as_millis() as u64, &mut repeat);
            if dx != 0 || dy != 0 {
                let c = crate::win::cursor_pos();
                let b = lens.bounds;
                let x = clamp_axis(c.0 + dx, b.0, 1, b.2);
                let y = clamp_axis(c.1 + dy, b.1, 1, b.3);
                crate::win::set_cursor_pos(x, y);
            }
        }
        let cursor = crate::win::cursor_pos();
        let focus = if cfg.select_area { anchor } else { cursor };
        lens.frame(cfg, focus, cursor);

        let spent = frame_start.elapsed();
        let budget = Duration::from_millis(FRAME_MS);
        if spent < budget {
            let ms = (budget - spent).as_millis() as u32;
            // Wakes early for window messages; returns after at most `ms`.
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, ms.max(1), QS_ALLINPUT);
        }
    }
}

// ------------------------------------------------------------------ frozen-screen version

/// Magnifier on a frozen picture of the screen (systems without Win32 overlay windows).
#[cfg(not(windows))]
pub mod snap {
    use super::*;
    use crate::settings::Settings;
    use crate::snap_tools::{hint_bar, Backdrop, Tool};
    use crate::ui::Ui;
    use macroquad::math::Rect;
    use macroquad::miniquad::{UniformDesc, UniformType};
    use macroquad::prelude::*;

    const VERTEX: &str = "#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
varying highp vec2 uv;
varying lowp vec4 color;
uniform mat4 Model;
uniform mat4 Projection;
void main() {
    gl_Position = Projection * Model * vec4(position, 1.0);
    color = color0 / 255.0;
    uv = texcoord;
}";

    /// Clips the picture to the lens shape (rounded rectangle, rectangle or ellipse), optionally
    /// inverts the colours and paints the accent border. `Lens` = size, corner radius, shape.
    const FRAGMENT: &str = "#version 100
precision highp float;
varying lowp vec4 color;
varying highp vec2 uv;
uniform sampler2D Texture;
uniform vec4 Src;
uniform vec4 Lens;
uniform vec4 Style;
uniform vec4 Border;
void main() {
    vec2 p = (uv - Src.xy) / Src.zw;
    vec2 q = (p - 0.5) * Lens.xy;
    float d;
    if (Lens.w > 1.5) {
        vec2 r = Lens.xy * 0.5;
        d = (length(q / r) - 1.0) * min(r.x, r.y);
    } else {
        vec2 a = abs(q) - (Lens.xy * 0.5 - vec2(Lens.z));
        d = length(max(a, 0.0)) + min(max(a.x, a.y), 0.0) - Lens.z;
    }
    if (d > 0.0) {
        discard;
    }
    vec4 c = texture2D(Texture, uv);
    if (Style.x > 0.5) {
        c.rgb = 1.0 - c.rgb;
    }
    if (Style.y > 0.0 && d > -Style.y) {
        c = Border;
    }
    gl_FragColor = vec4(c.rgb, 1.0);
}";

    pub struct Lens {
        cfg: MagnifierConfig,
        anchor: (i32, i32),
        /// Arrow-key offset from the real pointer; cleared when the mouse moves.
        offset: (i32, i32),
        last_mouse: Vec2,
        repeat: RepeatState,
        t0: Instant,
        material: Option<Material>,
    }

    impl Lens {
        pub fn new(mut cfg: MagnifierConfig, bd: &Backdrop, ui: &Ui) -> Lens {
            cfg.sanitize();
            let material = load_material(
                ShaderSource::Glsl {
                    vertex: VERTEX,
                    fragment: FRAGMENT,
                },
                MaterialParams {
                    uniforms: ["Src", "Lens", "Style", "Border"]
                        .map(|n| UniformDesc::new(n, UniformType::Float4))
                        .to_vec(),
                    ..Default::default()
                },
            )
            .ok();
            Lens {
                cfg,
                anchor: bd.cursor(ui),
                offset: (0, 0),
                last_mouse: vec2(f32::NAN, f32::NAN),
                repeat: RepeatState::default(),
                t0: Instant::now(),
                material,
            }
        }

        fn draw_lens(
            &self,
            bd: &Backdrop,
            src: Rect,
            dest: (f32, f32, f32, f32),
            size: (i32, i32),
            k: f32,
        ) {
            let (tw, th) = (bd.shot.w as f32, bd.shot.h as f32);
            bd.texture.set_filter(if self.cfg.smooth {
                FilterMode::Linear
            } else {
                FilterMode::Nearest
            });
            if let Some(m) = &self.material {
                let full = self.cfg.size == 0;
                let shape = Shape::from_style(self.cfg.style);
                let (radius, code) = if full {
                    (0.0, 1.0)
                } else {
                    match shape {
                        Shape::Rounded => (corner_diameter(size) as f32 / 2.0 / k, 0.0),
                        Shape::Rect => (0.0, 1.0),
                        Shape::Ellipse => (0.0, 2.0),
                    }
                };
                let border = if self.cfg.border && !full {
                    BORDER_PX as f32
                } else {
                    0.0
                };
                m.set_uniform("Src", vec4(src.x / tw, src.y / th, src.w / tw, src.h / th));
                m.set_uniform("Lens", vec4(dest.2, dest.3, radius, code));
                m.set_uniform(
                    "Style",
                    vec4(if self.cfg.negative { 1.0 } else { 0.0 }, border, 0.0, 0.0),
                );
                m.set_uniform("Border", vec4(0.0, 120.0 / 255.0, 215.0 / 255.0, 1.0));
                gl_use_material(m);
            }
            draw_texture_ex(
                &bd.texture,
                dest.0,
                dest.1,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(vec2(dest.2, dest.3)),
                    source: Some(src),
                    ..Default::default()
                },
            );
            if self.material.is_some() {
                gl_use_default_material();
            }
            bd.texture.set_filter(FilterMode::Linear);
        }
    }

    impl Tool for Lens {
        fn frame(&mut self, ui: &mut Ui, bd: &Backdrop) -> bool {
            if is_key_pressed(KeyCode::Escape)
                || is_mouse_button_pressed(MouseButton::Left)
                || is_mouse_button_pressed(MouseButton::Right)
            {
                return false;
            }
            let k = bd.k();
            let bounds = bd.bounds();
            if ui.mouse != self.last_mouse {
                self.last_mouse = ui.mouse;
                self.offset = (0, 0);
            }
            let base = bd.cursor(ui);
            if self.cfg.arrow_keys {
                let keys = [
                    is_key_down(KeyCode::Left),
                    is_key_down(KeyCode::Right),
                    is_key_down(KeyCode::Up),
                    is_key_down(KeyCode::Down),
                ];
                let (dx, dy) = nudge(keys, self.t0.elapsed().as_millis() as u64, &mut self.repeat);
                self.offset = (self.offset.0 + dx, self.offset.1 + dy);
            }
            let cursor = (
                clamp_axis(base.0 + self.offset.0, bounds.0, 1, bounds.2),
                clamp_axis(base.1 + self.offset.1, bounds.1, 1, bounds.3),
            );
            let focus = if self.cfg.select_area {
                self.anchor
            } else {
                cursor
            };
            let full = self.cfg.size == 0;
            let size = lens_size(&self.cfg, bounds);
            let src = source_rect(focus, size, self.cfg.zoom, bounds);
            let at = if full {
                (0, 0)
            } else if self.cfg.select_area {
                let r = lens_rect_centered(focus, size, bounds);
                (r.0, r.1)
            } else {
                let r = lens_rect(cursor, size, bounds);
                (r.0, r.1)
            };
            let dest = if full {
                (0.0, 0.0, screen_width(), screen_height())
            } else {
                (
                    at.0 as f32 / k,
                    at.1 as f32 / k,
                    size.0 as f32 / k,
                    size.1 as f32 / k,
                )
            };
            if !full {
                bd.draw_full(WHITE);
            }
            self.draw_lens(
                bd,
                Rect::new(src.0 as f32, src.1 as f32, src.2 as f32, src.3 as f32),
                dest,
                size,
                k,
            );

            if self.cfg.crosshair {
                let (mark, arm) = if full {
                    (map_point(cursor, src, size), Some(FULL_CROSS_ARM))
                } else {
                    (map_point(focus, src, size), None)
                };
                if let Some(c) = mark {
                    for r in cross_rects(c, size, arm) {
                        if r.2 > 0 && r.3 > 0 {
                            let (x, y) = (dest.0 + r.0 as f32 / k, dest.1 + r.1 as f32 / k);
                            let (w, h) = (r.2 as f32 / k, r.3 as f32 / k);
                            draw_rectangle(x - 1.0, y - 1.0, w + 2.0, h + 2.0, BLACK);
                            draw_rectangle(x, y, w, h, WHITE);
                        }
                    }
                }
            }
            hint_bar(ui, "Lupa • clique ou Esc para fechar");
            true
        }

        fn save(&self, _settings: &mut Settings) {}
    }
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use windows_sys::Win32::Foundation::RECT;
    #[cfg(windows)]
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect};

    const B: Rect = (0, 0, 1920, 1080);

    #[test]
    fn defaults_and_sanitize() {
        let d = MagnifierConfig::default();
        assert_eq!((d.zoom, d.size, d.style), (2.0, 0, 0));
        assert!(d.smooth && !d.negative && !d.border && !d.crosshair);
        assert!(!d.half_height && !d.arrow_keys && !d.select_area);

        let mut c = MagnifierConfig {
            zoom: 99.0,
            size: 5,
            style: 7,
            ..Default::default()
        };
        c.sanitize();
        assert_eq!((c.zoom, c.size, c.style), (16.0, 100, 0));
        c.zoom = 0.2;
        c.size = 5000;
        c.sanitize();
        assert_eq!((c.zoom, c.size), (1.5, 1200));
        c.zoom = f32::NAN;
        c.size = 0;
        c.sanitize();
        assert_eq!((c.zoom, c.size), (2.0, 0));
        let j: MagnifierConfig = serde_json::from_str(r#"{"zoom":4.0}"#).unwrap();
        assert_eq!((j.zoom, j.size, j.smooth), (4.0, 0, true));
    }

    #[test]
    fn lens_sizes() {
        let mut c = MagnifierConfig::default();
        assert_eq!(lens_size(&c, B), (1920, 1080));
        c.size = 400;
        assert_eq!(lens_size(&c, B), (400, 300));
        c.half_height = true;
        assert_eq!(lens_size(&c, B), (400, 150));
        c.size = 1200;
        c.half_height = false;
        assert_eq!(lens_size(&c, (0, 0, 800, 600)), (800, 600));
    }

    #[test]
    fn source_rect_is_centred_and_clamped() {
        assert_eq!(
            source_rect((500, 400), (400, 300), 2.0, B),
            (400, 325, 200, 150)
        );
        assert_eq!(source_rect((0, 0), (400, 300), 2.0, B), (0, 0, 200, 150));
        assert_eq!(
            source_rect((1919, 1079), (400, 300), 2.0, B),
            (1720, 930, 200, 150)
        );
        // Full mode: whole screen / zoom.
        assert_eq!(
            source_rect((960, 540), (1920, 1080), 2.0, B),
            (480, 270, 960, 540)
        );
        assert_eq!(
            source_rect((960, 540), (1920, 1080), 4.0, B),
            (720, 405, 480, 270)
        );
        // Negative origin (monitor left of the primary).
        let nb = (-1920, 0, 3840, 1080);
        assert_eq!(
            source_rect((-1900, 10), (400, 300), 2.0, nb),
            (-1920, 0, 200, 150)
        );
        // Non-integral zoom.
        assert_eq!(
            source_rect((500, 400), (300, 225), 1.5, B),
            (400, 325, 200, 150)
        );
        // Zoom 1 shows the lens-sized region.
        assert_eq!(
            source_rect((500, 400), (400, 300), 1.0, B),
            (300, 250, 400, 300)
        );
    }

    #[test]
    fn lens_rect_flips_near_edges() {
        let s = (400, 300);
        assert_eq!(lens_rect((100, 100), s, B), (124, 124, 400, 300));
        assert_eq!(lens_rect((1800, 500), s, B), (1376, 524, 400, 300));
        assert_eq!(lens_rect((500, 1000), s, B), (524, 676, 400, 300));
        assert_eq!(lens_rect((1800, 1000), s, B), (1376, 676, 400, 300));
        // Flipping the other way would leave the screen: clamp.
        assert_eq!(lens_rect((100, 100), (1900, 1070), B), (0, 0, 1900, 1070));
        for cx in (0..1920).step_by(97) {
            for cy in (0..1080).step_by(89) {
                let r = lens_rect((cx, cy), s, B);
                assert!(r.0 >= 0 && r.1 >= 0 && r.0 + r.2 <= 1920 && r.1 + r.3 <= 1080);
            }
        }
        assert_eq!(lens_rect_centered((960, 540), s, B), (760, 390, 400, 300));
        assert_eq!(lens_rect_centered((10, 10), s, B), (0, 0, 400, 300));
    }

    #[test]
    fn point_mapping_and_crosshair() {
        let src = (400, 325, 200, 150);
        assert_eq!(map_point((500, 400), src, (400, 300)), Some((201, 151)));
        assert_eq!(map_point((399, 400), src, (400, 300)), None);
        assert_eq!(map_point((600, 400), src, (400, 300)), None);
        let r = cross_rects((200, 150), (400, 300), None);
        assert_eq!(r, [(0, 150, 400, 1), (200, 0, 1, 300)]);
        let r = cross_rects((10, 150), (400, 300), Some(28));
        assert_eq!(r, [(0, 150, 39, 1), (10, 122, 1, 57)]);
    }

    #[test]
    fn arrow_auto_repeat() {
        let mut st = RepeatState::default();
        let left = [true, false, false, false];
        assert_eq!(nudge(left, 0, &mut st), (-1, 0));
        assert_eq!(nudge(left, 100, &mut st), (0, 0));
        assert_eq!(nudge(left, 399, &mut st), (0, 0));
        assert_eq!(nudge(left, 400, &mut st), (-1, 0));
        assert_eq!(nudge(left, 410, &mut st), (0, 0));
        assert_eq!(nudge(left, 430, &mut st), (-1, 0));
        assert_eq!(nudge(left, 459, &mut st), (0, 0));
        assert_eq!(nudge(left, 460, &mut st), (-1, 0));
        // Release resets; a new press fires at once.
        assert_eq!(nudge([false; 4], 470, &mut st), (0, 0));
        assert_eq!(nudge([false, false, false, true], 480, &mut st), (0, 1));
        // Opposite keys cancel; diagonal combines; changing direction fires at once.
        assert_eq!(nudge([true, true, false, false], 490, &mut st), (0, 0));
        assert_eq!(nudge([false, true, true, false], 500, &mut st), (1, -1));
        assert_eq!(nudge([false, true, false, false], 510, &mut st), (1, 0));
        // A long stall does not produce a burst.
        assert_eq!(nudge([false, true, false, false], 5000, &mut st), (1, 0));
        assert_eq!(nudge([false, true, false, false], 5010, &mut st), (0, 0));
    }

    #[cfg(windows)]
    fn windows_of_class(class: &str) -> Vec<(isize, RECT)> {
        struct Ctx(Vec<u16>, Vec<(isize, RECT)>);
        unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> i32 {
            let ctx = &mut *(lp as *mut Ctx);
            let mut buf = [0u16; 128];
            let n = GetClassNameW(h, buf.as_mut_ptr(), 128) as usize;
            if buf[..n] == ctx.0[..] {
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(h, &mut r);
                ctx.1.push((h as isize, r));
            }
            1
        }
        let mut ctx = Ctx(class.encode_utf16().collect(), Vec::new());
        // SAFETY: callback only runs during this call and `ctx` outlives it.
        unsafe { EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM) };
        ctx.1
    }

    #[cfg(windows)]
    #[test]
    fn windows_are_created_and_removed() {
        crate::win::init_dpi();
        let v = crate::win::virtual_screen();

        // Lens.
        let cfg = MagnifierConfig {
            size: 300,
            style: 2,
            border: true,
            crosshair: true,
            ..Default::default()
        };
        let h = start(cfg).expect("lens must start");
        std::thread::sleep(Duration::from_millis(300));
        assert!(h.is_running());
        let w = windows_of_class(CLASS_NAME);
        assert_eq!(w.len(), 1);
        let r = w[0].1;
        assert_eq!((r.right - r.left, r.bottom - r.top), (300, 225));
        assert!(r.left >= v.0 && r.top >= v.1 && r.right <= v.0 + v.2 && r.bottom <= v.1 + v.3);
        h.stop();
        h.stop();
        drop(h);
        assert!(windows_of_class(CLASS_NAME).is_empty());

        // Full screen.
        let h = start(MagnifierConfig::default()).expect("full mode must start");
        std::thread::sleep(Duration::from_millis(300));
        assert!(h.is_running());
        let w = windows_of_class(CLASS_NAME);
        assert_eq!(w.len(), 1);
        let r = w[0].1;
        assert_eq!(
            (r.left, r.top, r.right - r.left, r.bottom - r.top),
            (v.0, v.1, v.2, v.3)
        );
        h.stop();
        let t = Instant::now();
        while h.is_running() && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!h.is_running());
        assert!(windows_of_class(CLASS_NAME).is_empty());
    }
}
