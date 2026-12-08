//! Screen Color Picker: a self-contained native Win32 tool that lives on its own thread.
//!
//! Phase 1 freezes the screen into a fullscreen topmost window with a crosshair cursor and a
//! 9x9 pixel loupe; a left click picks the colour under the pointer, Esc / right click cancels.
//! Phase 2 (`after_pick == 0`) is a borderless dialog with the app's own title strip, a
//! saturation/brightness square, a hue strip, Original/New swatches, RGB read-outs and copy
//! buttons. All controls are GDI-drawn in the app's dark or light palette.

// Win32 overlays: on other systems only the portable model/config helpers are used.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use crate::img::Shot;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
#[cfg(windows)]
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_ESCAPE,
    VK_LBUTTON, VK_SHIFT,
};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type Rect = (i32, i32, i32, i32); // x, y, w, h

// ------------------------------------------------------------------ config

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PickerConfig {
    /// 0 = show the result dialog, 1 = copy `#RRGGBB` and close, 2 = copy `r,g,b` and close.
    pub after_pick: u8,
    /// Last confirmed colour; the caller stores `PickerHandle::last_color()` here.
    pub last: [u8; 3],
    /// Dark or light palette of the result dialog; the caller sets it from the app theme.
    #[serde(skip)]
    pub dark: bool,
}

impl Default for PickerConfig {
    fn default() -> Self {
        Self {
            after_pick: 0,
            last: [0, 0, 0],
            dark: true,
        }
    }
}

impl PickerConfig {
    pub fn sanitize(&mut self) {
        if self.after_pick > 2 {
            self.after_pick = 0;
        }
    }
}

// ------------------------------------------------------------------ pure colour helpers

/// Returns (hue 0..360, saturation 0..1, value 0..1).
pub fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (rf, gf, bf) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let h = if d <= 0.0 {
        0.0
    } else if max == rf {
        60.0 * ((gf - bf) / d).rem_euclid(6.0)
    } else if max == gf {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    };
    let s = if max <= 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

/// Hue in degrees (any value, wrapped), saturation and value in 0..1 (clamped).
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = if h.is_finite() {
        h.rem_euclid(360.0)
    } else {
        0.0
    };
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let q = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [q(r), q(g), q(b)]
}

/// `26,26,26`
pub fn format_rgb(c: [u8; 3]) -> String {
    format!("{},{},{}", c[0], c[1], c[2])
}

/// `1710618` = R*65536 + G*256 + B
pub fn format_dec(c: [u8; 3]) -> String {
    (((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32).to_string()
}

/// `1A1A1A` (uppercase, no leading `#`).
pub fn format_hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Accepts `#abc`, `abc`, `#aabbcc`, `aabbcc` (any case, surrounding blanks ignored).
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let t = s.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nib = |i: usize| u8::from_str_radix(&t[i..i + 1], 16).ok();
    let byte = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
    match t.len() {
        3 => Some([nib(0)? * 17, nib(1)? * 17, nib(2)? * 17]),
        6 => Some([byte(0)?, byte(2)?, byte(4)?]),
        _ => None,
    }
}

/// Text shown under the loupe: `RGB(26,26,26)  #1A1A1A`.
pub fn loupe_text(c: [u8; 3]) -> String {
    format!("RGB({})  #{}", format_rgb(c), format_hex(c))
}

const LOUPE_GAP: i32 = 24;

/// Top-left of the loupe panel: below-right of the cursor, flipped to the other side when it
/// would leave `bounds`, always inside `bounds`.
pub fn loupe_origin(cursor: (i32, i32), loupe_px: (i32, i32), bounds: Rect) -> (i32, i32) {
    let mut x = cursor.0 + LOUPE_GAP;
    if x + loupe_px.0 > bounds.0 + bounds.2 {
        x = cursor.0 - LOUPE_GAP - loupe_px.0;
    }
    let mut y = cursor.1 + LOUPE_GAP;
    if y + loupe_px.1 > bounds.1 + bounds.3 {
        y = cursor.1 - LOUPE_GAP - loupe_px.1;
    }
    (
        x.min(bounds.0 + bounds.2 - loupe_px.0).max(bounds.0),
        y.min(bounds.1 + bounds.3 - loupe_px.1).max(bounds.1),
    )
}

/// `n` x `n` pixels (row-major) centred on (cx, cy); coordinates are clamped to the image.
pub fn sample_grid(frozen: &Shot, cx: i32, cy: i32, n: usize) -> Vec<[u8; 3]> {
    let mut out = Vec::with_capacity(n * n);
    if frozen.w == 0 || frozen.h == 0 || frozen.rgba.len() < (frozen.w * frozen.h * 4) as usize {
        out.resize(n * n, [0, 0, 0]);
        return out;
    }
    let half = (n / 2) as i32;
    let (w, h) = (frozen.w as i32, frozen.h as i32);
    for j in 0..n as i32 {
        let y = (cy - half + j).clamp(0, h - 1) as usize;
        for i in 0..n as i32 {
            let x = (cx - half + i).clamp(0, w - 1) as usize;
            let o = (y * w as usize + x) * 4;
            out.push([frozen.rgba[o], frozen.rgba[o + 1], frozen.rgba[o + 2]]);
        }
    }
    out
}

// ------------------------------------------------------------------ dialog model (pure)

/// Colour state of the result dialog.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Model {
    orig: [u8; 3],
    hsv: (f32, f32, f32),
    rgb: [u8; 3],
}

impl Model {
    fn new(orig: [u8; 3]) -> Model {
        Model {
            orig,
            hsv: rgb_to_hsv(orig[0], orig[1], orig[2]),
            rgb: orig,
        }
    }

    fn set_hue(&mut self, h: f32) {
        self.hsv.0 = h;
        self.rgb = hsv_to_rgb(self.hsv.0, self.hsv.1, self.hsv.2);
    }

    fn set_sv(&mut self, s: f32, v: f32) {
        self.hsv.1 = s;
        self.hsv.2 = v;
        self.rgb = hsv_to_rgb(self.hsv.0, self.hsv.1, self.hsv.2);
    }

    /// Sets the colour from RGB, keeping the hue (and saturation) where RGB cannot express them.
    fn set_rgb(&mut self, c: [u8; 3]) {
        let (h, s, v) = rgb_to_hsv(c[0], c[1], c[2]);
        self.hsv = if v <= 0.0 {
            (self.hsv.0, self.hsv.1, 0.0)
        } else if s <= 0.0 {
            (self.hsv.0, 0.0, v)
        } else {
            (h, s, v)
        };
        self.rgb = c;
    }

    fn adjust(&mut self, channel: usize, delta: i32) {
        let mut c = self.rgb;
        c[channel] = (c[channel] as i32 + delta).clamp(0, 255) as u8;
        self.set_rgb(c);
    }

    fn texts(&self) -> [String; 3] {
        [
            format_rgb(self.rgb),
            format_dec(self.rgb),
            format_hex(self.rgb),
        ]
    }
}

// ------------------------------------------------------------------ dialog layout (pure)

const DESIGN_W: i32 = 400;
const DESIGN_H: i32 = 356;
const TITLE_H: i32 = 22;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    None,
    Sv,
    Hue,
    Orig,
    Row(usize),
    Copy(usize),
    Again,
    Close,
    Minimize,
    CloseBox,
}

#[derive(Clone, Debug)]
struct Layout {
    scale: f32,
    client: (i32, i32),
    sv: Rect,
    hue: Rect,
    orig_label: Rect,
    orig: Rect,
    new_label: Rect,
    new: Rect,
    rows: [Rect; 3],
    row_labels: [Rect; 3],
    row_vals: [Rect; 3],
    text_labels: [Rect; 3],
    text_boxes: [Rect; 3],
    copy: [Rect; 3],
    again: Rect,
    close: Rect,
    title_h: i32,
    min_btn: Rect,
    close_btn: Rect,
}

fn layout(scale: f32) -> Layout {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let sc = |v: i32| (v as f32 * s).round() as i32;
    let r = |x: i32, y: i32, w: i32, h: i32| -> Rect {
        let (x0, y0, x1, y1) = (sc(x), sc(y), sc(x + w), sc(y + h));
        (x0, y0, x1 - x0, y1 - y0)
    };
    let row_y = [130, 154, 178];
    let text_y = [226, 256, 286];
    Layout {
        scale: s,
        client: (sc(DESIGN_W), sc(DESIGN_H)),
        sv: r(12, 12, 200, 200),
        hue: r(222, 12, 22, 200),
        orig_label: r(258, 10, 130, 16),
        orig: r(258, 28, 130, 32),
        new_label: r(258, 66, 130, 16),
        new: r(258, 84, 130, 32),
        rows: [
            r(258, row_y[0], 130, 22),
            r(258, row_y[1], 130, 22),
            r(258, row_y[2], 130, 22),
        ],
        row_labels: [
            r(258, row_y[0], 64, 22),
            r(258, row_y[1], 64, 22),
            r(258, row_y[2], 64, 22),
        ],
        row_vals: [
            r(326, row_y[0], 62, 22),
            r(326, row_y[1], 62, 22),
            r(326, row_y[2], 62, 22),
        ],
        text_labels: [
            r(12, text_y[0], 44, 26),
            r(12, text_y[1], 44, 26),
            r(12, text_y[2], 44, 26),
        ],
        text_boxes: [
            r(58, text_y[0], 246, 26),
            r(58, text_y[1], 246, 26),
            r(58, text_y[2], 246, 26),
        ],
        copy: [
            r(312, text_y[0], 76, 26),
            r(312, text_y[1], 76, 26),
            r(312, text_y[2], 76, 26),
        ],
        again: r(12, 320, 176, 28),
        close: r(300, 320, 88, 28),
        title_h: sc(TITLE_H),
        min_btn: r(DESIGN_W - 40, 2, 18, 18),
        close_btn: r(DESIGN_W - 19, 2, 18, 18),
    }
}

fn contains(r: Rect, x: i32, y: i32) -> bool {
    x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3
}

fn hit_test(l: &Layout, x: i32, y: i32) -> Hit {
    if contains(l.sv, x, y) {
        return Hit::Sv;
    }
    if contains(l.hue, x, y) {
        return Hit::Hue;
    }
    if contains(l.orig, x, y) {
        return Hit::Orig;
    }
    for i in 0..3 {
        if contains(l.copy[i], x, y) {
            return Hit::Copy(i);
        }
        if contains(l.rows[i], x, y) {
            return Hit::Row(i);
        }
    }
    if contains(l.again, x, y) {
        return Hit::Again;
    }
    if contains(l.close, x, y) {
        return Hit::Close;
    }
    Hit::None
}

/// Hit under window coordinates: the title strip buttons, else the content below the strip.
fn hit_window(l: &Layout, x: i32, y: i32) -> Hit {
    if y < l.title_h {
        if contains(l.min_btn, x, y) {
            return Hit::Minimize;
        }
        if contains(l.close_btn, x, y) {
            return Hit::CloseBox;
        }
        return Hit::None;
    }
    hit_test(l, x, y - l.title_h)
}

/// Saturation / value under a point of the SV square (clamped to the square).
fn sv_from_point(r: Rect, x: i32, y: i32) -> (f32, f32) {
    let fx = (x - r.0) as f32 / (r.2 - 1).max(1) as f32;
    let fy = (y - r.1) as f32 / (r.3 - 1).max(1) as f32;
    (fx.clamp(0.0, 1.0), 1.0 - fy.clamp(0.0, 1.0))
}

/// Hue (0 ..= 359.99) under a y coordinate of the hue strip (clamped).
fn hue_from_point(r: Rect, y: i32) -> f32 {
    let f = (y - r.1) as f32 / (r.3 - 1).max(1) as f32;
    (f.clamp(0.0, 1.0) * 360.0).min(359.99)
}

/// Marker position inside the SV square for (s, v).
fn sv_marker(r: Rect, s: f32, v: f32) -> (i32, i32) {
    (
        r.0 + (s.clamp(0.0, 1.0) * (r.2 - 1) as f32).round() as i32,
        r.1 + ((1.0 - v.clamp(0.0, 1.0)) * (r.3 - 1) as f32).round() as i32,
    )
}

/// Marker y inside the hue strip for a hue.
fn hue_marker(r: Rect, h: f32) -> i32 {
    r.1 + ((h.rem_euclid(360.0) / 360.0).min(1.0) * (r.3 - 1) as f32).round() as i32
}

/// Fills a w*h buffer (0x00RRGGBB) with the SV square of `hue`: saturation grows to the right,
/// value falls towards the bottom.
fn fill_sv(buf: &mut Vec<u32>, w: i32, h: i32, hue: f32) {
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    buf.clear();
    buf.reserve(w * h);
    for y in 0..h {
        let v = 1.0 - y as f32 / (h - 1).max(1) as f32;
        for x in 0..w {
            let s = x as f32 / (w - 1).max(1) as f32;
            let c = hsv_to_rgb(hue, s, v);
            buf.push(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32);
        }
    }
}

/// Fills a w*h buffer (0x00RRGGBB) with the vertical hue strip (0 at the top).
fn fill_hue(buf: &mut Vec<u32>, w: i32, h: i32) {
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    buf.clear();
    buf.reserve(w * h);
    for y in 0..h {
        let c = hsv_to_rgb(360.0 * y as f32 / h as f32, 1.0, 1.0);
        let px = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
        buf.extend(std::iter::repeat(px).take(w));
    }
}

// ------------------------------------------------------------------ handle

pub struct PickerHandle {
    stop: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    last: Arc<Mutex<Option<[u8; 3]>>>,
    join: Option<JoinHandle<()>>,
}

impl PickerHandle {
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Asks the thread to close its windows and exit. Idempotent.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Last colour confirmed by the user (picked, or adjusted in the dialog and then closed).
    pub fn last_color(&self) -> Option<[u8; 3]> {
        *self.last.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for PickerHandle {
    fn drop(&mut self) {
        self.stop();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

struct RunningGuard(Arc<AtomicBool>);
impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

type Last = Arc<Mutex<Option<[u8; 3]>>>;

fn set_last(last: &Last, c: [u8; 3]) {
    *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
}

#[cfg(windows)]
pub fn start(mut cfg: PickerConfig) -> Result<PickerHandle, String> {
    cfg.sanitize();
    let stop = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(true));
    let last: Last = Arc::new(Mutex::new(None));
    let (tx, rx) = mpsc::channel::<Result<(), String>>();
    let (t_stop, t_run, t_last) = (stop.clone(), running.clone(), last.clone());
    let join = std::thread::Builder::new()
        .name("zash-picker".into())
        .spawn(move || {
            let _guard = RunningGuard(t_run);
            worker(&cfg, &t_stop, &t_last, tx);
        })
        .map_err(|e| format!("Não foi possível iniciar o seletor de cor: {e}"))?;
    match rx.recv() {
        Ok(Ok(())) => Ok(PickerHandle {
            stop,
            running,
            last,
            join: Some(join),
        }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            let _ = join.join();
            Err("O seletor de cor terminou inesperadamente".into())
        }
    }
}

#[cfg(windows)]
fn worker(
    cfg: &PickerConfig,
    stop: &AtomicBool,
    last: &Last,
    tx: mpsc::Sender<Result<(), String>>,
) {
    let mut ready = Some(tx);
    let mut model: Option<Model> = None;
    loop {
        match run_pick(stop, &mut ready) {
            Err(e) => {
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Err(e));
                }
                return;
            }
            Ok(PickEnd::Stopped) => return,
            // Cancelling "Pick Another Color" returns to the dialog; a first cancel ends the tool.
            Ok(PickEnd::Cancelled) => {
                if model.is_none() {
                    return;
                }
            }
            Ok(PickEnd::Color(c)) => {
                set_last(last, c);
                match cfg.after_pick {
                    1 => {
                        let _ = crate::win::clipboard_set_text(&format!("#{}", format_hex(c)));
                        return;
                    }
                    2 => {
                        let _ = crate::win::clipboard_set_text(&format_rgb(c));
                        return;
                    }
                    _ => model = Some(Model::new(c)),
                }
            }
        }
        let Some(m) = model.take() else { return };
        match run_dialog(m, stop, last, cfg.dark) {
            Ok((DlgEnd::Again, m)) => {
                model = Some(m);
                // Let the compositor drop the dialog before the screen is frozen again.
                std::thread::sleep(Duration::from_millis(120));
            }
            _ => return,
        }
    }
}

// ------------------------------------------------------------------ shared GDI helpers

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn cr(c: [u8; 3]) -> u32 {
    c[0] as u32 | ((c[1] as u32) << 8) | ((c[2] as u32) << 16)
}

#[cfg(windows)]
fn rect_of(r: Rect) -> RECT {
    RECT {
        left: r.0,
        top: r.1,
        right: r.0 + r.2,
        bottom: r.1 + r.3,
    }
}

#[cfg(windows)]
fn intersects(a: Rect, b: Rect) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

#[cfg(windows)]
fn union_rect(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.0.min(b.0), a.1.min(b.1));
    let (x1, y1) = ((a.0 + a.2).max(b.0 + b.2), (a.1 + a.3).max(b.1 + b.3));
    (x0, y0, x1 - x0, y1 - y0)
}

#[cfg(windows)]
fn clip_rect(a: Rect, to: Rect) -> Rect {
    let (x0, y0) = (a.0.max(to.0), a.1.max(to.1));
    let (x1, y1) = ((a.0 + a.2).min(to.0 + to.2), (a.1 + a.3).min(to.1 + to.3));
    (x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
}

#[cfg(windows)]
fn mouse_xy(lp: LPARAM) -> (i32, i32) {
    (
        (lp & 0xFFFF) as i16 as i32,
        ((lp >> 16) & 0xFFFF) as i16 as i32,
    )
}

#[cfg(windows)]
/// SAFETY: `dc` must be a valid device context.
unsafe fn fill(dc: HDC, r: Rect, c: [u8; 3]) {
    SelectObject(dc, GetStockObject(DC_BRUSH));
    SetDCBrushColor(dc, cr(c));
    PatBlt(dc, r.0, r.1, r.2, r.3, PATCOPY);
}

#[cfg(windows)]
/// Draws a `t`-pixel frame inside `r`.
unsafe fn frame(dc: HDC, r: Rect, t: i32, c: [u8; 3]) {
    fill(dc, (r.0, r.1, r.2, t), c);
    fill(dc, (r.0, r.1 + r.3 - t, r.2, t), c);
    fill(dc, (r.0, r.1 + t, t, r.3 - 2 * t), c);
    fill(dc, (r.0 + r.2 - t, r.1 + t, t, r.3 - 2 * t), c);
}

#[cfg(windows)]
unsafe fn text(dc: HDC, font: HFONT, s: &str, r: Rect, color: [u8; 3], flags: u32) {
    let w = wide(s);
    let mut rc = rect_of(r);
    SelectObject(dc, font);
    SetBkMode(dc, 1); // TRANSPARENT
    SetTextColor(dc, cr(color));
    DrawTextW(
        dc,
        w.as_ptr(),
        -1,
        &mut rc,
        flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
}

#[cfg(windows)]
unsafe fn make_font(px: i32, face: &str, weight: i32) -> HFONT {
    let f = wide(face);
    CreateFontW(px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr())
}

#[cfg(windows)]
unsafe fn bitmap_info(w: i32, h: i32) -> BITMAPINFO {
    let mut b: BITMAPINFO = std::mem::zeroed();
    b.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    b.bmiHeader.biWidth = w;
    b.bmiHeader.biHeight = -h;
    b.bmiHeader.biPlanes = 1;
    b.bmiHeader.biBitCount = 32;
    b.bmiHeader.biCompression = BI_RGB;
    b
}

#[cfg(windows)]
unsafe fn register_class(
    once: &Once,
    name: &str,
    proc_: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    cursor: windows_sys::core::PCWSTR,
) -> (Vec<u16>, windows_sys::Win32::Foundation::HINSTANCE) {
    let inst = GetModuleHandleW(std::ptr::null());
    let wname = wide(name);
    once.call_once(|| {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc_);
        wc.hInstance = inst;
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), cursor);
        wc.lpszClassName = wname.as_ptr();
        // An already existing class (ERROR_CLASS_ALREADY_EXISTS) is fine.
        RegisterClassW(&wc);
    });
    (wname, inst)
}

#[cfg(windows)]
fn pump_all() {
    // SAFETY: plain message pump for windows owned by this thread.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(windows)]
fn wait_input(ms: u32) {
    // SAFETY: waits for window messages or the timeout.
    unsafe {
        MsgWaitForMultipleObjects(0, std::ptr::null(), 0, ms, QS_ALLINPUT);
    }
}

// ------------------------------------------------------------------ phase 1: pick surface

#[cfg(windows)]
const CELL: i32 = 12;
#[cfg(windows)]
const GRID_N: usize = 9;
#[cfg(windows)]
const GRID_PX: i32 = CELL * GRID_N as i32;
#[cfg(windows)]
const LOUPE_PAD: i32 = 6;
#[cfg(windows)]
const LOUPE_TEXT_H: i32 = 22;
#[cfg(windows)]
const PANEL_W: i32 = 200;
#[cfg(windows)]
const PANEL_H: i32 = LOUPE_PAD + GRID_PX + LOUPE_PAD + LOUPE_TEXT_H + LOUPE_PAD;

#[cfg(windows)]
enum PickEnd {
    Color([u8; 3]),
    Cancelled,
    Stopped,
}

#[cfg(windows)]
struct Surface {
    hwnd: Cell<HWND>,
    frozen: Shot,
    size: (i32, i32),
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    font: HFONT,
    cursor: Cell<(i32, i32)>,
    result: Cell<Option<Option<[u8; 3]>>>,
}

#[cfg(windows)]
impl Surface {
    fn loupe_rect(&self) -> Rect {
        let o = loupe_origin(
            self.cursor.get(),
            (PANEL_W, PANEL_H),
            (0, 0, self.size.0, self.size.1),
        );
        (o.0, o.1, PANEL_W, PANEL_H)
    }

    /// Paints the frozen screen (and the loupe where it overlaps) into `r` of `dc`.
    /// SAFETY: `dc` must be valid; called on the owning thread.
    unsafe fn compose(&self, dc: HDC, r: Rect) {
        let r = clip_rect(r, (0, 0, self.size.0, self.size.1));
        if r.2 == 0 || r.3 == 0 {
            return;
        }
        let loupe = self.loupe_rect();
        let mut y = r.1;
        while y < r.1 + r.3 {
            let bh = (r.1 + r.3 - y).min(256);
            let band = (r.0, y, r.2, bh);
            if intersects(band, loupe) {
                let m = CreateCompatibleDC(dc);
                let b = CreateCompatibleBitmap(dc, band.2, band.3);
                let o = SelectObject(m, b);
                BitBlt(m, 0, 0, band.2, band.3, self.mem, band.0, band.1, SRCCOPY);
                SetViewportOrgEx(m, -band.0, -band.1, std::ptr::null_mut());
                self.draw_loupe(m, (loupe.0, loupe.1));
                SetViewportOrgEx(m, 0, 0, std::ptr::null_mut());
                BitBlt(dc, band.0, band.1, band.2, band.3, m, 0, 0, SRCCOPY);
                SelectObject(m, o);
                DeleteObject(b);
                DeleteDC(m);
            } else {
                BitBlt(
                    dc, band.0, band.1, band.2, band.3, self.mem, band.0, band.1, SRCCOPY,
                );
            }
            y += bh;
        }
    }

    unsafe fn draw_loupe(&self, dc: HDC, o: (i32, i32)) {
        let (cx, cy) = self.cursor.get();
        let grid = sample_grid(&self.frozen, cx, cy, GRID_N);
        fill(dc, (o.0, o.1, PANEL_W, PANEL_H), [32, 32, 32]);
        frame(dc, (o.0, o.1, PANEL_W, PANEL_H), 1, [200, 200, 200]);
        let gx = o.0 + (PANEL_W - GRID_PX) / 2;
        let gy = o.1 + LOUPE_PAD;
        for j in 0..GRID_N {
            for i in 0..GRID_N {
                let rect = (gx + i as i32 * CELL, gy + j as i32 * CELL, CELL, CELL);
                fill(dc, rect, grid[j * GRID_N + i]);
            }
        }
        let mid = GRID_N / 2;
        let centre = (gx + mid as i32 * CELL, gy + mid as i32 * CELL, CELL, CELL);
        frame(dc, centre, 1, [0, 0, 0]);
        frame(
            dc,
            (centre.0 + 1, centre.1 + 1, CELL - 2, CELL - 2),
            1,
            [255, 255, 255],
        );
        let c = grid[mid * GRID_N + mid];
        text(
            dc,
            self.font,
            &loupe_text(c),
            (o.0, gy + GRID_PX + LOUPE_PAD, PANEL_W, LOUPE_TEXT_H),
            [255, 255, 255],
            DT_CENTER,
        );
    }

    /// Moves the loupe to a new cursor position, repainting only the affected area.
    unsafe fn moved(&self, x: i32, y: i32) {
        let old = self.loupe_rect();
        self.cursor.set((x, y));
        let new = self.loupe_rect();
        let dc = GetDC(self.hwnd.get());
        if !dc.is_null() {
            self.compose(dc, union_rect(old, new));
            ReleaseDC(self.hwnd.get(), dc);
        }
    }
}

#[cfg(windows)]
impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: everything was created on this thread by `run_pick` and is freed once.
        unsafe {
            let h = self.hwnd.get();
            if !h.is_null() {
                DestroyWindow(h);
            }
            SelectObject(self.mem, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.mem);
            DeleteObject(self.font);
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn surface_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lp as *const CREATESTRUCTW;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Surface;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    // SAFETY: the pointer is the boxed Surface that outlives the window (see `run_pick`);
    // only shared access, mutation goes through Cells.
    let st = &*p;
    match msg {
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_CROSS));
            1
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let rc = ps.rcPaint;
            st.compose(
                dc,
                (rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top),
            );
            EndPaint(hwnd, &ps);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(lp);
            st.moved(x, y);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lp);
            let c = sample_grid(&st.frozen, x, y, 1)[0];
            st.result.set(Some(Some(c)));
            0
        }
        WM_RBUTTONDOWN => {
            st.result.set(Some(None));
            0
        }
        WM_KEYDOWN if wp as u32 == VK_ESCAPE as u32 => {
            st.result.set(Some(None));
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(windows)]
static SURFACE_CLASS: Once = Once::new();

#[cfg(windows)]
fn run_pick(
    stop: &AtomicBool,
    ready: &mut Option<mpsc::Sender<Result<(), String>>>,
) -> Result<PickEnd, String> {
    // The screen is captured BEFORE the window exists.
    let (shot, v) = crate::win::capture_virtual(false)?;
    // SAFETY: all GDI/USER objects below are created, used and destroyed on this thread.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmi = bitmap_info(v.2, v.3);
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(
            screen,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        ReleaseDC(std::ptr::null_mut(), screen);
        if mem.is_null() || bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            return Err("Não foi possível criar o buffer da tela congelada".into());
        }
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, shot.rgba.len());
        for (d, s) in dst.chunks_exact_mut(4).zip(shot.rgba.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
        let old = SelectObject(mem, bmp);
        let cur = crate::win::cursor_pos();
        let surface = Box::new(Surface {
            hwnd: Cell::new(std::ptr::null_mut()),
            frozen: shot,
            size: (v.2, v.3),
            mem,
            bmp,
            old,
            font: make_font(-15, "Segoe UI", 600),
            cursor: Cell::new((
                (cur.0 - v.0).clamp(0, v.2 - 1),
                (cur.1 - v.1).clamp(0, v.3 - 1),
            )),
            result: Cell::new(None),
        });

        let (wname, inst) =
            register_class(&SURFACE_CLASS, "ZashPickerShot", surface_proc, IDC_CROSS);
        let title = wide("");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            wname.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            v.0,
            v.1,
            v.2,
            v.3,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            &*surface as *const Surface as *const std::ffi::c_void,
        );
        if hwnd.is_null() {
            return Err("Não foi possível criar a janela de seleção de cor".into());
        }
        surface.hwnd.set(hwnd);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        if let Some(tx) = ready.take() {
            let _ = tx.send(Ok(()));
        }

        let mut esc = crate::win::key_down(VK_ESCAPE as i32);
        let outcome = loop {
            pump_all();
            if stop.load(Ordering::SeqCst) {
                break PickEnd::Stopped;
            }
            let esc_now = crate::win::key_down(VK_ESCAPE as i32);
            let pressed = esc_now && !esc;
            esc = esc_now;
            if pressed {
                break PickEnd::Cancelled;
            }
            match surface.result.get() {
                Some(Some(c)) => break PickEnd::Color(c),
                Some(None) => break PickEnd::Cancelled,
                None => {}
            }
            wait_input(16);
        };
        // Swallow the button release so it does not leak to the window below.
        let t = Instant::now();
        while crate::win::key_down(VK_LBUTTON as i32) && t.elapsed() < Duration::from_millis(400) {
            pump_all();
            wait_input(5);
        }
        Ok(outcome)
    }
}

// ------------------------------------------------------------------ phase 2: result dialog

#[cfg(windows)]
enum DlgEnd {
    Again,
    Close,
    Stopped,
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct Pal {
    bg: [u8; 3],
    panel: [u8; 3],
    panel2: [u8; 3],
    ink: [u8; 3],
    edge: [u8; 3],
    hover: [u8; 3],
    accent: [u8; 3],
    accent_text: [u8; 3],
}

#[cfg(windows)]
impl Pal {
    /// The app's dark or light theme, so the dialog looks like the other windows.
    fn new(dark: bool) -> Pal {
        let t = if dark {
            crate::ui::Theme::dark()
        } else {
            crate::ui::Theme::light()
        };
        let c = |c: macroquad::prelude::Color| {
            [
                (c.r * 255.0).round() as u8,
                (c.g * 255.0).round() as u8,
                (c.b * 255.0).round() as u8,
            ]
        };
        Pal {
            bg: c(t.bg),
            panel: c(t.panel),
            panel2: c(t.panel2),
            ink: c(t.text),
            edge: c(t.border),
            hover: c(t.hover),
            accent: c(t.accent),
            accent_text: c(t.accent_text),
        }
    }
}

#[cfg(windows)]
/// Blend of `a` towards `b` by `t` (0..1).
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let m = |i: usize| (a[i] as f32 * (1.0 - t) + b[i] as f32 * t).round() as u8;
    [m(0), m(1), m(2)]
}

#[cfg(windows)]
struct Dlg {
    model: Model,
    layout: Layout,
    drag: Hit,
    hover: Hit,
    pressed: Hit,
    tracking: bool,
    copied: Option<(usize, Instant)>,
    end: Option<DlgEnd>,
    sv_buf: Vec<u32>,
    sv_hue: f32,
    hue_buf: Vec<u32>,
    font: HFONT,
    bold: HFONT,
    mono: HFONT,
    strip: HFONT,
    pal: Pal,
}

#[cfg(windows)]
const COPIED_MS: u128 = 1200;

#[cfg(windows)]
impl Dlg {
    fn apply_drag(&mut self, x: i32, y: i32) {
        let y = y - self.layout.title_h;
        match self.drag {
            Hit::Sv => {
                let (s, v) = sv_from_point(self.layout.sv, x, y);
                self.model.set_sv(s, v);
            }
            Hit::Hue => {
                let h = hue_from_point(self.layout.hue, y);
                self.model.set_hue(h);
            }
            _ => {}
        }
    }

    fn copy_label(&self, i: usize) -> &'static str {
        match self.copied {
            Some((c, t)) if c == i && t.elapsed().as_millis() < COPIED_MS => "Copiado!",
            _ => "Copiar",
        }
    }

    /// SAFETY: `dc` must be a valid memory DC of the client size.
    unsafe fn draw(&mut self, dc: HDC) {
        let l = self.layout.clone();
        let s = l.scale;
        let sc = |v: i32| (v as f32 * s).round() as i32;
        let p = self.pal;
        let (ink, edge) = (p.ink, p.edge);
        fill(dc, (0, 0, l.client.0, l.client.1 + l.title_h), p.bg);
        self.draw_strip(dc);
        SetViewportOrgEx(dc, 0, l.title_h, std::ptr::null_mut());

        // Saturation / value square.
        if (self.sv_hue - self.model.hsv.0).abs() > f32::EPSILON || self.sv_buf.is_empty() {
            fill_sv(&mut self.sv_buf, l.sv.2, l.sv.3, self.model.hsv.0);
            self.sv_hue = self.model.hsv.0;
        }
        let bmi = bitmap_info(l.sv.2, l.sv.3);
        SetDIBitsToDevice(
            dc,
            l.sv.0,
            l.sv.1,
            l.sv.2 as u32,
            l.sv.3 as u32,
            0,
            0,
            0,
            l.sv.3 as u32,
            self.sv_buf.as_ptr() as *const _,
            &bmi,
            DIB_RGB_COLORS,
        );
        frame(
            dc,
            (l.sv.0 - 1, l.sv.1 - 1, l.sv.2 + 2, l.sv.3 + 2),
            1,
            edge,
        );
        let (mx, my) = sv_marker(l.sv, self.model.hsv.1, self.model.hsv.2);
        IntersectClipRect(dc, l.sv.0, l.sv.1, l.sv.0 + l.sv.2, l.sv.1 + l.sv.3);
        SelectObject(dc, GetStockObject(NULL_BRUSH));
        let pen = GetStockObject(DC_PEN);
        SelectObject(dc, pen);
        for (rad, col) in [
            (sc(7), [0, 0, 0]),
            (sc(6), [255, 255, 255]),
            (sc(5), [0, 0, 0]),
        ] {
            SetDCPenColor(dc, cr(col));
            Ellipse(dc, mx - rad, my - rad, mx + rad + 1, my + rad + 1);
        }
        SelectClipRgn(dc, std::ptr::null_mut());

        // Hue strip.
        if self.hue_buf.is_empty() {
            fill_hue(&mut self.hue_buf, l.hue.2, l.hue.3);
        }
        let bmi = bitmap_info(l.hue.2, l.hue.3);
        SetDIBitsToDevice(
            dc,
            l.hue.0,
            l.hue.1,
            l.hue.2 as u32,
            l.hue.3 as u32,
            0,
            0,
            0,
            l.hue.3 as u32,
            self.hue_buf.as_ptr() as *const _,
            &bmi,
            DIB_RGB_COLORS,
        );
        frame(
            dc,
            (l.hue.0 - 1, l.hue.1 - 1, l.hue.2 + 2, l.hue.3 + 2),
            1,
            edge,
        );
        let hy = hue_marker(l.hue, self.model.hsv.0);
        let mh = sc(3);
        let marker = (l.hue.0 - sc(3), hy - mh, l.hue.2 + 2 * sc(3), 2 * mh + 1);
        frame(dc, marker, 1, [0, 0, 0]);
        frame(
            dc,
            (marker.0 + 1, marker.1 + 1, marker.2 - 2, marker.3 - 2),
            1,
            [255, 255, 255],
        );

        // Swatches.
        text(dc, self.font, "Original", l.orig_label, ink, DT_LEFT);
        fill(dc, l.orig, self.model.orig);
        frame(
            dc,
            l.orig,
            1,
            if self.hover == Hit::Orig {
                p.accent
            } else {
                edge
            },
        );
        text(dc, self.font, "Nova", l.new_label, ink, DT_LEFT);
        fill(dc, l.new, self.model.rgb);
        frame(dc, l.new, 1, edge);

        // Numeric read-outs.
        let names = ["Vermelho:", "Verde:", "Azul:"];
        for i in 0..3 {
            text(dc, self.font, names[i], l.row_labels[i], ink, DT_LEFT);
            fill(dc, l.row_vals[i], p.panel);
            frame(
                dc,
                l.row_vals[i],
                1,
                if self.hover == Hit::Row(i) {
                    p.accent
                } else {
                    edge
                },
            );
            text(
                dc,
                self.font,
                &self.model.rgb[i].to_string(),
                l.row_vals[i],
                ink,
                DT_CENTER,
            );
        }

        // Text boxes with copy buttons.
        let labels = ["RGB:", "Dec:", "Hex:"];
        let texts = self.model.texts();
        for i in 0..3 {
            text(dc, self.font, labels[i], l.text_labels[i], ink, DT_LEFT);
            fill(dc, l.text_boxes[i], p.panel);
            frame(dc, l.text_boxes[i], 1, edge);
            let pad = sc(8);
            let tb = l.text_boxes[i];
            text(
                dc,
                self.mono,
                &texts[i],
                (tb.0 + pad, tb.1, tb.2 - pad, tb.3),
                ink,
                DT_LEFT,
            );
            self.button(dc, l.copy[i], self.copy_label(i), Hit::Copy(i), false);
        }
        self.button(dc, l.again, "Selecionar outra cor", Hit::Again, true);
        self.button(dc, l.close, "Fechar", Hit::Close, false);
        SetViewportOrgEx(dc, 0, 0, std::ptr::null_mut());
    }

    /// The strip of the other windows: mark, title, minimise and close.
    unsafe fn draw_strip(&self, dc: HDC) {
        let l = &self.layout;
        let p = &self.pal;
        let sc = |v: i32| (v as f32 * l.scale).round() as i32;
        fill(dc, (0, 0, l.client.0, l.title_h), p.panel);
        fill(dc, (0, l.title_h - 1, l.client.0, 1), p.edge);
        for (a, b, col) in [
            ((5, 17), (13, 5), [10, 177, 94]),
            ((13, 5), (19, 17), [238, 45, 64]),
        ] {
            let pen = CreatePen(PS_SOLID, sc(2).max(1), cr(col));
            let old = SelectObject(dc, pen);
            MoveToEx(dc, sc(a.0), sc(a.1), std::ptr::null_mut());
            LineTo(dc, sc(b.0), sc(b.1));
            SelectObject(dc, old);
            DeleteObject(pen);
        }
        text(
            dc,
            self.strip,
            "Seletor de Cor da Tela",
            (sc(22), 0, l.client.0 - sc(70), l.title_h - 1),
            p.ink,
            DT_LEFT,
        );
        for (r, glyph, id) in [
            (l.min_btn, "\u{2014}", Hit::Minimize),
            (l.close_btn, "\u{00d7}", Hit::CloseBox),
        ] {
            if self.hover == id {
                fill(dc, r, p.hover);
            }
            text(dc, self.strip, glyph, r, p.ink, DT_CENTER);
        }
    }

    unsafe fn button(&self, dc: HDC, r: Rect, label: &str, id: Hit, primary: bool) {
        let p = &self.pal;
        let hot = self.hover == id;
        let down = self.pressed == id && hot;
        let (face, border, fg) = if primary {
            let f = if down {
                mix(p.accent, [0, 0, 0], 0.25)
            } else if hot {
                mix(p.accent, [255, 255, 255], 0.15)
            } else {
                p.accent
            };
            (f, f, p.accent_text)
        } else if down {
            (p.panel2, p.accent, p.ink)
        } else if hot {
            (p.hover, p.accent, p.ink)
        } else {
            (p.panel, p.edge, p.ink)
        };
        fill(dc, r, face);
        frame(dc, r, 1, border);
        let f = if primary { self.bold } else { self.font };
        text(dc, f, label, r, fg, DT_CENTER);
    }
}

#[cfg(windows)]
/// Reads CF_UNICODETEXT from the clipboard.
fn clipboard_text() -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: standard clipboard read; the locked memory is only read up to its NUL.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let mut out = None;
        let h = GetClipboardData(CF_UNICODETEXT);
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let mut n = 0;
                while *p.add(n) != 0 && n < 4096 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

#[cfg(windows)]
unsafe extern "system" fn dlg_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lp as *const CREATESTRUCTW;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Dlg>;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    // SAFETY: the pointer is the boxed RefCell<Dlg> owned by `run_dialog`, which outlives the
    // window. Borrows are scoped so that nested messages never see an active borrow.
    let st = &*p;
    let redraw = || {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    };
    match msg {
        WM_ERASEBKGND => 1,
        WM_CLOSE => {
            st.borrow_mut().end = Some(DlgEnd::Close);
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let (cw, ch) = {
                let l = &st.borrow().layout;
                (l.client.0, l.client.1 + l.title_h)
            };
            let mem = CreateCompatibleDC(hdc);
            let bmp = CreateCompatibleBitmap(hdc, cw, ch);
            let old = SelectObject(mem, bmp);
            st.borrow_mut().draw(mem);
            BitBlt(hdc, 0, 0, cw, ch, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hwnd, &ps);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lp);
            let hit = hit_window(&st.borrow().layout, x, y);
            SetCapture(hwnd);
            {
                let mut d = st.borrow_mut();
                match hit {
                    Hit::Sv | Hit::Hue => {
                        d.drag = hit;
                        d.apply_drag(x, y);
                    }
                    Hit::None | Hit::Row(_) => {}
                    _ => d.pressed = hit,
                }
                d.hover = hit;
            }
            redraw();
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(lp);
            let track = {
                let mut d = st.borrow_mut();
                let hit = hit_window(&d.layout, x, y);
                d.hover = hit;
                d.apply_drag(x, y);
                let t = !d.tracking;
                d.tracking = true;
                t
            };
            if track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            redraw();
            0
        }
        WM_MOUSELEAVE => {
            {
                let mut d = st.borrow_mut();
                d.hover = Hit::None;
                d.tracking = false;
            }
            redraw();
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(lp);
            ReleaseCapture();
            let action = {
                let mut d = st.borrow_mut();
                let hit = hit_window(&d.layout, x, y);
                let pressed = d.pressed;
                d.pressed = Hit::None;
                d.drag = Hit::None;
                if pressed != Hit::None && pressed == hit {
                    Some(hit)
                } else {
                    None
                }
            };
            match action {
                Some(Hit::Orig) => {
                    let mut d = st.borrow_mut();
                    let o = d.model.orig;
                    d.model.set_rgb(o);
                }
                Some(Hit::Copy(i)) => {
                    let txt = st.borrow().model.texts()[i].clone();
                    if crate::win::clipboard_set_text(&txt).is_ok() {
                        st.borrow_mut().copied = Some((i, Instant::now()));
                    }
                }
                Some(Hit::Again) => st.borrow_mut().end = Some(DlgEnd::Again),
                Some(Hit::Close) => st.borrow_mut().end = Some(DlgEnd::Close),
                Some(Hit::Minimize) => {
                    ShowWindow(hwnd, SW_MINIMIZE);
                }
                Some(Hit::CloseBox) => st.borrow_mut().end = Some(DlgEnd::Close),
                _ => {}
            }
            redraw();
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
            let mut pt = POINT {
                x: (lp & 0xFFFF) as i16 as i32,
                y: ((lp >> 16) & 0xFFFF) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            {
                let mut d = st.borrow_mut();
                if let Hit::Row(i) = hit_window(&d.layout, pt.x, pt.y) {
                    let step = if crate::win::key_down(VK_SHIFT as i32) {
                        10
                    } else {
                        1
                    };
                    d.model.adjust(i, if delta > 0 { step } else { -step });
                }
            }
            redraw();
            0
        }
        WM_KEYDOWN => {
            if wp as u32 == VK_ESCAPE as u32 {
                st.borrow_mut().end = Some(DlgEnd::Close);
            } else if wp as u32 == 'V' as u32 && crate::win::key_down(VK_CONTROL as i32) {
                if let Some(c) = clipboard_text().and_then(|t| parse_hex(&t)) {
                    st.borrow_mut().model.set_rgb(c);
                    redraw();
                }
            }
            0
        }
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lp & 0xFFFF) as i16 as i32,
                y: ((lp >> 16) & 0xFFFF) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let d = st.borrow();
            let in_strip =
                pt.x >= 0 && pt.x < d.layout.client.0 && pt.y >= 0 && pt.y < d.layout.title_h;
            if in_strip && hit_window(&d.layout, pt.x, pt.y) == Hit::None {
                HTCAPTION as LRESULT
            } else {
                HTCLIENT as LRESULT
            }
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(windows)]
static DLG_CLASS: Once = Once::new();

#[cfg(windows)]
fn run_dialog(
    model: Model,
    stop: &AtomicBool,
    last: &Last,
    dark: bool,
) -> Result<(DlgEnd, Model), String> {
    // SAFETY: all objects are created, used and destroyed on this thread.
    unsafe {
        let scale = crate::win::dpi_scale();
        let l = layout(scale);
        let dlg = Box::new(RefCell::new(Dlg {
            model,
            layout: l.clone(),
            drag: Hit::None,
            hover: Hit::None,
            pressed: Hit::None,
            tracking: false,
            copied: None,
            end: None,
            sv_buf: Vec::new(),
            sv_hue: f32::NAN,
            hue_buf: Vec::new(),
            font: make_font(-(15.0 * l.scale).round() as i32, "Segoe UI", 400),
            bold: make_font(-(15.0 * l.scale).round() as i32, "Segoe UI", 600),
            mono: make_font(-(16.0 * l.scale).round() as i32, "Consolas", 400),
            strip: make_font(-(12.0 * l.scale).round() as i32, "Segoe UI", 400),
            pal: Pal::new(dark),
        }));
        let free_fonts = |d: &RefCell<Dlg>| {
            let d = d.borrow();
            DeleteObject(d.font);
            DeleteObject(d.bold);
            DeleteObject(d.mono);
            DeleteObject(d.strip);
        };

        let (wname, inst) = register_class(&DLG_CLASS, "ZashPickerDialog", dlg_proc, IDC_ARROW);
        let style = WS_POPUP | WS_MINIMIZEBOX;
        let ex = WS_EX_TOPMOST;
        let (ow, oh) = (l.client.0, l.client.1 + l.title_h);
        let m = crate::win::monitor_at_cursor();
        let (x, y) = (m.0 + (m.2 - ow) / 2, m.1 + (m.3 - oh) / 2);
        let title = wide("Seletor de Cor da Tela");
        let hwnd = CreateWindowExW(
            ex,
            wname.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            ow,
            oh,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            &*dlg as *const RefCell<Dlg> as *const std::ffi::c_void,
        );
        if hwnd.is_null() {
            free_fonts(&dlg);
            return Err("Não foi possível criar a janela do seletor de cor".into());
        }
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        UpdateWindow(hwnd);

        let mut esc = crate::win::key_down(VK_ESCAPE as i32);
        let mut last_copied = false;
        let outcome = loop {
            pump_all();
            if stop.load(Ordering::SeqCst) {
                break DlgEnd::Stopped;
            }
            let esc_now = crate::win::key_down(VK_ESCAPE as i32);
            if esc_now && !esc {
                break DlgEnd::Close;
            }
            esc = esc_now;
            {
                let mut d = dlg.borrow_mut();
                if let Some(e) = d.end.take() {
                    break e;
                }
                // Repaint once when a "Copiado!" caption expires.
                let showing =
                    matches!(d.copied, Some((_, t)) if t.elapsed().as_millis() < COPIED_MS);
                if last_copied && !showing {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                last_copied = showing;
            }
            wait_input(16);
        };
        let final_model = dlg.borrow().model;
        set_last(last, final_model.rgb);
        DestroyWindow(hwnd);
        free_fonts(&dlg);
        Ok((outcome, final_model))
    }
}

// ------------------------------------------------------------------ frozen-screen version

/// Colour picker on a frozen picture of the screen (systems without Win32 overlay windows): the
/// loupe phase and the result dialog both run inside the main window.
#[cfg(not(windows))]
pub mod snap {
    use super::*;
    use crate::settings::Settings;
    use crate::snap_tools::{Backdrop, Tool};
    use crate::ui::Ui;
    use macroquad::prelude::*;

    const CELL: f32 = 12.0;
    const GRID_N: usize = 9;
    const GRID_PX: f32 = CELL * GRID_N as f32;
    const LOUPE_PAD: f32 = 6.0;
    const LOUPE_TEXT_H: f32 = 22.0;
    const PANEL_W: f32 = 200.0;
    const PANEL_H: f32 = LOUPE_PAD + GRID_PX + LOUPE_PAD + LOUPE_TEXT_H + LOUPE_PAD;
    const COPIED_MS: u128 = 1200;

    fn col(c: [u8; 3]) -> Color {
        Color::from_rgba(c[0], c[1], c[2], 255)
    }

    enum Phase {
        Pick,
        Dialog,
    }

    pub struct Picker {
        cfg: PickerConfig,
        phase: Phase,
        model: Option<Model>,
        last: Option<[u8; 3]>,
        layout: Layout,
        drag: Hit,
        pressed: Hit,
        copied: Option<(usize, Instant)>,
        sv: Option<(Texture2D, f32)>,
        hue: Option<Texture2D>,
    }

    impl Picker {
        pub fn new(mut cfg: PickerConfig) -> Picker {
            cfg.sanitize();
            Picker {
                cfg,
                phase: Phase::Pick,
                model: None,
                last: None,
                layout: layout(1.0),
                drag: Hit::None,
                pressed: Hit::None,
                copied: None,
                sv: None,
                hue: None,
            }
        }

        fn texture(buf: &[u32], w: i32, h: i32) -> Texture2D {
            let mut rgba = Vec::with_capacity(buf.len() * 4);
            for p in buf {
                rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]);
            }
            let t = Texture2D::from_rgba8(w as u16, h as u16, &rgba);
            t.set_filter(FilterMode::Nearest);
            t
        }

        /// Loupe phase. `Some(Some(c))` picked, `Some(None)` cancelled.
        fn pick(&mut self, ui: &Ui, bd: &Backdrop) -> Option<Option<[u8; 3]>> {
            if is_key_pressed(KeyCode::Escape) || is_mouse_button_pressed(MouseButton::Right) {
                return Some(None);
            }
            bd.draw_full(WHITE);
            let c = bd.cursor(ui);
            let grid = sample_grid(&bd.shot, c.0, c.1, GRID_N);
            let centre = grid[GRID_N * GRID_N / 2];
            let size = ui.size();
            let (lx, ly) = loupe_origin(
                (ui.mouse.x as i32, ui.mouse.y as i32),
                (PANEL_W as i32, PANEL_H as i32),
                (0, 0, size.x as i32, size.y as i32),
            );
            let (lx, ly) = (lx as f32, ly as f32);
            ui.rect(lx, ly, PANEL_W, PANEL_H, Color::new(0.03, 0.05, 0.08, 0.95));
            ui.frame(
                lx,
                ly,
                PANEL_W,
                PANEL_H,
                0.5,
                Color::new(1.0, 1.0, 1.0, 0.8),
            );
            let (gx, gy) = (lx + (PANEL_W - GRID_PX) / 2.0, ly + LOUPE_PAD);
            for (i, px) in grid.iter().enumerate() {
                let (cx, cy) = ((i % GRID_N) as f32, (i / GRID_N) as f32);
                draw_rectangle(gx + cx * CELL, gy + cy * CELL, CELL, CELL, col(*px));
            }
            let mid = (GRID_N / 2) as f32;
            draw_rectangle_lines(gx + mid * CELL, gy + mid * CELL, CELL, CELL, 2.0, BLACK);
            draw_rectangle_lines(
                gx + mid * CELL + 1.0,
                gy + mid * CELL + 1.0,
                CELL - 2.0,
                CELL - 2.0,
                1.0,
                WHITE,
            );
            ui.text_c(
                &loupe_text(centre),
                lx + PANEL_W / 2.0,
                gy + GRID_PX + LOUPE_PAD + LOUPE_TEXT_H / 2.0,
                14.0,
                WHITE,
            );
            if ui.pressed {
                return Some(Some(centre));
            }
            None
        }

        /// Result dialog. Returns false when the tool should end.
        fn dialog(&mut self, ui: &mut Ui, bd: &Backdrop) -> bool {
            let Some(mut m) = self.model else {
                return false;
            };
            bd.draw_full(WHITE);
            ui.rect(
                0.0,
                0.0,
                screen_width(),
                screen_height(),
                Color::new(0.0, 0.0, 0.0, 0.55),
            );
            let t = ui.theme;
            let l = self.layout.clone();
            let (cw, ch) = (l.client.0 as f32, (l.client.1 + l.title_h) as f32);
            let size = ui.size();
            let (ox, oy) = (((size.x - cw) / 2.0).round(), ((size.y - ch) / 2.0).round());
            let top = oy + l.title_h as f32;
            let at = |r: (i32, i32, i32, i32)| {
                (ox + r.0 as f32, top + r.1 as f32, r.2 as f32, r.3 as f32)
            };
            let (mx, my) = (ui.mouse.x - ox, ui.mouse.y - oy);
            let hit = hit_window(&l, mx as i32, my as i32);
            let mut keep = true;

            // Input.
            if is_key_pressed(KeyCode::Escape) {
                keep = false;
            }
            if (is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl))
                && is_key_pressed(KeyCode::V)
            {
                if let Some(c) = crate::win::clipboard_get_text().and_then(|t| parse_hex(&t)) {
                    m.set_rgb(c);
                }
            }
            if ui.pressed {
                match hit {
                    Hit::Sv | Hit::Hue => self.drag = hit,
                    Hit::None | Hit::Row(_) => {}
                    h => self.pressed = h,
                }
            }
            if ui.down {
                let (cx, cy) = (mx as i32, (my - l.title_h as f32) as i32);
                match self.drag {
                    Hit::Sv => {
                        let (s, v) = sv_from_point(l.sv, cx, cy);
                        m.set_sv(s, v);
                    }
                    Hit::Hue => m.set_hue(hue_from_point(l.hue, cy)),
                    _ => {}
                }
            } else {
                self.drag = Hit::None;
            }
            if ui.released {
                if self.pressed != Hit::None && self.pressed == hit {
                    match hit {
                        Hit::Orig => {
                            let o = m.orig;
                            m.set_rgb(o);
                        }
                        Hit::CloseBox => keep = false,
                        _ => {}
                    }
                }
                self.pressed = Hit::None;
            }
            if let (Hit::Row(i), true) = (hit, ui.wheel != 0.0) {
                let step = if is_key_down(KeyCode::LeftShift) {
                    10
                } else {
                    1
                };
                m.adjust(i, if ui.wheel > 0.0 { step } else { -step });
            }

            // Frame and title strip.
            ui.rect(ox - 1.0, oy - 1.0, cw + 2.0, ch + 2.0, t.border);
            ui.rect(ox, oy, cw, ch, t.bg);
            ui.rect(ox, oy, cw, l.title_h as f32, t.panel);
            ui.rect(ox, oy + l.title_h as f32 - 1.0, cw, 1.0, t.border);
            ui.line(
                ox + 5.0,
                oy + 17.0,
                ox + 13.0,
                oy + 5.0,
                2.0,
                Color::from_rgba(10, 177, 94, 255),
            );
            ui.line(
                ox + 13.0,
                oy + 5.0,
                ox + 19.0,
                oy + 17.0,
                2.0,
                Color::from_rgba(238, 45, 64, 255),
            );
            ui.text(
                "Seletor de Cor da Tela",
                ox + 24.0,
                oy + l.title_h as f32 / 2.0,
                12.0,
                t.text,
            );
            let cb = (
                ox + l.close_btn.0 as f32,
                oy + l.close_btn.1 as f32,
                l.close_btn.2 as f32,
                l.close_btn.3 as f32,
            );
            if hit == Hit::CloseBox {
                ui.rect(cb.0, cb.1, cb.2, cb.3, t.hover);
            }
            ui.text_c("×", cb.0 + cb.2 / 2.0, cb.1 + cb.3 / 2.0, 14.0, t.text);

            // Saturation / value square.
            if self
                .sv
                .as_ref()
                .map_or(true, |(_, h)| (h - m.hsv.0).abs() > f32::EPSILON)
            {
                let mut buf = Vec::new();
                fill_sv(&mut buf, l.sv.2, l.sv.3, m.hsv.0);
                self.sv = Some((Self::texture(&buf, l.sv.2, l.sv.3), m.hsv.0));
            }
            let sv = at(l.sv);
            ui.rect(sv.0 - 1.0, sv.1 - 1.0, sv.2 + 2.0, sv.3 + 2.0, t.border);
            if let Some((tex, _)) = &self.sv {
                draw_texture(tex, sv.0, sv.1, WHITE);
            }
            let (mkx, mky) = sv_marker(l.sv, m.hsv.1, m.hsv.2);
            let (mkx, mky) = (ox + mkx as f32, top + mky as f32);
            for (r, c) in [(7.0, BLACK), (6.0, WHITE), (5.0, BLACK)] {
                draw_circle_lines(mkx, mky, r, 1.0, c);
            }

            // Hue strip.
            if self.hue.is_none() {
                let mut buf = Vec::new();
                fill_hue(&mut buf, l.hue.2, l.hue.3);
                self.hue = Some(Self::texture(&buf, l.hue.2, l.hue.3));
            }
            let hs = at(l.hue);
            ui.rect(hs.0 - 1.0, hs.1 - 1.0, hs.2 + 2.0, hs.3 + 2.0, t.border);
            if let Some(tex) = &self.hue {
                draw_texture(tex, hs.0, hs.1, WHITE);
            }
            let hy = top + hue_marker(l.hue, m.hsv.0) as f32;
            draw_rectangle_lines(hs.0 - 3.0, hy - 3.0, hs.2 + 6.0, 7.0, 2.0, BLACK);
            draw_rectangle_lines(hs.0 - 2.0, hy - 2.0, hs.2 + 4.0, 5.0, 1.0, WHITE);

            // Swatches.
            let lab = at(l.orig_label);
            ui.text("Original", lab.0, lab.1 + lab.3 / 2.0, 14.0, t.text);
            let o = at(l.orig);
            ui.rect(o.0, o.1, o.2, o.3, col(m.orig));
            ui.frame(
                o.0,
                o.1,
                o.2,
                o.3,
                0.5,
                if hit == Hit::Orig { t.accent } else { t.border },
            );
            let lab = at(l.new_label);
            ui.text("Nova", lab.0, lab.1 + lab.3 / 2.0, 14.0, t.text);
            let n = at(l.new);
            ui.rect(n.0, n.1, n.2, n.3, col(m.rgb));
            ui.frame(n.0, n.1, n.2, n.3, 0.5, t.border);

            // Numeric read-outs.
            for (i, name) in ["Vermelho:", "Verde:", "Azul:"].iter().enumerate() {
                let lb = at(l.row_labels[i]);
                ui.text(name, lb.0, lb.1 + lb.3 / 2.0, 14.0, t.text);
                let v = at(l.row_vals[i]);
                ui.rect(v.0, v.1, v.2, v.3, t.panel);
                ui.frame(
                    v.0,
                    v.1,
                    v.2,
                    v.3,
                    0.5,
                    if hit == Hit::Row(i) {
                        t.accent
                    } else {
                        t.border
                    },
                );
                ui.text_c(
                    &m.rgb[i].to_string(),
                    v.0 + v.2 / 2.0,
                    v.1 + v.3 / 2.0,
                    14.0,
                    t.text,
                );
            }

            // Text boxes with copy buttons.
            let texts = m.texts();
            for (i, name) in ["RGB:", "Dec:", "Hex:"].iter().enumerate() {
                let lb = at(l.text_labels[i]);
                ui.text(name, lb.0, lb.1 + lb.3 / 2.0, 14.0, t.text);
                let b = at(l.text_boxes[i]);
                ui.rect(b.0, b.1, b.2, b.3, t.panel);
                ui.frame(b.0, b.1, b.2, b.3, 0.5, t.border);
                ui.text(&texts[i], b.0 + 8.0, b.1 + b.3 / 2.0, 15.0, t.text);
                let c = at(l.copy[i]);
                let label = match self.copied {
                    Some((j, at)) if j == i && at.elapsed().as_millis() < COPIED_MS => "Copiado!",
                    _ => "Copiar",
                };
                if ui.button(c.0, c.1, c.2, c.3, label, false) {
                    match crate::win::clipboard_set_text(&texts[i]) {
                        Ok(()) => self.copied = Some((i, Instant::now())),
                        Err(e) => ui.toast(e, true),
                    }
                }
            }
            let a = at(l.again);
            if ui.button(a.0, a.1, a.2, a.3, "Selecionar outra cor", true) {
                self.phase = Phase::Pick;
            }
            let c = at(l.close);
            if ui.button(c.0, c.1, c.2, c.3, "Fechar", false) {
                keep = false;
            }
            self.model = Some(m);
            keep
        }
    }

    impl Tool for Picker {
        fn frame(&mut self, ui: &mut Ui, bd: &Backdrop) -> bool {
            match self.phase {
                Phase::Pick => match self.pick(ui, bd) {
                    None => true,
                    Some(None) => {
                        self.model.is_some() && {
                            self.phase = Phase::Dialog;
                            true
                        }
                    }
                    Some(Some(c)) => {
                        self.last = Some(c);
                        let text = match self.cfg.after_pick {
                            1 => Some(format!("#{}", format_hex(c))),
                            2 => Some(format_rgb(c)),
                            _ => None,
                        };
                        if let Some(text) = text {
                            match crate::win::clipboard_set_text(&text) {
                                Ok(()) => {
                                    ui.toast("Cor copiada", false);
                                    return false;
                                }
                                Err(e) => ui.toast(e, true),
                            }
                        }
                        self.model = Some(Model::new(c));
                        self.phase = Phase::Dialog;
                        true
                    }
                },
                Phase::Dialog => self.dialog(ui, bd),
            }
        }

        fn cursor(&self) -> crate::win::Cursor {
            match self.phase {
                Phase::Pick => crate::win::Cursor::Cross,
                Phase::Dialog => crate::win::Cursor::Arrow,
            }
        }

        fn save(&self, settings: &mut Settings) {
            if let Some(c) = self.last {
                settings.picker.last = c;
            }
        }
    }
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowRect};

    #[test]
    fn hsv_known_values() {
        assert_eq!(rgb_to_hsv(255, 0, 0), (0.0, 1.0, 1.0));
        assert_eq!(rgb_to_hsv(0, 255, 0), (120.0, 1.0, 1.0));
        assert_eq!(rgb_to_hsv(0, 0, 255), (240.0, 1.0, 1.0));
        assert_eq!(rgb_to_hsv(255, 255, 0), (60.0, 1.0, 1.0));
        assert_eq!(rgb_to_hsv(255, 0, 255), (300.0, 1.0, 1.0));
        assert_eq!(rgb_to_hsv(0, 0, 0), (0.0, 0.0, 0.0));
        assert_eq!(rgb_to_hsv(255, 255, 255), (0.0, 0.0, 1.0));
        assert_eq!(rgb_to_hsv(26, 26, 26), (0.0, 0.0, 26.0 / 255.0));
        assert_eq!(hsv_to_rgb(0.0, 1.0, 1.0), [255, 0, 0]);
        assert_eq!(hsv_to_rgb(360.0, 1.0, 1.0), [255, 0, 0]);
        assert_eq!(hsv_to_rgb(-60.0, 1.0, 1.0), [255, 0, 255]);
        assert_eq!(hsv_to_rgb(120.0, 1.0, 1.0), [0, 255, 0]);
        assert_eq!(hsv_to_rgb(240.0, 1.0, 0.5), [0, 0, 128]);
        assert_eq!(hsv_to_rgb(200.0, 0.0, 0.5), [128, 128, 128]);
        assert_eq!(hsv_to_rgb(10.0, 5.0, 2.0), hsv_to_rgb(10.0, 1.0, 1.0));
    }

    #[test]
    fn hsv_round_trip_on_grid() {
        let vals: Vec<u8> = (0..17).map(|i| (i * 16).min(255) as u8).collect();
        for &r in &vals {
            for &g in &vals {
                for &b in &vals {
                    let (h, s, v) = rgb_to_hsv(r, g, b);
                    let o = hsv_to_rgb(h, s, v);
                    for (a, c) in [r, g, b].iter().zip(o.iter()) {
                        assert!((*a as i32 - *c as i32).abs() <= 1, "{r},{g},{b} -> {o:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn formatting_and_parsing() {
        let c = [26, 26, 26];
        assert_eq!(format_rgb(c), "26,26,26");
        assert_eq!(format_dec(c), "1710618");
        assert_eq!(format_hex(c), "1A1A1A");
        assert_eq!(format_hex([255, 0, 171]), "FF00AB");
        assert_eq!(format_dec([255, 255, 255]), "16777215");
        assert_eq!(loupe_text(c), "RGB(26,26,26)  #1A1A1A");
        assert_eq!(parse_hex("1A1A1A"), Some(c));
        assert_eq!(parse_hex("#1a1a1a"), Some(c));
        assert_eq!(parse_hex("  #FFF "), Some([255, 255, 255]));
        assert_eq!(parse_hex("abc"), Some([170, 187, 204]));
        assert_eq!(parse_hex("#12"), None);
        assert_eq!(parse_hex("12345"), None);
        assert_eq!(parse_hex("1234567"), None);
        assert_eq!(parse_hex("GGGGGG"), None);
        assert_eq!(parse_hex("+12345"), None);
        assert_eq!(parse_hex(""), None);
        assert_eq!(parse_hex("##123456"), None);
        for c in [[0, 0, 0], [1, 2, 3], [255, 128, 7]] {
            assert_eq!(parse_hex(&format_hex(c)), Some(c));
            assert_eq!(parse_hex(&format!("#{}", format_hex(c))), Some(c));
        }
    }

    #[test]
    fn loupe_placement() {
        let b = (0, 0, 1920, 1080);
        let s = (200, 148);
        assert_eq!(loupe_origin((100, 100), s, b), (124, 124));
        assert_eq!(loupe_origin((1800, 100), s, b), (1576, 124));
        assert_eq!(loupe_origin((100, 1000), s, b), (124, 828));
        assert_eq!(loupe_origin((1900, 1070), s, b), (1676, 898));
        let nb = (-1920, 0, 3840, 1080);
        assert_eq!(loupe_origin((-1900, 10), s, nb), (-1876, 34));
        assert_eq!(loupe_origin((10, 10), (5000, 5000), b), (0, 0));
    }

    #[test]
    fn sample_grid_clamps_at_edges() {
        let mut s = Shot::new(4, 3);
        for y in 0..3u32 {
            for x in 0..4u32 {
                let o = ((y * 4 + x) * 4) as usize;
                s.rgba[o..o + 4].copy_from_slice(&[x as u8 * 10, y as u8 * 10, 7, 255]);
            }
        }
        let g = sample_grid(&s, 1, 1, 3);
        assert_eq!(g.len(), 9);
        assert_eq!(g[0], [0, 0, 7]);
        assert_eq!(g[4], [10, 10, 7]);
        assert_eq!(g[8], [20, 20, 7]);
        let g = sample_grid(&s, 0, 0, 3);
        assert_eq!(
            g,
            vec![
                [0, 0, 7],
                [0, 0, 7],
                [10, 0, 7],
                [0, 0, 7],
                [0, 0, 7],
                [10, 0, 7],
                [0, 10, 7],
                [0, 10, 7],
                [10, 10, 7]
            ]
        );
        let g = sample_grid(&s, 100, 100, 3);
        assert!(g.iter().all(|p| *p == [30, 20, 7]));
        assert_eq!(sample_grid(&s, 2, 1, 1), vec![[20, 10, 7]]);
        assert_eq!(sample_grid(&Shot::default(), 0, 0, 2), vec![[0, 0, 0]; 4]);
        // The centre cell of the 9x9 loupe is the pixel under the cursor.
        assert_eq!(sample_grid(&s, 2, 1, 9)[40], [20, 10, 7]);
    }

    #[test]
    fn config_sanitize_and_defaults() {
        let d = PickerConfig::default();
        assert_eq!((d.after_pick, d.last), (0, [0, 0, 0]));
        let mut c = PickerConfig {
            after_pick: 9,
            last: [1, 2, 3],
            ..PickerConfig::default()
        };
        c.sanitize();
        assert_eq!((c.after_pick, c.last), (0, [1, 2, 3]));
        c.after_pick = 2;
        c.sanitize();
        assert_eq!(c.after_pick, 2);
        let j: PickerConfig = serde_json::from_str(r#"{"after_pick":1}"#).unwrap();
        assert_eq!((j.after_pick, j.last), (1, [0, 0, 0]));
    }

    #[test]
    fn model_keeps_hue_for_greys_and_black() {
        let mut m = Model::new([255, 0, 0]);
        m.set_hue(200.0);
        m.set_sv(0.0, 0.5);
        assert_eq!(m.rgb, [128, 128, 128]);
        m.set_sv(1.0, 1.0);
        assert_eq!(m.rgb, hsv_to_rgb(200.0, 1.0, 1.0));
        // Dragging to black and wheeling back keeps the hue.
        m.set_sv(1.0, 0.0);
        assert_eq!(m.rgb, [0, 0, 0]);
        m.adjust(2, 100);
        assert_eq!(m.rgb, [0, 0, 100]);
        // Grey keeps hue when a channel is adjusted to equality.
        let mut g = Model::new([10, 10, 10]);
        g.set_hue(90.0);
        g.adjust(0, 0);
        assert_eq!(g.hsv.0, 90.0);
        assert_eq!(g.rgb, [10, 10, 10]);
        g.adjust(0, 300);
        assert_eq!(g.rgb, [255, 10, 10]);
        g.adjust(1, -300);
        assert_eq!(g.rgb, [255, 0, 10]);
        assert_eq!(g.orig, [10, 10, 10]);
        let t = Model::new([26, 26, 26]).texts();
        assert_eq!(
            t,
            ["26,26,26".to_string(), "1710618".into(), "1A1A1A".into()]
        );
    }

    #[cfg(windows)]
    #[test]
    fn dialog_geometry() {
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let l = layout(scale);
            let all: Vec<Rect> = [l.sv, l.hue, l.orig, l.new, l.again, l.close]
                .into_iter()
                .chain(l.rows)
                .chain(l.text_boxes)
                .chain(l.copy)
                .collect();
            for (i, a) in all.iter().enumerate() {
                assert!(a.2 > 0 && a.3 > 0);
                assert!(a.0 >= 0 && a.1 >= 0 && a.0 + a.2 <= l.client.0 && a.1 + a.3 <= l.client.1);
                for b in &all[i + 1..] {
                    assert!(!intersects(*a, *b), "{a:?} overlaps {b:?} at {scale}");
                }
            }
            // The SV square stays a square: dragging maps corners exactly.
            assert_eq!(sv_from_point(l.sv, l.sv.0, l.sv.1), (0.0, 1.0));
            assert_eq!(
                sv_from_point(l.sv, l.sv.0 + l.sv.2 - 1, l.sv.1 + l.sv.3 - 1),
                (1.0, 0.0)
            );
            assert_eq!(sv_from_point(l.sv, -50, 9999), (0.0, 0.0));
        }
        let l = layout(1.0);
        assert_eq!(l.client, (400, 356));
        assert_eq!(hit_test(&l, 20, 20), Hit::Sv);
        assert_eq!(hit_test(&l, 230, 100), Hit::Hue);
        assert_eq!(hit_test(&l, 300, 40), Hit::Orig);
        assert_eq!(hit_test(&l, 300, 100), Hit::None);
        assert_eq!(hit_test(&l, 300, 160), Hit::Row(1));
        assert_eq!(hit_test(&l, 350, 240), Hit::Copy(0));
        assert_eq!(hit_test(&l, 350, 300), Hit::Copy(2));
        assert_eq!(hit_test(&l, 50, 330), Hit::Again);
        assert_eq!(hit_test(&l, 350, 330), Hit::Close);
        assert_eq!(hit_test(&l, 2, 2), Hit::None);
        // Hue strip: top = 0, bottom ~ 360, marker round trip.
        assert_eq!(hue_from_point(l.hue, l.hue.1), 0.0);
        assert_eq!(hue_from_point(l.hue, 10_000), 359.99);
        assert_eq!(hue_marker(l.hue, 0.0), l.hue.1);
        assert_eq!(hue_marker(l.hue, 359.99), l.hue.1 + l.hue.3 - 1);
        let y = l.hue.1 + 100;
        assert_eq!(hue_marker(l.hue, hue_from_point(l.hue, y)), y);
        assert_eq!(sv_marker(l.sv, 0.0, 1.0), (l.sv.0, l.sv.1));
        assert_eq!(sv_marker(l.sv, 1.0, 0.0), (l.sv.0 + 199, l.sv.1 + 199));
    }

    #[cfg(windows)]
    #[test]
    fn title_strip_hits_and_content_offset() {
        for scale in [1.0f32, 1.5, 2.0] {
            let l = layout(scale);
            for b in [l.min_btn, l.close_btn] {
                assert!(b.0 >= 0 && b.0 + b.2 <= l.client.0 && b.1 + b.3 <= l.title_h);
            }
            assert!(!intersects(l.min_btn, l.close_btn));
        }
        let l = layout(1.0);
        assert_eq!(l.title_h, 22);
        assert_eq!(hit_window(&l, l.min_btn.0 + 2, 5), Hit::Minimize);
        assert_eq!(hit_window(&l, l.close_btn.0 + 2, 5), Hit::CloseBox);
        // The rest of the strip drags the window and hits nothing.
        assert_eq!(hit_window(&l, 100, 5), Hit::None);
        // Content is offset by the strip.
        assert_eq!(hit_window(&l, 20, 22 + 20), Hit::Sv);
        assert_eq!(hit_window(&l, 350, 22 + 330), Hit::Close);
        assert_eq!(hit_window(&l, 20, 5), Hit::None);
    }

    #[test]
    fn gradient_buffers() {
        let mut b = Vec::new();
        fill_sv(&mut b, 5, 4, 0.0);
        assert_eq!(b.len(), 20);
        assert_eq!(b[0], 0xFFFFFF); // top-left: white
        assert_eq!(b[4], 0xFF0000); // top-right: pure hue
        assert_eq!(b[15], 0x000000); // bottom-left: black
        assert_eq!(b[19], 0x000000); // bottom-right: black
        fill_hue(&mut b, 3, 6);
        assert_eq!(b.len(), 18);
        assert_eq!(b[0], 0xFF0000);
        assert_eq!(b[0], b[2]);
        assert_eq!(b[3 * 3], 0x00FFFF); // half way = cyan
    }

    #[cfg(windows)]
    fn windows_of_class(class: &str) -> Vec<RECT> {
        struct Ctx(Vec<u16>, Vec<RECT>);
        unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> i32 {
            let ctx = &mut *(lp as *mut Ctx);
            let mut buf = [0u16; 128];
            let n = GetClassNameW(h, buf.as_mut_ptr(), 128) as usize;
            if buf[..n] == ctx.0[..] {
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(h, &mut r);
                ctx.1.push(r);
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
    fn pick_surface_window_exists_then_goes_away() {
        crate::win::init_dpi();
        let v = crate::win::virtual_screen();
        let h = start(PickerConfig::default()).expect("picker must start");
        std::thread::sleep(Duration::from_millis(300));
        assert!(h.is_running());
        let w = windows_of_class("ZashPickerShot");
        assert_eq!(w.len(), 1);
        let r = w[0];
        assert_eq!(
            (r.left, r.top, r.right - r.left, r.bottom - r.top),
            (v.0, v.1, v.2, v.3)
        );
        assert_eq!(h.last_color(), None);
        h.stop();
        h.stop();
        drop(h);
        assert!(windows_of_class("ZashPickerShot").is_empty());
        assert!(windows_of_class("ZashPickerDialog").is_empty());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "activates a topmost dialog (steals focus); run with --ignored"]
    fn dialog_window_has_expected_size_and_closes_on_stop() {
        crate::win::init_dpi();
        let stop = AtomicBool::new(false);
        let last: Last = Arc::new(Mutex::new(None));
        std::thread::scope(|s| {
            let t = s.spawn(|| run_dialog(Model::new([26, 26, 26]), &stop, &last, true));
            let t0 = Instant::now();
            let mut w = Vec::new();
            while w.is_empty() && t0.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(20));
                w = windows_of_class("ZashPickerDialog");
            }
            assert_eq!(w.len(), 1);
            let (ow, oh) = (w[0].right - w[0].left, w[0].bottom - w[0].top);
            assert!(
                (400..=700).contains(&ow) && (360..=700).contains(&oh),
                "{ow}x{oh}"
            );
            stop.store(true, Ordering::SeqCst);
            let (end, m) = t.join().unwrap().unwrap();
            assert!(matches!(end, DlgEnd::Stopped));
            assert_eq!(m.rgb, [26, 26, 26]);
        });
        assert!(windows_of_class("ZashPickerDialog").is_empty());
        assert_eq!(*last.lock().unwrap(), Some([26, 26, 26]));
    }
}
