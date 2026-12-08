//! Thin, safe-ish wrappers over the Win32 calls ZashCapture needs.
//! Every `unsafe` block is small and releases the handles it opens.

use crate::img::Shot;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub type Rect4 = (i32, i32, i32, i32); // x, y, w, h

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn local_time_fields() -> [u16; 6] {
    let mut now = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut now) };
    [
        now.wYear,
        now.wMonth,
        now.wDay,
        now.wHour,
        now.wMinute,
        now.wSecond,
    ]
}
// ---------------------------------------------------------------- process / DPI

pub fn init_dpi() {
    unsafe {
        SetProcessDPIAware();
    }
}

/// UI scale factor of the system DPI (1.0 at 96 dpi).
pub fn dpi_scale() -> f32 {
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return 1.0;
        }
        let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32);
        ReleaseDC(std::ptr::null_mut(), dc);
        if dpi <= 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }
}

pub fn virtual_screen() -> Rect4 {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

pub fn primary_screen() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// Usable desktop rectangle on the primary monitor (without the taskbar).
pub fn work_area() -> Rect4 {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut c_void, 0) != 0 {
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        } else {
            let (w, h) = primary_screen();
            (0, 0, w, h)
        }
    }
}

// ---------------------------------------------------------------- own window

struct Find {
    pid: u32,
    found: HWND,
}

unsafe extern "system" fn find_cb(hwnd: HWND, lp: LPARAM) -> i32 {
    let f = &mut *(lp as *mut Find);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == f.pid && GetWindow(hwnd, GW_OWNER).is_null() && class_name(hwnd) == "MINIQUADAPP" {
        f.found = hwnd;
        return 0;
    }
    1
}

pub fn own_window() -> isize {
    unsafe {
        let mut f = Find {
            pid: GetCurrentProcessId(),
            found: std::ptr::null_mut(),
        };
        EnumWindows(Some(find_cb), &mut f as *mut _ as LPARAM);
        f.found as isize
    }
}

fn h(hwnd: isize) -> HWND {
    hwnd as HWND
}

pub fn hide_window(hwnd: isize) {
    unsafe {
        ShowWindow(h(hwnd), SW_HIDE);
    }
}

pub fn show_window(hwnd: isize) {
    unsafe {
        ShowWindow(h(hwnd), SW_SHOW);
    }
}

pub fn focus_window(hwnd: isize) {
    unsafe {
        // The ALT tap lets a process that just received input take the foreground.
        keybd_event(VK_MENU as u8, 0, 0, 0);
        keybd_event(VK_MENU as u8, 0, KEYEVENTF_KEYUP, 0);
        SetForegroundWindow(h(hwnd));
    }
}

/// True while `hwnd` is the foreground window; menus close when focus moves elsewhere.
pub fn is_foreground(hwnd: isize) -> bool {
    unsafe { GetForegroundWindow() == h(hwnd) }
}

pub fn set_title(hwnd: isize, title: &str) {
    unsafe {
        SetWindowTextW(h(hwnd), wide(title).as_ptr());
    }
}

/// Place the window behind everything without activating it (used by `--screenshot`).
pub fn send_to_bottom(hwnd: isize) {
    unsafe {
        SetWindowPos(
            h(hwnd),
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Keep the window out of screenshots/recordings made by screen capture APIs (Windows 10 2004+).
pub fn exclude_from_capture(hwnd: isize, exclude: bool) -> bool {
    unsafe { SetWindowDisplayAffinity(h(hwnd), if exclude { 0x11 } else { 0 }) != 0 }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// Fixed-size window without a title bar; the toolbar draws its own drag strip.
    Toolbar,
    /// Window without a native frame; the Rust title strip (chrome.rs) moves, resizes and closes it.
    Window,
}

/// Work area (desktop minus taskbar) of the monitor nearest to `rect`.
fn work_area_near(rect: &RECT) -> RECT {
    unsafe {
        let monitor = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rcWork
        } else {
            let (x, y, w, h) = virtual_screen();
            RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            }
        }
    }
}

/// Place a span of `size` starting at `pos` inside `[lo, hi)`; pin it to `lo` when it cannot fit.
fn fit_span(pos: i32, size: i32, lo: i32, hi: i32) -> i32 {
    if size >= hi - lo {
        lo
    } else {
        pos.clamp(lo, hi - size)
    }
}

/// Window style and extended style for a frame kind.
fn frame_styles(frame: Frame) -> (u32, u32) {
    let style = WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_POPUP | WS_VISIBLE;
    let ex = if frame == Frame::Toolbar {
        WS_EX_APPWINDOW | WS_EX_TOOLWINDOW
    } else {
        WS_EX_APPWINDOW
    };
    (style, ex)
}

/// Like `set_framed`, with the window centred in the work area of the monitor it is on now.
pub fn set_framed_centered(hwnd: isize, frame: Frame, cw: i32, ch: i32, topmost: bool) {
    let (style, ex) = frame_styles(frame);
    let mut r = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: ch,
    };
    let mut cur = RECT::default();
    unsafe {
        AdjustWindowRectEx(&mut r, style, 0, ex);
        GetWindowRect(h(hwnd), &mut cur);
    }
    let work = work_area_near(&cur);
    let (w, hgt) = (r.right - r.left, r.bottom - r.top);
    let x = work.left + (work.right - work.left - w) / 2;
    let y = work.top + (work.bottom - work.top - hgt) / 2;
    set_framed(hwnd, frame, Some(x), Some(y), cw, ch, topmost);
}

/// Cursor shown over our window. Windows reads the window-class cursor, so it survives WM_SETCURSOR.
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

pub fn set_cursor(hwnd: isize, cursor: Cursor) {
    let id = match cursor {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Cross => IDC_CROSS,
        Cursor::Hand => IDC_HAND,
        Cursor::SizeWE => IDC_SIZEWE,
        Cursor::SizeNS => IDC_SIZENS,
        Cursor::SizeNWSE => IDC_SIZENWSE,
        Cursor::SizeNESW => IDC_SIZENESW,
    };
    unsafe {
        let c = LoadCursorW(std::ptr::null_mut(), id);
        SetClassLongPtrW(h(hwnd), GCLP_HCURSOR, c as isize);
    }
}

/// Turn the window into a normal framed window with the given client size at (x, y) (outer position).
/// A missing coordinate keeps the current one. The result always lies inside the work area of the
/// monitor nearest to the window, so a stale saved position cannot leave it off-screen.
pub fn set_framed(
    hwnd: isize,
    frame: Frame,
    x: Option<i32>,
    y: Option<i32>,
    cw: i32,
    ch: i32,
    topmost: bool,
) {
    set_toolbar_accessibility(false);
    unsafe {
        let (style, ex) = frame_styles(frame);
        SetWindowLongPtrW(h(hwnd), GWL_STYLE, style as isize);
        SetWindowLongPtrW(h(hwnd), GWL_EXSTYLE, ex as isize);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: cw,
            bottom: ch,
        };
        AdjustWindowRectEx(&mut r, style, 0, ex);
        let (w, hgt) = (r.right - r.left, r.bottom - r.top);
        let mut cur = RECT::default();
        GetWindowRect(h(hwnd), &mut cur);
        let (x0, y0) = (x.unwrap_or(cur.left), y.unwrap_or(cur.top));
        let probe = RECT {
            left: x0,
            top: y0,
            right: x0 + w,
            bottom: y0 + hgt,
        };
        let work = work_area_near(&probe);
        SetWindowRgn(h(hwnd), std::ptr::null_mut(), 0);
        SetWindowPos(
            h(hwnd),
            if topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            fit_span(x0, w, work.left, work.right),
            fit_span(y0, hgt, work.top, work.bottom),
            w,
            hgt,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
    }
}

/// Places a menu window whose main column stays at screen x `anchor_x` (`main_w` px wide), sized
/// `cw` x `ch`. When the menu does not fit to the right of the column, the window grows to the
/// left instead, so the column stays under the pointer. Returns true for that left layout.
pub fn set_menu_framed(hwnd: isize, anchor_x: i32, y: i32, main_w: i32, cw: i32, ch: i32) -> bool {
    let probe = RECT {
        left: anchor_x,
        top: y,
        right: anchor_x + cw,
        bottom: y + ch,
    };
    let left = anchor_x + cw > work_area_near(&probe).right;
    let x = if left {
        anchor_x + main_w - cw
    } else {
        anchor_x
    };
    set_framed(hwnd, Frame::Toolbar, Some(x), Some(y), cw, ch, true);
    left
}

/// Clips the window to the union of rounded `rects` ([x, y, w, h] in window pixels), so the
/// empty corner beside a shorter menu column shows what is behind instead of window background.
pub fn set_menu_region(hwnd: isize, rects: &[[i32; 4]]) {
    unsafe {
        let rgn = CreateRectRgn(0, 0, 0, 0);
        for r in rects {
            let part = CreateRoundRectRgn(r[0], r[1], r[0] + r[2] + 1, r[1] + r[3] + 1, 12, 12);
            CombineRgn(rgn, rgn, part, RGN_OR);
            DeleteObject(part);
        }
        if SetWindowRgn(h(hwnd), rgn, 1) == 0 {
            DeleteObject(rgn);
        }
    }
}

/// Common-control toolbar styles (commctrl.h): keep the control at its declared size and position.
const CCS_NORESIZE: u32 = 0x0000_0004;
const CCS_NOPARENTALIGN: u32 = 0x0000_0008;

/// Add a real native accessibility hierarchy for the immediate-mode toolbar.
/// The one-pixel controls do not cover the canvas or intercept normal toolbar clicks.
static TOOLBAR_A11Y: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Show or hide the accessibility toolbar; it must be hidden on every screen except the toolbar
/// because the control swallows mouse clicks in the rectangle it occupies.
pub fn set_toolbar_accessibility(visible: bool) {
    let t = TOOLBAR_A11Y.load(std::sync::atomic::Ordering::Relaxed);
    if t != 0 {
        unsafe {
            ShowWindow(t as HWND, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }
}

pub fn install_toolbar_accessibility(hwnd: isize) {
    unsafe {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        InitCommonControlsEx(&controls);
        let toolbar = CreateWindowExW(
            WS_EX_TRANSPARENT,
            wide("ToolbarWindow32").as_ptr(),
            wide("TBXToolbar2").as_ptr(),
            WS_CHILD | WS_VISIBLE | CCS_NORESIZE | CCS_NOPARENTALIGN,
            0,
            57,
            347,
            1,
            h(hwnd),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        if toolbar.is_null() {
            return;
        }
        // Hit-testing must never reach this control: a common-control toolbar otherwise grows to
        // the full button row at the top and swallows the title-bar drag and every click there.
        SetWindowRgn(toolbar, CreateRectRgn(0, 0, 0, 0), 0);
        TOOLBAR_A11Y.store(toolbar as isize, std::sync::atomic::Ordering::Relaxed);
        let labels = [
            "Open File in Editor",
            "Capture Active Window",
            "Capture Window / Object",
            "Capture Rectangular Region",
            "Capture Freehand Region",
            "Capture Full Screen",
            "Capture Scrolling Window",
            "Capture Fixed-Size Region",
            "Screen Recorder",
            "Output",
            "Settings",
        ];
        for (i, label) in labels.iter().enumerate() {
            CreateWindowExW(
                WS_EX_TRANSPARENT,
                wide("BUTTON").as_ptr(),
                wide(label).as_ptr(),
                WS_CHILD | WS_VISIBLE | BS_OWNERDRAW as u32,
                i as i32 * 29,
                0,
                1,
                1,
                toolbar,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
        }
    }
}

/// Borderless, topmost window covering the rectangle (used for selection overlays).
pub fn set_overlay(hwnd: isize, rect: Rect4) {
    set_toolbar_accessibility(false);
    unsafe {
        SetWindowLongPtrW(h(hwnd), GWL_STYLE, (WS_POPUP | WS_VISIBLE) as isize);
        SetWindowLongPtrW(
            h(hwnd),
            GWL_EXSTYLE,
            (WS_EX_TOPMOST | WS_EX_TOOLWINDOW) as isize,
        );
        SetWindowPos(
            h(hwnd),
            HWND_TOPMOST,
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
    }
    focus_window(hwnd);
}

pub fn window_pos(hwnd: isize) -> (i32, i32) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(h(hwnd), &mut r);
        (r.left, r.top)
    }
}

pub fn window_size(hwnd: isize) -> (i32, i32) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(h(hwnd), &mut r);
        (r.right - r.left, r.bottom - r.top)
    }
}

// ---------------------------------------------------------------- screen capture

/// Copy a screen rectangle (virtual-desktop coordinates). Optionally draws the mouse pointer.
pub fn capture_rect(x: i32, y: i32, w: i32, hgt: i32, with_cursor: bool) -> Result<Shot, String> {
    if w <= 0 || hgt <= 0 || w > 32768 || hgt > 32768 {
        return Err("Dimensões de captura inválidas".into());
    }
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return Err("Não foi possível acessar a tela".into());
        }
        let mem = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -hgt;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(
            screen,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if mem.is_null() || bmp.is_null() || bits.is_null() {
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            if !mem.is_null() {
                DeleteDC(mem);
            }
            ReleaseDC(std::ptr::null_mut(), screen);
            return Err("Não foi possível criar o buffer de captura".into());
        }
        let old = SelectObject(mem, bmp);
        let ok = BitBlt(mem, 0, 0, w, hgt, screen, x, y, SRCCOPY | CAPTUREBLT);
        if ok != 0 && with_cursor {
            draw_cursor(mem, x, y);
        }
        let n = (w as usize) * (hgt as usize) * 4;
        let mut px = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
        SelectObject(mem, old);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        if ok == 0 {
            return Err("A cópia dos pixels da tela falhou (BitBlt)".into());
        }
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        Ok(Shot {
            w: w as u32,
            h: hgt as u32,
            rgba: px,
        })
    }
}

unsafe fn draw_cursor(mem: HDC, ox: i32, oy: i32) {
    let mut ci: CURSORINFO = std::mem::zeroed();
    ci.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
    if GetCursorInfo(&mut ci) == 0 || ci.flags != CURSOR_SHOWING {
        return;
    }
    let mut ii: ICONINFO = std::mem::zeroed();
    if GetIconInfo(ci.hCursor, &mut ii) != 0 {
        let x = ci.ptScreenPos.x - ii.xHotspot as i32 - ox;
        let y = ci.ptScreenPos.y - ii.yHotspot as i32 - oy;
        DrawIconEx(
            mem,
            x,
            y,
            ci.hCursor,
            0,
            0,
            0,
            std::ptr::null_mut(),
            DI_NORMAL,
        );
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask);
        }
        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor);
        }
    }
}

pub fn capture_virtual(with_cursor: bool) -> Result<(Shot, Rect4), String> {
    let v = virtual_screen();
    capture_rect(v.0, v.1, v.2, v.3, with_cursor).map(|s| (s, v))
}

// ---------------------------------------------------------------- windows & objects

#[derive(Clone, Debug)]
pub struct WinInfo {
    pub rect: Rect4,
    pub top: usize,
    pub child: bool,
}

fn class_name(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

/// Visible frame of a top-level window (excludes the invisible resize margin on Windows 10/11).
pub fn frame_rect(hwnd: isize) -> Option<Rect4> {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            h(hwnd),
            9,
            &mut r as *mut _ as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr != 0 && GetWindowRect(h(hwnd), &mut r) == 0 {
            return None;
        }
        Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

fn is_cloaked(hwnd: HWND) -> bool {
    unsafe {
        let mut v: u32 = 0;
        DwmGetWindowAttribute(hwnd, 14, &mut v as *mut _ as *mut c_void, 4) == 0 && v != 0
    }
}

struct Collect {
    out: Vec<WinInfo>,
    skip: isize,
    cur_top: usize,
    with_children: bool,
}

unsafe extern "system" fn child_cb(hwnd: HWND, lp: LPARAM) -> i32 {
    let c = &mut *(lp as *mut Collect);
    if IsWindowVisible(hwnd) != 0 {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut r) != 0 && r.right - r.left > 3 && r.bottom - r.top > 3 {
            c.out.push(WinInfo {
                rect: (r.left, r.top, r.right - r.left, r.bottom - r.top),
                top: c.cur_top,
                child: true,
            });
        }
    }
    1
}

unsafe extern "system" fn top_cb(hwnd: HWND, lp: LPARAM) -> i32 {
    let c = &mut *(lp as *mut Collect);
    if hwnd as isize == c.skip
        || IsWindowVisible(hwnd) == 0
        || IsIconic(hwnd) != 0
        || is_cloaked(hwnd)
    {
        return 1;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TRANSPARENT != 0 && ex & WS_EX_LAYERED != 0 {
        return 1;
    }
    let cls = class_name(hwnd);
    if cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd" && false {
        return 1;
    }
    if let Some(rect) = frame_rect(hwnd as isize) {
        if rect.2 <= 0 || rect.3 <= 0 {
            return 1;
        }
        let idx = c.out.len();
        c.out.push(WinInfo {
            rect,
            top: idx,
            child: false,
        });
        if c.with_children {
            c.cur_top = idx;
            EnumChildWindows(hwnd, Some(child_cb), lp);
        }
    }
    1
}

/// Visible top-level windows in Z order (front first), each followed by its visible child controls.
pub fn list_windows(skip: isize, with_children: bool) -> Vec<WinInfo> {
    let mut c = Collect {
        out: Vec::new(),
        skip,
        cur_top: 0,
        with_children,
    };
    unsafe {
        EnumWindows(Some(top_cb), &mut c as *mut _ as LPARAM);
    }
    c.out
}

/// The window or control under a screen point: front-most top-level, then its smallest child there.
pub fn pick_at(list: &[WinInfo], x: i32, y: i32, objects: bool) -> Option<&WinInfo> {
    let inside = |r: &Rect4| x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3;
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

/// The top-level window that currently has the foreground, if any.
pub fn foreground_top_level() -> Option<isize> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return None;
        }
        // Use the top-level ancestor so a focused child still yields the whole window.
        let root = GetAncestor(fg, GA_ROOT);
        Some((if root.is_null() { fg } else { root }) as isize)
    }
}

/// Frame of a window worth capturing; minimised windows sit off-screen, so they yield `None`.
pub fn capturable_rect(hwnd: isize) -> Option<Rect4> {
    if hwnd == 0 || unsafe { IsIconic(h(hwnd)) } != 0 {
        return None;
    }
    frame_rect(hwnd)
}

// ---------------------------------------------------------------- input

pub fn key_down(vk: i32) -> bool {
    unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

/// True while the left mouse button is held (global state, not window messages).
pub fn left_button_down() -> bool {
    key_down(VK_LBUTTON as i32)
}

pub fn cursor_pos() -> (i32, i32) {
    unsafe {
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        (p.x, p.y)
    }
}

pub fn set_cursor_pos(x: i32, y: i32) {
    unsafe {
        SetCursorPos(x, y);
    }
}

/// Spin the mouse wheel (negative scrolls down) with the pointer where it is.
pub fn wheel(delta: i32) {
    unsafe {
        mouse_event(MOUSEEVENTF_WHEEL, 0, 0, delta, 0);
    }
}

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
    if key_down(VK_CONTROL as i32) {
        mods |= MOD_CONTROL;
    }
    if key_down(VK_MENU as i32) {
        mods |= MOD_ALT;
    }
    if key_down(VK_SHIFT as i32) {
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

/// Background thread that owns RegisterHotKey registrations and reports presses.
pub struct Hotkeys {
    thread_id: u32,
    shared: Arc<Mutex<Vec<(i32, u32, u32)>>>,
}

const WM_APP_REREG: u32 = WM_APP + 1;

impl Hotkeys {
    pub fn start(tx: Sender<i32>) -> Hotkeys {
        let shared: Arc<Mutex<Vec<(i32, u32, u32)>>> = Arc::new(Mutex::new(Vec::new()));
        let (idtx, idrx) = std::sync::mpsc::channel();
        let sh = shared.clone();
        std::thread::spawn(move || unsafe {
            let mut msg: MSG = std::mem::zeroed();
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE); // create the queue
            let _ = idtx.send(GetCurrentThreadId());
            let mut registered: Vec<i32> = Vec::new();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_APP_REREG {
                    for id in registered.drain(..) {
                        UnregisterHotKey(std::ptr::null_mut(), id);
                    }
                    for (id, mods, vk) in sh.lock().unwrap().iter() {
                        if RegisterHotKey(std::ptr::null_mut(), *id, mods | MOD_NOREPEAT, *vk) != 0
                        {
                            registered.push(*id);
                        }
                    }
                } else if msg.message == WM_HOTKEY {
                    if !registered.contains(&(msg.wParam as i32)) {
                        continue;
                    }
                    let _ = tx.send(msg.wParam as i32);
                }
            }
        });
        let thread_id = idrx.recv().unwrap_or(0);
        Hotkeys { thread_id, shared }
    }

    /// Replace the registered set: (id, modifiers, virtual key).
    pub fn set(&self, list: Vec<(i32, u32, u32)>) {
        *self.shared.lock().unwrap() = list;
        unsafe {
            PostThreadMessageW(self.thread_id, WM_APP_REREG, 0, 0);
        }
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        if self.thread_id != 0 {
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
        }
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

const CF_DIB: u32 = 8;

/// Put the picture on the clipboard as a 24-bit DIB (and as "PNG" when it has transparency).
pub fn clipboard_set_image(s: &Shot) -> Result<(), String> {
    if s.is_empty() {
        return Err("Imagem vazia".into());
    }
    let flat = s.flatten([255, 255, 255]);
    let stride = ((flat.w * 3 + 3) / 4 * 4) as usize;
    let mut dib = vec![0u8; 40 + stride * flat.h as usize];
    dib[0..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&(flat.w as i32).to_le_bytes());
    dib[8..12].copy_from_slice(&(flat.h as i32).to_le_bytes()); // positive = bottom-up
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&24u16.to_le_bytes());
    dib[20..24].copy_from_slice(&((stride * flat.h as usize) as u32).to_le_bytes());
    for y in 0..flat.h as usize {
        let dst = 40 + (flat.h as usize - 1 - y) * stride;
        for x in 0..flat.w as usize {
            let p = flat.px(x as u32, y as u32);
            dib[dst + x * 3] = p[2];
            dib[dst + x * 3 + 1] = p[1];
            dib[dst + x * 3 + 2] = p[0];
        }
    }
    let png = if s.has_alpha() {
        crate::img::encode(s, crate::img::Format::Png, 90).ok()
    } else {
        None
    };
    unsafe {
        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if !opened {
            return Err("A área de transferência está ocupada".into());
        }
        EmptyClipboard();
        let put = |fmt: u32, data: &[u8]| -> bool {
            let hm = GlobalAlloc(GMEM_MOVEABLE, data.len());
            if hm.is_null() {
                return false;
            }
            let p = GlobalLock(hm) as *mut u8;
            if p.is_null() {
                return false;
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            GlobalUnlock(hm);
            !SetClipboardData(fmt, hm as _).is_null()
        };
        let ok = put(CF_DIB, &dib);
        if let Some(png) = png {
            let f = RegisterClipboardFormatW(wide("PNG").as_ptr());
            if f != 0 {
                put(f, &png);
            }
        }
        CloseClipboard();
        if ok {
            Ok(())
        } else {
            Err("Falha ao gravar na área de transferência".into())
        }
    }
}

/// Read a picture from the clipboard (24/32-bit uncompressed DIB or "PNG").
pub fn clipboard_get_image() -> Option<Shot> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let mut result = None;
        let pngf = RegisterClipboardFormatW(wide("PNG").as_ptr());
        if pngf != 0 && IsClipboardFormatAvailable(pngf) != 0 {
            let hm = GetClipboardData(pngf);
            if !hm.is_null() {
                let size = GlobalSize(hm as _);
                let p = GlobalLock(hm as _) as *const u8;
                if !p.is_null() {
                    result = crate::img::decode(std::slice::from_raw_parts(p, size)).ok();
                    GlobalUnlock(hm as _);
                }
            }
        }
        if result.is_none() && IsClipboardFormatAvailable(CF_DIB) != 0 {
            let hm = GetClipboardData(CF_DIB);
            if !hm.is_null() {
                let size = GlobalSize(hm as _);
                let p = GlobalLock(hm as _) as *const u8;
                if !p.is_null() {
                    result = dib_to_shot(std::slice::from_raw_parts(p, size));
                    GlobalUnlock(hm as _);
                }
            }
        }
        CloseClipboard();
        result
    }
}

fn dib_to_shot(d: &[u8]) -> Option<Shot> {
    if d.len() < 40 {
        return None;
    }
    let rd = |o: usize| i32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let hdr = rd(0) as usize;
    let (w, hh) = (rd(4), rd(8));
    let bpp = u16::from_le_bytes([d[14], d[15]]) as usize;
    let comp = rd(16);
    if comp != 0 && comp != 3 || (bpp != 24 && bpp != 32) || w <= 0 || hh == 0 {
        return None;
    }
    let top_down = hh < 0;
    let (w, hgt) = (w as usize, hh.unsigned_abs() as usize);
    let mut off = hdr;
    if comp == 3 {
        off += 12;
    }
    let stride = (w * bpp / 8 + 3) / 4 * 4;
    if d.len() < off + stride * hgt {
        return None;
    }
    let mut s = Shot::new(w as u32, hgt as u32);
    for y in 0..hgt {
        let sy = if top_down { y } else { hgt - 1 - y };
        let row = &d[off + sy * stride..];
        for x in 0..w {
            let b = bpp / 8;
            s.set(
                x as u32,
                y as u32,
                [row[x * b + 2], row[x * b + 1], row[x * b], 255],
            );
        }
    }
    Some(s)
}

// ---------------------------------------------------------------- shell

use windows_sys::Win32::UI::Shell::ShellExecuteW;

pub fn open_with_shell(verb: &str, path: &str) -> bool {
    unsafe {
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            wide(verb).as_ptr(),
            wide(path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        r as isize > 32
    }
}

/// Folder where the user keeps pictures/videos: `%USERPROFILE%\<sub>`.
pub fn user_folder(sub: &str) -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| ".".into())
        .join(sub)
}

pub fn app_data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("ZASHCAPTURE_HOME") {
        return PathBuf::from(p);
    }
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| ".".into())
        .join("ZashCapture")
}

// ---------------------------------------------------------------- status notice

static NOTICE_CLASS: std::sync::Once = std::sync::Once::new();

unsafe extern "system" fn notice_proc(hwnd: HWND, msg: u32, wp: usize, lp: LPARAM) -> isize {
    if msg == WM_PAINT {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let brush = CreateSolidBrush(0x0000_F0FF); // BGR: light yellow
        FillRect(dc, &r, brush);
        DeleteObject(brush);
        SetBkMode(dc, 1);
        let mut buf = [0u16; 160];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        DrawTextW(
            dc,
            buf.as_ptr(),
            n,
            &mut r,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        EndPaint(hwnd, &ps);
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Small topmost, non-activating text strip that is excluded from screen captures.
/// Must be created, pumped and dropped on the same thread.
pub struct Notice(HWND);

impl Notice {
    pub fn show(text: &str, at: Rect4) -> Option<Notice> {
        unsafe {
            let inst =
                windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
            let name = wide("ZashNotice");
            NOTICE_CLASS.call_once(|| {
                let mut wc: WNDCLASSW = std::mem::zeroed();
                wc.lpfnWndProc = Some(notice_proc);
                wc.hInstance = inst;
                wc.lpszClassName = name.as_ptr();
                RegisterClassW(&wc);
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                name.as_ptr(),
                wide(text).as_ptr(),
                WS_POPUP | WS_VISIBLE,
                at.0,
                at.1,
                at.2,
                at.3,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }
            SetWindowDisplayAffinity(hwnd, 0x11);
            Some(Notice(hwnd))
        }
    }

    pub fn set_text(&self, text: &str) {
        unsafe {
            SetWindowTextW(self.0, wide(text).as_ptr());
            InvalidateRect(self.0, std::ptr::null(), 1);
        }
    }

    pub fn pump(&self) {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, self.0, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for Notice {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

// ---------------------------------------------------------------- native popup menus

/// One entry of a native popup menu (checkmarks, disabled items, separators, submenus).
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

// ---------------------------------------------------------------- misc shell helpers

/// Put plain text on the clipboard (CF_UNICODETEXT).
pub fn clipboard_set_text(text: &str) -> Result<(), String> {
    const CF_UNICODETEXT: u32 = 13;
    let w = wide(text);
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("Não foi possível abrir a área de transferência".into());
        }
        EmptyClipboard();
        let bytes = w.len() * 2;
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let mut ok = false;
        if !mem.is_null() {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                GlobalUnlock(mem);
                ok = !SetClipboardData(CF_UNICODETEXT, mem as _).is_null();
            }
            if !ok {
                windows_sys::Win32::Foundation::GlobalFree(mem);
            }
        }
        CloseClipboard();
        if ok {
            Ok(())
        } else {
            Err("Falha ao gravar texto na área de transferência".into())
        }
    }
}

/// Rectangle of the monitor that contains the mouse pointer.
pub fn monitor_at_cursor() -> Rect4 {
    unsafe {
        let (x, y) = cursor_pos();
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            let r = mi.rcMonitor;
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        } else {
            virtual_screen()
        }
    }
}

/// Short confirmation sound when a capture is taken.
pub fn play_capture_sound() {
    unsafe {
        windows_sys::Win32::Media::Audio::PlaySoundW(
            wide("SystemAsterisk").as_ptr(),
            std::ptr::null_mut(),
            windows_sys::Win32::Media::Audio::SND_ALIAS
                | windows_sys::Win32::Media::Audio::SND_ASYNC
                | windows_sys::Win32::Media::Audio::SND_NODEFAULT,
        );
    }
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "ZashCapture";

/// Add/remove this executable from the per-user Windows start-up list.
pub fn set_run_at_startup(enable: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        ) != 0
        {
            return Err("Não foi possível abrir a chave de inicialização do Windows".into());
        }
        let r = if enable {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = wide(&format!("\"{}\" --minimized", exe.display()));
            RegSetValueExW(
                key,
                wide(RUN_VALUE).as_ptr(),
                0,
                REG_SZ,
                cmd.as_ptr() as *const u8,
                (cmd.len() * 2) as u32,
            )
        } else {
            let r = RegDeleteValueW(key, wide(RUN_VALUE).as_ptr());
            if r == 2 {
                0
            } else {
                r
            } // ERROR_FILE_NOT_FOUND: already absent
        };
        RegCloseKey(key);
        if r == 0 {
            Ok(())
        } else {
            Err("Não foi possível atualizar a inicialização automática".into())
        }
    }
}

/// Local and connected printers, plus the name of the default one.
pub fn printers() -> (Vec<String>, Option<String>) {
    use windows_sys::Win32::Graphics::Printing::{EnumPrintersW, PRINTER_INFO_4W};
    const LOCAL_AND_CONNECTIONS: u32 = 2 | 4;
    const LEVEL_4: u32 = 4;
    unsafe {
        let mut bytes = 0u32;
        let mut count = 0u32;
        EnumPrintersW(
            LOCAL_AND_CONNECTIONS,
            std::ptr::null_mut(),
            LEVEL_4,
            std::ptr::null_mut(),
            0,
            &mut bytes,
            &mut count,
        );
        // u64 storage keeps the buffer aligned for PRINTER_INFO_4W
        let mut buf = vec![0u64; (bytes as usize).div_ceil(8).max(1)];
        let cap = bytes;
        if EnumPrintersW(
            LOCAL_AND_CONNECTIONS,
            std::ptr::null_mut(),
            LEVEL_4,
            buf.as_mut_ptr() as *mut u8,
            cap,
            &mut bytes,
            &mut count,
        ) == 0
        {
            return (Vec::new(), default_printer());
        }
        let list =
            std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, count as usize);
        let names = list.iter().map(|p| from_wide(p.pPrinterName)).collect();
        (names, default_printer())
    }
}

/// Name of the default printer, if one is configured.
pub fn default_printer() -> Option<String> {
    use windows_sys::Win32::Graphics::Printing::GetDefaultPrinterW;
    unsafe {
        let mut len = 0u32;
        GetDefaultPrinterW(std::ptr::null_mut(), &mut len);
        if len == 0 {
            return None;
        }
        let mut name = vec![0u16; len as usize];
        if GetDefaultPrinterW(name.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        Some(from_wide(name.as_ptr()))
    }
}

/// Copies a NUL-terminated UTF-16 string.
///
/// # Safety
/// `p` must point to a valid NUL-terminated UTF-16 string.
unsafe fn from_wide(p: *const u16) -> String {
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Print a picture on the named printer (no dialog).
pub fn print_shot(s: &Shot, printer: &str) -> Result<(), String> {
    unsafe {
        let name = wide(printer);
        let dc: HDC = CreateDCW(
            wide("WINSPOOL").as_ptr(),
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
        );
        if dc.is_null() {
            return Err("Não foi possível acessar a impressora".into());
        }
        use windows_sys::Win32::Storage::Xps::{EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
        let mut doc: DOCINFOW = std::mem::zeroed();
        doc.cbSize = std::mem::size_of::<DOCINFOW>() as i32;
        let name = wide("ZashCapture");
        doc.lpszDocName = name.as_ptr();
        if StartDocW(dc, &doc) <= 0 {
            DeleteDC(dc);
            return Err("A impressora recusou o documento".into());
        }
        StartPage(dc);
        let pw = GetDeviceCaps(dc, HORZRES as i32);
        let ph = GetDeviceCaps(dc, VERTRES as i32);
        let scale = (pw as f32 / s.w as f32).min(ph as f32 / s.h as f32);
        let (dw, dh) = ((s.w as f32 * scale) as i32, (s.h as f32 * scale) as i32);
        let mut bgra = s.rgba.clone();
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = s.w as i32;
        info.bmiHeader.biHeight = -(s.h as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        SetStretchBltMode(dc, HALFTONE);
        let ok = StretchDIBits(
            dc,
            0,
            0,
            dw,
            dh,
            0,
            0,
            s.w as i32,
            s.h as i32,
            bgra.as_ptr() as *const c_void,
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        EndPage(dc);
        EndDoc(dc);
        DeleteDC(dc);
        if ok == 0 || ok == GDI_ERROR as i32 {
            Err("Falha ao enviar a imagem para a impressora".into())
        } else {
            Ok(())
        }
    }
}

/// Render single-line text with a real Windows font into an RGBA picture (used for captions).
/// `width` 0 sizes the picture to the text plus `pad` on every side.
pub fn render_text(
    text: &str,
    font_px: i32,
    fg: [u8; 3],
    bg: [u8; 3],
    pad: i32,
    min_width: u32,
) -> Option<Shot> {
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let face = wide("Segoe UI");
        let font = CreateFontW(
            -font_px.max(6),
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            1,
            0,
            0,
            5, // CLEARTYPE_QUALITY-like antialiasing
            0,
            face.as_ptr(),
        );
        let old_font = SelectObject(dc, font);
        let w16: Vec<u16> = text.encode_utf16().collect();
        let mut size = windows_sys::Win32::Foundation::SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, w16.as_ptr(), w16.len() as i32, &mut size);
        let w = ((size.cx + pad * 2).max(1) as u32).max(min_width);
        let hgt = (size.cy + pad * 2).max(1);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w as i32;
        info.bmiHeader.biHeight = -hgt;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(
            screen,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        let mut result = None;
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp);
            let brush = CreateSolidBrush(bg[0] as u32 | (bg[1] as u32) << 8 | (bg[2] as u32) << 16);
            let r = RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: hgt,
            };
            FillRect(dc, &r, brush);
            DeleteObject(brush);
            SetBkMode(dc, 1);
            SetTextColor(
                dc,
                fg[0] as u32 | (fg[1] as u32) << 8 | (fg[2] as u32) << 16,
            );
            let x = ((w as i32 - size.cx) / 2).max(pad);
            TextOutW(dc, x, pad, w16.as_ptr(), w16.len() as i32);
            let n = w as usize * hgt as usize * 4;
            let mut px = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
            for p in px.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            result = Some(Shot {
                w,
                h: hgt as u32,
                rgba: px,
            });
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        SelectObject(dc, old_font);
        DeleteObject(font);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        result
    }
}

// ---------------------------------------------------------------- window dragging & tray icon

/// Offset from the cursor to the window's top-left corner, taken when a drag starts.
pub fn drag_anchor(hwnd: isize) -> (i32, i32) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(h(hwnd), &mut r);
        let (cx, cy) = cursor_pos();
        (r.left - cx, r.top - cy)
    }
}

/// Move the window so its top-left corner keeps `anchor` from the cursor, inside the work area.
/// Called every frame while the button is held: a native move loop would pump messages from
/// inside the frame and re-enter the renderer, which aborts.
pub fn drag_to_cursor(hwnd: isize, anchor: (i32, i32)) {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(h(hwnd), &mut r) == 0 {
            return;
        }
        let (w, ht) = (r.right - r.left, r.bottom - r.top);
        let (cx, cy) = cursor_pos();
        let (x, y) = (cx + anchor.0, cy + anchor.1);
        let area = work_area_near(&RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + ht,
        });
        SetWindowPos(
            h(hwnd),
            HWND_TOP,
            fit_span(x, w, area.left, area.right),
            fit_span(y, ht, area.top, area.bottom),
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Minimise the window to the taskbar.
pub fn minimize(hwnd: isize) {
    unsafe {
        ShowWindow(h(hwnd), SW_MINIMIZE);
    }
}

/// Edge bits for `resize_start`: which sides of the window a grip moves.
pub const EDGE_LEFT: u8 = 1;
pub const EDGE_TOP: u8 = 2;
pub const EDGE_RIGHT: u8 = 4;
pub const EDGE_BOTTOM: u8 = 8;

/// Smallest window size a resize grip may reach, in pixels.
const MIN_RESIZE: (i32, i32) = (360, 260);

/// Window rectangle and cursor position taken when a resize grip is pressed.
pub struct ResizeGrab {
    cursor: (i32, i32),
    rect: RECT,
    edges: u8,
}

impl ResizeGrab {
    /// The edge bits this grip moves.
    pub fn edges(&self) -> u8 {
        self.edges
    }
}

pub fn resize_start(hwnd: isize, edges: u8) -> ResizeGrab {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(h(hwnd), &mut r);
        ResizeGrab {
            cursor: cursor_pos(),
            rect: r,
            edges,
        }
    }
}

/// Move the grabbed edges of the window with the cursor. Called every frame while the button is
/// held, like `drag_to_cursor`; the opposite edge stays put when a side hits `MIN_RESIZE`.
pub fn resize_to_cursor(hwnd: isize, grab: &ResizeGrab) {
    let (cx, cy) = cursor_pos();
    let (dx, dy) = (cx - grab.cursor.0, cy - grab.cursor.1);
    let e = grab.edges;
    let mut r = grab.rect;
    if e & EDGE_LEFT != 0 {
        r.left += dx;
    }
    if e & EDGE_RIGHT != 0 {
        r.right += dx;
    }
    if e & EDGE_TOP != 0 {
        r.top += dy;
    }
    if e & EDGE_BOTTOM != 0 {
        r.bottom += dy;
    }
    if r.right - r.left < MIN_RESIZE.0 {
        if e & EDGE_LEFT != 0 {
            r.left = r.right - MIN_RESIZE.0;
        } else {
            r.right = r.left + MIN_RESIZE.0;
        }
    }
    if r.bottom - r.top < MIN_RESIZE.1 {
        if e & EDGE_TOP != 0 {
            r.top = r.bottom - MIN_RESIZE.1;
        } else {
            r.bottom = r.top + MIN_RESIZE.1;
        }
    }
    unsafe {
        SetWindowPos(
            h(hwnd),
            HWND_TOP,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// What the notification-area icon reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// Left click on the icon: minimise/restore the toolbar.
    Toggle,
    /// Right click on the icon, at screen pixels (x, y); the host opens its menu there.
    Menu(i32, i32),
}

const WM_TRAY: u32 = WM_APP + 7;

struct TrayCtx {
    tx: Sender<TrayEvent>,
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: usize, lp: LPARAM) -> isize {
    if msg == WM_TRAY {
        let ctx = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TrayCtx;
        if !ctx.is_null() {
            let ctx = &*ctx;
            match (lp as u32) & 0xFFFF {
                WM_LBUTTONUP => {
                    let _ = ctx.tx.send(TrayEvent::Toggle);
                }
                WM_RBUTTONUP => {
                    let mut p = POINT { x: 0, y: 0 };
                    GetCursorPos(&mut p);
                    let _ = ctx.tx.send(TrayEvent::Menu(p.x, p.y));
                }
                _ => {}
            }
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// 16x16 icon painted at run time (small peak mark, same colours as the toolbar logo).
unsafe fn tray_icon() -> HICON {
    let mut rgba = vec![0u8; 16 * 16 * 4];
    let mut put = |x: i32, y: i32, c: [u8; 3]| {
        if (0..16).contains(&x) && (0..16).contains(&y) {
            let i = ((y * 16 + x) * 4) as usize;
            rgba[i..i + 4].copy_from_slice(&[c[2], c[1], c[0], 255]);
        }
    };
    for y in 0..16 {
        for x in 0..16 {
            // peak: left slope green, right slope red
            let top = 14 - ((x - 7i32).abs() * 2).min(13);
            if y >= top && y < 15 {
                put(x, y, if x < 8 { [10, 177, 94] } else { [238, 45, 64] });
            }
        }
    }
    let color = CreateBitmap(16, 16, 1, 32, rgba.as_ptr() as *const c_void);
    let mask = CreateBitmap(16, 16, 1, 1, std::ptr::null());
    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = CreateIconIndirect(&info);
    DeleteObject(color);
    DeleteObject(mask);
    icon
}

/// Notification-area icon living on its own thread.
pub struct Tray {
    thread_id: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Tray {
    pub fn start(tx: Sender<TrayEvent>, tip: &str) -> Option<Tray> {
        let tip = tip.to_string();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<u32>();
        let thread = std::thread::spawn(move || unsafe {
            let inst =
                windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
            let class = wide("ZashTray");
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(tray_proc);
            wc.hInstance = inst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                inst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                let _ = ready_tx.send(0);
                return;
            }
            let ctx = Box::into_raw(Box::new(TrayCtx { tx }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx as isize);
            let icon = tray_icon();
            let mut nid: windows_sys::Win32::UI::Shell::NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of_val(&nid) as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = windows_sys::Win32::UI::Shell::NIF_ICON
                | windows_sys::Win32::UI::Shell::NIF_MESSAGE
                | windows_sys::Win32::UI::Shell::NIF_TIP;
            nid.uCallbackMessage = WM_TRAY;
            nid.hIcon = icon;
            for (i, c) in tip.encode_utf16().take(120).enumerate() {
                nid.szTip[i] = c;
            }
            let added = windows_sys::Win32::UI::Shell::Shell_NotifyIconW(
                windows_sys::Win32::UI::Shell::NIM_ADD,
                &nid,
            ) != 0;
            let _ = ready_tx.send(if added { GetCurrentThreadId() } else { 0 });
            if added {
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                windows_sys::Win32::UI::Shell::Shell_NotifyIconW(
                    windows_sys::Win32::UI::Shell::NIM_DELETE,
                    &nid,
                );
            }
            DestroyWindow(hwnd);
            DestroyIcon(icon);
            drop(Box::from_raw(ctx));
        });
        let thread_id = ready_rx.recv().ok().filter(|id| *id != 0);
        match thread_id {
            Some(thread_id) => Some(Tray {
                thread_id,
                thread: Some(thread),
            }),
            None => {
                let _ = thread.join();
                None
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ---------------------------------------------------------------- editor menu bar support
// (paste at the end of win.rs; needs no extra windows-sys features)

/// True when the clipboard currently holds a picture (cheap: nothing is read or decoded).
pub fn clipboard_has_image() -> bool {
    unsafe {
        let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
        (png != 0 && IsClipboardFormatAvailable(png) != 0)
            || IsClipboardFormatAvailable(CF_DIB) != 0
            || IsClipboardFormatAvailable(2) != 0 // CF_BITMAP
    }
}
