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
            bg: rgb(24, 28, 27),
            panel: rgb(32, 37, 35),
            panel2: rgb(42, 49, 46),
            text: rgb(239, 243, 240),
            dim: rgb(167, 181, 173),
            accent: rgb(79, 197, 132),
            accent_text: rgb(16, 39, 25),
            border: rgb(79, 93, 85),
            hover: rgb(58, 72, 64),
            danger: rgb(255, 139, 147),
            ok: rgb(105, 212, 149),
        }
    }
    pub fn light() -> Theme {
        Theme {
            bg: rgb(241, 244, 241),
            panel: rgb(255, 255, 255),
            panel2: rgb(230, 236, 231),
            text: rgb(28, 39, 32),
            dim: rgb(82, 100, 89),
            accent: rgb(20, 118, 66),
            accent_text: rgb(255, 255, 255),
            border: rgb(159, 177, 164),
            hover: rgb(209, 223, 213),
            danger: rgb(184, 32, 48),
            ok: rgb(20, 118, 66),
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
    hover_seen: bool,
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
            hover_seen: false,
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
        self.hover_seen = false;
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
        if !hov || self.down {
            return;
        }
        self.hover_seen = true;
        if self.hover_id != id {
            self.hover_id = id;
            self.hover_since = self.time;
        }
        if self.time - self.hover_since > 0.45 && !tip.is_empty() {
            self.tip = Some((tip.to_string(), vec2(x, y + h + 6.0)));
        }
    }

    pub fn button(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, primary: bool) -> bool {
        self.button_enabled(x, y, w, h, label, primary, true)
    }

    fn control_fill(&self, selected: bool, hovered: bool) -> Color {
        let t = self.theme;
        match (selected, hovered, self.down) {
            (true, true, true) => blend(t.accent, t.text, 0.20),
            (true, true, false) => blend(t.accent, t.text, 0.10),
            (true, false, _) => t.accent,
            (false, true, true) => blend(t.hover, t.text, 0.12),
            (false, true, false) => t.hover,
            (false, false, _) => t.panel2,
        }
    }

    fn button_enabled(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        primary: bool,
        enabled: bool,
    ) -> bool {
        let hov = enabled && self.hovered(x, y, w, h);
        let t = self.theme;
        let bg = if enabled {
            self.control_fill(primary, hov)
        } else {
            t.panel2
        };
        let border = if primary && enabled {
            bg
        } else if hov {
            t.dim
        } else {
            t.border
        };
        self.round_rect(x, y, w, h, 5.0, border);
        self.round_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 4.0, bg);
        let fg = if !enabled {
            t.dim
        } else if primary {
            t.accent_text
        } else {
            t.text
        };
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
        if active || hov {
            self.round_rect(x, y, w, h, 5.0, self.control_fill(active, hov));
        }
        let col = if active { t.accent_text } else { t.text };
        self.icon(icon, x + w / 2.0, y + h / 2.0, w.min(h) * 0.56, col, active);
        self.tooltip(id, hov, tip, x, y, h);
        hov && self.pressed
    }

    pub fn checkbox(&mut self, x: f32, y: f32, label: &str, value: &mut bool) -> bool {
        let w = 23.0 + self.text_width(label, 13.0);
        let hov = self.hovered(x, y, w, 20.0);
        let changed = hov && self.pressed;
        if changed {
            *value = !*value;
        }
        let t = self.theme;
        let border = if hov || *value { t.accent } else { t.dim };
        self.round_rect(x, y + 2.0, 16.0, 16.0, 4.0, border);
        self.round_rect(
            x + 1.0,
            y + 3.0,
            14.0,
            14.0,
            3.0,
            self.control_fill(*value, hov),
        );
        if *value {
            self.icon(Icon::Check, x + 8.0, y + 10.0, 11.0, t.accent_text, true);
        }
        self.text(label, x + 23.0, y + 10.0, 13.0, t.text);
        changed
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
            if hov && self.pressed && *sel != i {
                *sel = i;
                changed = true;
            }
            if *sel == i || hov {
                self.round_rect(
                    ix + 2.0,
                    y + 2.0,
                    iw - 4.0,
                    22.0,
                    5.0,
                    self.control_fill(*sel == i, hov),
                );
            }
            self.text_c(
                label,
                ix + iw / 2.0,
                y + 13.0,
                12.5,
                if *sel == i { t.accent_text } else { t.text },
            );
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
        if self.button_enabled(x + 2.0, y + 2.0, 22.0, 22.0, "-", false, *v > min) {
            *v = (*v - big).max(min);
            ch = true;
        }
        if self.button_enabled(x + w - 24.0, y + 2.0, 22.0, 22.0, "+", false, *v < max) {
            *v = (*v + big).min(max);
            ch = true;
        }
        let label = format!("{}{}", v, unit);
        self.text_c(&label, x + w / 2.0, y + 13.0, 13.0, t.text);
        if self.hovered(x, y, w, 26.0) && self.wheel != 0.0 {
            let next = (*v + if self.wheel > 0.0 { step } else { -step }).clamp(min, max);
            ch |= next != *v;
            *v = next;
        }
        ch
    }

    pub fn slider(&mut self, x: f32, y: f32, w: f32, v: &mut f32, min: f32, max: f32) -> bool {
        let t = self.theme;
        let id = (x as u64) << 16 ^ y as u64 ^ 0x5000_0000;
        let hov = self.hovered(x - 6.0, y - 8.0, w + 12.0, 22.0);
        let active = self.focus == Some(id);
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
        let f = ((*v - min) / (max - min)).clamp(0.0, 1.0);
        self.round_rect(x, y + 3.0, w, 4.0, 2.0, t.border);
        self.round_rect(x, y + 3.0, w * f, 4.0, 2.0, t.accent);
        if hov || active {
            self.circle(x + w * f, y + 5.0, 10.0, t.hover);
        }
        self.circle(x + w * f, y + 5.0, 7.0, t.accent);
        self.circle(x + w * f, y + 5.0, 3.0, t.accent_text);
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
        let focused = self.focus == Some(id);
        let border = if focused {
            t.accent
        } else if hov {
            t.dim
        } else {
            t.border
        };
        let inset = if focused { 2.0 } else { 1.0 };
        self.round_rect(x, y, w, h, 5.0, border);
        self.round_rect(
            x + inset,
            y + inset,
            w - inset * 2.0,
            h - inset * 2.0,
            5.0 - inset,
            t.panel,
        );
        // These fields append at the end, so keep the end and caret visible without copying
        // unmasked text or repeatedly shifting a String's contents.
        let masked =
            std::mem::take(&mut self.mask_next).then(|| "\u{2022}".repeat(text.chars().count()));
        let source = masked.as_deref().unwrap_or(text.as_str());
        let available = (w - 18.0).max(0.0);
        let mut used = 0.0;
        let mut start = source.len();
        for (at, c) in source.char_indices().rev() {
            let mut bytes = [0; 4];
            used += self.text_width(c.encode_utf8(&mut bytes), 13.0);
            if used > available {
                break;
            }
            start = at;
        }
        let shown = &source[start..];
        self.text(shown, x + 7.0, y + h / 2.0, 13.0, t.text);
        if focused && ((self.time * 1.8) as u64) % 2 == 0 {
            let cx = x + 8.0 + self.text_width(shown, 13.0);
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

    /// Borrowed, word-wrapped lines, including hard breaks and unbroken paths/URLs.
    fn wrap_lines<'a>(&self, text: &'a str, width: f32, size: f32) -> Vec<&'a str> {
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let mut remaining = paragraph.trim();
            if remaining.is_empty() {
                lines.push("");
            }
            if !remaining.is_empty() && self.text_width(remaining, size) <= width {
                lines.push(remaining);
                continue;
            }
            while !remaining.is_empty() {
                let mut used = 0.0;
                let mut end = remaining.len();
                let mut space = None;
                for (at, c) in remaining.char_indices() {
                    let mut bytes = [0; 4];
                    used += self.text_width(c.encode_utf8(&mut bytes), size);
                    if used > width && at > 0 {
                        end = space.filter(|&s| s > 0).unwrap_or(at);
                        break;
                    }
                    if c.is_whitespace() {
                        space = Some(at);
                    }
                }
                lines.push(remaining[..end].trim_end());
                remaining = remaining[end..].trim_start();
            }
        }
        lines
    }

    /// Draw toasts at the bottom of the window plus any pending tooltip. Call last each frame.
    pub fn end(&mut self) {
        let now = get_time();
        self.toasts.retain(|t| t.2 > now);
        let size = self.size();
        let t = self.theme;
        let compact = size.y < 80.0 && self.top == 0.0;
        if compact {
            // Preserve the toolbar's 22-unit title strip and its minimise/close targets.
            if let Some((msg, err, _)) = self.toasts.last() {
                let x0 = 22.0;
                let maxw = (size.x - x0 - 46.0).max(0.0);
                let mut end = msg.len();
                while end > 0 && self.text_width(&msg[..end], 11.0) + 18.0 > maxw {
                    end = msg[..end].char_indices().next_back().unwrap().0;
                }
                self.rect(x0 - 2.0, 3.0, maxw, 16.0, t.panel);
                let status = if *err { t.danger } else { t.ok };
                self.rect(x0 - 2.0, 3.0, 2.0, 16.0, status);
                self.text(&msg[..end], x0 + 4.0, 11.5, 11.0, t.text);
                if end < msg.len() {
                    self.text(
                        "…",
                        x0 + 4.0 + self.text_width(&msg[..end], 11.0),
                        11.5,
                        11.0,
                        t.text,
                    );
                }
            }
        } else {
            let maxw = (size.x - 32.0).clamp(32.0, 660.0);
            let mut bottom = size.y - 16.0;
            for (msg, err, _) in self.toasts.iter().rev() {
                let lines = self.wrap_lines(msg, (maxw - 56.0).max(8.0), 13.0);
                let max_lines = ((size.y - 44.0) / 19.0).max(1.0) as usize;
                let visible = lines.len().min(max_lines);
                let h = visible as f32 * 19.0 + 20.0;
                let y = bottom - h;
                if y < 8.0 {
                    break;
                }
                let text_w = lines
                    .iter()
                    .take(visible)
                    .map(|line| self.text_width(line, 13.0))
                    .fold(0.0, f32::max);
                let truncated = lines.len() > visible;
                let w = (text_w + if truncated { 56.0 } else { 44.0 }).min(maxw);
                let x = (size.x - w) / 2.0;
                let status = if *err { t.danger } else { t.ok };
                self.round_rect(x + 1.0, y + 3.0, w, h, 6.0, Color::new(0.0, 0.0, 0.0, 0.20));
                self.round_rect(x, y, w, h, 6.0, t.border);
                self.round_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 5.0, t.panel);
                self.rect(x + 1.0, y + 7.0, 3.0, h - 14.0, status);
                if *err {
                    self.text_c("!", x + 16.0, y + 19.5, 15.0, status);
                } else {
                    self.icon(Icon::Check, x + 16.0, y + 19.5, 12.0, status, true);
                }
                for (i, line) in lines.iter().take(visible).enumerate() {
                    let cy = y + 19.5 + i as f32 * 19.0;
                    self.text(line, x + 30.0, cy, 13.0, t.text);
                    if truncated && i + 1 == visible {
                        self.text(
                            "…",
                            x + 30.0 + self.text_width(line, 13.0),
                            cy,
                            13.0,
                            t.text,
                        );
                    }
                }
                bottom = y - 8.0;
            }
        }
        if let Some((tip, pos)) = self.tip.take() {
            let maxw = (size.x - 16.0).max(16.0);
            let lines = self.wrap_lines(&tip, maxw - 16.0, 12.0);
            let w = (lines
                .iter()
                .map(|line| self.text_width(line, 12.0))
                .fold(0.0, f32::max)
                + 16.0)
                .min(maxw);
            let h = lines.len() as f32 * 17.0 + 10.0;
            let x = pos.x.min(size.x - w - 4.0).max(4.0);
            let y = if pos.y + h > size.y {
                (pos.y - h - 35.0).max(2.0)
            } else {
                pos.y
            };
            self.round_rect(x, y, w, h, 5.0, t.border);
            self.round_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 4.0, t.panel);
            for (i, line) in lines.iter().enumerate() {
                self.text(line, x + 8.0, y + 13.5 + i as f32 * 17.0, 12.0, t.text);
            }
        }
        if !self.hover_seen {
            self.hover_id = 0;
            self.hover_since = now;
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

fn blend(from: Color, to: Color, amount: f32) -> Color {
    Color::new(
        from.r + (to.r - from.r) * amount,
        from.g + (to.g - from.g) * amount,
        from.b + (to.b - from.b) * amount,
        1.0,
    )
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
