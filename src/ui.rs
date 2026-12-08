//! Immediate-mode UI toolkit on top of macroquad: theme, text, widgets, icons, toasts.
//! All coordinates passed in are "UI units"; they are multiplied by the DPI scale when drawn.

use macroquad::prelude::*;

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Color,
    pub panel: Color,
    pub panel2: Color,
    pub text: Color,
    pub dim: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub border: Color,
    pub hover: Color,
    pub danger: Color,
    pub ok: Color,
}

pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba(r, g, b, 255)
}

impl Theme {
    pub fn dark() -> Theme {
        Theme {
            bg: rgb(18, 22, 30),
            panel: rgb(27, 33, 45),
            panel2: rgb(36, 44, 60),
            text: rgb(232, 238, 247),
            dim: rgb(140, 152, 172),
            accent: rgb(45, 212, 191),
            accent_text: rgb(8, 30, 28),
            border: rgb(52, 62, 82),
            hover: rgb(48, 60, 82),
            danger: rgb(248, 113, 113),
            ok: rgb(74, 222, 128),
        }
    }
    pub fn light() -> Theme {
        Theme {
            bg: rgb(240, 243, 248),
            panel: rgb(255, 255, 255),
            panel2: rgb(229, 234, 243),
            text: rgb(22, 30, 46),
            dim: rgb(98, 110, 130),
            accent: rgb(13, 148, 136),
            accent_text: rgb(255, 255, 255),
            border: rgb(205, 212, 225),
            hover: rgb(214, 224, 240),
            danger: rgb(220, 38, 38),
            ok: rgb(22, 163, 74),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Open,
    Window,
    Object,
    Rect,
    Freehand,
    Full,
    Scroll,
    Fixed,
    Record,
    Output,
    Gear,
    Repeat,
    Magnifier,
    Picker,
    Crosshair,
    Ruler,
    Pdf,
    Join,
    // editor
    Select,
    Pen,
    Line,
    Arrow,
    Square,
    Ellipse,
    Highlight,
    Text,
    Mosaic,
    Crop,
    Undo,
    Redo,
    Save,
    Copy,
    Resize,
    Number,
    Close,
    Check,
}

pub struct Ui {
    pub font: Option<Font>,
    pub scale: f32,
    pub theme: Theme,
    pub mouse: Vec2,
    pub pressed: bool,
    pub released: bool,
    pub down: bool,
    pub wheel: f32,
    pub focus: Option<u64>,
    toasts: Vec<(String, bool, f64)>,
    tip: Option<(String, Vec2)>,
    hover_since: f64,
    hover_id: u64,
    bs_since: f64,
    pub time: f64,
    pub consumed: bool,
    /// When set, the next `text_input` hides its content behind bullets (password fields).
    pub mask_next: bool,
    /// Pointer in UI units, before the content origin is applied.
    pub pointer: Vec2,
    /// Height in UI units of the title strip above the content; 0 when content starts at the top.
    top: f32,
}

impl Ui {
    pub fn new(font: Option<Font>, scale: f32, dark: bool) -> Ui {
        Ui {
            font,
            scale,
            theme: if dark { Theme::dark() } else { Theme::light() },
            mouse: Vec2::ZERO,
            pressed: false,
            released: false,
            down: false,
            wheel: 0.0,
            focus: None,
            toasts: Vec::new(),
            tip: None,
            hover_since: 0.0,
            hover_id: 0,
            bs_since: 0.0,
            time: 0.0,
            consumed: false,
            mask_next: false,
            pointer: Vec2::ZERO,
            top: 0.0,
        }
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.theme = if dark { Theme::dark() } else { Theme::light() };
    }

    /// Call once per frame before any widget.
    pub fn begin(&mut self) {
        let (mx, my) = mouse_position();
        self.pointer = vec2(mx / self.scale, my / self.scale);
        self.mouse = self.pointer;
        self.top = 0.0;
        set_default_camera();
        self.pressed = is_mouse_button_pressed(MouseButton::Left);
        self.released = is_mouse_button_released(MouseButton::Left);
        self.down = is_mouse_button_down(MouseButton::Left);
        self.wheel = mouse_wheel().1;
        self.time = get_time();
        self.tip = None;
        self.consumed = false;
    }

    /// Size of the whole window in UI units, title strip included.
    pub fn window_size(&self) -> Vec2 {
        vec2(screen_width() / self.scale, screen_height() / self.scale)
    }

    /// Size of the content area: the window minus the title strip set by `set_top`.
    pub fn size(&self) -> Vec2 {
        vec2(
            screen_width() / self.scale,
            screen_height() / self.scale - self.top,
        )
    }

    /// Start the content `top` UI units below the window's top edge. Drawing and pointer
    /// coordinates shift together; `top` 0 restores the window origin.
    pub fn set_top(&mut self, top: f32) {
        self.top = top;
        self.mouse = vec2(self.pointer.x, self.pointer.y - top);
        if top > 0.0 {
            let (w, h) = (screen_width(), screen_height());
            // Macroquad negates zoom.y internally, so +2/h keeps y growing downward.
            set_camera(&Camera2D {
                target: vec2(w / 2.0, h / 2.0 - top * self.scale),
                zoom: vec2(2.0 / w, 2.0 / h),
                ..Default::default()
            });
        } else {
            set_default_camera();
        }
    }

    /// Height in UI units of the strip above the content (0 when none).
    pub fn top(&self) -> f32 {
        self.top
    }

    // ---------------------------------------------------------- drawing primitives

    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32, c: Color) {
        let s = self.scale;
        draw_rectangle(
            (x * s).round(),
            (y * s).round(),
            (w * s).round(),
            (h * s).round(),
            c,
        );
    }
    pub fn frame(&self, x: f32, y: f32, w: f32, h: f32, t: f32, c: Color) {
        let s = self.scale;
        draw_rectangle_lines(
            (x * s).round(),
            (y * s).round(),
            (w * s).round(),
            (h * s).round(),
            t * s * 2.0,
            c,
        );
    }
    /// Rounded rectangle approximated with a body and corner discs.
    pub fn round_rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
        let r = r.min(w / 2.0).min(h / 2.0);
        if r < 1.0 {
            return self.rect(x, y, w, h, c);
        }
        self.rect(x + r, y, w - 2.0 * r, h, c);
        self.rect(x, y + r, r, h - 2.0 * r, c);
        self.rect(x + w - r, y + r, r, h - 2.0 * r, c);
        let s = self.scale;
        for (cx, cy) in [
            (x + r, y + r),
            (x + w - r, y + r),
            (x + r, y + h - r),
            (x + w - r, y + h - r),
        ] {
            draw_circle(cx * s, cy * s, r * s, c);
        }
    }
    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, t: f32, c: Color) {
        let s = self.scale;
        draw_line(x1 * s, y1 * s, x2 * s, y2 * s, (t * s).max(1.0), c);
    }
    pub fn circle(&self, x: f32, y: f32, r: f32, c: Color) {
        let s = self.scale;
        draw_circle(x * s, y * s, r * s, c);
    }
    pub fn circle_line(&self, x: f32, y: f32, r: f32, t: f32, c: Color) {
        let s = self.scale;
        draw_circle_lines(x * s, y * s, r * s, (t * s).max(1.0), c);
    }

    pub fn text_width(&self, t: &str, size: f32) -> f32 {
        measure_text(
            t,
            self.font.as_ref(),
            (size * self.scale).round() as u16,
            1.0,
        )
        .width
            / self.scale
    }

    /// Text with its left edge at x and vertically centred on cy.
    pub fn text(&self, t: &str, x: f32, cy: f32, size: f32, c: Color) {
        let px = (size * self.scale).round();
        draw_text_ex(
            t,
            (x * self.scale).round(),
            (cy * self.scale + px * 0.36).round(),
            TextParams {
                font: self.font.as_ref(),
                font_size: px as u16,
                color: c,
                ..Default::default()
            },
        );
    }
    pub fn text_c(&self, t: &str, cx: f32, cy: f32, size: f32, c: Color) {
        let w = self.text_width(t, size);
        self.text(t, cx - w / 2.0, cy, size, c);
    }
    pub fn text_r(&self, t: &str, right: f32, cy: f32, size: f32, c: Color) {
        let w = self.text_width(t, size);
        self.text(t, right - w, cy, size, c);
    }

    // ---------------------------------------------------------- interaction helpers

    pub fn hovered(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        !self.consumed
            && self.mouse.x >= x
            && self.mouse.y >= y
            && self.mouse.x < x + w
            && self.mouse.y < y + h
    }

    fn tooltip(&mut self, id: u64, hov: bool, tip: &str, x: f32, y: f32, h: f32) {
        if !hov {
            return;
        }
        if self.hover_id != id {
            self.hover_id = id;
            self.hover_since = self.time;
        }
        if self.time - self.hover_since > 0.45 && !tip.is_empty() {
            self.tip = Some((tip.to_string(), vec2(x, y + h + 6.0)));
        }
    }

    pub fn button(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, primary: bool) -> bool {
        let hov = self.hovered(x, y, w, h);
        let t = self.theme;
        let bg = if primary {
            if hov {
                t.accent.with_alpha_blend(0.85)
            } else {
                t.accent
            }
        } else if hov {
            t.hover
        } else {
            t.panel2
        };
        self.round_rect(x, y, w, h, 5.0, bg);
        let fg = if primary { t.accent_text } else { t.text };
        self.text_c(label, x + w / 2.0, y + h / 2.0, 13.0, fg);
        hov && self.pressed
    }

    /// Square icon button. `active` draws it as selected.
    pub fn icon_button(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        icon: Icon,
        tip: &str,
        active: bool,
    ) -> bool {
        let id = (x as u64) << 20 ^ (y as u64) << 8 ^ icon as u64;
        let hov = self.hovered(x, y, w, h);
        let t = self.theme;
        if active {
            self.round_rect(x, y, w, h, 5.0, t.accent);
        } else if hov {
            self.round_rect(x, y, w, h, 5.0, t.hover);
        }
        let col = if active { t.accent_text } else { t.text };
        self.icon(icon, x + w / 2.0, y + h / 2.0, w.min(h) * 0.56, col, active);
        self.tooltip(id, hov, tip, x, y, h);
        hov && self.pressed
    }

    pub fn checkbox(&mut self, x: f32, y: f32, label: &str, value: &mut bool) -> bool {
        let w = 22.0 + self.text_width(label, 13.0);
        let hov = self.hovered(x, y, w, 20.0);
        let t = self.theme;
        self.round_rect(
            x,
            y + 2.0,
            16.0,
            16.0,
            4.0,
            if *value { t.accent } else { t.panel2 },
        );
        if !*value {
            self.frame(x, y + 2.0, 16.0, 16.0, 0.5, t.border);
        } else {
            self.icon(Icon::Check, x + 8.0, y + 10.0, 11.0, t.accent_text, false);
        }
        self.text(
            label,
            x + 23.0,
            y + 10.0,
            13.0,
            if hov { t.text } else { t.text },
        );
        if hov && self.pressed {
            *value = !*value;
            return true;
        }
        false
    }

    /// Row of mutually exclusive options. Returns true when the selection changed.
    pub fn choice(&mut self, x: f32, y: f32, w: f32, items: &[&str], sel: &mut usize) -> bool {
        let n = items.len() as f32;
        let iw = w / n;
        let t = self.theme;
        let mut changed = false;
        self.round_rect(x, y, w, 26.0, 6.0, t.panel2);
        for (i, label) in items.iter().enumerate() {
            let ix = x + iw * i as f32;
            let hov = self.hovered(ix, y, iw, 26.0);
            if *sel == i {
                self.round_rect(ix + 2.0, y + 2.0, iw - 4.0, 22.0, 5.0, t.accent);
            } else if hov {
                self.round_rect(ix + 2.0, y + 2.0, iw - 4.0, 22.0, 5.0, t.hover);
            }
            self.text_c(
                label,
                ix + iw / 2.0,
                y + 13.0,
                12.5,
                if *sel == i { t.accent_text } else { t.text },
            );
            if hov && self.pressed && *sel != i {
                *sel = i;
                changed = true;
            }
        }
        changed
    }

    /// `- value +` stepper. Returns true when it changed.
    pub fn stepper(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        v: &mut i32,
        min: i32,
        max: i32,
        step: i32,
        unit: &str,
    ) -> bool {
        let t = self.theme;
        let mut ch = false;
        self.round_rect(x, y, w, 26.0, 6.0, t.panel2);
        let big = if is_key_down(KeyCode::LeftShift) {
            step * 10
        } else {
            step
        };
        if self.button(x + 2.0, y + 2.0, 22.0, 22.0, "-", false) && *v > min {
            *v = (*v - big).max(min);
            ch = true;
        }
        if self.button(x + w - 24.0, y + 2.0, 22.0, 22.0, "+", false) && *v < max {
            *v = (*v + big).min(max);
            ch = true;
        }
        let label = format!("{}{}", v, unit);
        self.text_c(&label, x + w / 2.0, y + 13.0, 13.0, t.text);
        if self.hovered(x, y, w, 26.0) && self.wheel != 0.0 {
            *v = (*v + if self.wheel > 0.0 { step } else { -step }).clamp(min, max);
            ch = true;
        }
        ch
    }

    pub fn slider(&mut self, x: f32, y: f32, w: f32, v: &mut f32, min: f32, max: f32) -> bool {
        let t = self.theme;
        let id = (x as u64) << 16 ^ y as u64 ^ 0x5000_0000;
        let hov = self.hovered(x - 6.0, y - 8.0, w + 12.0, 22.0);
        self.round_rect(x, y + 3.0, w, 4.0, 2.0, t.panel2);
        let f = ((*v - min) / (max - min)).clamp(0.0, 1.0);
        self.round_rect(x, y + 3.0, w * f, 4.0, 2.0, t.accent);
        self.circle(x + w * f, y + 5.0, 7.0, t.accent);
        let mut ch = false;
        if hov && self.pressed {
            self.focus = Some(id);
        }
        if self.focus == Some(id) {
            if self.down {
                let nf = ((self.mouse.x - x) / w).clamp(0.0, 1.0);
                *v = min + nf * (max - min);
                ch = true;
            } else {
                self.focus = None;
            }
        }
        ch
    }

    /// Single-line text field. Returns true when the text changed.
    pub fn text_input(
        &mut self,
        id: u64,
        x: f32,
        y: f32,
        w: f32,
        text: &mut String,
        numeric: bool,
    ) -> bool {
        let t = self.theme;
        let h = 26.0;
        let hov = self.hovered(x, y, w, h);
        let focused = self.focus == Some(id);
        self.round_rect(x, y, w, h, 5.0, t.panel2);
        if focused {
            self.frame(x, y, w, h, 1.0, t.accent);
        }
        if self.pressed {
            if hov {
                self.focus = Some(id);
            } else if focused {
                self.focus = None;
            }
        }
        let focused = self.focus == Some(id);
        let mut changed = false;
        if focused {
            while let Some(c) = get_char_pressed() {
                if c.is_control() || (numeric && !c.is_ascii_digit()) {
                    continue;
                }
                text.push(c);
                changed = true;
            }
            let bs = is_key_down(KeyCode::Backspace);
            if is_key_pressed(KeyCode::Backspace) {
                self.bs_since = self.time;
                if text.pop().is_some() {
                    changed = true;
                }
            } else if bs && self.time - self.bs_since > 0.45 && (self.time * 30.0) as u64 % 2 == 0 {
                if text.pop().is_some() {
                    changed = true;
                }
            }
            if (is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl))
                && is_key_pressed(KeyCode::V)
            {
                if let Some(clip) = macroquad::miniquad::window::clipboard_get() {
                    for c in clip
                        .chars()
                        .filter(|c| !c.is_control() && (!numeric || c.is_ascii_digit()))
                    {
                        text.push(c);
                        changed = true;
                    }
                }
            }
            if is_key_pressed(KeyCode::Enter) || is_key_pressed(KeyCode::Escape) {
                self.focus = None;
            }
        }
        // show the tail of long text
        let mut shown = if std::mem::take(&mut self.mask_next) {
            "\u{2022}".repeat(text.chars().count())
        } else {
            text.clone()
        };
        while self.text_width(&shown, 13.0) > w - 14.0 && shown.chars().count() > 1 {
            shown.remove(0);
        }
        self.text(&shown, x + 7.0, y + h / 2.0, 13.0, t.text);
        if focused && ((self.time * 1.8) as u64) % 2 == 0 {
            let cx = x + 8.0 + self.text_width(&shown, 13.0);
            self.rect(cx, y + 6.0, 1.0, h - 12.0, t.accent);
        }
        changed
    }

    // ---------------------------------------------------------- feedback

    pub fn toast(&mut self, msg: impl Into<String>, error: bool) {
        self.toasts.push((
            msg.into(),
            error,
            get_time() + if error { 6.0 } else { 3.5 },
        ));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    /// Draw toasts at the bottom of the window plus any pending tooltip. Call last each frame.
    pub fn end(&mut self) {
        let now = get_time();
        self.toasts.retain(|t| t.2 > now);
        let size = self.size();
        let t = self.theme;
        let compact = size.y < 80.0;
        if compact {
            // Toolbar-sized window: show the newest message in the title bar so the buttons stay usable.
            if let Some((msg, err, until)) = self.toasts.last() {
                let a = ((until - now) as f32 / 0.4).clamp(0.0, 1.0);
                let x0 = 22.0;
                let maxw = size.x - x0 - 46.0;
                let mut shown = msg.clone();
                while self.text_width(&shown, 11.0) > maxw - 10.0 && shown.chars().count() > 6 {
                    shown.pop();
                    if self.text_width(&shown, 11.0) <= maxw - 10.0 {
                        shown.push('…');
                        break;
                    }
                }
                let mut bg = if *err { t.danger } else { t.accent };
                bg.a = a;
                self.rect(x0 - 2.0, 3.0, maxw, 16.0, bg);
                let mut fg = if *err {
                    rgb(255, 255, 255)
                } else {
                    t.accent_text
                };
                fg.a = a;
                self.text(&shown, x0 + 3.0, 11.5, 11.0, fg);
            }
        }
        let mut y = size.y - 10.0;
        let shown_toasts: Vec<_> = if compact {
            Vec::new()
        } else {
            self.toasts.iter().rev().cloned().collect()
        };
        for (msg, err, until) in shown_toasts.iter() {
            let a = ((until - now) as f32 / 0.4).clamp(0.0, 1.0);
            let maxw = (size.x - 20.0).max(60.0);
            let mut shown = msg.clone();
            while self.text_width(&shown, 12.5) + 28.0 > maxw && shown.chars().count() > 8 {
                shown.pop();
                if self.text_width(&shown, 12.5) + 28.0 <= maxw {
                    shown.push('…');
                    break;
                }
            }
            let w = (self.text_width(&shown, 12.5) + 28.0).min(maxw);
            let x = (size.x - w) / 2.0;
            y -= 30.0;
            let bg = if *err { t.danger } else { t.panel2 };
            let mut bg = bg;
            bg.a = a;
            self.round_rect(x, y, w, 26.0, 7.0, bg);
            let mut fg = if *err { rgb(255, 255, 255) } else { t.text };
            fg.a = a;
            self.text_c(&shown, x + w / 2.0, y + 13.0, 12.5, fg);
            let mut dot = if *err { rgb(255, 255, 255) } else { t.ok };
            dot.a = a;
            self.circle(x + 10.0, y + 13.0, 3.0, dot);
            y -= 6.0;
        }
        if let Some((tip, pos)) = self.tip.take() {
            let w = self.text_width(&tip, 12.0) + 14.0;
            let x = pos.x.min(size.x - w - 2.0).max(2.0);
            let y = if pos.y + 24.0 > size.y {
                pos.y - 52.0
            } else {
                pos.y
            };
            self.round_rect(x, y, w, 22.0, 5.0, rgb(10, 12, 18));
            self.text(&tip, x + 7.0, y + 11.0, 12.0, rgb(240, 244, 250));
        }
    }

    // ---------------------------------------------------------- icons (procedural, original artwork)

    pub fn icon(&self, icon: Icon, cx: f32, cy: f32, size: f32, c: Color, on_accent: bool) {
        let u = size / 16.0; // design grid is 16 units
        let t = (1.4 * u).max(1.0);
        let acc = if on_accent { c } else { self.theme.accent };
        let l = |x1: f32, y1: f32, x2: f32, y2: f32, col: Color| {
            self.line(cx + x1 * u, cy + y1 * u, cx + x2 * u, cy + y2 * u, t, col)
        };
        let r = |x: f32, y: f32, w: f32, h: f32, col: Color| {
            self.line(cx + x * u, cy + y * u, cx + (x + w) * u, cy + y * u, t, col);
            self.line(
                cx + (x + w) * u,
                cy + y * u,
                cx + (x + w) * u,
                cy + (y + h) * u,
                t,
                col,
            );
            self.line(
                cx + (x + w) * u,
                cy + (y + h) * u,
                cx + x * u,
                cy + (y + h) * u,
                t,
                col,
            );
            self.line(cx + x * u, cy + (y + h) * u, cx + x * u, cy + y * u, t, col);
        };
        match icon {
            Icon::Open => {
                r(-7.0, -4.0, 14.0, 10.0, c);
                l(-7.0, -4.0, -4.0, -7.0, c);
                l(-4.0, -7.0, 0.0, -7.0, c);
                l(0.0, -7.0, 1.5, -4.0, c);
            }
            Icon::Window => {
                r(-7.0, -6.0, 14.0, 12.0, c);
                l(-7.0, -3.0, 7.0, -3.0, c);
                self.circle(cx - 5.0 * u, cy - 4.5 * u, 0.8 * u, acc);
            }
            Icon::Object => {
                r(-7.0, -6.0, 14.0, 12.0, c);
                r(-3.5, -2.0, 8.0, 6.0, acc);
            }
            Icon::Rect => {
                for i in 0..4 {
                    let a = -7.0 + i as f32 * 4.0;
                    l(a, -6.0, a + 2.2, -6.0, c);
                    l(a, 6.0, a + 2.2, 6.0, c);
                    l(-7.0, a, -7.0, a + 2.2, c);
                    l(7.0, a, 7.0, a + 2.2, c);
                }
            }
            Icon::Freehand => {
                let pts = [
                    (-7.0, 4.0),
                    (-4.0, -5.0),
                    (0.0, 1.0),
                    (3.0, -6.0),
                    (7.0, 2.0),
                ];
                for w in pts.windows(2) {
                    l(w[0].0, w[0].1, w[1].0, w[1].1, acc);
                }
                self.circle(cx - 7.0 * u, cy + 4.0 * u, 1.3 * u, c);
            }
            Icon::Full => {
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    l(sx * 7.0, sy * 7.0, sx * 7.0, sy * 3.5, c);
                    l(sx * 7.0, sy * 7.0, sx * 3.5, sy * 7.0, c);
                }
                r(-3.0, -2.5, 6.0, 5.0, acc);
            }
            Icon::Scroll => {
                r(-6.0, -7.0, 12.0, 14.0, c);
                l(0.0, -3.5, 0.0, 4.0, acc);
                l(0.0, 4.0, -2.5, 1.5, acc);
                l(0.0, 4.0, 2.5, 1.5, acc);
            }
            Icon::Fixed => {
                r(-7.0, -5.0, 14.0, 10.0, c);
                l(-7.0, 8.0, 7.0, 8.0, acc);
                l(-7.0, 6.5, -7.0, 9.5, acc);
                l(7.0, 6.5, 7.0, 9.5, acc);
            }
            Icon::Record => {
                r(-7.0, -5.0, 14.0, 10.0, c);
                self.circle(cx, cy, 2.8 * u, self.theme.danger);
            }
            Icon::Output => {
                r(-7.0, 0.0, 14.0, 7.0, c);
                l(0.0, -7.0, 0.0, 3.0, acc);
                l(0.0, 3.0, -3.0, 0.0, acc);
                l(0.0, 3.0, 3.0, 0.0, acc);
            }
            Icon::Gear => {
                self.circle_line(cx, cy, 4.0 * u, t, c);
                self.circle(cx, cy, 1.4 * u, acc);
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    l(
                        a.cos() * 5.4,
                        a.sin() * 5.4,
                        a.cos() * 7.4,
                        a.sin() * 7.4,
                        c,
                    );
                }
            }
            Icon::Repeat => {
                self.circle_line(cx, cy, 6.0 * u, t, c);
                l(3.0, -7.5, 6.0, -5.0, acc);
                l(3.0, -7.5, 5.5, -9.0, acc);
            }
            Icon::Magnifier => {
                self.circle_line(cx - 1.5 * u, cy - 1.5 * u, 5.0 * u, t, c);
                l(2.0, 2.0, 7.0, 7.0, acc);
            }
            Icon::Picker => {
                l(-7.0, 7.0, 1.0, -1.0, c);
                l(1.0, -1.0, 4.0, -4.0, acc);
                l(-1.0, -3.0, 5.0, 3.0, c);
                l(4.0, -7.0, 7.0, -4.0, acc);
            }
            Icon::Crosshair => {
                self.circle_line(cx, cy, 4.5 * u, t, c);
                l(-8.0, 0.0, -2.0, 0.0, acc);
                l(2.0, 0.0, 8.0, 0.0, acc);
                l(0.0, -8.0, 0.0, -2.0, acc);
                l(0.0, 2.0, 0.0, 8.0, acc);
            }
            Icon::Ruler => {
                r(-8.0, -3.0, 16.0, 6.0, c);
                for i in 0..5 {
                    let x = -5.5 + i as f32 * 2.75;
                    l(x, -3.0, x, if i % 2 == 0 { 1.0 } else { -0.5 }, acc);
                }
            }
            Icon::Pdf => {
                r(-5.0, -7.0, 10.0, 14.0, c);
                l(-2.5, -1.0, 2.5, -1.0, acc);
                l(-2.5, 2.0, 2.5, 2.0, acc);
                l(-2.5, 5.0, 0.5, 5.0, acc);
            }
            Icon::Join => {
                r(-8.0, -5.0, 7.0, 10.0, c);
                r(1.0, -5.0, 7.0, 10.0, c);
                l(-1.0, 0.0, 1.0, 0.0, acc);
            }
            Icon::Select => {
                l(-5.0, -7.0, -5.0, 6.0, c);
                l(-5.0, -7.0, 6.0, 2.0, c);
                l(-5.0, 6.0, -2.0, 3.0, c);
                l(-2.0, 3.0, 6.0, 2.0, c);
            }
            Icon::Pen => {
                l(-6.0, 6.0, 5.0, -5.0, c);
                l(-7.0, 7.0, -4.5, 6.5, acc);
                l(5.0, -5.0, 7.0, -7.0, c);
                l(-6.0, 6.0, -5.5, 3.5, acc);
            }
            Icon::Line => l(-7.0, 6.0, 7.0, -6.0, c),
            Icon::Arrow => {
                l(-7.0, 6.0, 6.0, -6.0, c);
                l(6.0, -6.0, 1.0, -6.0, c);
                l(6.0, -6.0, 6.0, -1.0, c);
            }
            Icon::Square => r(-7.0, -5.0, 14.0, 10.0, c),
            Icon::Ellipse => {
                let mut prev = (7.0, 0.0);
                for i in 1..=24 {
                    let a = i as f32 / 24.0 * std::f32::consts::TAU;
                    let p = (a.cos() * 7.0, a.sin() * 5.0);
                    l(prev.0, prev.1, p.0, p.1, c);
                    prev = p;
                }
            }
            Icon::Highlight => {
                let mut hc = acc;
                hc.a = 0.55;
                self.rect(cx - 7.0 * u, cy - 3.0 * u, 14.0 * u, 6.0 * u, hc);
                l(-7.0, 6.5, 7.0, 6.5, c);
            }
            Icon::Text => {
                l(-6.0, -6.0, 6.0, -6.0, c);
                l(0.0, -6.0, 0.0, 7.0, c);
                l(-2.0, 7.0, 2.0, 7.0, c);
            }
            Icon::Mosaic => {
                for i in 0..3 {
                    for j in 0..3 {
                        if (i + j) % 2 == 0 {
                            self.rect(
                                cx + (-6.0 + i as f32 * 4.0) * u,
                                cy + (-6.0 + j as f32 * 4.0) * u,
                                4.0 * u,
                                4.0 * u,
                                c,
                            );
                        }
                    }
                }
            }
            Icon::Crop => {
                l(-3.0, -8.0, -3.0, 4.0, c);
                l(-7.0, -4.0, 8.0, -4.0 + 0.0, c);
                l(3.0, -4.0, 3.0, 8.0, c);
                l(-8.0, 4.0, 7.0, 4.0, c);
            }
            Icon::Undo => {
                l(-6.0, -3.0, -2.0, -6.5, c);
                l(-6.0, -3.0, -2.0, 0.5, c);
                l(-6.0, -3.0, 3.0, -3.0, c);
                l(3.0, -3.0, 7.0, 1.0, c);
                l(7.0, 1.0, 4.0, 6.0, c);
            }
            Icon::Redo => {
                l(6.0, -3.0, 2.0, -6.5, c);
                l(6.0, -3.0, 2.0, 0.5, c);
                l(6.0, -3.0, -3.0, -3.0, c);
                l(-3.0, -3.0, -7.0, 1.0, c);
                l(-7.0, 1.0, -4.0, 6.0, c);
            }
            Icon::Save => {
                r(-7.0, -7.0, 14.0, 14.0, c);
                r(-4.0, -7.0, 8.0, 5.0, acc);
                r(-4.0, 2.0, 8.0, 5.0, c);
            }
            Icon::Copy => {
                r(-3.0, -7.0, 10.0, 11.0, c);
                r(-7.0, -3.0, 10.0, 10.0, acc);
            }
            Icon::Resize => {
                r(-7.0, -7.0, 9.0, 9.0, c);
                r(-1.0, -1.0, 8.0, 8.0, acc);
            }
            Icon::Number => {
                self.circle_line(cx, cy, 6.5 * u, t, c);
                l(-1.0, -3.0, 1.0, -4.5, acc);
                l(1.0, -4.5, 1.0, 4.5, acc);
            }
            Icon::Close => {
                l(-5.0, -5.0, 5.0, 5.0, c);
                l(5.0, -5.0, -5.0, 5.0, c);
            }
            Icon::Check => {
                l(-5.0, 0.0, -1.5, 4.0, c);
                l(-1.5, 4.0, 5.5, -4.0, c);
            }
        }
    }
}

trait AlphaBlend {
    fn with_alpha_blend(self, a: f32) -> Color;
}
impl AlphaBlend for Color {
    fn with_alpha_blend(self, a: f32) -> Color {
        Color::new(
            self.r * a + 1.0 * (1.0 - a),
            self.g * a + 1.0 * (1.0 - a),
            self.b * a + 1.0 * (1.0 - a),
            1.0,
        )
    }
}

/// Segoe UI from the user's own Windows installation (not bundled); falls back to macroquad's built-in font.
pub fn load_system_font() -> Option<Font> {
    #[cfg(windows)]
    let paths: Vec<std::path::PathBuf> = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .collect();
    // fontconfig picks Segoe UI/Arial when installed, else a free metric-compatible sans face
    #[cfg(not(windows))]
    let paths: Vec<std::path::PathBuf> = ["Segoe UI", "Arial", "sans-serif"]
        .iter()
        .filter_map(|f| crate::win::system_font_path(f, "Regular"))
        .collect();
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(f) = load_ttf_font_from_bytes(&bytes) {
                return Some(f);
            }
        }
    }
    None
}
