//! Screen tools (magnifier, colour picker, crosshair, ruler) for systems without the Win32
//! overlay windows of the originals.
//!
//! Neither Wayland nor a plain X11 window manager lets an ordinary client place a click-through
//! window above everything, read the global pointer or keep a window on top. What every desktop
//! does allow is a full-screen window, which the capture overlay already uses. Each tool therefore
//! runs inside the main window on a frozen picture of the screen taken when it starts: the same
//! interaction as the originals, measured on a snapshot instead of the live desktop.

use crate::img::Shot;
use crate::settings::Settings;
use crate::ui::Ui;
use macroquad::prelude::*;

/// Frozen picture of the virtual screen shared by the tools.
pub struct Backdrop {
    pub shot: Shot,
    pub texture: Texture2D,
    /// Top-left of the picture on the virtual desktop.
    pub origin: (i32, i32),
}

impl Backdrop {
    pub fn new(shot: Shot, origin: (i32, i32)) -> Backdrop {
        let texture = Texture2D::from_rgba8(shot.w as u16, shot.h as u16, &shot.rgba);
        texture.set_filter(FilterMode::Linear);
        Backdrop {
            shot,
            texture,
            origin,
        }
    }

    /// Picture pixels per window unit (1.0 unless the window is scaled).
    pub fn k(&self) -> f32 {
        self.shot.w as f32 / screen_width().max(1.0)
    }

    /// Picture bounds in picture pixels.
    pub fn bounds(&self) -> (i32, i32, i32, i32) {
        (0, 0, self.shot.w as i32, self.shot.h as i32)
    }

    /// Pointer in picture pixels, clamped to the picture.
    pub fn cursor(&self, ui: &Ui) -> (i32, i32) {
        let k = self.k();
        (
            ((ui.mouse.x * k) as i32).clamp(0, self.shot.w as i32 - 1),
            ((ui.mouse.y * k) as i32).clamp(0, self.shot.h as i32 - 1),
        )
    }

    /// The whole picture over the whole window, multiplied by `tint`.
    pub fn draw_full(&self, tint: Color) {
        self.texture.set_filter(FilterMode::Linear);
        draw_texture_ex(
            &self.texture,
            0.0,
            0.0,
            tint,
            DrawTextureParams {
                dest_size: Some(vec2(screen_width(), screen_height())),
                ..Default::default()
            },
        );
    }

    /// Picture rectangle `src` (picture pixels) stretched into `dest` (window units).
    pub fn draw_part(&self, src: (i32, i32, i32, i32), dest: (f32, f32, f32, f32), smooth: bool) {
        self.texture.set_filter(if smooth {
            FilterMode::Linear
        } else {
            FilterMode::Nearest
        });
        draw_texture_ex(
            &self.texture,
            dest.0,
            dest.1,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(dest.2, dest.3)),
                source: Some(Rect::new(
                    src.0 as f32,
                    src.1 as f32,
                    src.2 as f32,
                    src.3 as f32,
                )),
                ..Default::default()
            },
        );
        self.texture.set_filter(FilterMode::Linear);
    }
}

/// One running tool, driven once per frame by the main loop.
pub trait Tool {
    /// Draw and handle input; `false` ends the tool.
    fn frame(&mut self, ui: &mut Ui, bd: &Backdrop) -> bool;
    /// Mouse cursor wanted over the window.
    fn cursor(&self) -> crate::win::Cursor {
        crate::win::Cursor::Arrow
    }
    /// Store what the tool wants to remember (last colour, ruler state).
    fn save(&self, _settings: &mut Settings) {}
}

/// A tool together with its picture.
pub struct Session {
    pub action: crate::settings::Action,
    pub backdrop: Backdrop,
    pub tool: Box<dyn Tool>,
}

impl Session {
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        self.tool.frame(ui, &self.backdrop)
    }
}

/// Windows virtual-key state through Macroquad, for the tools' shared key logic.
pub fn vk_down(vk: i32) -> bool {
    let key = match vk {
        0x10 => return is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift),
        0x11 => return is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl),
        0x1B => KeyCode::Escape,
        0x25 => KeyCode::Left,
        0x26 => KeyCode::Up,
        0x27 => KeyCode::Right,
        0x28 => KeyCode::Down,
        0x50 => KeyCode::P,
        0x42 => KeyCode::B,
        0x48 => KeyCode::H,
        0x56 => KeyCode::V,
        0x52 => KeyCode::R,
        _ => return false,
    };
    is_key_down(key)
}

/// Dim the picture and show the hint bar every tool has at the top-left.
pub fn hint_bar(ui: &Ui, text: &str) {
    let w = ui.text_width(text, 15.0) + 40.0;
    ui.round_rect(18.0, 16.0, w, 38.0, 8.0, Color::new(0.03, 0.05, 0.08, 0.92));
    ui.text(text, 34.0, 35.0, 15.0, WHITE);
}
