//! Title strip and edge resizing for the windows without a native frame: Settings, Recorder,
//! caption prompt and Editor. The strip is the toolbar's strip (logo, title, minimise, close),
//! drawn by Rust. Moving and resizing come from per-frame input through `win`.

use crate::ui::Ui;
use crate::win;
use macroquad::prelude::*;

/// Height of the title strip in UI units; the same height as the toolbar's strip.
pub const TITLE_H: f32 = 22.0;
/// Width of the band along each edge that starts a resize.
const GRIP: f32 = 5.0;

/// What the strip's buttons asked for this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    None,
    Close,
    Minimize,
}

#[derive(Default)]
pub struct Chrome {
    /// Cursor offset from the window's top-left corner while the strip is dragged.
    drag: Option<(i32, i32)>,
    /// Window rectangle and edges while an edge grip is dragged.
    grab: Option<win::ResizeGrab>,
}

/// Resize cursor for the grabbed edges; `None` when no edge is involved.
fn resize_cursor(edges: u8) -> Option<win::Cursor> {
    let left = edges & win::EDGE_LEFT != 0;
    let right = edges & win::EDGE_RIGHT != 0;
    let top = edges & win::EDGE_TOP != 0;
    let bottom = edges & win::EDGE_BOTTOM != 0;
    match (left || right, top || bottom) {
        (false, false) => None,
        (true, false) => Some(win::Cursor::SizeWE),
        (false, true) => Some(win::Cursor::SizeNS),
        _ if (left && top) || (right && bottom) => Some(win::Cursor::SizeNWSE),
        _ => Some(win::Cursor::SizeNESW),
    }
}

impl Chrome {
    /// Draw the strip for `title` and handle its input, before the content is drawn. The caller
    /// then calls `ui.set_top(TITLE_H)`. `resizable` enables the edge grips. Returns the button
    /// pressed, and the resize cursor to show while over an edge.
    pub fn frame(
        &mut self,
        ui: &mut Ui,
        hwnd: isize,
        title: &str,
        resizable: bool,
    ) -> (Event, Option<win::Cursor>) {
        let t = ui.theme;
        let win_size = ui.window_size();
        let (w, wh) = (win_size.x, win_size.y);
        let p = ui.pointer;
        let (min_x, close_x) = (w - 37.0, w - 16.0);
        let on_min = ui.hovered(min_x - 3.0, 2.0, 18.0, 18.0);
        let on_close = ui.hovered(close_x - 3.0, 2.0, 18.0, 18.0);

        let inside = p.x >= 0.0 && p.x < w && p.y >= 0.0 && p.y < wh;
        let mut edges = 0;
        if resizable && inside && !on_min && !on_close {
            if p.x < GRIP {
                edges |= win::EDGE_LEFT;
            }
            if p.x >= w - GRIP {
                edges |= win::EDGE_RIGHT;
            }
            if p.y < GRIP {
                edges |= win::EDGE_TOP;
            }
            if p.y >= wh - GRIP {
                edges |= win::EDGE_BOTTOM;
            }
        }

        if !ui.down {
            self.grab = None;
            self.drag = None;
        }
        if let Some(g) = &self.grab {
            win::resize_to_cursor(hwnd, g);
        }
        if let Some(anchor) = self.drag {
            win::drag_to_cursor(hwnd, anchor);
        }

        let mut event = Event::None;
        if ui.pressed {
            if on_min {
                event = Event::Minimize;
            } else if on_close {
                event = Event::Close;
            } else if edges != 0 {
                self.grab = Some(win::resize_start(hwnd, edges));
            } else if inside && p.y < TITLE_H {
                self.drag = Some(win::drag_anchor(hwnd));
            }
        }

        let cursor = match &self.grab {
            Some(g) => resize_cursor(g.edges()),
            None => resize_cursor(edges),
        };

        ui.rect(0.0, 0.0, w, TITLE_H, t.panel);
        ui.line(0.0, TITLE_H, w, TITLE_H, 1.0, t.border);
        // same mark and text placement as the toolbar's strip
        ui.line(
            5.0,
            17.0,
            13.0,
            5.0,
            2.0,
            Color::from_rgba(10, 177, 94, 255),
        );
        ui.line(
            13.0,
            5.0,
            19.0,
            17.0,
            2.0,
            Color::from_rgba(238, 45, 64, 255),
        );
        ui.text(title, 22.0, 11.5, 11.0, t.text);
        for (bx, glyph, sz, hot) in [(min_x, "—", 13.0, on_min), (close_x, "×", 14.0, on_close)]
        {
            if hot {
                ui.rect(bx - 3.0, 2.0, 18.0, 18.0, t.hover);
            }
            ui.text(glyph, bx, 11.0, sz, t.text);
        }
        (event, cursor)
    }
}
