//! Scrolling capture: wheel-scroll a window or control, grab frames and stitch them vertically.

use crate::img::{same_frame, Push, Shot, Stitcher};
use crate::win::{self, Rect4};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Hard ceiling so a never-ending feed cannot exhaust memory.
pub const MAX_HEIGHT: u32 = 60_000;
const NOTCH: i32 = 120;
const VK_ESCAPE: i32 = 0x1B;
const VK_SPACE: i32 = 0x20;

pub struct Outcome {
    pub shot: Shot,
}

/// Capture one frame and wait until it stops changing (smooth scrolling animations settle).
fn grab(rect: Rect4) -> Result<Shot, String> {
    let (x, y, w, h) = rect;
    let mut prev = win::capture_rect(x, y, w, h, false)?;
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(30));
        let next = win::capture_rect(x, y, w, h, false)?;
        if same_frame(&prev, &next) {
            return Ok(next);
        }
        prev = next;
    }
    Ok(prev)
}

/// Diagnostic log enabled by `ZASHCAPTURE_TRACE=<file>`; used by the parity tests.
fn trace(msg: &str) {
    if let Some(path) = std::env::var_os("ZASHCAPTURE_TRACE") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{msg}");
        }
    }
}

/// With tracing on, save a frame next to the log so mismatches can be inspected offline.
fn trace_frame(name: &str, shot: &Shot) {
    if let Some(path) = std::env::var_os("ZASHCAPTURE_TRACE") {
        let dir = std::path::Path::new(&path)
            .parent()
            .map(|p| p.to_path_buf());
        if let (Some(dir), Ok(png)) = (dir, crate::img::encode(shot, crate::img::Format::Png, 90)) {
            let _ = std::fs::write(dir.join(name), png);
        }
    }
}

/// Scroll the content under `rect` with the mouse wheel until the end, Esc/Space, or `cancel`.
pub fn capture(rect: Rect4, interval_ms: u64, cancel: &AtomicBool) -> Result<Outcome, String> {
    #[cfg(not(windows))]
    win::continuous_capture()?;
    let (x, y, w, h) = rect;
    let wa = win::work_area();
    let notice = win::Notice::show(
        "Rolando… pressione Esc para parar",
        (wa.0 + (wa.2 - 340) / 2, wa.1 + wa.3 - 24, 340, 22),
    );
    let stop =
        || cancel.load(Ordering::Relaxed) || win::key_down(VK_ESCAPE) || win::key_down(VK_SPACE);
    let wait = |ms: u64| {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if let Some(n) = &notice {
                n.pump();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    // The click that picked the target may still be held; releasing mid-drag would select text.
    let limit = Instant::now() + Duration::from_secs(3);
    while win::key_down(0x01) && Instant::now() < limit {
        wait(20);
    }
    win::set_cursor_pos(x + w / 2, y + h / 2);
    wait(250);
    let first = grab(rect)?;
    trace_frame("frame0.png", &first);
    let mut stitcher = Stitcher::new(first);
    let mut frames = 1;
    trace(&format!(
        "start rect={rect:?} first={}x{}",
        stitcher.out.w, stitcher.out.h
    ));
    let mut notches: i32 = 1;
    let mut same = 0;
    loop {
        if stop() {
            break;
        }
        if stitcher.out.h >= MAX_HEIGHT {
            break;
        }
        win::wheel(-NOTCH * notches);
        trace(&format!("wheel notches={notches}"));
        wait(interval_ms);
        let frame = grab(rect)?;
        trace_frame(&format!("frame{frames}.png"), &frame);
        let pushed = stitcher.push(frame);
        trace(&format!("push -> {pushed:?} total={}", stitcher.out.h));
        match pushed {
            Push::Added(d) => {
                same = 0;
                frames += 1;
                // Aim for roughly half a viewport per step: enough overlap to match, few frames.
                let ideal = notches as f32 * (h as f32 / 2.0) / d as f32;
                notches = (ideal.round() as i32).clamp(1, 40);
                if let Some(n) = &notice {
                    n.set_text(&format!("Rolando… {} px — Esc para parar", stitcher.out.h));
                }
            }
            Push::Same => {
                same += 1;
                if same >= 2 {
                    break;
                }
            }
            Push::NoOverlap => {
                // Scrolled too far for the frames to overlap: step back and use smaller steps.
                win::wheel(NOTCH * notches);
                wait(interval_ms);
                if notches == 1 {
                    break;
                }
                notches = (notches / 2).max(1);
                same = 0;
            }
        }
    }
    Ok(Outcome { shot: stitcher.out })
}
