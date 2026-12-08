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
        use crate::settings::Action;
        let (title, hint) = match self.action {
            Action::Magnifier => (
                "Lupa",
                "Mova o ponteiro para ampliar. Clique ou pressione Esc para sair.",
            ),
            Action::ColorPicker => (
                "Conta-gotas",
                "Clique em um pixel para escolher a cor. Esc cancela a seleção.",
            ),
            Action::Crosshair => (
                "Mira",
                "Mova o ponteiro. Ctrl+Shift+P pausa a mira; Esc fecha.",
            ),
            Action::Ruler => (
                "Régua",
                "Arraste para mover. Puxe as pontas para medir; Esc fecha.",
            ),
            _ => unreachable!("screen tools only"),
        };
        let w = (ui.size().x - 32.0).min(740.0).max(0.0);
        let header = Rect::new(16.0, 16.0, w, 76.0);
        let back = Rect::new(header.x + w - 138.0, header.y + 14.0, 122.0, 36.0);
        if header.contains(ui.mouse) && back.contains(ui.mouse) && ui.pressed {
            return false;
        }
        // The instruction panel is not a pixel-selection or ruler-drag target.
        let pointer = (ui.pressed, ui.down, ui.released);
        if header.contains(ui.mouse) {
            ui.pressed = false;
            ui.down = false;
            ui.released = false;
        }
        let keep = self.tool.frame(ui, &self.backdrop);
        (ui.pressed, ui.down, ui.released) = pointer;
        let t = ui.theme;
        ui.round_rect(header.x, header.y, w, header.h, 8.0, t.panel);
        ui.rect(header.x, header.y + 12.0, 3.0, header.h - 24.0, t.accent);
        ui.text(title, 32.0, 38.0, 18.0, t.text);
        let badge_x = 32.0 + ui.text_width(title, 18.0) + 18.0;
        if badge_x + 120.0 < back.x {
            ui.text("Imagem congelada", badge_x, 38.0, 12.0, t.dim);
        }
        let mut end = hint.len();
        while end > 0 && ui.text_width(&hint[..end], 13.0) > w - 32.0 {
            end = hint[..end].char_indices().next_back().map_or(0, |(i, _)| i);
        }
        ui.text(&hint[..end], 32.0, 72.0, 13.0, t.dim);
        ui.button(back.x, back.y, back.w, back.h, "Voltar à barra", false);
        keep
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
