//! Title strip and edge resizing for Settings, Recorder, caption prompt and Editor.
//! The compact capture toolbar keeps its own smaller strip. Moving and resizing come
//! from per-frame input through `win`.

use crate::ui::Ui;
use crate::win;
use macroquad::prelude::*;

/// Height of the title strip in UI units, independent of the compact capture toolbar.
pub const TITLE_H: f32 = 34.0;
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
        let button_w = 42.0;
        let (min_x, close_x) = (w - button_w * 2.0, w - button_w);
        let on_min = ui.hovered(min_x, 0.0, button_w, TITLE_H);
        let on_close = ui.hovered(close_x, 0.0, button_w, TITLE_H);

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
        let cy = TITLE_H / 2.0;
        ui.line(
            9.0,
            cy + 6.0,
            17.0,
            cy - 6.0,
            2.5,
            Color::from_rgba(10, 177, 94, 255),
        );
        ui.line(
            17.0,
            cy - 6.0,
            23.0,
            cy + 6.0,
            2.5,
            Color::from_rgba(238, 45, 64, 255),
        );
        // Keep long image names out of the window controls without allocating a copy.
        let mut end = title.len();
        let available = (min_x - 43.0).max(0.0);
        while end > 0 && ui.text_width(&title[..end], 13.0) > available {
            end = title[..end].char_indices().next_back().unwrap().0;
        }
        ui.text(&title[..end], 32.0, cy, 13.0, t.text);
        if end < title.len() {
            ui.text(
                "…",
                32.0 + ui.text_width(&title[..end], 13.0),
                cy,
                13.0,
                t.dim,
            );
        }
        for (bx, hot, close) in [(min_x, on_min, false), (close_x, on_close, true)] {
            if hot {
                let bg = if close {
                    if ui.down {
                        Color::from_rgba(157, 26, 40, 255)
                    } else {
                        Color::from_rgba(192, 38, 54, 255)
                    }
                } else if ui.down {
                    t.border
                } else {
                    t.hover
                };
                ui.rect(bx, 0.0, button_w, TITLE_H - 1.0, bg);
            }
            let fg = if close && hot { WHITE } else { t.text };
            let cx = bx + button_w / 2.0;
            if close {
                ui.line(cx - 4.0, cy - 4.0, cx + 4.0, cy + 4.0, 1.5, fg);
                ui.line(cx + 4.0, cy - 4.0, cx - 4.0, cy + 4.0, 1.5, fg);
            } else {
                ui.line(cx - 5.0, cy + 3.0, cx + 5.0, cy + 3.0, 1.5, fg);
            }
        }
        (event, cursor)
    }
}
