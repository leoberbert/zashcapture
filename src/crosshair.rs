//! Screen Crosshair: two click-through line windows that follow the mouse plus a docked info
//! panel with a magnified live view, the cursor coordinates and the hotkey help. Everything is
//! native Win32 on its own thread and independent of the main toolbar window.

// Win32 overlays: on other systems only the portable model/config helpers are used.
#![cfg_attr(not(windows), allow(dead_code, unused_imports))]

use crate::win;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type Rect4 = (i32, i32, i32, i32); // x, y, w, h

const CLASS_LINE: &str = "ZashCrossLine";
const CLASS_PANEL: &str = "ZashCrossPanel";

// Panel layout (pixels).
const BORDER: i32 = 2;
const VIEW_H: i32 = 166;
const BAR_H: i32 = 24;
const HELP_LINE_H: i32 = 15;
const PANEL_H: i32 = BORDER + VIEW_H + BAR_H + 6 * HELP_LINE_H + BORDER; // 284
/// Height of the reading-mode band on screen.
const BAND_H: i32 = 28;
const BAND_ALPHA: u8 = 80;
const PANEL_BLUE: [u8; 3] = [51, 102, 153];
const BAR_GREY: [u8; 3] = [192, 192, 192];
const BAR_PAUSED: [u8; 3] = [255, 226, 140];
const HILITE: [u8; 3] = [255, 226, 120];

pub const STYLE_BOTH: u8 = 0;
pub const STYLE_HORIZONTAL: u8 = 1;
pub const STYLE_VERTICAL: u8 = 2;
pub const STYLE_DOT: u8 = 3;

// ------------------------------------------------------------------ config

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrosshairConfig {
    /// Magnification of the panel view, 1.0..=16.0.
    pub zoom: f32,
    /// Width of the magnified view in pixels, 120..=480 (panel width = size + 4).
    pub size: u32,
    /// Initial line style: 0 = both lines, 1 = horizontal, 2 = vertical, 3 = dot.
    pub style: u8,
    pub color: [u8; 3],
    /// HALFTONE (smooth) instead of COLORONCOLOR (crisp pixels) magnification.
    pub smooth: bool,
    /// Draw the arrow cursor into the magnified view.
    pub show_mouse: bool,
    /// 1 px lines instead of 3 px.
    pub thin: bool,
}

impl Default for CrosshairConfig {
    fn default() -> Self {
        CrosshairConfig {
            zoom: 3.0,
            size: 240,
            style: STYLE_BOTH,
            color: [255, 0, 0],
            smooth: false,
            show_mouse: true,
            thin: true,
        }
    }
}

impl CrosshairConfig {
    pub fn sanitize(&mut self) {
        self.zoom = if self.zoom.is_finite() {
            self.zoom.clamp(1.0, 16.0)
        } else {
            3.0
        };
        self.size = self.size.clamp(120, 480);
        self.style = self.style.min(STYLE_DOT);
    }

    fn panel_w(&self) -> i32 {
        self.size as i32 + 2 * BORDER
    }
}

// ------------------------------------------------------------------ pure helpers

/// Source rectangle on the screen that is magnified into a `view`-sized area: centred on the
/// cursor (odd extent, so the cursor pixel is the middle one) and clamped inside `bounds`.
pub fn zoom_source_rect(cursor: (i32, i32), view: (i32, i32), zoom: f32, bounds: Rect4) -> Rect4 {
    let zoom = if zoom.is_finite() {
        zoom.clamp(1.0, 16.0)
    } else {
        1.0
    };
    let odd = |v: i32| {
        let n = ((v as f32 / zoom).round() as i32).max(1);
        n | 1
    };
    let sw = odd(view.0).min(bounds.2.max(1));
    let sh = odd(view.1).min(bounds.3.max(1));
    let x = (cursor.0 - sw / 2).clamp(bounds.0, bounds.0 + bounds.2 - sw);
    let y = (cursor.1 - sh / 2).clamp(bounds.1, bounds.1 + bounds.3 - sh);
    (x, y, sw, sh)
}

/// Position (in view pixels) of the centre of the cursor pixel inside the magnified view.
pub fn cursor_in_view(cursor: (i32, i32), src: Rect4, view: (i32, i32)) -> (i32, i32) {
    let fx = (cursor.0 - src.0) as f32 + 0.5;
    let fy = (cursor.1 - src.1) as f32 + 0.5;
    (
        (fx * view.0 as f32 / src.2.max(1) as f32) as i32,
        (fy * view.1 as f32 / src.3.max(1) as f32) as i32,
    )
}

/// `X , Y = 1000 , 500`
pub fn coord_text(x: i32, y: i32) -> String {
    format!("X , Y = {} , {}", x, y)
}

/// Window rectangles for the two line windows: `[vertical-or-dot, horizontal-or-band]`, `None`
/// meaning that window is hidden.
fn line_slots(
    cursor: (i32, i32),
    bounds: Rect4,
    thin: bool,
    style: u8,
    reading: bool,
) -> [Option<Rect4>; 2] {
    let (cx, cy) = cursor;
    let t = if thin { 1 } else { 3 };
    if reading {
        return [None, Some((bounds.0, cy - BAND_H / 2, bounds.2, BAND_H))];
    }
    let vline = (cx - (t - 1) / 2, bounds.1, t, bounds.3);
    let hline = (bounds.0, cy - (t - 1) / 2, bounds.2, t);
    match style {
        STYLE_HORIZONTAL => [None, Some(hline)],
        STYLE_VERTICAL => [Some(vline), None],
        STYLE_DOT => {
            let d = if thin { 5 } else { 9 };
            [Some((cx - d / 2, cy - d / 2, d, d)), None]
        }
        _ => [Some(vline), Some(hline)],
    }
}

#[cfg(test)]
/// Rectangles of the visible line windows (vertical first, then horizontal) for a style:
/// 0 both lines, 1 horizontal, 2 vertical, 3 dot. Reading mode replaces everything by one
/// 28 px tall horizontal band across `bounds`, centred on the cursor row.
pub fn line_rects(
    cursor: (i32, i32),
    bounds: Rect4,
    thin: bool,
    style: u8,
    reading: bool,
) -> Vec<Rect4> {
    line_slots(cursor, bounds, thin, style, reading)
        .into_iter()
        .flatten()
        .collect()
}

const VK_CONTROL: i32 = 0x11;
const VK_SHIFT: i32 = 0x10;
const VK_ESCAPE: i32 = 0x1B;
const KEY_P: i32 = 0x50;
const KEY_B: i32 = 0x42;
const KEY_H: i32 = 0x48;
const KEY_V: i32 = 0x56;
const KEY_R: i32 = 0x52;

/// Hotkey state machine (Ctrl+Shift+P/B/H/V/R, Esc), edge triggered.
#[derive(Clone, Debug)]
pub struct Mode {
    pub paused: bool,
    /// Active line style (0 both, 1 horizontal, 2 vertical, 3 dot).
    pub style: u8,
    pub reading: bool,
    prev: [bool; 5],
    esc_armed: bool,
}

impl Mode {
    pub fn new(style: u8) -> Mode {
        Mode {
            paused: false,
            style: style.min(STYLE_DOT),
            reading: false,
            prev: [false; 5],
            esc_armed: false,
        }
    }

    pub fn both(&self) -> bool {
        !self.reading && self.style == STYLE_BOTH
    }
    pub fn horizontal(&self) -> bool {
        !self.reading && self.style == STYLE_HORIZONTAL
    }
    pub fn vertical(&self) -> bool {
        !self.reading && self.style == STYLE_VERTICAL
    }

    /// Feed the current key states. Returns `true` when closing was requested (Esc, which is
    /// ignored until it has been seen released once, so a held Esc at start does not close).
    /// B/H/V pick the line style and leave reading mode; P and R toggle.
    pub fn update(&mut self, keys: &dyn Fn(i32) -> bool) -> bool {
        let esc = keys(VK_ESCAPE);
        if !esc {
            self.esc_armed = true;
        }
        let chord = keys(VK_CONTROL) && keys(VK_SHIFT);
        let now = [KEY_P, KEY_B, KEY_H, KEY_V, KEY_R].map(|k| chord && keys(k));
        for i in 0..5 {
            if now[i] && !self.prev[i] {
                match i {
                    0 => self.paused = !self.paused,
                    1 | 2 | 3 => {
                        self.style = i as u8 - 1;
                        self.reading = false;
                    }
                    _ => self.reading = !self.reading,
                }
            }
        }
        self.prev = now;
        esc && self.esc_armed
    }
}

/// Help text of the panel (`key text`, pt-BR) in display order.
pub const HELP: [&str; 6] = [
    "Ctrl+Shift+P : Pausar / Continuar",
    "Ctrl+Shift+B : Duas linhas",
    "Ctrl+Shift+H : Linha horizontal",
    "Ctrl+Shift+V : Linha vertical",
    "Ctrl+Shift+R : Modo de leitura",
    "Esc : Fechar",
];

// ------------------------------------------------------------------ public handle

pub struct CrosshairHandle {
    join: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl CrosshairHandle {
    pub fn is_running(&self) -> bool {
        self.join.as_ref().map_or(false, |j| !j.is_finished())
    }

    /// Ask the thread to close its windows and exit (idempotent).
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for CrosshairHandle {
    fn drop(&mut self) {
        self.stop();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(windows)]
pub fn start(mut cfg: CrosshairConfig) -> Result<CrosshairHandle, String> {
    cfg.sanitize();
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let s2 = stop.clone();
    let join = std::thread::Builder::new()
        .name("zash-crosshair".into())
        .spawn(move || run(cfg, s2, tx))
        .map_err(|e| format!("Não foi possível iniciar a mira: {e}"))?;
    let handle = CrosshairHandle {
        join: Some(join),
        stop,
    };
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(handle),
        Ok(Err(e)) => Err(e),
        Err(_) => Err("A mira não respondeu ao iniciar".into()),
    }
}

// ------------------------------------------------------------------ win32 helpers

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn rgb(c: [u8; 3]) -> u32 {
    c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16
}

#[cfg(windows)]
fn fill(dc: HDC, r: Rect4, color: [u8; 3]) {
    let rc = RECT {
        left: r.0,
        top: r.1,
        right: r.0 + r.2,
        bottom: r.1 + r.3,
    };
    // SAFETY: temporary brush created and deleted here; `dc` is a valid DC.
    unsafe {
        let b = CreateSolidBrush(rgb(color));
        FillRect(dc, &rc, b);
        DeleteObject(b);
    }
}

#[cfg(windows)]
unsafe extern "system" fn line_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_NCHITTEST => return -1, // HTTRANSPARENT
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            let c = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32;
            let b = CreateSolidBrush(c);
            FillRect(dc, &r, b);
            DeleteObject(b);
            EndPaint(hwnd, &ps);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[cfg(windows)]
unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return 1,
        WM_NCHITTEST => return -1, // HTTRANSPARENT
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_PAINT => {
            // The back buffer DC lives in GWLP_USERDATA (set once it exists).
            let mem = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HDC;
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            if !mem.is_null() {
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(hwnd, &mut r);
                BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[cfg(windows)]
static REGISTER: Once = Once::new();

#[cfg(windows)]
fn register_classes() {
    REGISTER.call_once(|| {
        // SAFETY: class data outlives each registration call; existing classes are tolerated.
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            for (name, proc) in [
                (
                    CLASS_LINE,
                    Some(
                        line_proc
                            as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
                    ),
                ),
                (
                    CLASS_PANEL,
                    Some(
                        panel_proc
                            as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
                    ),
                ),
            ] {
                let n = wide(name);
                let mut wc: WNDCLASSW = std::mem::zeroed();
                wc.style = CS_HREDRAW | CS_VREDRAW;
                wc.lpfnWndProc = proc;
                wc.hInstance = inst;
                wc.lpszClassName = n.as_ptr();
                RegisterClassW(&wc);
            }
        }
    });
}

#[cfg(windows)]
/// Click-through, topmost, non-activating layered window excluded from screen capture.
fn create_overlay(
    class: &str,
    title: &str,
    r: Rect4,
    alpha: u8,
    show: bool,
) -> Result<HWND, String> {
    let (c, t) = (wide(class), wide(title));
    // SAFETY: standard window creation; strings are NUL terminated and outlive the call.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            c.as_ptr(),
            t.as_ptr(),
            WS_POPUP,
            r.0,
            r.1,
            r.2,
            r.3,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err("Não foi possível criar as janelas da mira".into());
        }
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
        win::exclude_from_capture(hwnd as isize, true);
        if show {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(hwnd)
    }
}

// ------------------------------------------------------------------ line windows

#[cfg(windows)]
struct LineWin {
    hwnd: HWND,
    rect: Rect4,
    visible: bool,
    alpha: u8,
}

#[cfg(windows)]
impl LineWin {
    fn new(hwnd: HWND, rect: Rect4) -> LineWin {
        LineWin {
            hwnd,
            rect,
            visible: false,
            alpha: 255,
        }
    }

    fn apply(&mut self, slot: Option<Rect4>, alpha: u8) {
        // SAFETY: plain show/hide/move calls on windows owned by this thread.
        unsafe {
            match slot {
                None => {
                    if self.visible {
                        ShowWindow(self.hwnd, SW_HIDE);
                        self.visible = false;
                    }
                }
                Some(r) => {
                    if alpha != self.alpha {
                        SetLayeredWindowAttributes(self.hwnd, 0, alpha, LWA_ALPHA);
                        self.alpha = alpha;
                    }
                    if !self.visible || r != self.rect {
                        let flags = SWP_NOACTIVATE | if self.visible { 0 } else { SWP_SHOWWINDOW };
                        SetWindowPos(self.hwnd, HWND_TOPMOST, r.0, r.1, r.2, r.3, flags);
                        self.rect = r;
                        self.visible = true;
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ info panel

#[cfg(windows)]
struct Panel {
    hwnd: HWND,
    w: i32,
    mem: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    /// Cached magnified capture (only refreshed while not paused).
    view: HDC,
    view_bmp: HBITMAP,
    view_old: HGDIOBJ,
    font_bar: HFONT,
    font_help: HFONT,
    src: Rect4,
}

#[cfg(windows)]
impl Panel {
    fn new(hwnd: HWND, w: i32, size: i32) -> Result<Panel, String> {
        let fh = ((12 * w.min(244)) / 244).max(9);
        let face = wide("Segoe UI");
        let font = |px: i32| {
            // SAFETY: `face` is NUL terminated and outlives the call.
            unsafe {
                CreateFontW(
                    -px,
                    0,
                    0,
                    0,
                    FW_BOLD as i32,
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
        };
        // SAFETY: the screen DC is used only to create compatible objects and released.
        unsafe {
            let scr = GetDC(std::ptr::null_mut());
            if scr.is_null() {
                return Err("Não foi possível acessar a tela".into());
            }
            let mem = CreateCompatibleDC(scr);
            let bmp = CreateCompatibleBitmap(scr, w, PANEL_H);
            let view = CreateCompatibleDC(scr);
            let view_bmp = CreateCompatibleBitmap(scr, size, VIEW_H);
            ReleaseDC(std::ptr::null_mut(), scr);
            if mem.is_null() || bmp.is_null() || view.is_null() || view_bmp.is_null() {
                return Err("Não foi possível criar o painel da mira".into());
            }
            let old_bmp = SelectObject(mem, bmp);
            let view_old = SelectObject(view, view_bmp);
            let p = Panel {
                hwnd,
                w,
                mem,
                bmp,
                old_bmp,
                view,
                view_bmp,
                view_old,
                font_bar: font(fh + 2),
                font_help: font(fh),
                src: (0, 0, 1, 1),
            };
            fill(p.view, (0, 0, size, VIEW_H), [0, 0, 0]);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, mem as isize);
            Ok(p)
        }
    }

    /// Re-capture and magnify the screen around the cursor into the cached view.
    fn capture(&mut self, cursor: (i32, i32), cfg: &CrosshairConfig) {
        let size = cfg.size as i32;
        self.src = zoom_source_rect(cursor, (size, VIEW_H), cfg.zoom, win::virtual_screen());
        // SAFETY: the screen DC is acquired and released here; the view DC is ours.
        unsafe {
            let scr = GetDC(std::ptr::null_mut());
            if scr.is_null() {
                return;
            }
            SetStretchBltMode(self.view, if cfg.smooth { HALFTONE } else { COLORONCOLOR });
            if cfg.smooth {
                SetBrushOrgEx(self.view, 0, 0, std::ptr::null_mut());
            }
            StretchBlt(
                self.view, 0, 0, size, VIEW_H, scr, self.src.0, self.src.1, self.src.2, self.src.3,
                SRCCOPY,
            );
            ReleaseDC(std::ptr::null_mut(), scr);
        }
    }

    /// Compose the whole panel into the back buffer.
    fn compose(&self, cursor: (i32, i32), mode: &Mode, cfg: &CrosshairConfig) {
        let size = cfg.size as i32;
        let dc = self.mem;
        let t = if cfg.thin { 1 } else { 3 };
        fill(dc, (0, 0, self.w, PANEL_H), PANEL_BLUE);
        // SAFETY: all GDI objects are selected/deselected inside this function; DCs are valid.
        unsafe {
            BitBlt(dc, BORDER, BORDER, size, VIEW_H, self.view, 0, 0, SRCCOPY);

            // Crosshair in the middle of the magnified view (clipped to it).
            let (vx, vy) = cursor_in_view(cursor, self.src, (size, VIEW_H));
            IntersectClipRect(dc, BORDER, BORDER, BORDER + size, BORDER + VIEW_H);
            let (gx, gy) = (BORDER + vx, BORDER + vy);
            let hline = |y: i32, th: i32| fill(dc, (BORDER, y - (th - 1) / 2, size, th), cfg.color);
            let vline =
                |x: i32, th: i32| fill(dc, (x - (th - 1) / 2, BORDER, th, VIEW_H), cfg.color);
            if mode.reading {
                let half = (BAND_H as f32 / 2.0 * VIEW_H as f32 / self.src.3.max(1) as f32) as i32;
                hline(gy - half, 1);
                hline(gy + half, 1);
            } else {
                match mode.style {
                    STYLE_HORIZONTAL => hline(gy, t),
                    STYLE_VERTICAL => vline(gx, t),
                    STYLE_DOT => {
                        let d = if cfg.thin { 5 } else { 9 };
                        fill(dc, (gx - d / 2, gy - d / 2, d, d), cfg.color);
                    }
                    _ => {
                        hline(gy, t);
                        vline(gx, t);
                    }
                }
            }
            if cfg.show_mouse {
                draw_cursor(dc, gx, gy);
            }
            SelectClipRgn(dc, std::ptr::null_mut());

            // Coordinates bar.
            let bar = (BORDER, BORDER + VIEW_H, self.w - 2 * BORDER, BAR_H);
            fill(dc, bar, if mode.paused { BAR_PAUSED } else { BAR_GREY });
            SetBkMode(dc, TRANSPARENT as i32);
            let old = SelectObject(dc, self.font_bar);
            SetTextColor(dc, 0);
            draw_text(dc, &coord_text(cursor.0, cursor.1), bar, DT_CENTER);

            // Help lines.
            SelectObject(dc, self.font_help);
            let active = [
                mode.paused,
                mode.both(),
                mode.horizontal(),
                mode.vertical(),
                mode.reading,
                false,
            ];
            let top = BORDER + VIEW_H + BAR_H;
            for (i, line) in HELP.iter().enumerate() {
                SetTextColor(dc, rgb(if active[i] { HILITE } else { [255, 255, 255] }));
                let r = (8, top + i as i32 * HELP_LINE_H, self.w - 12, HELP_LINE_H);
                draw_text(dc, line, r, DT_LEFT);
            }
            SelectObject(dc, old);
        }
    }

    fn present(&self) {
        // SAFETY: window DC acquired and released here.
        unsafe {
            let dc = GetDC(self.hwnd);
            if dc.is_null() {
                return;
            }
            BitBlt(dc, 0, 0, self.w, PANEL_H, self.mem, 0, 0, SRCCOPY);
            ReleaseDC(self.hwnd, dc);
        }
    }
}

#[cfg(windows)]
impl Drop for Panel {
    fn drop(&mut self) {
        // SAFETY: releases exactly the GDI objects created in `Panel::new`.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            SelectObject(self.mem, self.old_bmp);
            SelectObject(self.view, self.view_old);
            DeleteObject(self.bmp);
            DeleteObject(self.view_bmp);
            DeleteDC(self.mem);
            DeleteDC(self.view);
            DeleteObject(self.font_bar);
            DeleteObject(self.font_help);
        }
    }
}

#[cfg(windows)]
fn draw_text(dc: HDC, s: &str, r: Rect4, align: u32) {
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut rc = RECT {
        left: r.0,
        top: r.1,
        right: r.0 + r.2,
        bottom: r.1 + r.3,
    };
    // SAFETY: slice pointer/length are valid for the call.
    unsafe {
        DrawTextW(
            dc,
            w.as_ptr(),
            w.len() as i32,
            &mut rc,
            align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

#[cfg(windows)]
/// Draw the current arrow cursor with its hotspot at (x, y).
fn draw_cursor(dc: HDC, x: i32, y: i32) {
    // SAFETY: CURSORINFO/ICONINFO are plain data; bitmaps returned by GetIconInfo are freed.
    unsafe {
        let mut ci: CURSORINFO = std::mem::zeroed();
        ci.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut ci) == 0 || ci.flags & CURSOR_SHOWING == 0 || ci.hCursor.is_null() {
            return;
        }
        let mut ii: ICONINFO = std::mem::zeroed();
        let (mut hx, mut hy) = (0, 0);
        if GetIconInfo(ci.hCursor, &mut ii) != 0 {
            hx = ii.xHotspot as i32;
            hy = ii.yHotspot as i32;
            if !ii.hbmMask.is_null() {
                DeleteObject(ii.hbmMask);
            }
            if !ii.hbmColor.is_null() {
                DeleteObject(ii.hbmColor);
            }
        }
        DrawIconEx(
            dc,
            x - hx,
            y - hy,
            ci.hCursor,
            0,
            0,
            0,
            std::ptr::null_mut(),
            DI_NORMAL,
        );
    }
}

// ------------------------------------------------------------------ thread main

#[cfg(windows)]
struct Windows {
    v: LineWin,
    h: LineWin,
    panel_hwnd: HWND,
}

#[cfg(windows)]
impl Windows {
    fn destroy(&self) {
        // SAFETY: destroys windows owned by this thread.
        unsafe {
            for h in [self.v.hwnd, self.h.hwnd, self.panel_hwnd] {
                if !h.is_null() {
                    DestroyWindow(h);
                }
            }
        }
    }
}

#[cfg(windows)]
fn create_all(cfg: &CrosshairConfig) -> Result<Windows, String> {
    register_classes();
    let wa = win::work_area();
    let pw = cfg.panel_w();
    let panel_rect = (wa.0 + wa.2 - pw, wa.1 + wa.3 - PANEL_H, pw, PANEL_H);
    let vs = win::virtual_screen();
    let cur = win::cursor_pos();
    let slots = line_slots(cur, vs, cfg.thin, cfg.style, false);
    let v_rect = slots[0].unwrap_or((cur.0, vs.1, 1, vs.3));
    let h_rect = slots[1].unwrap_or((vs.0, cur.1, vs.2, 1));
    let color = rgb(cfg.color) as isize;
    let mut made: Vec<HWND> = Vec::new();
    let result = (|| {
        let v = create_overlay(CLASS_LINE, "Mira vertical", v_rect, 255, false)?;
        made.push(v);
        let h = create_overlay(CLASS_LINE, "Mira horizontal", h_rect, 255, false)?;
        made.push(h);
        let p = create_overlay(CLASS_PANEL, "Mira", panel_rect, 255, true)?;
        made.push(p);
        // SAFETY: store the line colour in the window's user data for its paint handler.
        unsafe {
            SetWindowLongPtrW(v, GWLP_USERDATA, color);
            SetWindowLongPtrW(h, GWLP_USERDATA, color);
        }
        Ok(Windows {
            v: LineWin::new(v, v_rect),
            h: LineWin::new(h, h_rect),
            panel_hwnd: p,
        })
    })();
    if result.is_err() {
        // SAFETY: destroys the windows created so far.
        unsafe {
            for h in made {
                DestroyWindow(h);
            }
        }
    }
    result
}

#[cfg(windows)]
fn run(cfg: CrosshairConfig, stop: Arc<AtomicBool>, ready: mpsc::Sender<Result<(), String>>) {
    let wins = match create_all(&cfg) {
        Ok(w) => w,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let Windows {
        mut v,
        mut h,
        panel_hwnd,
    } = wins;
    let panel = match Panel::new(panel_hwnd, cfg.panel_w(), cfg.size as i32) {
        Ok(p) => p,
        Err(e) => {
            Windows { v, h, panel_hwnd }.destroy();
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut panel = panel;
    let _ = ready.send(Ok(()));

    let mut mode = Mode::new(cfg.style);
    let mut cursor = win::cursor_pos();
    let mut applied: Option<((i32, i32), u8, bool)> = None;
    let mut last_render = Instant::now() - Duration::from_secs(1);
    let mut was_paused = false;
    let mut dirty = true;

    loop {
        // SAFETY: standard message pump for this thread's windows.
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    stop.store(true, Ordering::SeqCst);
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }

        let before = (mode.paused, mode.style, mode.reading);
        if mode.update(&|vk| win::key_down(vk)) {
            break;
        }
        if before != (mode.paused, mode.style, mode.reading) {
            dirty = true;
        }
        if !mode.paused {
            cursor = win::cursor_pos();
        }

        // Lines: only touch the windows when something changed.
        let state = (cursor, mode.style, mode.reading);
        if applied != Some(state) {
            let vs = win::virtual_screen();
            let slots = line_slots(cursor, vs, cfg.thin, mode.style, mode.reading);
            v.apply(slots[0], 255);
            h.apply(slots[1], if mode.reading { BAND_ALPHA } else { 255 });
            applied = Some(state);
        }

        // Panel: live view ~25 fps while running, cached image while paused.
        let now = Instant::now();
        if !mode.paused {
            if was_paused || dirty || now.duration_since(last_render) >= Duration::from_millis(40) {
                panel.capture(cursor, &cfg);
                panel.compose(cursor, &mode, &cfg);
                panel.present();
                last_render = now;
                dirty = false;
            }
        } else if dirty || now.duration_since(last_render) >= Duration::from_millis(250) {
            if was_paused != mode.paused {
                panel.capture(cursor, &cfg);
            }
            panel.compose(cursor, &mode, &cfg);
            panel.present();
            last_render = now;
            dirty = false;
        }
        was_paused = mode.paused;

        // SAFETY: waits for input or 10 ms, whichever comes first.
        unsafe {
            MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 10, QS_ALLINPUT);
        }
    }

    drop(panel);
    Windows { v, h, panel_hwnd }.destroy();
    // SAFETY: drains messages that were posted to the now destroyed windows.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {}
    }
}

// ------------------------------------------------------------------ frozen-screen version

/// Screen crosshair on a frozen picture of the screen (systems without Win32 overlay windows).
#[cfg(not(windows))]
pub mod snap {
    use super::*;
    use crate::settings::Settings;
    use crate::snap_tools::{vk_down, Backdrop, Tool};
    use crate::ui::Ui;
    use macroquad::prelude::*;

    fn rgb_a(c: [u8; 3], a: f32) -> Color {
        Color::new(
            c[0] as f32 / 255.0,
            c[1] as f32 / 255.0,
            c[2] as f32 / 255.0,
            a,
        )
    }

    pub struct Cross {
        cfg: CrosshairConfig,
        mode: Mode,
        cursor: (i32, i32),
    }

    impl Cross {
        pub fn new(mut cfg: CrosshairConfig, bd: &Backdrop, ui: &Ui) -> Cross {
            cfg.sanitize();
            Cross {
                mode: Mode::new(cfg.style),
                cursor: bd.cursor(ui),
                cfg,
            }
        }

        fn panel(&self, ui: &Ui, bd: &Backdrop) {
            let size = self.cfg.size as i32;
            let pw = self.cfg.panel_w() as f32;
            let (px, py) = (screen_width() - pw, screen_height() - PANEL_H as f32);
            let blue = rgb_a(PANEL_BLUE, 1.0);
            ui.rect(px, py, pw, PANEL_H as f32, blue);

            // Magnified view with the crosshair at the cursor pixel.
            let bounds = bd.bounds();
            let src = zoom_source_rect(self.cursor, (size, VIEW_H), self.cfg.zoom, bounds);
            let (vx0, vy0) = (px + BORDER as f32, py + BORDER as f32);
            bd.draw_part(src, (vx0, vy0, size as f32, VIEW_H as f32), self.cfg.smooth);
            let (vx, vy) = cursor_in_view(self.cursor, src, (size, VIEW_H));
            let (gx, gy) = (vx0 + vx as f32, vy0 + vy as f32);
            let color = rgb_a(self.cfg.color, 1.0);
            let t = if self.cfg.thin { 1.0 } else { 3.0 };
            let (right, bottom) = (vx0 + size as f32, vy0 + VIEW_H as f32);
            let hline = |y: f32, th: f32| {
                let (y0, y1) = (
                    (y - (th - 1.0) / 2.0).max(vy0),
                    (y + (th + 1.0) / 2.0).min(bottom),
                );
                if y1 > y0 {
                    draw_rectangle(vx0, y0, size as f32, y1 - y0, color);
                }
            };
            if self.mode.reading {
                let half = BAND_H as f32 / 2.0 * VIEW_H as f32 / src.3.max(1) as f32;
                hline(gy - half, 1.0);
                hline(gy + half, 1.0);
            } else {
                let vline = |x: f32, th: f32| {
                    let (x0, x1) = (
                        (x - (th - 1.0) / 2.0).max(vx0),
                        (x + (th + 1.0) / 2.0).min(right),
                    );
                    if x1 > x0 {
                        draw_rectangle(x0, vy0, x1 - x0, VIEW_H as f32, color);
                    }
                };
                match self.mode.style {
                    STYLE_HORIZONTAL => hline(gy, t),
                    STYLE_VERTICAL => vline(gx, t),
                    STYLE_DOT => {
                        let d = if self.cfg.thin { 5.0 } else { 9.0 };
                        draw_rectangle(gx - d / 2.0, gy - d / 2.0, d, d, color);
                    }
                    _ => {
                        hline(gy, t);
                        vline(gx, t);
                    }
                }
            }
            if self.cfg.show_mouse {
                let a = vec2(gx, gy);
                let (b, c) = (a + vec2(0.0, 16.0), a + vec2(11.0, 11.0));
                draw_triangle(a, b, c, WHITE);
                draw_triangle_lines(a, b, c, 1.0, BLACK);
            }

            // Coordinates bar and help lines.
            let fh = ((12 * (pw as i32).min(244)) / 244).max(9) as f32;
            let bar_y = py + (BORDER + VIEW_H) as f32;
            let bar = if self.mode.paused {
                BAR_PAUSED
            } else {
                BAR_GREY
            };
            ui.rect(
                px + BORDER as f32,
                bar_y,
                pw - 2.0 * BORDER as f32,
                BAR_H as f32,
                rgb_a(bar, 1.0),
            );
            let abs = (self.cursor.0 + bd.origin.0, self.cursor.1 + bd.origin.1);
            ui.text_c(
                &coord_text(abs.0, abs.1),
                px + pw / 2.0,
                bar_y + BAR_H as f32 / 2.0,
                fh + 2.0,
                BLACK,
            );
            let active = [
                self.mode.paused,
                self.mode.both(),
                self.mode.horizontal(),
                self.mode.vertical(),
                self.mode.reading,
                false,
            ];
            let top = bar_y + BAR_H as f32;
            for (i, line) in HELP.iter().enumerate() {
                let c = if active[i] { rgb_a(HILITE, 1.0) } else { WHITE };
                let cy = top + (i as i32 * HELP_LINE_H) as f32 + HELP_LINE_H as f32 / 2.0;
                ui.text(line, px + 8.0, cy, fh, c);
            }
        }
    }

    impl Tool for Cross {
        fn frame(&mut self, ui: &mut Ui, bd: &Backdrop) -> bool {
            if self.mode.update(&vk_down) {
                return false;
            }
            if !self.mode.paused {
                self.cursor = bd.cursor(ui);
            }
            bd.draw_full(WHITE);
            let k = bd.k();
            let slots = line_slots(
                self.cursor,
                bd.bounds(),
                self.cfg.thin,
                self.mode.style,
                self.mode.reading,
            );
            for (i, slot) in slots.iter().enumerate() {
                if let Some(r) = slot {
                    let a = if self.mode.reading && i == 1 {
                        BAND_ALPHA as f32 / 255.0
                    } else {
                        1.0
                    };
                    draw_rectangle(
                        r.0 as f32 / k,
                        r.1 as f32 / k,
                        r.2 as f32 / k,
                        r.3 as f32 / k,
                        rgb_a(self.cfg.color, a),
                    );
                }
            }
            self.panel(ui, bd);
            true
        }

        fn save(&self, _settings: &mut Settings) {}
    }
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[cfg(windows)]
    use windows_sys::Win32::Foundation::TRUE;

    const VS: Rect4 = (0, 0, 1920, 1080);

    fn keys(down: &'static [i32]) -> impl Fn(i32) -> bool {
        move |k| down.contains(&k)
    }

    #[test]
    fn sanitize_clamps_everything() {
        let mut c = CrosshairConfig {
            zoom: 99.0,
            size: 5,
            style: 9,
            ..Default::default()
        };
        c.sanitize();
        assert_eq!((c.zoom, c.size, c.style), (16.0, 120, 3));
        c.zoom = f32::NAN;
        c.size = 9000;
        c.sanitize();
        assert_eq!((c.zoom, c.size), (3.0, 480));
        c.zoom = 0.1;
        c.sanitize();
        assert_eq!(c.zoom, 1.0);
        assert_eq!(c.panel_w(), 484);
        assert_eq!(CrosshairConfig::default().panel_w(), 244);
        assert_eq!(PANEL_H, 284);
        let d: CrosshairConfig = serde_json::from_str("{\"zoom\":5.0}").unwrap();
        assert_eq!((d.zoom, d.size, d.color), (5.0, 240, [255, 0, 0]));
    }

    #[test]
    fn zoom_rect_centred_and_clamped() {
        // 240/3 = 80 -> 81 (odd), 166/3 = 55.3 -> 55.
        assert_eq!(
            zoom_source_rect((1000, 500), (240, 166), 3.0, VS),
            (960, 473, 81, 55)
        );
        // Cursor pixel is the middle one.
        let r = zoom_source_rect((1000, 500), (240, 166), 3.0, VS);
        assert_eq!(r.0 + r.2 / 2, 1000);
        assert_eq!(r.1 + r.3 / 2, 500);
        // Clamped at the corners.
        assert_eq!(
            zoom_source_rect((0, 0), (240, 166), 3.0, VS),
            (0, 0, 81, 55)
        );
        assert_eq!(
            zoom_source_rect((1919, 1079), (240, 166), 3.0, VS),
            (1839, 1025, 81, 55)
        );
        // Zoom 1: view-sized source; zoom 16.
        assert_eq!(
            zoom_source_rect((500, 500), (240, 166), 1.0, VS),
            (380, 417, 241, 167)
        );
        assert_eq!(
            zoom_source_rect((500, 500), (240, 166), 16.0, VS),
            (493, 495, 15, 11)
        );
        // Negative-origin virtual screen.
        let nb = (-1920, 0, 3840, 1080);
        assert_eq!(
            zoom_source_rect((-1919, 10), (240, 166), 3.0, nb),
            (-1920, 0, 81, 55)
        );
        // Source never larger than the screen.
        assert_eq!(
            zoom_source_rect((5, 5), (480, 166), 1.0, (0, 0, 100, 100)).2,
            100
        );
    }

    #[test]
    fn cursor_position_inside_view() {
        let src = zoom_source_rect((1000, 500), (240, 166), 3.0, VS);
        let (x, y) = cursor_in_view((1000, 500), src, (240, 166));
        assert_eq!((x, y), (120, 83));
        // At the screen corner the cursor is off-centre.
        let src = zoom_source_rect((0, 0), (240, 166), 3.0, VS);
        assert_eq!(cursor_in_view((0, 0), src, (240, 166)), (1, 1));
    }

    #[test]
    fn coordinate_text() {
        assert_eq!(coord_text(1000, 500), "X , Y = 1000 , 500");
        assert_eq!(coord_text(-5, 0), "X , Y = -5 , 0");
    }

    #[test]
    fn line_geometry() {
        let c = (1000, 500);
        assert_eq!(
            line_rects(c, VS, true, 0, false),
            vec![(1000, 0, 1, 1080), (0, 500, 1920, 1)]
        );
        assert_eq!(
            line_rects(c, VS, false, 0, false),
            vec![(999, 0, 3, 1080), (0, 499, 1920, 3)]
        );
        assert_eq!(line_rects(c, VS, true, 1, false), vec![(0, 500, 1920, 1)]);
        assert_eq!(line_rects(c, VS, true, 2, false), vec![(1000, 0, 1, 1080)]);
        assert_eq!(line_rects(c, VS, true, 3, false), vec![(998, 498, 5, 5)]);
        assert_eq!(line_rects(c, VS, false, 3, false), vec![(996, 496, 9, 9)]);
        // Reading mode: one 28 px band regardless of style / thickness.
        for style in 0..4 {
            assert_eq!(
                line_rects(c, VS, true, style, true),
                vec![(0, 486, 1920, 28)]
            );
        }
        // Virtual screen with negative origin.
        assert_eq!(
            line_rects((-100, 20), (-1920, -200, 3840, 1280), true, 0, false),
            vec![(-100, -200, 1, 1280), (-1920, 20, 3840, 1)]
        );
    }

    #[test]
    fn hotkey_state_machine() {
        let mut m = Mode::new(0);
        let none: &'static [i32] = &[];
        assert!(!m.update(&keys(none)));
        // Without Ctrl+Shift nothing happens.
        assert!(!m.update(&keys(&[KEY_P])));
        assert!(!m.paused);
        // Chord + P toggles once per press (edge).
        let p: &'static [i32] = &[VK_CONTROL, VK_SHIFT, KEY_P];
        assert!(!m.update(&keys(p)));
        assert!(m.paused);
        m.update(&keys(p));
        assert!(m.paused, "held key must not retrigger");
        m.update(&keys(none));
        m.update(&keys(p));
        assert!(!m.paused);
        // H / V / B pick styles.
        let h: &'static [i32] = &[VK_CONTROL, VK_SHIFT, KEY_H];
        let v: &'static [i32] = &[VK_CONTROL, VK_SHIFT, KEY_V];
        let b: &'static [i32] = &[VK_CONTROL, VK_SHIFT, KEY_B];
        m.update(&keys(h));
        assert!((m.horizontal(), m.vertical(), m.both()) == (true, false, false));
        m.update(&keys(none));
        m.update(&keys(v));
        assert!(m.vertical());
        m.update(&keys(none));
        // Reading mode toggles and is left by choosing a line style.
        let r: &'static [i32] = &[VK_CONTROL, VK_SHIFT, KEY_R];
        m.update(&keys(r));
        assert!(m.reading && !m.vertical());
        m.update(&keys(none));
        m.update(&keys(r));
        assert!(!m.reading && m.vertical());
        m.update(&keys(none));
        m.update(&keys(r));
        m.update(&keys(none));
        m.update(&keys(b));
        assert!(!m.reading && m.both());
        // Chord keys pressed together with the main key in either order.
        m.update(&keys(none));
        let only_key: &'static [i32] = &[KEY_P];
        m.update(&keys(only_key));
        m.update(&keys(p));
        assert!(m.paused, "chord completed after the letter is a new edge");
    }

    #[test]
    fn escape_requires_prior_release() {
        let mut m = Mode::new(1);
        assert_eq!(m.style, 1);
        let esc: &'static [i32] = &[VK_ESCAPE];
        // Esc held from the very start does not close.
        assert!(!m.update(&keys(esc)));
        assert!(!m.update(&keys(&[])));
        assert!(m.update(&keys(esc)));
        // Injected closure is really consulted per update.
        let n = Cell::new(0);
        let f = |k: i32| {
            n.set(n.get() + 1);
            k == VK_ESCAPE
        };
        let mut m2 = Mode::new(0);
        m2.update(&f);
        assert!(n.get() >= 1);
    }

    #[cfg(windows)]
    fn class_of(h: HWND) -> String {
        let mut b = [0u16; 64];
        // SAFETY: buffer is valid for 64 u16.
        let n = unsafe { GetClassNameW(h, b.as_mut_ptr(), 64) };
        String::from_utf16_lossy(&b[..n.max(0) as usize])
    }

    #[cfg(windows)]
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> i32 {
        let v = &mut *(lp as *mut Vec<HWND>);
        if class_of(h) == CLASS_LINE {
            v.push(h);
        }
        TRUE
    }

    #[cfg(windows)]
    fn lines() -> Vec<HWND> {
        let mut v: Vec<HWND> = Vec::new();
        // SAFETY: callback only touches the vector passed through LPARAM.
        unsafe {
            EnumWindows(Some(collect), &mut v as *mut _ as LPARAM);
        }
        v
    }

    #[cfg(windows)]
    fn panel() -> HWND {
        let c = wide(CLASS_PANEL);
        // SAFETY: NUL-terminated class name.
        unsafe { FindWindowW(c.as_ptr(), std::ptr::null()) }
    }

    #[cfg(windows)]
    fn rect_of(h: HWND) -> Rect4 {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        // SAFETY: RECT filled by the call for a window handle we just found.
        unsafe { GetWindowRect(h, &mut r) };
        (r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    #[cfg(windows)]
    #[test]
    fn window_lifecycle() {
        assert!(lines().is_empty() && panel().is_null());
        let vs = win::virtual_screen();
        let wa = win::work_area();
        {
            let c0 = win::cursor_pos();
            let h = start(CrosshairConfig::default()).expect("start");
            std::thread::sleep(Duration::from_millis(300));
            let c1 = win::cursor_pos();
            assert!(h.is_running());
            let ls = lines();
            assert_eq!(ls.len(), 2);
            let rects: Vec<Rect4> = ls.iter().map(|h| rect_of(*h)).collect();
            let vline = rects.iter().find(|r| r.2 == 1).expect("vertical line");
            let hline = rects.iter().find(|r| r.3 == 1).expect("horizontal line");
            assert_eq!((vline.1, vline.3), (vs.1, vs.3));
            assert_eq!((hline.0, hline.2), (vs.0, vs.2));
            if c0 == c1 {
                assert_eq!((vline.0, hline.1), (c1.0, c1.1));
            }
            for l in &ls {
                // SAFETY: queries on windows of this process.
                unsafe {
                    assert_ne!(IsWindowVisible(*l), 0);
                    let ex = GetWindowLongW(*l, GWL_EXSTYLE) as u32;
                    assert_ne!(ex & WS_EX_TRANSPARENT, 0);
                    assert_ne!(ex & WS_EX_TOOLWINDOW, 0);
                    assert_ne!(ex & WS_EX_TOPMOST, 0);
                }
            }
            let p = panel();
            assert!(!p.is_null());
            assert_eq!(rect_of(p), (wa.0 + wa.2 - 244, wa.1 + wa.3 - 284, 244, 284));
            h.stop();
            h.stop();
            std::thread::sleep(Duration::from_millis(200));
            assert!(!h.is_running());
            assert!(lines().is_empty());
            assert!(panel().is_null());
        }
        // Dot style, thick, wide panel: only one small window is visible.
        let cfg = CrosshairConfig {
            style: STYLE_DOT,
            thin: false,
            size: 300,
            ..Default::default()
        };
        let h = start(cfg).expect("start dot");
        std::thread::sleep(Duration::from_millis(300));
        assert!(h.is_running());
        let visible: Vec<Rect4> = lines()
            .into_iter()
            // SAFETY: visibility query on a window of this process.
            .filter(|w| unsafe { IsWindowVisible(*w) } != 0)
            .map(rect_of)
            .collect();
        assert_eq!(visible.len(), 1);
        assert_eq!((visible[0].2, visible[0].3), (9, 9));
        assert_eq!(
            rect_of(panel()),
            (wa.0 + wa.2 - 304, wa.1 + wa.3 - 284, 304, 284)
        );
        drop(h);
        assert!(lines().is_empty() && panel().is_null());
    }
}
