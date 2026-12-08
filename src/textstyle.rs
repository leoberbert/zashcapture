//! Text annotation styling: the font families found on the user's own Windows installation (not
//! bundled), line layout / drawing with alignment, underline and bold/italic variants, and the
//! floating "Estilo do texto" panel shown while a text annotation is selected or being typed.

use crate::ui::{rgb, Ui};
use macroquad::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextStyle {
    /// Index into [`FAMILIES`].
    pub family: usize,
    /// Height in picture pixels.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub align: Align,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: 0,
            size: 24.0,
            bold: false,
            italic: false,
            underline: false,
            align: Align::Left,
        }
    }
}

pub const MIN_SIZE: f32 = 6.0;
pub const MAX_SIZE: f32 = 300.0;

/// Family name and the files of its regular, bold, italic and bold-italic faces. A face the family
/// lacks repeats another file; a missing bold is then faked by drawing the text twice.
const FAMILIES: &[(&str, [&str; 4])] = &[
    (
        "Arial",
        ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
    ),
    (
        "Times New Roman",
        ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
    ),
    (
        "Courier New",
        ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"],
    ),
    (
        "Segoe UI",
        [
            "segoeui.ttf",
            "segoeuib.ttf",
            "segoeuii.ttf",
            "segoeuiz.ttf",
        ],
    ),
    (
        "Calibri",
        [
            "calibri.ttf",
            "calibrib.ttf",
            "calibrii.ttf",
            "calibriz.ttf",
        ],
    ),
    (
        "Verdana",
        [
            "verdana.ttf",
            "verdanab.ttf",
            "verdanai.ttf",
            "verdanaz.ttf",
        ],
    ),
    (
        "Tahoma",
        ["tahoma.ttf", "tahomabd.ttf", "tahoma.ttf", "tahomabd.ttf"],
    ),
    (
        "Trebuchet MS",
        ["trebuc.ttf", "trebucbd.ttf", "trebucit.ttf", "trebucbi.ttf"],
    ),
    (
        "Georgia",
        [
            "georgia.ttf",
            "georgiab.ttf",
            "georgiai.ttf",
            "georgiaz.ttf",
        ],
    ),
    (
        "Consolas",
        [
            "consola.ttf",
            "consolab.ttf",
            "consolai.ttf",
            "consolaz.ttf",
        ],
    ),
    (
        "Comic Sans MS",
        ["comic.ttf", "comicbd.ttf", "comici.ttf", "comicz.ttf"],
    ),
    (
        "Impact",
        ["impact.ttf", "impact.ttf", "impact.ttf", "impact.ttf"],
    ),
];

#[cfg(windows)]
const FONT_DIR: &str = r"C:\Windows\Fonts";

thread_local! {
    static FACES: RefCell<HashMap<(usize, usize), Option<Font>>> = RefCell::new(HashMap::new());
    static FILES: RefCell<HashMap<usize, [Option<std::path::PathBuf>; 4]>> = RefCell::new(HashMap::new());
}

/// Font files of a family: regular, bold, italic, bold italic (`None` when not installed).
#[cfg(windows)]
fn compute_files(family: usize) -> [Option<std::path::PathBuf>; 4] {
    let names = FAMILIES.get(family).map(|f| f.1).unwrap_or(FAMILIES[0].1);
    names.map(|n| {
        let p = std::path::Path::new(FONT_DIR).join(n);
        p.is_file().then_some(p)
    })
}

/// Same lookup through fontconfig; only the family itself (or a metric-compatible free font
/// for Arial, Times New Roman and Courier New) counts as installed.
#[cfg(not(windows))]
fn compute_files(family: usize) -> [Option<std::path::PathBuf>; 4] {
    let name = FAMILIES.get(family).map(|f| f.0).unwrap_or(FAMILIES[0].0);
    ["Regular", "Bold", "Italic", "Bold Italic"]
        .map(|style| crate::win::system_font_path(name, style))
}

fn files(family: usize) -> [Option<std::path::PathBuf>; 4] {
    FILES.with(|c| {
        c.borrow_mut()
            .entry(family)
            .or_insert_with(|| compute_files(family))
            .clone()
    })
}

/// Indexes into [`FAMILIES`] of the families whose regular face is installed.
pub fn installed() -> Vec<usize> {
    (0..FAMILIES.len())
        .filter(|&i| files(i)[0].is_some())
        .collect()
}

pub fn family_name(i: usize) -> &'static str {
    FAMILIES.get(i).map(|f| f.0).unwrap_or(FAMILIES[0].0)
}

fn face(family: usize, which: usize) -> Option<Font> {
    FACES.with(|c| {
        c.borrow_mut()
            .entry((family, which))
            .or_insert_with(|| {
                let bytes = std::fs::read(files(family)[which].as_ref()?).ok()?;
                load_ttf_font_from_bytes(&bytes).ok()
            })
            .clone()
    })
}

/// The face for a style and whether bold has to be faked. Falls back to `fallback` when the family
/// is not installed.
fn resolve(st: &TextStyle, fallback: Option<&Font>) -> (Option<Font>, bool) {
    let files = files(st.family);
    let want = st.bold as usize | (st.italic as usize) << 1;
    // closest face first: exact, then keep bold, then keep italic, then regular
    let order: &[usize] = match want {
        3 => &[3, 1, 2, 0],
        1 => &[1, 0],
        2 => &[2, 0],
        _ => &[0],
    };
    for &w in order {
        if let Some(f) = face(st.family, w) {
            let fake = st.bold && files[w] == files[w & 2];
            return (Some(f), fake);
        }
    }
    (fallback.cloned(), false)
}

/// Lines of a text laid out at one pixel size.
pub struct Layout {
    pub lines: Vec<(String, f32)>,
    pub width: f32,
    pub line_h: f32,
    pub ascent: f32,
    pub size: f32,
}

impl Layout {
    pub fn height(&self) -> f32 {
        self.line_h * self.lines.len() as f32
    }
    /// Left offset of line `i` inside the block.
    pub fn offset(&self, i: usize, align: Align) -> f32 {
        let w = self.lines.get(i).map(|l| l.1).unwrap_or(0.0);
        match align {
            Align::Center => (self.width - w) / 2.0,
            Align::Right => self.width - w,
            Align::Left | Align::Justify => 0.0,
        }
    }
}

pub fn layout(s: &str, st: &TextStyle, size: f32, fallback: Option<&Font>) -> Layout {
    let (font, _) = resolve(st, fallback);
    let fs = size.round().max(1.0) as u16;
    let lines: Vec<(String, f32)> = s
        .split('\n')
        .map(|l| (l.to_string(), measure_text(l, font.as_ref(), fs, 1.0).width))
        .collect();
    let width = lines.iter().map(|l| l.1).fold(size, f32::max);
    Layout {
        lines,
        width,
        line_h: size * 1.25,
        ascent: size * 0.95,
        size,
    }
}

/// Draw `s` with its top-left corner at `p` (target pixels); `size` is the already scaled height.
pub fn draw(s: &str, p: Vec2, st: &TextStyle, size: f32, color: Color, fallback: Option<&Font>) {
    let (font, fake_bold) = resolve(st, fallback);
    let fs = size.round().max(1.0) as u16;
    let lay = layout(s, st, size, fallback);
    let n = lay.lines.len();
    let put = |t: &str, x: f32, y: f32| {
        let params = TextParams {
            font: font.as_ref(),
            font_size: fs,
            color,
            ..Default::default()
        };
        if fake_bold {
            draw_text_ex(t, x + (size / 28.0).max(0.6), y, params.clone());
        }
        draw_text_ex(t, x, y, params);
    };
    for (i, (line, w)) in lay.lines.iter().enumerate() {
        let base = p.y + lay.ascent + lay.line_h * i as f32;
        let words: Vec<&str> = line.split_whitespace().collect();
        let stretch = st.align == Align::Justify && i + 1 < n && words.len() > 1;
        let (x0, shown_w) = if stretch {
            let total: f32 = words
                .iter()
                .map(|w| measure_text(w, font.as_ref(), fs, 1.0).width)
                .sum();
            let gap = (lay.width - total) / (words.len() - 1) as f32;
            let mut x = p.x;
            for w in &words {
                put(w, x, base);
                x += measure_text(w, font.as_ref(), fs, 1.0).width + gap;
            }
            (p.x, lay.width)
        } else {
            let x = p.x + lay.offset(i, st.align);
            if !line.is_empty() {
                put(line, x, base);
            }
            (x, *w)
        };
        if st.underline && shown_w > 0.0 {
            let th = (size / 16.0).max(1.0);
            draw_rectangle(x0, base + size * 0.1, shown_w, th, color);
        }
    }
    if s.is_empty() {
        draw_line(p.x, p.y, p.x, p.y + size, 2.0, color);
    }
}

// ---------------------------------------------------------------------------- panel

pub const PANEL_W: f32 = 560.0;
const SIZE_FIELD: u64 = 0x7E57_0001;
const TITLE_H: f32 = 22.0;
const PANEL_H: f32 = TITLE_H + 40.0;
const ROW_H: f32 = 24.0;

#[derive(Clone, Debug, Default)]
pub struct PanelState {
    /// Top-left in UI units once the user dragged the panel; docked top-right until then.
    pos: Option<Vec2>,
    grab: Option<Vec2>,
    fonts_open: bool,
    size_text: String,
}

impl PanelState {
    pub fn dragging(&self) -> bool {
        self.grab.is_some()
    }

    fn origin(&self, canvas: Rect) -> Vec2 {
        let d = self
            .pos
            .unwrap_or(vec2(canvas.x + canvas.w - PANEL_W - 18.0, canvas.y + 10.0));
        vec2(
            d.x.min(canvas.x + canvas.w - PANEL_W).max(canvas.x),
            d.y.min(canvas.y + canvas.h - PANEL_H).max(canvas.y),
        )
    }
}

/// Area the panel (and its open font list) occupies, so the picture underneath ignores clicks there.
pub fn rect(ps: &PanelState, canvas: Rect) -> Rect {
    let o = ps.origin(canvas);
    let extra = if ps.fonts_open {
        installed().len() as f32 * ROW_H + 6.0
    } else {
        0.0
    };
    Rect::new(o.x, o.y, PANEL_W, PANEL_H + extra)
}

fn toggle(ui: &mut Ui, x: f32, y: f32, on: bool) -> bool {
    let t = ui.theme;
    let hov = ui.hovered(x, y, 26.0, 26.0);
    let bg = if on {
        t.accent
    } else if hov {
        t.hover
    } else {
        t.panel2
    };
    ui.round_rect(x, y, 26.0, 26.0, 5.0, bg);
    hov && ui.pressed
}

fn align_glyph(ui: &Ui, x: f32, y: f32, a: Align, c: Color) {
    let widths = [14.0, 9.0, 14.0, 9.0];
    for (i, w) in widths.iter().enumerate() {
        let w = if a == Align::Justify { 14.0 } else { *w };
        let lx = match a {
            Align::Left | Align::Justify => x + 6.0,
            Align::Center => x + 13.0 - w / 2.0,
            Align::Right => x + 20.0 - w,
        };
        ui.rect(lx, y + 7.0 + i as f32 * 3.5, w, 1.5, c);
    }
}

/// Draw the panel for `style`/`color`. Returns the style after the user's change (if any) and the
/// spot where the colour picker should open when the swatch was clicked.
pub fn show(
    ui: &mut Ui,
    ps: &mut PanelState,
    canvas: Rect,
    style: &TextStyle,
    color: [u8; 3],
) -> (Option<TextStyle>, Option<Vec2>) {
    let t = ui.theme;
    let o = ps.origin(canvas);
    let mut st = *style;
    let mut pick = None;

    // drag by the title strip
    if let Some(g) = ps.grab {
        if ui.down {
            ps.pos = Some(ui.mouse - g);
        } else {
            ps.grab = None;
        }
    } else if ui.pressed && ui.hovered(o.x, o.y, PANEL_W, TITLE_H) {
        ps.grab = Some(ui.mouse - o);
        ps.pos = Some(o);
    }

    ui.round_rect(o.x, o.y, PANEL_W, PANEL_H, 6.0, t.panel);
    ui.frame(o.x, o.y, PANEL_W, PANEL_H, 0.5, t.border);
    ui.round_rect(o.x, o.y, PANEL_W, TITLE_H, 6.0, t.panel2);
    ui.rect(o.x, o.y + TITLE_H - 6.0, PANEL_W, 6.0, t.panel2);
    ui.text(
        "Estilo do texto",
        o.x + 10.0,
        o.y + TITLE_H / 2.0,
        12.0,
        t.dim,
    );

    let y = o.y + TITLE_H + 7.0;
    let mut x = o.x + 8.0;

    // font family combo
    let fw = 160.0;
    let hov = ui.hovered(x, y, fw, 26.0);
    ui.round_rect(x, y, fw, 26.0, 5.0, if hov { t.hover } else { t.panel2 });
    ui.text(family_name(st.family), x + 8.0, y + 13.0, 13.0, t.text);
    ui.text_r("v", x + fw - 8.0, y + 13.0, 11.0, t.dim);
    if hov && ui.pressed {
        ps.fonts_open = !ps.fonts_open;
        ui.pressed = false;
    }
    let list = installed();
    if ps.fonts_open {
        let lh = list.len() as f32 * ROW_H + 6.0;
        let ly = y + 28.0;
        ui.round_rect(x, ly, fw, lh, 5.0, t.panel2);
        ui.frame(x, ly, fw, lh, 0.5, t.border);
        let mut chosen = None;
        for (row, &fam) in list.iter().enumerate() {
            let ry = ly + 3.0 + row as f32 * ROW_H;
            let rh = ui.hovered(x + 2.0, ry, fw - 4.0, ROW_H);
            if rh || fam == st.family {
                ui.round_rect(
                    x + 2.0,
                    ry,
                    fw - 4.0,
                    ROW_H,
                    4.0,
                    if rh { t.hover } else { t.bg },
                );
            }
            ui.text(family_name(fam), x + 10.0, ry + ROW_H / 2.0, 13.0, t.text);
            if rh && ui.pressed {
                chosen = Some(fam);
            }
        }
        if let Some(f) = chosen {
            st.family = f;
            ps.fonts_open = false;
            ui.pressed = false;
        } else if ui.pressed && !ui.hovered(x, y, fw, 26.0 + lh + 2.0) {
            ps.fonts_open = false;
        }
    }
    x += fw + 6.0;

    // size: - [typed value] +
    let sw = 120.0;
    let t = ui.theme;
    ui.round_rect(x, y, sw, 26.0, 6.0, t.panel2);
    let step = if is_key_down(KeyCode::LeftShift) {
        10.0
    } else {
        1.0
    };
    if ui.button(x + 2.0, y + 2.0, 22.0, 22.0, "-", false) {
        st.size = (st.size.round() - step).clamp(MIN_SIZE, MAX_SIZE);
    }
    if ui.button(x + sw - 24.0, y + 2.0, 22.0, 22.0, "+", false) {
        st.size = (st.size.round() + step).clamp(MIN_SIZE, MAX_SIZE);
    }
    if ui.focus != Some(SIZE_FIELD) {
        ps.size_text = (st.size.round() as i32).to_string();
    }
    let was_focused = ui.focus == Some(SIZE_FIELD);
    let typed = ui.text_input(
        SIZE_FIELD,
        x + 26.0,
        y,
        sw - 52.0 - 18.0,
        &mut ps.size_text,
        true,
    );
    if !was_focused && ui.focus == Some(SIZE_FIELD) {
        // a fresh click replaces the value instead of appending to it
        ps.size_text.clear();
    }
    if typed {
        if let Ok(v) = ps.size_text.parse::<f32>() {
            if (MIN_SIZE..=MAX_SIZE).contains(&v) {
                st.size = v;
            }
        }
    }
    ui.text("px", x + sw - 24.0 - 18.0, y + 13.0, 12.0, t.dim);
    x += sw + 10.0;

    // bold / italic / underline
    for (i, on) in [st.bold, st.italic, st.underline].into_iter().enumerate() {
        let bx = x + i as f32 * 28.0;
        if toggle(ui, bx, y, on) {
            match i {
                0 => st.bold = !on,
                1 => st.italic = !on,
                _ => st.underline = !on,
            }
        }
        let c = if on { t.accent_text } else { t.text };
        let (cx, cy) = (bx + 13.0, y + 13.0);
        match i {
            0 => {
                ui.text_c("B", cx - 0.4, cy, 14.0, c);
                ui.text_c("B", cx + 0.4, cy, 14.0, c);
            }
            1 => {
                ui.text_c("I", cx, cy, 14.0, c);
                ui.line(cx + 3.0, cy - 6.0, cx - 3.0, cy + 6.0, 1.5, c);
            }
            _ => {
                ui.text_c("U", cx, cy - 1.0, 14.0, c);
                ui.rect(cx - 5.0, cy + 7.0, 10.0, 1.5, c);
            }
        }
    }
    x += 3.0 * 28.0 + 8.0;

    // alignment
    for (i, a) in [Align::Left, Align::Center, Align::Right, Align::Justify]
        .into_iter()
        .enumerate()
    {
        let bx = x + i as f32 * 28.0;
        let on = st.align == a;
        if toggle(ui, bx, y, on) {
            st.align = a;
        }
        align_glyph(ui, bx, y, a, if on { t.accent_text } else { t.text });
    }
    x += 4.0 * 28.0 + 8.0;

    // colour
    let hov = ui.hovered(x, y, 30.0, 26.0);
    ui.round_rect(x, y, 30.0, 26.0, 5.0, rgb(color[0], color[1], color[2]));
    ui.frame(x, y, 30.0, 26.0, 0.5, if hov { t.text } else { t.border });
    if hov && ui.pressed {
        pick = Some(vec2(x, y + 30.0));
        ui.pressed = false;
    }

    ((st != *style).then_some(st), pick)
}
