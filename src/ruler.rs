//! Screen Ruler: a borderless, topmost, draggable on-screen ruler (px / cm / in) living in its
//! own native Win32 window on its own thread. It does not depend on the main toolbar window.

use crate::win;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type Rect4 = (i32, i32, i32, i32); // x, y, w, h

/// Cross-axis size of the ruler (its "thickness").
const THICK: i32 = 100;
const MIN_LEN: i32 = 50;
const MAX_LEN: i32 = 8000;
/// Resize grips at both short ends.
const GRIP: i32 = 6;
/// Toolbar button size, gap and width of the centred size label (along the long axis).
const BTN: i32 = 22;
const GAP: i32 = 2;
const SLOT: i32 = BTN + GAP;
const LABEL_W: i32 = 90;
/// Key auto-repeat of the keyboard nudging.
const REPEAT_DELAY_MS: u64 = 350;
const REPEAT_RATE_MS: u64 = 40;
const CLASS: &str = "ZashRuler";

// ------------------------------------------------------------------ config

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulerConfig {
    /// Length along the long axis in pixels (50..=8000).
    pub length: i32,
    pub vertical: bool,
    /// 0 = px, 1 = cm, 2 = in.
    pub unit: u8,
    /// Colour preset 0..=3.
    pub color: u8,
    /// Layered window alpha 170 instead of 255.
    pub translucent: bool,
}

impl Default for RulerConfig {
    fn default() -> Self {
        RulerConfig {
            length: 500,
            vertical: false,
            unit: 0,
            color: 0,
            translucent: false,
        }
    }
}

impl RulerConfig {
    pub fn sanitize(&mut self) {
        self.length = self.length.clamp(MIN_LEN, MAX_LEN);
        self.unit = self.unit.min(2);
        self.color = self.color.min(3);
    }
}

// ------------------------------------------------------------------ pure helpers

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tick {
    /// Offset along the long axis in pixels.
    pub pos: i32,
    /// Tick length in pixels.
    pub len: i32,
    pub label: Option<String>,
}

/// Tick marks for a ruler of `length` pixels (positions `0..length`).
/// px: every 5 px (4), 10 px (8), 50 px (14 + number). cm: every mm / 5 mm / cm.
/// in: every 1/16, 1/8, 1/4, 1/2 and whole inch.
pub fn tick_marks(length: i32, unit: u8, dpi: u32) -> Vec<Tick> {
    let dpi = dpi.max(1) as f64;
    let mut out = Vec::new();
    match unit {
        1 => {
            let mut k = 0i32;
            loop {
                let pos = (k as f64 * dpi / 25.4).round() as i32;
                if pos >= length {
                    break;
                }
                let (len, label) = if k % 10 == 0 {
                    (14, Some((k / 10).to_string()))
                } else if k % 5 == 0 {
                    (8, None)
                } else {
                    (4, None)
                };
                out.push(Tick { pos, len, label });
                k += 1;
            }
        }
        2 => {
            let mut k = 0i32;
            loop {
                let pos = (k as f64 * dpi / 16.0).round() as i32;
                if pos >= length {
                    break;
                }
                let (len, label) = if k % 16 == 0 {
                    (14, Some((k / 16).to_string()))
                } else if k % 8 == 0 {
                    (10, None)
                } else if k % 4 == 0 {
                    (8, None)
                } else if k % 2 == 0 {
                    (6, None)
                } else {
                    (4, None)
                };
                out.push(Tick { pos, len, label });
                k += 1;
            }
        }
        _ => {
            let mut pos = 0;
            while pos < length {
                let (len, label) = if pos % 50 == 0 {
                    (14, Some(pos.to_string()))
                } else if pos % 10 == 0 {
                    (8, None)
                } else {
                    (4, None)
                };
                out.push(Tick { pos, len, label });
                pos += 5;
            }
        }
    }
    out
}

pub fn unit_suffix(unit: u8) -> &'static str {
    match unit {
        1 => "cm",
        2 => "in",
        _ => "px",
    }
}

/// A pixel length converted to the display unit as text (`500`, `13.23`, `5.21`).
fn fmt_len(px: i32, unit: u8, dpi: u32) -> String {
    let dpi = dpi.max(1) as f64;
    match unit {
        1 => format!("{:.2}", px as f64 * 2.54 / dpi),
        2 => format!("{:.2}", px as f64 / dpi),
        _ => px.to_string(),
    }
}

/// `W=500 px`, `H=13.23 cm`, `W=5.21 in`.
pub fn format_size(vertical: bool, length: i32, unit: u8, dpi: u32) -> String {
    format!(
        "{}={} {}",
        if vertical { 'H' } else { 'W' },
        fmt_len(length, unit, dpi),
        unit_suffix(unit)
    )
}

/// Clipboard text of the whole window size: `500 x 100 px`, `13.23 x 2.65 cm`.
pub fn size_text(w: i32, h: i32, unit: u8, dpi: u32) -> String {
    format!(
        "{} x {} {}",
        fmt_len(w, unit, dpi),
        fmt_len(h, unit, dpi),
        unit_suffix(unit)
    )
}

fn clamp_into(r: Rect4, b: Rect4) -> Rect4 {
    let (x, y, w, h) = r;
    let w = w.min(b.2);
    let h = h.min(b.3);
    (
        x.clamp(b.0, b.0 + b.2 - w),
        y.clamp(b.1, b.1 + b.3 - h),
        w,
        h,
    )
}

/// Swap width and height around the window centre, clamped to `bounds`.
pub fn toggle_orientation_in(rect: Rect4, bounds: Rect4) -> Rect4 {
    let (x, y, w, h) = rect;
    let (cx, cy) = (x + w / 2, y + h / 2);
    let (nw, nh) = (h.min(bounds.2), w.min(bounds.3));
    clamp_into((cx - nw / 2, cy - nh / 2, nw, nh), bounds)
}

/// [`toggle_orientation_in`] against the virtual screen.
pub fn toggle_orientation(rect: Rect4) -> Rect4 {
    toggle_orientation_in(rect, win::virtual_screen())
}

/// Move a window rectangle by (dx, dy), keeping it inside `bounds`.
pub fn nudge(rect: Rect4, dx: i32, dy: i32, bounds: Rect4) -> Rect4 {
    clamp_into((rect.0 + dx, rect.1 + dy, rect.2, rect.3), bounds)
}

/// Change the long axis by `delta` (start edge fixed), length within 50..=bounds.
pub fn resize_long(rect: Rect4, vertical: bool, delta: i32, bounds: Rect4) -> Rect4 {
    let (x, y, w, h) = rect;
    let max = if vertical { bounds.3 } else { bounds.2 }.max(MIN_LEN);
    let len = ((if vertical { h } else { w }) + delta).clamp(MIN_LEN, max);
    let r = if vertical {
        (x, y, w, len)
    } else {
        (x, y, len, h)
    };
    clamp_into(r, bounds)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Close,
    CopySize,
    Unit,
    Color,
    Translucent,
    Orientation,
    GripStart,
    GripEnd,
    Body,
}

/// Toolbar geometry along the long axis: `(button, start)` of each visible button (each `BTN`
/// long) and the optional `(start, extent)` of the size label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub buttons: Vec<(Hit, i32)>,
    pub label: Option<(i32, i32)>,
}

/// Visual order of the buttons.
const ORDER: [Hit; 6] = [
    Hit::Orientation,
    Hit::Unit,
    Hit::Color,
    Hit::Translucent,
    Hit::CopySize,
    Hit::Close,
];
/// Buttons are kept in this order when the ruler is too short for all of them.
const PRIORITY: [Hit; 6] = [
    Hit::Close,
    Hit::Orientation,
    Hit::CopySize,
    Hit::Unit,
    Hit::Translucent,
    Hit::Color,
];

pub fn layout(len: i32) -> Layout {
    let avail = len - 2 * GRIP - 8;
    if avail >= 6 * SLOT + LABEL_W {
        let ls = (len - LABEL_W) / 2;
        let mut buttons = Vec::with_capacity(6);
        for (k, b) in ORDER[..3].iter().enumerate() {
            buttons.push((*b, ls - (3 - k as i32) * SLOT));
        }
        for (k, b) in ORDER[3..].iter().enumerate() {
            buttons.push((*b, ls + LABEL_W + GAP + k as i32 * SLOT));
        }
        return Layout {
            buttons,
            label: Some((ls, LABEL_W)),
        };
    }
    let n = (((avail + GAP) / SLOT).max(1) as usize).min(6);
    let kept: Vec<Hit> = ORDER
        .iter()
        .copied()
        .filter(|b| PRIORITY[..n].contains(b))
        .collect();
    let total = n as i32 * SLOT - GAP;
    let start = (len - total) / 2;
    Layout {
        buttons: kept
            .into_iter()
            .enumerate()
            .map(|(i, b)| (b, start + i as i32 * SLOT))
            .collect(),
        label: None,
    }
}

/// What lies under client point (x, y) of a ruler of client size w x h.
pub fn hit_test(x: i32, y: i32, w: i32, h: i32, vertical: bool) -> Hit {
    let (long, cross, len, thick) = if vertical { (y, x, h, w) } else { (x, y, w, h) };
    if long < GRIP {
        return Hit::GripStart;
    }
    if long >= len - GRIP {
        return Hit::GripEnd;
    }
    let c0 = (thick - BTN) / 2;
    if cross >= c0 && cross < c0 + BTN {
        for (b, s) in layout(len).buttons {
            if long >= s && long < s + BTN {
                return b;
            }
        }
    }
    Hit::Body
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub bg: [u8; 3],
    pub ink: [u8; 3],
    pub border: [u8; 3],
}

pub fn palette(color: u8) -> Palette {
    match color {
        1 => Palette {
            bg: [255, 243, 176],
            ink: [64, 52, 16],
            border: [70, 60, 20],
        },
        2 => Palette {
            bg: [205, 228, 252],
            ink: [20, 50, 90],
            border: [40, 70, 110],
        },
        3 => Palette {
            bg: [45, 45, 48],
            ink: [235, 235, 235],
            border: [170, 170, 170],
        },
        _ => Palette {
            bg: [255, 255, 255],
            ink: [50, 50, 50],
            border: [40, 40, 40],
        },
    }
}

/// Linear blend `a + (b - a) * t`.
pub fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let f = |i: usize| {
        (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [f(0), f(1), f(2)]
}

/// Auto-repeat gate for a polled key: fires on press, then after a delay at a fixed rate.
#[derive(Clone, Copy, Debug, Default)]
pub struct Repeater {
    since: Option<u64>,
    last: u64,
}

impl Repeater {
    pub fn step(&mut self, down: bool, now_ms: u64) -> bool {
        if !down {
            self.since = None;
            return false;
        }
        match self.since {
            None => {
                self.since = Some(now_ms);
                self.last = now_ms;
                true
            }
            Some(s) => {
                if now_ms - s >= REPEAT_DELAY_MS && now_ms - self.last >= REPEAT_RATE_MS {
                    self.last = now_ms;
                    true
                } else {
                    false
                }
            }
        }
    }
}

// ------------------------------------------------------------------ public handle

pub struct RulerHandle {
    join: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<RulerConfig>>,
}

impl RulerHandle {
    pub fn is_running(&self) -> bool {
        self.join.as_ref().map_or(false, |j| !j.is_finished())
    }

    /// Ask the ruler thread to close its window and exit (idempotent).
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Live state of the ruler (valid after the window is closed too).
    pub fn config(&self) -> RulerConfig {
        *self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for RulerHandle {
    fn drop(&mut self) {
        self.stop();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

pub fn start(mut cfg: RulerConfig) -> Result<RulerHandle, String> {
    cfg.sanitize();
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Mutex::new(cfg));
    let (tx, rx) = mpsc::channel();
    let (s2, sh2) = (stop.clone(), shared.clone());
    let join = std::thread::Builder::new()
        .name("zash-ruler".into())
        .spawn(move || run(cfg, sh2, s2, tx))
        .map_err(|e| format!("Não foi possível iniciar a régua: {e}"))?;
    let handle = RulerHandle {
        join: Some(join),
        stop,
        shared,
    };
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("A régua não respondeu ao iniciar".into()),
    }
}

// ------------------------------------------------------------------ window thread state

#[derive(Clone, Copy)]
struct St {
    cfg: RulerConfig,
    dpi: u32,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    /// Temporary label text feedback after "copy size" (until, ok).
    flash: Option<(Instant, bool)>,
    closed: bool,
    font_small: HFONT,
    font_bold: HFONT,
    font_vert: HFONT,
}

thread_local! {
    static ST: Cell<St> = Cell::new(St {
        cfg: RulerConfig { length: 500, vertical: false, unit: 0, color: 0, translucent: false },
        dpi: 96,
        hover: None,
        pressed: None,
        flash: None,
        closed: false,
        font_small: std::ptr::null_mut(),
        font_bold: std::ptr::null_mut(),
        font_vert: std::ptr::null_mut(),
    });
    static SHARED: RefCell<Option<Arc<Mutex<RulerConfig>>>> = const { RefCell::new(None) };
}

fn st() -> St {
    ST.with(|c| c.get())
}

fn upd(f: impl FnOnce(&mut St)) {
    ST.with(|c| {
        let mut s = c.get();
        f(&mut s);
        c.set(s);
    });
}

fn publish() {
    let cfg = st().cfg;
    let arc = SHARED.with(|s| s.borrow().clone());
    if let Some(a) = arc {
        *a.lock().unwrap_or_else(|e| e.into_inner()) = cfg;
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(c: [u8; 3]) -> u32 {
    c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16
}

fn system_dpi() -> u32 {
    // SAFETY: the screen DC is acquired and released within this block.
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return 96;
        }
        let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32);
        ReleaseDC(std::ptr::null_mut(), dc);
        if dpi > 0 {
            dpi as u32
        } else {
            96
        }
    }
}

fn make_font(px: i32, bold: bool, escapement: i32) -> HFONT {
    let face = wide("Segoe UI");
    // SAFETY: `face` is NUL terminated and outlives the call.
    unsafe {
        CreateFontW(
            -px,
            0,
            escapement,
            escapement,
            if bold {
                FW_BOLD as i32
            } else {
                FW_NORMAL as i32
            },
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    }
}

fn point_i16(lp: LPARAM) -> (i32, i32) {
    let v = lp as u32;
    ((v & 0xFFFF) as i16 as i32, (v >> 16) as i16 as i32)
}

fn window_rect(hwnd: HWND) -> Rect4 {
    // SAFETY: RECT is plain data filled by the call.
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut r);
        (r.left, r.top, r.right - r.left, r.bottom - r.top)
    }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    // SAFETY: RECT is plain data filled by the call.
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        (r.right, r.bottom)
    }
}

fn set_rect(hwnd: HWND, r: Rect4) {
    // SAFETY: plain window move/size on our own window.
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            r.0,
            r.1,
            r.2,
            r.3,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn invalidate(hwnd: HWND) {
    // SAFETY: invalidates our own window.
    unsafe {
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

fn apply_alpha(hwnd: HWND, translucent: bool) {
    // SAFETY: our own layered window.
    unsafe {
        SetLayeredWindowAttributes(hwnd, 0, if translucent { 170 } else { 255 }, LWA_ALPHA);
    }
}

// ------------------------------------------------------------------ painting

struct Pen(HPEN);
impl Drop for Pen {
    fn drop(&mut self) {
        // SAFETY: the pen was created by `CreatePen` and is no longer selected.
        unsafe {
            DeleteObject(self.0);
        }
    }
}

fn line(dc: HDC, x1: i32, y1: i32, x2: i32, y2: i32) {
    // SAFETY: drawing on a valid memory DC.
    unsafe {
        MoveToEx(dc, x1, y1, std::ptr::null_mut());
        LineTo(dc, x2, y2);
    }
}

fn fill(dc: HDC, r: RECT, color: [u8; 3]) {
    // SAFETY: temporary brush created and deleted here.
    unsafe {
        let b = CreateSolidBrush(rgb(color));
        FillRect(dc, &r, b);
        DeleteObject(b);
    }
}

fn frame(dc: HDC, r: RECT, color: [u8; 3]) {
    // SAFETY: temporary brush created and deleted here.
    unsafe {
        let b = CreateSolidBrush(rgb(color));
        FrameRect(dc, &r, b);
        DeleteObject(b);
    }
}

fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

fn text_size(dc: HDC, s: &str) -> (i32, i32) {
    let w: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: slice pointer/length are valid; SIZE is plain data.
    unsafe {
        let mut sz = std::mem::zeroed();
        GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut sz);
        (sz.cx, sz.cy)
    }
}

fn text_at(dc: HDC, x: i32, y: i32, s: &str) {
    let w: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: slice pointer/length are valid.
    unsafe {
        TextOutW(dc, x, y, w.as_ptr(), w.len() as i32);
    }
}

fn text_centered(dc: HDC, s: &str, mut r: RECT) {
    let w: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: slice pointer/length are valid.
    unsafe {
        DrawTextW(
            dc,
            w.as_ptr(),
            w.len() as i32,
            &mut r,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

fn render(dc: HDC, w: i32, h: i32, s: &St) {
    let pal = palette(s.cfg.color);
    let vertical = s.cfg.vertical;
    let (len, thick) = if vertical { (h, w) } else { (w, h) };
    // SAFETY: all GDI objects are created, selected and released inside this function;
    // `dc` is a valid memory DC of size w x h.
    unsafe {
        fill(dc, rc(0, 0, w, h), pal.bg);
        let ink = Pen(CreatePen(PS_SOLID, 1, rgb(pal.ink)));
        let old_pen = SelectObject(dc, ink.0);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, rgb(pal.ink));
        let old_font = SelectObject(dc, s.font_small);

        // Ticks and numbers on both long edges.
        for t in tick_marks(len, s.cfg.unit, s.dpi) {
            if vertical {
                line(dc, 1, t.pos, 1 + t.len, t.pos);
                line(dc, w - 1, t.pos, w - 1 - t.len, t.pos);
            } else {
                line(dc, t.pos, 1, t.pos, 1 + t.len);
                line(dc, t.pos, h - 1, t.pos, h - 1 - t.len);
            }
            if let Some(label) = &t.label {
                let (tw, th) = text_size(dc, label);
                if vertical {
                    let y = (t.pos - th / 2).max(1);
                    text_at(dc, 1 + 14 + 3, y, label);
                    text_at(dc, w - 1 - 14 - 3 - tw, y, label);
                } else {
                    let x = if t.pos == 0 { 3 } else { t.pos - tw / 2 };
                    text_at(dc, x, 1 + 14 + 2, label);
                    text_at(dc, x, h - 1 - 14 - 2 - th, label);
                }
            }
        }

        // Toolbar row / column.
        let lay = layout(len);
        let c0 = (thick - BTN) / 2;
        let cell = |start: i32, extent: i32| {
            if vertical {
                rc(c0, start, c0 + BTN, start + extent)
            } else {
                rc(start, c0, start + extent, c0 + BTN)
            }
        };
        for (b, start) in &lay.buttons {
            draw_button(dc, cell(*start, BTN), *b, s, &pal);
        }
        if let Some((ls, extent)) = lay.label {
            let flashing = s.flash.filter(|(t, _)| *t > Instant::now());
            let text = match flashing {
                Some((_, true)) => "Copiado".to_string(),
                Some((_, false)) => "Erro".to_string(),
                None => format_size(vertical, s.cfg.length, s.cfg.unit, s.dpi),
            };
            SetTextColor(dc, rgb(pal.ink));
            if vertical {
                SelectObject(dc, s.font_vert);
                let (tw, th) = text_size(dc, &text);
                // Text runs bottom-to-top: the anchor is its bottom-left corner.
                text_at(dc, w / 2 + th / 2, ls + extent / 2 + tw / 2, &text);
            } else {
                SelectObject(dc, s.font_bold);
                text_centered(dc, &text, cell(ls, extent));
            }
        }

        SelectObject(dc, old_font);
        SelectObject(dc, old_pen);
        frame(dc, rc(0, 0, w, h), pal.border);
    }
}

fn draw_button(dc: HDC, r: RECT, kind: Hit, s: &St, pal: &Palette) {
    let hovered = s.hover == Some(kind);
    let bg = mix(pal.bg, pal.ink, if hovered { 0.22 } else { 0.07 });
    let ink = pal.ink;
    fill(dc, r, bg);
    frame(dc, r, mix(pal.bg, pal.ink, 0.45));
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    // SAFETY: drawing on a valid memory DC with objects released below.
    unsafe {
        let pen = Pen(CreatePen(PS_SOLID, 1, rgb(ink)));
        let old = SelectObject(dc, pen.0);
        match kind {
            Hit::Orientation => {
                frame(dc, rc(cx - 7, cy - 3, cx + 7, cy + 4), ink);
                frame(dc, rc(cx - 3, cy - 7, cx + 4, cy + 7), ink);
            }
            Hit::Unit => {
                SelectObject(dc, s.font_small);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, rgb(ink));
                text_centered(dc, unit_suffix(s.cfg.unit), r);
            }
            Hit::Color => {
                for i in 0..4 {
                    let (gx, gy) = (cx - 7 + (i % 2) * 8, cy - 7 + (i / 2) * 8);
                    let sw = rc(gx, gy, gx + 6, gy + 6);
                    fill(dc, sw, palette(i as u8).bg);
                    frame(
                        dc,
                        sw,
                        if i as u8 == s.cfg.color {
                            ink
                        } else {
                            mix(pal.bg, ink, 0.45)
                        },
                    );
                }
            }
            Hit::Translucent => {
                let sq = rc(cx - 6, cy - 6, cx + 6, cy + 6);
                frame(dc, sq, ink);
                if s.cfg.translucent {
                    fill(dc, rc(cx - 6, cy - 6, cx, cy + 6), ink);
                } else {
                    line(dc, cx - 6, cy + 5, cx + 6, cy - 7);
                }
            }
            Hit::CopySize => {
                frame(dc, rc(cx - 6, cy - 6, cx + 2, cy + 2), ink);
                frame(dc, rc(cx - 2, cy - 2, cx + 6, cy + 6), ink);
            }
            Hit::Close => {
                line(dc, cx - 5, cy - 5, cx + 6, cy + 6);
                line(dc, cx - 5, cy + 5, cx + 6, cy - 6);
                line(dc, cx - 4, cy - 5, cx + 6, cy + 5);
                line(dc, cx - 4, cy + 5, cx + 6, cy - 5);
            }
            _ => {}
        }
        SelectObject(dc, old);
    }
}

fn paint(hwnd: HWND) {
    // SAFETY: standard BeginPaint/EndPaint pair; the back buffer is released before returning.
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let (w, h) = client_size(hwnd);
        if w > 0 && h > 0 {
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, w, h);
            if !mem.is_null() && !bmp.is_null() {
                let old = SelectObject(mem, bmp);
                render(mem, w, h, &st());
                BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
                SelectObject(mem, old);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
        }
        EndPaint(hwnd, &ps);
    }
}

// ------------------------------------------------------------------ actions

fn perform(hwnd: HWND, hit: Hit) {
    match hit {
        Hit::Close => {
            // SAFETY: destroys our own window from its own thread.
            unsafe {
                DestroyWindow(hwnd);
            }
            return;
        }
        Hit::CopySize => {
            let s = st();
            let (w, h) = client_size(hwnd);
            let ok = win::clipboard_set_text(&size_text(w, h, s.cfg.unit, s.dpi)).is_ok();
            upd(|s| s.flash = Some((Instant::now() + Duration::from_millis(900), ok)));
        }
        Hit::Unit => upd(|s| s.cfg.unit = (s.cfg.unit + 1) % 3),
        Hit::Color => upd(|s| s.cfg.color = (s.cfg.color + 1) % 4),
        Hit::Translucent => {
            upd(|s| s.cfg.translucent = !s.cfg.translucent);
            apply_alpha(hwnd, st().cfg.translucent);
        }
        Hit::Orientation => {
            upd(|s| s.cfg.vertical = !s.cfg.vertical);
            set_rect(hwnd, toggle_orientation(window_rect(hwnd)));
        }
        _ => return,
    }
    publish();
    invalidate(hwnd);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // The window has no non-client area at all (borderless); WS_THICKFRAME only enables sizing.
        WM_NCCALCSIZE => {
            if wp != 0 {
                return 0;
            }
        }
        WM_NCPAINT | WM_NCACTIVATE => return 1,
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_NCLBUTTONDBLCLK => return 0,
        WM_SYSCOMMAND => {
            let c = (wp & 0xFFF0) as u32;
            if c == SC_MAXIMIZE || c == SC_MINIMIZE || c == SC_RESTORE {
                return 0;
            }
        }
        WM_NCHITTEST => {
            let (sx, sy) = point_i16(lp);
            let (wx, wy, ww, wh) = window_rect(hwnd);
            let v = st().cfg.vertical;
            return match hit_test(sx - wx, sy - wy, ww, wh, v) {
                Hit::GripStart => (if v { HTTOP } else { HTLEFT }) as LRESULT,
                Hit::GripEnd => (if v { HTBOTTOM } else { HTRIGHT }) as LRESULT,
                Hit::Body => HTCAPTION as LRESULT,
                _ => HTCLIENT as LRESULT,
            };
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp as *mut MINMAXINFO);
            let (_, _, vw, vh) = win::virtual_screen();
            if st().cfg.vertical {
                mmi.ptMinTrackSize.x = THICK;
                mmi.ptMaxTrackSize.x = THICK;
                mmi.ptMinTrackSize.y = MIN_LEN;
                mmi.ptMaxTrackSize.y = vh.max(MIN_LEN);
            } else {
                mmi.ptMinTrackSize.y = THICK;
                mmi.ptMaxTrackSize.y = THICK;
                mmi.ptMinTrackSize.x = MIN_LEN;
                mmi.ptMaxTrackSize.x = vw.max(MIN_LEN);
            }
            return 0;
        }
        WM_SIZE => {
            let (w, h) = ((lp as u32 & 0xFFFF) as i32, ((lp as u32) >> 16) as i32);
            upd(|s| {
                let l = if s.cfg.vertical { h } else { w };
                s.cfg.length = l.clamp(MIN_LEN, MAX_LEN);
            });
            publish();
            invalidate(hwnd);
            return 0;
        }
        WM_PAINT => {
            paint(hwnd);
            return 0;
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point_i16(lp);
            let (w, h) = client_size(hwnd);
            let hit = hit_test(x, y, w, h, st().cfg.vertical);
            upd(|s| s.pressed = Some(hit));
            return 0;
        }
        WM_LBUTTONUP => {
            let (x, y) = point_i16(lp);
            let (w, h) = client_size(hwnd);
            let hit = hit_test(x, y, w, h, st().cfg.vertical);
            let pressed = st().pressed;
            upd(|s| s.pressed = None);
            if pressed == Some(hit) {
                perform(hwnd, hit);
            }
            return 0;
        }
        WM_DESTROY => {
            upd(|s| s.closed = true);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

static REGISTER: Once = Once::new();

fn register_class() {
    REGISTER.call_once(|| {
        let name = wide(CLASS);
        // SAFETY: class data outlives the registration call; an existing class is tolerated.
        unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.style = CS_HREDRAW | CS_VREDRAW;
            wc.lpfnWndProc = Some(wnd_proc);
            wc.hInstance = GetModuleHandleW(std::ptr::null());
            wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
            wc.lpszClassName = name.as_ptr();
            RegisterClassW(&wc);
        }
    });
}

fn create_window(cfg: &RulerConfig) -> Result<HWND, String> {
    register_class();
    let (sw, sh) = win::primary_screen();
    let (_, _, vw, vh) = win::virtual_screen();
    let len = cfg
        .length
        .min(if cfg.vertical { vh } else { vw })
        .max(MIN_LEN);
    let (w, h) = if cfg.vertical {
        (THICK, len)
    } else {
        (len, THICK)
    };
    let name = wide(CLASS);
    let title = wide("Régua de tela");
    // SAFETY: standard window creation with NUL-terminated strings that outlive the call.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_THICKFRAME,
            (sw - w) / 2,
            (sh - h) / 2,
            w,
            h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("Não foi possível criar a janela da régua".into());
        }
        Ok(hwnd)
    }
}

// ------------------------------------------------------------------ thread main

fn run(
    cfg: RulerConfig,
    shared: Arc<Mutex<RulerConfig>>,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(), String>>,
) {
    let dpi = system_dpi();
    let px = |pt: i32| (pt * dpi as i32 + 36) / 72;
    SHARED.with(|s| *s.borrow_mut() = Some(shared));
    upd(|s| {
        s.cfg = cfg;
        s.dpi = dpi;
        s.closed = false;
        s.hover = None;
        s.pressed = None;
        s.flash = None;
        s.font_small = make_font(px(8), false, 0);
        s.font_bold = make_font(px(9), true, 0);
        s.font_vert = make_font(px(9), true, 900);
    });
    let hwnd = match create_window(&cfg) {
        Ok(h) => h,
        Err(e) => {
            free_fonts();
            let _ = ready.send(Err(e));
            return;
        }
    };
    apply_alpha(hwnd, cfg.translucent);
    // SAFETY: shows our own window without activating it.
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    invalidate(hwnd);
    let _ = ready.send(Ok(()));

    let t0 = Instant::now();
    let mut esc_armed = false;
    let mut flash_shown = false;
    let mut reps = [Repeater::default(); 4];
    const ARROWS: [i32; 4] = [
        VK_LEFT as i32,
        VK_RIGHT as i32,
        VK_UP as i32,
        VK_DOWN as i32,
    ];

    'outer: loop {
        // SAFETY: standard message pump for this thread's windows.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    break 'outer;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if st().closed || stop.load(Ordering::SeqCst) {
            break;
        }

        // Esc closes from anywhere, but only after it has been seen released once.
        if win::key_down(VK_ESCAPE as i32) {
            if esc_armed {
                break;
            }
        } else {
            esc_armed = true;
        }

        let (cx, cy) = win::cursor_pos();
        let (wx, wy, ww, wh) = window_rect(hwnd);
        let inside = cx >= wx && cx < wx + ww && cy >= wy && cy < wy + wh;
        let vertical = st().cfg.vertical;

        let hover = if inside {
            match hit_test(cx - wx, cy - wy, ww, wh, vertical) {
                Hit::Body | Hit::GripStart | Hit::GripEnd => None,
                b => Some(b),
            }
        } else {
            None
        };
        let flashing = st().flash.map_or(false, |(t, _)| t > Instant::now());
        if hover != st().hover || flashing != flash_shown {
            upd(|s| s.hover = hover);
            flash_shown = flashing;
            invalidate(hwnd);
        }

        // Keyboard nudging while the pointer is over the ruler.
        let now = t0.elapsed().as_millis() as u64;
        let (ctrl, shift) = (
            win::key_down(VK_CONTROL as i32),
            win::key_down(VK_SHIFT as i32),
        );
        let step = if shift { 10 } else { 1 };
        for (i, vk) in ARROWS.iter().enumerate() {
            let down = inside && win::key_down(*vk);
            if !reps[i].step(down, now) {
                continue;
            }
            let bounds = win::virtual_screen();
            let r = (wx, wy, ww, wh);
            let (dx, dy) = [(-step, 0), (step, 0), (0, -step), (0, step)][i];
            let new = if ctrl {
                // Ctrl + Left/Up shrinks, Ctrl + Right/Down grows the long axis.
                resize_long(r, vertical, if i % 2 == 0 { -step } else { step }, bounds)
            } else {
                nudge(r, dx, dy, bounds)
            };
            if new != r {
                set_rect(hwnd, new);
            }
            break;
        }

        // SAFETY: waits for input or ~16 ms, whichever comes first.
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 16, QS_ALLINPUT);
        }
    }

    // SAFETY: destroys our own window (if still alive) on its owning thread.
    unsafe {
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {}
    }
    publish();
    free_fonts();
    SHARED.with(|s| *s.borrow_mut() = None);
}

fn free_fonts() {
    let s = st();
    // SAFETY: fonts were created by `make_font` and the window using them is gone.
    unsafe {
        for f in [s.font_small, s.font_bold, s.font_vert] {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
    }
    upd(|s| {
        s.font_small = std::ptr::null_mut();
        s.font_bold = std::ptr::null_mut();
        s.font_vert = std::ptr::null_mut();
    });
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;

    const VS: Rect4 = (0, 0, 1920, 1080);

    #[test]
    fn sanitize_clamps_everything() {
        let mut c = RulerConfig {
            length: 99999,
            vertical: true,
            unit: 7,
            color: 9,
            translucent: true,
        };
        c.sanitize();
        assert_eq!((c.length, c.unit, c.color), (8000, 2, 3));
        c.length = -4;
        c.sanitize();
        assert_eq!(c.length, 50);
        let d: RulerConfig = serde_json::from_str("{\"vertical\":true}").unwrap();
        assert_eq!(
            d,
            RulerConfig {
                vertical: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn px_ticks() {
        let t = tick_marks(120, 0, 96);
        assert_eq!(t.len(), 24);
        assert_eq!(
            t[0],
            Tick {
                pos: 0,
                len: 14,
                label: Some("0".into())
            }
        );
        assert_eq!(
            t[1],
            Tick {
                pos: 5,
                len: 4,
                label: None
            }
        );
        assert_eq!(
            t[2],
            Tick {
                pos: 10,
                len: 8,
                label: None
            }
        );
        assert_eq!(
            t[10],
            Tick {
                pos: 50,
                len: 14,
                label: Some("50".into())
            }
        );
        assert_eq!(
            t[20],
            Tick {
                pos: 100,
                len: 14,
                label: Some("100".into())
            }
        );
        assert!(t.iter().all(|k| k.pos < 120));
    }

    #[test]
    fn cm_and_inch_ticks() {
        let cm = tick_marks(100, 1, 96);
        assert_eq!(cm[0].label.as_deref(), Some("0"));
        assert_eq!((cm[1].pos, cm[1].len), (4, 4)); // 1 mm = 3.78 px
        assert_eq!((cm[5].pos, cm[5].len), (19, 8)); // 5 mm
        assert_eq!(
            (cm[10].pos, cm[10].len, cm[10].label.as_deref()),
            (38, 14, Some("1"))
        );
        assert_eq!(cm.last().unwrap().pos, 98); // 26 mm
        let inch = tick_marks(200, 2, 96);
        assert_eq!((inch[1].pos, inch[1].len), (6, 4)); // 1/16 in
        assert_eq!((inch[2].pos, inch[2].len), (12, 6)); // 1/8
        assert_eq!((inch[4].pos, inch[4].len), (24, 8)); // 1/4
        assert_eq!((inch[8].pos, inch[8].len), (48, 10)); // 1/2
        assert_eq!(
            (inch[16].pos, inch[16].len, inch[16].label.as_deref()),
            (96, 14, Some("1"))
        );
        assert_eq!(inch[32].label.as_deref(), Some("2"));
        assert!(inch.iter().all(|k| k.pos < 200));
        // Different dpi changes spacing.
        assert_eq!(tick_marks(400, 2, 192)[16].pos, 192);
    }

    #[test]
    fn size_formatting() {
        assert_eq!(format_size(false, 500, 0, 96), "W=500 px");
        assert_eq!(format_size(true, 500, 0, 96), "H=500 px");
        assert_eq!(format_size(true, 500, 1, 96), "H=13.23 cm");
        assert_eq!(format_size(false, 500, 2, 96), "W=5.21 in");
        assert_eq!(format_size(false, 500, 2, 144), "W=3.47 in");
        assert_eq!(size_text(500, 100, 0, 96), "500 x 100 px");
        assert_eq!(size_text(500, 100, 1, 96), "13.23 x 2.65 cm");
        assert_eq!(size_text(500, 100, 2, 96), "5.21 x 1.04 in");
    }

    #[test]
    fn orientation_toggle_keeps_centre_and_clamps() {
        assert_eq!(
            toggle_orientation_in((100, 100, 500, 100), VS),
            (300, 0, 100, 500)
        );
        assert_eq!(
            toggle_orientation_in((710, 490, 500, 100), VS),
            (910, 290, 100, 500)
        );
        assert_eq!(
            toggle_orientation_in((910, 290, 100, 500), VS),
            (710, 490, 500, 100)
        );
        // Near the right edge: pushed back inside.
        assert_eq!(
            toggle_orientation_in((1860, 500, 120, 100), VS),
            (1820, 490, 100, 120)
        );
        // Longer than the screen is shrunk.
        assert_eq!(
            toggle_orientation_in((0, 0, 3000, 100), VS),
            (1450, 0, 100, 1080)
        );
        // Negative-origin virtual screens.
        assert_eq!(
            toggle_orientation_in((-1900, 10, 400, 100), (-1920, 0, 1920, 1080)),
            (-1750, 0, 100, 400)
        );
    }

    #[test]
    fn nudge_and_resize() {
        assert_eq!(nudge((10, 10, 500, 100), -20, 5, VS), (0, 15, 500, 100));
        assert_eq!(nudge((1400, 10, 500, 100), 50, 0, VS), (1420, 10, 500, 100));
        assert_eq!(
            resize_long((10, 10, 500, 100), false, 10, VS),
            (10, 10, 510, 100)
        );
        assert_eq!(
            resize_long((10, 10, 500, 100), false, -1000, VS),
            (10, 10, 50, 100)
        );
        assert_eq!(
            resize_long((10, 10, 100, 500), true, 1, VS),
            (10, 10, 100, 501)
        );
        assert_eq!(
            resize_long((10, 10, 100, 500), true, 5000, VS),
            (10, 0, 100, 1080)
        );
    }

    #[test]
    fn layout_and_hit_testing() {
        let l = layout(500);
        assert_eq!(l.label, Some((205, 90)));
        assert_eq!(l.buttons.len(), 6);
        assert_eq!(l.buttons[0], (Hit::Orientation, 205 - 72));
        assert_eq!(l.buttons[2], (Hit::Color, 205 - 24));
        assert_eq!(l.buttons[3], (Hit::Translucent, 205 + 92));
        assert_eq!(l.buttons[5], (Hit::Close, 205 + 92 + 48));
        let close_x = 205 + 92 + 48 + 5;
        // Horizontal ruler 500x100: buttons are in the vertical middle band 39..61.
        assert_eq!(hit_test(close_x, 50, 500, 100, false), Hit::Close);
        assert_eq!(hit_test(close_x, 20, 500, 100, false), Hit::Body);
        assert_eq!(hit_test(close_x, 38, 500, 100, false), Hit::Body);
        assert_eq!(hit_test(close_x, 39, 500, 100, false), Hit::Close);
        assert_eq!(hit_test(close_x, 61, 500, 100, false), Hit::Body);
        assert_eq!(
            hit_test(l.buttons[0].1 + 1, 50, 500, 100, false),
            Hit::Orientation
        );
        assert_eq!(hit_test(l.buttons[1].1, 50, 500, 100, false), Hit::Unit);
        assert_eq!(hit_test(l.buttons[2].1, 50, 500, 100, false), Hit::Color);
        assert_eq!(
            hit_test(l.buttons[3].1, 50, 500, 100, false),
            Hit::Translucent
        );
        assert_eq!(hit_test(l.buttons[4].1, 50, 500, 100, false), Hit::CopySize);
        assert_eq!(hit_test(250, 50, 500, 100, false), Hit::Body); // label
                                                                   // Grips.
        assert_eq!(hit_test(0, 50, 500, 100, false), Hit::GripStart);
        assert_eq!(hit_test(5, 5, 500, 100, false), Hit::GripStart);
        assert_eq!(hit_test(6, 5, 500, 100, false), Hit::Body);
        assert_eq!(hit_test(493, 50, 500, 100, false), Hit::Body);
        assert_eq!(hit_test(494, 50, 500, 100, false), Hit::GripEnd);
        assert_eq!(hit_test(499, 50, 500, 100, false), Hit::GripEnd);
        // Vertical ruler 100x500: same layout transposed.
        assert_eq!(hit_test(50, close_x, 100, 500, true), Hit::Close);
        assert_eq!(hit_test(20, close_x, 100, 500, true), Hit::Body);
        assert_eq!(hit_test(50, 0, 100, 500, true), Hit::GripStart);
        assert_eq!(hit_test(50, 499, 100, 500, true), Hit::GripEnd);
        assert_eq!(hit_test(0, 250, 100, 500, true), Hit::Body);
    }

    #[test]
    fn short_rulers_keep_close_first() {
        let l = layout(50);
        assert_eq!(l.label, None);
        assert_eq!(l.buttons.len(), 1);
        assert_eq!(l.buttons[0].0, Hit::Close);
        assert!(l.buttons[0].1 >= GRIP && l.buttons[0].1 + BTN <= 50 - GRIP);
        let l = layout(200);
        assert_eq!(l.label, None);
        assert_eq!(l.buttons.len(), 6);
        let l = layout(120);
        assert_eq!(l.label, None);
        let kinds: Vec<Hit> = l.buttons.iter().map(|b| b.0).collect();
        assert_eq!(
            kinds,
            vec![Hit::Orientation, Hit::Unit, Hit::CopySize, Hit::Close]
        );
        for w in l.buttons.windows(2) {
            assert!(w[0].1 + BTN <= w[1].1);
        }
        assert!(l
            .buttons
            .iter()
            .all(|(_, s)| *s >= GRIP && s + BTN <= 120 - GRIP));
    }

    #[test]
    fn colour_math() {
        assert_eq!(mix([0, 0, 0], [255, 255, 255], 0.0), [0, 0, 0]);
        assert_eq!(mix([0, 100, 200], [100, 200, 0], 0.5), [50, 150, 100]);
        assert_eq!(mix([10, 10, 10], [20, 20, 20], 1.0), [20, 20, 20]);
        assert_eq!(palette(0).bg, [255, 255, 255]);
        assert_eq!(palette(200), palette(0));
        assert_eq!(rgb([1, 2, 3]), 0x0003_0201);
    }

    #[test]
    fn repeater_edges() {
        let mut r = Repeater::default();
        assert!(!r.step(false, 0));
        assert!(r.step(true, 0)); // press
        assert!(!r.step(true, 16));
        assert!(!r.step(true, 340));
        assert!(r.step(true, 350)); // after the delay
        assert!(!r.step(true, 370));
        assert!(r.step(true, 390)); // rate
        assert!(!r.step(false, 400));
        assert!(r.step(true, 410)); // new press fires at once
    }

    fn find(class: &str) -> HWND {
        let c = wide(class);
        // SAFETY: NUL-terminated class name.
        unsafe { FindWindowW(c.as_ptr(), std::ptr::null()) }
    }

    fn rect_of(hwnd: HWND) -> Rect4 {
        window_rect(hwnd)
    }

    #[test]
    fn window_lifecycle() {
        let (sw, sh) = win::primary_screen();
        assert!(find(CLASS).is_null());
        {
            let h = start(RulerConfig::default()).expect("start");
            std::thread::sleep(Duration::from_millis(300));
            assert!(h.is_running());
            let hwnd = find(CLASS);
            assert!(!hwnd.is_null());
            assert_eq!(rect_of(hwnd), ((sw - 500) / 2, (sh - 100) / 2, 500, 100));
            // SAFETY: queries on a window of this process.
            unsafe {
                assert_ne!(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST, 0);
                assert_ne!(
                    GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW,
                    0
                );
                assert_ne!(IsWindowVisible(hwnd), 0);
            }
            assert_eq!(h.config(), RulerConfig::default());
            h.stop();
            h.stop();
            std::thread::sleep(Duration::from_millis(200));
            assert!(!h.is_running());
            assert!(find(CLASS).is_null());
        }
        // Vertical, custom length, state survives the window.
        let cfg = RulerConfig {
            length: 300,
            vertical: true,
            unit: 1,
            color: 2,
            translucent: true,
        };
        let h = start(cfg).expect("start vertical");
        std::thread::sleep(Duration::from_millis(300));
        assert!(h.is_running());
        let hwnd = find(CLASS);
        assert!(!hwnd.is_null());
        assert_eq!(rect_of(hwnd), ((sw - 100) / 2, (sh - 300) / 2, 100, 300));
        assert_eq!(h.config(), cfg);
        drop(h);
        assert!(find(CLASS).is_null());
    }
}
