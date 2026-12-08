//! Modal dialogs of the editor (New, Resize, Canvas, Expand, Rotate, Selection size, Caption,
//! Adjust Colors, Sharpen/Blur, Edge/Watermark, Join, JPEG quality ...).
//!
//! Each dialog owns its parameters and reports what the workspace should do through [`Out`].
//! Dialogs with a live preview work on a flattened snapshot of the picture taken when they opened
//! and answer [`Out::Preview`] whenever a parameter changed; the pixel maths is in plain methods
//! (`compute`, `target`, ...) that are unit-tested.

use crate::edit_ops::{self, Resample};
use crate::fx;
use crate::img::Shot;
use crate::selection::{IRect, Selection};
use crate::ui::Ui;
use macroquad::prelude::*;
use std::path::PathBuf;
use std::rc::Rc;

/// Which dialog field asked for a file picker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Browse {
    /// Watermark picture (Edge dialog).
    Watermark,
    /// Extra pictures for the join dialog.
    JoinAdd,
}

/// What the workspace has to do after a dialog frame.
pub enum Out {
    Keep,
    Cancel,
    Preview(Shot),
    /// Replace the picture with this result and close.
    Apply(Shot),
    NewDoc(Shot),
    Save {
        path: PathBuf,
        quality: u8,
        selection: bool,
    },
    Join(JoinReq),
    Selection(IRect),
    /// Open a file picker for this dialog; the workspace answers with the chosen file(s).
    Browse(Browse),
}

pub struct Env<'a> {
    pub font: Option<&'a Font>,
    /// Current paint colour (offered as a fill colour in several dialogs).
    pub paint: [u8; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub enum JoinSrc {
    Tab(usize),
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct JoinReq {
    pub items: Vec<JoinSrc>,
    pub horizontal: bool,
    pub gap: u32,
    pub bg: [u8; 4],
    pub align: fx::Align,
}

pub const SWATCHES: [[u8; 3]; 10] = [
    [0, 0, 0],
    [255, 255, 255],
    [128, 128, 128],
    [230, 57, 70],
    [245, 158, 11],
    [250, 204, 21],
    [34, 197, 94],
    [45, 212, 191],
    [59, 130, 246],
    [168, 85, 247],
];

pub fn parse_dim(s: &str) -> Option<u32> {
    s.trim()
        .parse::<u32>()
        .ok()
        .filter(|v| (1..=16000).contains(v))
}

/// Fill colour from the shared choice list (white, black, transparent, current paint colour).
pub fn fill_choice(idx: usize, paint: [u8; 3]) -> [u8; 4] {
    match idx {
        0 => [255, 255, 255, 255],
        1 => [0, 0, 0, 255],
        2 => [0, 0, 0, 0],
        _ => [paint[0], paint[1], paint[2], 255],
    }
}
const FILL_LABELS: [&str; 4] = ["Branco", "Preto", "Transp.", "Cor atual"];

// ---------------------------------------------------------------------- form helper

struct Form {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(PartialEq)]
enum Btn {
    None,
    Ok,
    Cancel,
}

impl Form {
    /// Draw the backdrop and panel. `side` puts the panel at the right edge so the preview stays visible.
    fn open(ui: &Ui, title: &str, w: f32, h: f32, side: bool) -> Form {
        let size = ui.size();
        let t = ui.theme;
        // drawn from the window's top edge so the title strip is dimmed with the content
        draw_rectangle(
            0.0,
            -ui.top() * ui.scale,
            screen_width(),
            screen_height(),
            Color::new(0.0, 0.0, 0.0, if side { 0.0 } else { 0.5 }),
        );
        let h = h.min(size.y - 16.0);
        let (x, y) = if side {
            (size.x - w - 16.0, ((size.y - h) / 2.0).max(8.0))
        } else {
            ((size.x - w) / 2.0, ((size.y - h) / 2.0).max(8.0))
        };
        ui.round_rect(x, y, w, h, 10.0, t.panel);
        ui.frame(x, y, w, h, 0.5, t.border);
        ui.text(title, x + 16.0, y + 22.0, 15.0, t.text);
        Form { x, y, w, h }
    }

    fn row_y(&self, row: f32) -> f32 {
        self.y + 48.0 + row * 34.0
    }
    fn label(&self, ui: &Ui, row: f32, text: &str) {
        ui.text(
            text,
            self.x + 16.0,
            self.row_y(row) + 13.0,
            13.0,
            ui.theme.dim,
        );
    }
    fn input_x(&self) -> f32 {
        self.x + 150.0
    }
    fn input_w(&self) -> f32 {
        self.w - 166.0
    }

    fn text(
        &self,
        ui: &mut Ui,
        id: u64,
        row: f32,
        label: &str,
        s: &mut String,
        numeric: bool,
    ) -> bool {
        self.label(ui, row, label);
        ui.text_input(
            id,
            self.input_x(),
            self.row_y(row),
            self.input_w().min(160.0),
            s,
            numeric,
        )
    }

    fn slider(
        &self,
        ui: &mut Ui,
        row: f32,
        label: &str,
        v: &mut f32,
        min: f32,
        max: f32,
        shown: String,
    ) -> bool {
        self.label(ui, row, label);
        let w = self.input_w() - 56.0;
        let ch = ui.slider(self.input_x(), self.row_y(row) + 8.0, w, v, min, max);
        ui.text_r(
            &shown,
            self.x + self.w - 16.0,
            self.row_y(row) + 13.0,
            12.5,
            ui.theme.text,
        );
        ch
    }

    fn slider_i(
        &self,
        ui: &mut Ui,
        row: f32,
        label: &str,
        v: &mut i32,
        min: i32,
        max: i32,
        unit: &str,
    ) -> bool {
        let mut f = *v as f32;
        let ch = self.slider(
            ui,
            row,
            label,
            &mut f,
            min as f32,
            max as f32,
            format!("{}{}", *v, unit),
        );
        if ch {
            *v = f.round() as i32;
        }
        ch
    }

    fn stepper(
        &self,
        ui: &mut Ui,
        row: f32,
        label: &str,
        v: &mut i32,
        min: i32,
        max: i32,
        step: i32,
        unit: &str,
    ) -> bool {
        self.label(ui, row, label);
        ui.stepper(
            self.input_x(),
            self.row_y(row),
            150.0,
            v,
            min,
            max,
            step,
            unit,
        )
    }

    fn check(&self, ui: &mut Ui, row: f32, label: &str, v: &mut bool) -> bool {
        ui.checkbox(self.x + 16.0, self.row_y(row) + 3.0, label, v)
    }

    fn choice(&self, ui: &mut Ui, row: f32, label: &str, items: &[&str], sel: &mut usize) -> bool {
        self.label(ui, row, label);
        ui.choice(self.input_x(), self.row_y(row), self.input_w(), items, sel)
    }

    fn swatches(&self, ui: &mut Ui, row: f32, label: &str, sel: &mut usize) -> bool {
        self.label(ui, row, label);
        let mut changed = false;
        let y = self.row_y(row) + 3.0;
        for (i, c) in SWATCHES.iter().enumerate() {
            let x = self.input_x() + i as f32 * 24.0;
            ui.round_rect(x, y, 20.0, 20.0, 4.0, crate::ui::rgb(c[0], c[1], c[2]));
            if *sel == i {
                ui.frame(x - 1.0, y - 1.0, 22.0, 22.0, 1.0, ui.theme.accent);
            } else {
                ui.frame(x, y, 20.0, 20.0, 0.5, ui.theme.border);
            }
            if ui.hovered(x, y, 20.0, 20.0) && ui.pressed && *sel != i {
                *sel = i;
                changed = true;
            }
        }
        changed
    }

    fn buttons(&self, ui: &mut Ui, ok: &str) -> Btn {
        let y = self.y + self.h - 44.0;
        let mut r = Btn::None;
        if ui.button(self.x + self.w - 180.0, y, 80.0, 30.0, ok, true)
            || is_key_pressed(KeyCode::Enter)
        {
            r = Btn::Ok;
        }
        if ui.button(self.x + self.w - 92.0, y, 80.0, 30.0, "Cancelar", false)
            || is_key_pressed(KeyCode::Escape)
        {
            r = Btn::Cancel;
        }
        r
    }
}

/// Live-preview bookkeeping: the snapshot the dialog works on and a "recompute" flag.
struct Pv {
    src: Rc<Shot>,
    sel: Option<Selection>,
    dirty: bool,
}

impl Pv {
    fn new(src: Shot, sel: Option<Selection>) -> Self {
        Pv {
            src: Rc::new(src),
            sel,
            dirty: true,
        }
    }
    /// Run `f` on the selection (or the whole picture) of the snapshot.
    fn run(&self, f: impl FnOnce(&Shot) -> Shot) -> Shot {
        match &self.sel {
            Some(s) => s.apply(&self.src, f).unwrap_or_else(|| (*self.src).clone()),
            None => f(&self.src),
        }
    }
}

/// Resolve OK / Cancel for preview dialogs: OK re-computes the final picture.
fn finish(btn: Btn, apply: impl FnOnce() -> Shot, keep: Out) -> Out {
    match btn {
        Btn::Ok => Out::Apply(apply()),
        Btn::Cancel => Out::Cancel,
        Btn::None => keep,
    }
}

// ---------------------------------------------------------------------- text rendering

/// Render `text` white on black into a mask (needs GL). `None` for empty text.
pub fn render_mask(font: Option<&Font>, text: &str, size: u16) -> Option<Shot> {
    if text.is_empty() || size == 0 {
        return None;
    }
    let m = measure_text(text, font, size, 1.0);
    let w = (m.width.ceil() as u32 + 4).clamp(1, 8000);
    let h = (size as f32 * 1.35).ceil() as u32;
    let rt = render_target(w, h);
    rt.texture.set_filter(FilterMode::Nearest);
    let mut cam = Camera2D::from_display_rect(Rect::new(0.0, 0.0, w as f32, h as f32));
    cam.render_target = Some(rt.clone());
    set_camera(&cam);
    clear_background(BLACK);
    draw_text_ex(
        text,
        2.0,
        size as f32 * 1.0,
        TextParams {
            font,
            font_size: size,
            color: WHITE,
            ..Default::default()
        },
    );
    set_default_camera();
    let img = rt.texture.get_texture_data();
    Some(
        Shot {
            w,
            h,
            rgba: img.bytes,
        }
        .flip(false),
    )
}

/// Caption band: `mask` coloured `fg` on `bg`, `pad` px around, at least `min_w` wide, aligned
/// 0 = left, 1 = centre, 2 = right.
pub fn compose_band(
    mask: &Shot,
    min_w: u32,
    fg: [u8; 3],
    bg: [u8; 4],
    pad: u32,
    align: usize,
) -> Shot {
    let w = min_w.max(mask.w + 2 * pad).max(1);
    let h = mask.h + 2 * pad;
    let mut out = Shot::filled(w, h, bg);
    let x0 = match align {
        0 => pad,
        1 => (w - mask.w) / 2,
        _ => w - mask.w - pad,
    };
    for y in 0..mask.h {
        for x in 0..mask.w {
            let a = mask.px(x, y)[0] as u32;
            if a == 0 {
                continue;
            }
            let i = (((y + pad) * w + x0 + x) * 4) as usize;
            for c in 0..3 {
                out.rgba[i + c] =
                    ((fg[c] as u32 * a + out.rgba[i + c] as u32 * (255 - a) + 127) / 255) as u8;
            }
            out.rgba[i + 3] = 255.max(out.rgba[i + 3] as u32) as u8;
        }
    }
    out
}

/// Text stamp: `mask` luminance becomes alpha, colour `fg`.
pub fn stamp_from_mask(mask: &Shot, fg: [u8; 3]) -> Shot {
    let mut out = Shot::new(mask.w, mask.h);
    for (o, m) in out.rgba.chunks_exact_mut(4).zip(mask.rgba.chunks_exact(4)) {
        o[..3].copy_from_slice(&fg);
        o[3] = m[0];
    }
    out
}

// ---------------------------------------------------------------------- New

pub struct NewDlg {
    w: String,
    h: String,
    color: usize,
    clip: Option<(u32, u32)>,
}

impl NewDlg {
    pub fn new(clip: Option<(u32, u32)>) -> Self {
        let (w, h) = clip.unwrap_or((800, 600));
        NewDlg {
            w: w.to_string(),
            h: h.to_string(),
            color: 0,
            clip,
        }
    }
    pub fn build(&self, paint: [u8; 3]) -> Result<Shot, String> {
        match (parse_dim(&self.w), parse_dim(&self.h)) {
            (Some(w), Some(h)) => Ok(Shot::filled(w, h, fill_choice(self.color, paint))),
            _ => Err("Largura e altura devem ficar entre 1 e 16000 px".into()),
        }
    }
    fn show(&mut self, ui: &mut Ui, env: &Env) -> Out {
        let f = Form::open(ui, "Nova imagem", 380.0, 270.0, false);
        f.text(ui, 9201, 0.0, "Largura (px)", &mut self.w, true);
        f.text(ui, 9202, 1.0, "Altura (px)", &mut self.h, true);
        f.choice(ui, 2.0, "Fundo", &FILL_LABELS, &mut self.color);
        if ui.button(
            f.x + 16.0,
            f.row_y(3.2),
            f.w - 32.0,
            28.0,
            "Usar o tamanho da imagem da área de transferência",
            false,
        ) {
            match crate::win::clipboard_get_image() {
                Some(s) => {
                    self.w = s.w.to_string();
                    self.h = s.h.to_string();
                    self.clip = Some((s.w, s.h));
                }
                None => ui.toast("Não há imagem na área de transferência", true),
            }
        }
        match f.buttons(ui, "Criar") {
            Btn::Ok => match self.build(env.paint) {
                Ok(s) => Out::NewDoc(s),
                Err(e) => {
                    ui.toast(e, true);
                    Out::Keep
                }
            },
            Btn::Cancel => Out::Cancel,
            Btn::None => Out::Keep,
        }
    }
}

// ---------------------------------------------------------------------- JPEG quality

pub struct JpegDlg {
    path: PathBuf,
    q: i32,
    selection: bool,
}

impl JpegDlg {
    pub fn new(path: PathBuf, q: u8, selection: bool) -> Self {
        JpegDlg {
            path,
            q: q as i32,
            selection,
        }
    }
    fn show(&mut self, ui: &mut Ui, _env: &Env) -> Out {
        let f = Form::open(ui, "Qualidade JPEG", 380.0, 190.0, false);
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ui.text(&name, f.x + 16.0, f.row_y(0.0) + 6.0, 12.5, ui.theme.dim);
        f.slider_i(ui, 1.0, "Qualidade", &mut self.q, 10, 100, "");
        match f.buttons(ui, "Salvar") {
            Btn::Ok => Out::Save {
                path: self.path.clone(),
                quality: self.q.clamp(10, 100) as u8,
                selection: self.selection,
            },
            Btn::Cancel => Out::Cancel,
            Btn::None => Out::Keep,
        }
    }
}

// ---------------------------------------------------------------------- Resize

pub struct ResizeDlg {
    orig: (u32, u32),
    mode: usize,
    pct: String,
    w: String,
    h: String,
    lock: bool,
    filter: usize,
    src: Rc<Shot>,
}

impl ResizeDlg {
    pub fn new(src: Shot) -> Self {
        let orig = (src.w, src.h);
        ResizeDlg {
            orig,
            mode: 0,
            pct: "100".into(),
            w: orig.0.to_string(),
            h: orig.1.to_string(),
            lock: true,
            filter: 1,
            src: Rc::new(src),
        }
    }
    /// Size the current parameters ask for.
    pub fn target(&self) -> Option<(u32, u32)> {
        let (w, h) = if self.mode == 0 {
            let p: f32 = self.pct.trim().parse().ok()?;
            if p <= 0.0 {
                return None;
            }
            edit_ops::scaled_size(self.orig.0, self.orig.1, p)
        } else {
            (parse_dim(&self.w)?, parse_dim(&self.h)?)
        };
        ((1..=16000).contains(&w) && (1..=16000).contains(&h)).then_some((w, h))
    }
    /// Keep the pixel fields consistent when one of them was typed.
    pub fn sync_pixels(&mut self, edited_w: bool) {
        if !self.lock {
            return;
        }
        if edited_w {
            if let Some(w) = self.w.trim().parse::<u32>().ok().filter(|v| *v > 0) {
                self.h = edit_ops::height_for_width(self.orig.0, self.orig.1, w).to_string();
            }
        } else if let Some(h) = self.h.trim().parse::<u32>().ok().filter(|v| *v > 0) {
            self.w = edit_ops::width_for_height(self.orig.0, self.orig.1, h).to_string();
        }
    }
    fn show(&mut self, ui: &mut Ui, _env: &Env) -> Out {
        let f = Form::open(ui, "Redimensionar", 400.0, 340.0, false);
        let before = self.mode;
        f.choice(ui, 0.0, "Modo", &["Porcentagem", "Pixels"], &mut self.mode);
        if before != self.mode && self.mode == 1 {
            if let Some((w, h)) = self.target() {
                self.w = w.to_string();
                self.h = h.to_string();
            }
        }
        if self.mode == 0 {
            f.text(ui, 9211, 1.0, "Porcentagem (%)", &mut self.pct, false);
            ui.text(
                &format!("Original: {} x {} px", self.orig.0, self.orig.1),
                f.x + 16.0,
                f.row_y(2.0) + 13.0,
                12.5,
                ui.theme.dim,
            );
        } else {
            if f.text(ui, 9212, 1.0, "Largura (px)", &mut self.w, true) {
                self.sync_pixels(true);
            }
            if f.text(ui, 9213, 2.0, "Altura (px)", &mut self.h, true) {
                self.sync_pixels(false);
            }
            f.check(ui, 3.0, "Manter proporção", &mut self.lock);
        }
        let mut fi = self.filter;
        let labels: Vec<&str> = Resample::ALL.iter().map(|r| r.label()).collect();
        f.choice(ui, 4.0, "Reamostragem", &labels, &mut fi);
        self.filter = fi;
        match self.target() {
            Some((w, h)) => ui.text(
                &format!("Novo tamanho: {w} x {h} px"),
                f.x + 16.0,
                f.row_y(5.0) + 13.0,
                12.5,
                ui.theme.text,
            ),
            None => ui.text(
                "Tamanho inválido (1 a 16000 px)",
                f.x + 16.0,
                f.row_y(5.0) + 13.0,
                12.5,
                ui.theme.danger,
            ),
        }
        match f.buttons(ui, "Aplicar") {
            Btn::Ok => match self.target() {
                Some((w, h)) => Out::Apply(edit_ops::resize_with(
                    &self.src,
                    w,
                    h,
                    Resample::ALL[self.filter],
                )),
                None => {
                    ui.toast("Digite um tamanho válido", true);
                    Out::Keep
                }
            },
            Btn::Cancel => Out::Cancel,
            Btn::None => Out::Keep,
        }
    }
}

// ---------------------------------------------------------------------- Canvas size

pub struct CanvasDlg {
    w: String,
    h: String,
    anchor: usize,
    color: usize,
    src: Rc<Shot>,
}

impl CanvasDlg {
    pub fn new(src: Shot) -> Self {
        CanvasDlg {
            w: src.w.to_string(),
            h: src.h.to_string(),
            anchor: 4,
            color: 0,
            src: Rc::new(src),
        }
    }
    pub fn build(&self, paint: [u8; 3]) -> Result<Shot, String> {
        match (parse_dim(&self.w), parse_dim(&self.h)) {
            (Some(w), Some(h)) => Ok(edit_ops::canvas_resize(
                &self.src,
                w,
                h,
                (self.anchor % 3) as u8,
                (self.anchor / 3) as u8,
                fill_choice(self.color, paint),
            )),
            _ => Err("Largura e altura devem ficar entre 1 e 16000 px".into()),
        }
    }
    fn show(&mut self, ui: &mut Ui, env: &Env) -> Out {
        let f = Form::open(ui, "Tamanho da tela", 420.0, 340.0, false);
        f.text(ui, 9221, 0.0, "Largura (px)", &mut self.w, true);
        f.text(ui, 9222, 1.0, "Altura (px)", &mut self.h, true);
        f.label(ui, 2.0, "Âncora");
        for i in 0..9usize {
            let (cx, cy) = (
                f.input_x() + (i % 3) as f32 * 30.0,
                f.row_y(2.0) + (i / 3) as f32 * 26.0,
            );
            let on = self.anchor == i;
            ui.round_rect(
                cx,
                cy,
                26.0,
                22.0,
                4.0,
                if on { ui.theme.accent } else { ui.theme.panel2 },
            );
            if ui.hovered(cx, cy, 26.0, 22.0) && ui.pressed {
                self.anchor = i;
            }
        }
        f.choice(ui, 4.4, "Novo fundo", &FILL_LABELS, &mut self.color);
        ui.text(
            &format!("Atual: {} x {} px", self.src.w, self.src.h),
            f.x + 16.0,
            f.row_y(5.4) + 13.0,
            12.5,
            ui.theme.dim,
        );
        match f.buttons(ui, "Aplicar") {
            Btn::Ok => match self.build(env.paint) {
                Ok(s) => Out::Apply(s),
                Err(e) => {
                    ui.toast(e, true);
                    Out::Keep
                }
            },
            Btn::Cancel => Out::Cancel,
            Btn::None => Out::Keep,
        }
    }
}

// ---------------------------------------------------------------------- Expand canvas

pub struct ExpandDlg {
    m: [i32; 4], // left, top, right, bottom
    same: bool,
    color: usize,
    src: Rc<Shot>,
}

impl ExpandDlg {
    pub fn new(src: Shot) -> Self {
        ExpandDlg {
            m: [20; 4],
            same: true,
            color: 0,
            src: Rc::new(src),
        }
    }
    pub fn build(&self, paint: [u8; 3]) -> Shot {
        let m = self.m.map(|v| v.max(0) as u32);
        self.src
            .expand(m[0], m[1], m[2], m[3], fill_choice(self.color, paint))
    }
    fn show(&mut self, ui: &mut Ui, env: &Env) -> Out {
        let f = Form::open(ui, "Expandir tela", 400.0, 380.0, false);
        f.check(ui, 0.0, "Mesma medida nos quatro lados", &mut self.same);
        for (i, name) in ["Esquerda", "Superior", "Direita", "Inferior"]
            .iter()
            .enumerate()
        {
            let mut v = self.m[i];
            if f.stepper(ui, 1.0 + i as f32, name, &mut v, 0, 4000, 5, " px") {
                if self.same {
                    self.m = [v; 4];
                } else {
                    self.m[i] = v;
                }
            }
        }
        f.choice(ui, 5.0, "Preencher com", &FILL_LABELS, &mut self.color);
        let (w, h) = (
            self.src.w + (self.m[0] + self.m[2]) as u32,
            self.src.h + (self.m[1] + self.m[3]) as u32,
        );
        ui.text(
            &format!("Novo tamanho: {w} x {h} px"),
            f.x + 16.0,
            f.row_y(6.0) + 13.0,
            12.5,
            ui.theme.dim,
        );
        match f.buttons(ui, "Aplicar") {
            Btn::Ok => {
                if w > 16000 || h > 16000 {
                    ui.toast("O tamanho final não pode passar de 16000 px", true);
                    Out::Keep
                } else {
                    Out::Apply(self.build(env.paint))
                }
            }
            Btn::Cancel => Out::Cancel,
            Btn::None => Out::Keep,
        }
    }
}

// ---------------------------------------------------------------------- Free rotation

pub struct RotateDlg {
    angle: i32,
    expand: bool,
    color: usize,
    pv: Pv,
}

impl RotateDlg {
    pub fn new(src: Shot) -> Self {
        RotateDlg {
            angle: 15,
            expand: true,
            color: 2,
            pv: Pv::new(src, None),
        }
    }
    pub fn compute(&self, paint: [u8; 3]) -> Shot {
        edit_ops::rotate_free(
            &self.pv.src,
            self.angle as f32,
            self.expand,
            fill_choice(self.color, paint),
        )
    }
    fn show(&mut self, ui: &mut Ui, env: &Env) -> Out {
        let f = Form::open(ui, "Girar em ângulo livre", 380.0, 300.0, true);
        let mut ch = f.slider_i(ui, 0.0, "Ângulo", &mut self.angle, -180, 180, "°");
        ch |= f.stepper(ui, 1.0, "Ângulo exato", &mut self.angle, -180, 180, 1, "°");
        ch |= f.check(
            ui,
            2.0,
            "Expandir a tela para caber a imagem",
            &mut self.expand,
        );
        ch |= f.choice(ui, 3.0, "Área vazia", &FILL_LABELS, &mut self.color);
        self.pv.dirty |= ch;
        let keep = if std::mem::take(&mut self.pv.dirty) {
            Out::Preview(self.compute(env.paint))
        } else {
            Out::Keep
        };
        finish(f.buttons(ui, "Aplicar"), || self.compute(env.paint), keep)
    }
}

// ---------------------------------------------------------------------- Selection size

pub struct SelSizeDlg {
    x: String,
    y: String,
    w: String,
    h: String,
    img: (u32, u32),
}

impl SelSizeDlg {
    pub fn new(sel: Option<IRect>, img: (u32, u32)) -> Self {
        let (x, y, w, h) = sel.unwrap_or((0, 0, img.0 as i32, img.1 as i32));
        SelSizeDlg {
            x: x.to_string(),
            y: y.to_string(),
            w: w.to_string(),
            h: h.to_string(),
            img,
        }
    }
    pub fn rect(&self) -> Option<IRect> {
        let x = self.x.trim().parse::<i32>().ok()?;
        let y = self.y.trim().parse::<i32>().ok()?;
        let w = parse_dim(&self.w)? as i32;
        let h = parse_dim(&self.h)? as i32;
        crate::selection::clamp(self.img.0, self.img.1, (x, y, w, h))?;
        Some((x, y, w, h))
    }
    fn show(&mut self, ui: &mut Ui, _env: &Env) -> Out {
        let f = Form::open(ui, "Definir tamanho da seleção", 380.0, 290.0, false);
        f.text(ui, 9231, 0.0, "Esquerda (X)", &mut self.x, true);
        f.text(ui, 9232, 1.0, "Topo (Y)", &mut self.y, true);
        f.text(ui, 9233, 2.0, "Largura", &mut self.w, true);
        f.text(ui, 9234, 3.0, "Altura", &mut self.h, true);
        ui.text(
            &format!("Imagem: {} x {} px", self.img.0, self.img.1),
            f.x + 16.0,
            f.row_y(4.0) + 13.0,
            12.5,
            ui.theme.dim,
        );
        match f.buttons(ui, "Definir") {
            Btn::Ok => match self.rect() {
                Some(r) => Out::Selection(r),
                None => {
                    ui.toast("A seleção precisa ficar dentro da imagem", true);
                    Out::Keep
                }
            },
            Btn::Cancel => Out::Cancel,
            Btn::None => Out::Keep,
        }
    }
}

// ---------------------------------------------------------------------- Caption

pub struct CaptionDlg {
    text: String,
    size: i32,
    fg: usize,
    bg: usize,
    bottom: usize,
    align: usize,
    pv: Pv,
    mask: Option<Shot>,
    mask_key: Option<(String, i32)>,
}

impl CaptionDlg {
    pub fn new(src: Shot) -> Self {
        CaptionDlg {
            text: String::new(),
            size: 24,
            fg: 0,
            bg: 1,
            bottom: 1,
            align: 1,
            pv: Pv::new(src, None),
            mask: None,
            mask_key: None,
        }
    }
    /// Picture with the caption band added (needs the text mask to be rendered).
    pub fn compute(&self) -> Shot {
        let Some(mask) = &self.mask else {
            return (*self.pv.src).clone();
        };
        let bg = SWATCHES[self.bg.min(9)];
        let band = compose_band(
            mask,
            self.pv.src.w,
            SWATCHES[self.fg.min(9)],
            [bg[0], bg[1], bg[2], 255],
            (self.size as u32 / 3).max(4),
            self.align,
        );
        fx::add_caption(&self.pv.src, &band, self.bottom == 0)
    }
    fn show(&mut self, ui: &mut Ui, env: &Env) -> Out {
        let f = Form::open(ui, "Legenda", 460.0, 380.0, true);
        let mut ch = f.text(ui, 9241, 0.0, "Texto", &mut self.text, false);
        ch |= f.stepper(
            ui,
            1.0,
            "Tamanho da fonte",
            &mut self.size,
            8,
            160,
            2,
            " px",
        );
        ch |= f.swatches(ui, 2.0, "Cor do texto", &mut self.fg);
        ch |= f.swatches(ui, 3.0, "Cor do fundo", &mut self.bg);
        ch |= f.choice(ui, 4.0, "Posição", &["Acima", "Abaixo"], &mut self.bottom);
        ch |= f.choice(
            ui,
            5.0,
            "Alinhamento",
            &["Esquerda", "Centro", "Direita"],
            &mut self.align,
        );
        let key = (self.text.clone(), self.size);
        if self.mask_key.as_ref() != Some(&key) {
            self.mask = render_mask(env.font, &self.text, self.size as u16);
            self.mask_key = Some(key);
            ch = true;
        }
        self.pv.dirty |= ch;
        let keep = if self.pv.dirty {
            self.pv.dirty = false;
            Out::Preview(self.compute())
        } else {
            Out::Keep
        };
        match f.buttons(ui, "Aplicar") {
            Btn::Ok => {
                if self.mask.is_none() {
                    ui.toast("Digite o texto da legenda", true);
                    keep
                } else {
                    Out::Apply(self.compute())
                }
            }
            Btn::Cancel => Out::Cancel,
            Btn::None => keep,
        }
    }
}

// ---------------------------------------------------------------------- Adjust colors

pub struct AdjustDlg {
    pub a: fx::Adjust,
    pv: Pv,
}

impl AdjustDlg {
    pub fn new(src: Shot, sel: Option<Selection>) -> Self {
        AdjustDlg {
            a: fx::Adjust::default(),
            pv: Pv::new(src, sel),
        }
    }
    pub fn compute(&self) -> Shot {
        let a = self.a;
        self.pv.run(|s| fx::adjust_colors(s, None, a))
    }
    fn show(&mut self, ui: &mut Ui, _env: &Env) -> Out {
        let f = Form::open(ui, "Ajustar cores", 400.0, 450.0, true);
        let mut ch = false;
        let a = &mut self.a;
        ch |= f.slider_i(ui, 0.0, "Brilho", &mut a.brightness, -100, 100, "");
        ch |= f.slider_i(ui, 1.0, "Contraste", &mut a.contrast, -100, 100, "");
        let mut g = a.gamma;
        if f.slider(ui, 2.0, "Gama", &mut g, 0.1, 5.0, format!("{:.2}", a.gamma)) {
            a.gamma = (g * 100.0).round() / 100.0;
            ch = true;
        }
        ch |= f.slider_i(ui, 3.0, "Matiz", &mut a.hue, -180, 180, "°");
        ch |= f.slider_i(ui, 4.0, "Saturação", &mut a.saturation, -100, 100, "");
        ch |= f.slider_i(ui, 5.0, "Vermelho", &mut a.red, -100, 100, "");
        ch |= f.slider_i(ui, 6.0, "Verde", &mut a.green, -100, 100, "");
        ch |= f.slider_i(ui, 7.0, "Azul", &mut a.blue, -100, 100, "");
        if ui.button(f.x + 16.0, f.y + f.h - 44.0, 90.0, 30.0, "Restaurar", false) {
            self.a = fx::Adjust::default();
            ch = true;
        }
        self.pv.dirty |= ch;
        let keep = if self.pv.dirty {
            self.pv.dirty = false;
            Out::Preview(self.compute())
        } else {
            Out::Keep
        };
        finish(f.buttons(ui, "OK"), || self.compute(), keep)
    }
}

// ---------------------------------------------------------------------- Sharpen / blur

pub struct SharpenBlurDlg {
    mode: usize, // 0 sharpen, 1 blur
    sharpen: i32,
    blur: i32,
    pv: Pv,
}

impl SharpenBlurDlg {
    pub fn new(src: Shot, sel: Option<Selection>) -> Self {
        SharpenBlurDlg {
            mode: 0,
            sharpen: 50,
            blur: 4,
            pv: Pv::new(src, sel),
        }
    }
    pub fn compute(&self) -> Shot {
        let (mode, sh, bl) = (self.mode, self.sharpen as u32, self.blur as u32);
        self.pv.run(|s| {
            if mode == 0 {
                fx::sharpen(s, None, sh)
            } else {
                fx::blur(s, None, bl)
            }
        })
    }
    fn show(&mut self, ui: &mut Ui, _env: &Env) -> Out {
        let f = Form::open(ui, "Nitidez / desfoque", 400.0, 230.0, true);
        let mut ch = f.choice(ui, 0.0, "Efeito", &["Nitidez", "Desfoque"], &mut self.mode);
        if self.mode == 0 {
            ch |= f.slider_i(ui, 1.0, "Intensidade", &mut self.sharpen, 1, 100, "");
        } else {
            ch |= f.slider_i(ui, 1.0, "Raio", &mut self.blur, 1, 50, " px");
        }
        self.pv.dirty |= ch;
        let keep = if std::mem::take(&mut self.pv.dirty) {
            Out::Preview(self.compute())
        } else {
            Out::Keep
        };
        finish(f.buttons(ui, "OK"), || self.compute(), keep)
    }
}

// ---------------------------------------------------------------------- Make transparent

pub struct TransparentDlg {
    tol: i32,
    pv: Pv,
}

impl TransparentDlg {
    pub fn new(src: Shot) -> Self {
        TransparentDlg {
            tol: 12,
            pv: Pv::new(src, None),
        }
    }
    /// Key colour: the top-left pixel.
    pub fn key(&self) -> [u8; 3] {
        let p = self.pv.src.px(0, 0);
        [p[0], p[1], p[2]]
    }
    pub fn compute(&self) -> Shot {
        if self.pv.src.is_empty() {
            return (*self.pv.src).clone();
        }
        fx::make_transparent(&self.pv.src, self.key(), self.tol.clamp(0, 255) as u8)
    }
    fn show(&mut self, ui: &mut Ui, _env: &Env) -> Out {
        let f = Form::open(ui, "Tornar o fundo transparente", 400.0, 210.0, true);
        let k = self.key();
        ui.text(
            "Cor do fundo (canto superior esquerdo)",
            f.x + 16.0,
            f.row_y(0.0) + 13.0,
            12.5,
            ui.theme.dim,
        );
        ui.round_rect(
            f.x + f.w - 52.0,
            f.row_y(0.0) + 1.0,
            34.0,
            22.0,
            4.0,
            crate::ui::rgb(k[0], k[1], k[2]),
        );
        let ch = f.slider_i(ui, 1.0, "Tolerância", &mut self.tol, 0, 80, "");
        self.pv.dirty |= ch;
        let keep = if self.pv.dirty {
            self.pv.dirty = false;
            Out::Preview(self.compute())
        } else {
            Out::Keep
        };
        finish(f.buttons(ui, "OK"), || self.compute(), keep)
    }
}

// ---------------------------------------------------------------------- Edge / watermark

const WM_POS: [fx::WatermarkPos; 10] = [
    fx::WatermarkPos::TopLeft,
    fx::WatermarkPos::TopCenter,
    fx::WatermarkPos::TopRight,
    fx::WatermarkPos::MiddleLeft,
    fx::WatermarkPos::Center,
    fx::WatermarkPos::MiddleRight,
    fx::WatermarkPos::BottomLeft,
    fx::WatermarkPos::BottomCenter,
    fx::WatermarkPos::BottomRight,
    fx::WatermarkPos::Tile,
];

pub struct EdgeDlg {
    pub tab: usize,
    // shadow
    pub offset: i32,
    pub blur: i32,
    pub shadow_color: usize,
    pub shadow_opacity: i32,
    pub shadow_bg: usize,
    // frame
    pub thickness: i32,
    pub frame_color: usize,
    pub bevel: usize,
    // torn / fade
    pub depth: i32,
    pub seed: u64,
    pub fade: i32,
    pub sides: [bool; 4], // top right bottom left
    // watermark
    pub wm_image: bool,
    pub wm_text: String,
    pub wm_size: i32,
    pub wm_color: usize,
    pub wm_pos: usize,
    pub wm_opacity: i32,
    pub wm_margin: i32,
    wm_file: Option<(String, Shot)>,
    wm_mask: Option<Shot>,
    wm_key: Option<(String, i32)>,
    pv: Pv,
}

impl EdgeDlg {
    pub fn new(src: Shot, tab: usize) -> Self {
        EdgeDlg {
            tab: tab.min(4),
            offset: 8,
            blur: 8,
            shadow_color: 0,
            shadow_opacity: 60,
            shadow_bg: 1,
            thickness: 6,
            frame_color: 0,
            bevel: 0,
            depth: 12,
            seed: 1,
            fade: 24,
            sides: [true; 4],
            wm_image: false,
            wm_text: String::new(),
            wm_size: 28,
            wm_color: 1,
            wm_pos: 8,
            wm_opacity: 50,
            wm_margin: 10,
            wm_file: None,
            wm_mask: None,
            wm_key: None,
            pv: Pv::new(src, None),
        }
    }

    fn mark(&self) -> Option<Shot> {
        if self.wm_image {
            self.wm_file.as_ref().map(|(_, s)| s.clone())
        } else {
            self.wm_mask
                .as_ref()
                .map(|m| stamp_from_mask(m, SWATCHES[self.wm_color.min(9)]))
        }
    }

    /// Result of the current tab applied to `src`.
    pub fn compute_on(&self, src: &Shot, mark: Option<&Shot>) -> Shot {
        let sides = fx::Sides {
            top: self.sides[0],
            right: self.sides[1],
            bottom: self.sides[2],
            left: self.sides[3],
        };
        match self.tab {
            0 => {
                let bg = if self.shadow_bg == 0 {
                    [0, 0, 0, 0]
                } else {
                    [255, 255, 255, 255]
                };
                fx::drop_shadow(
                    src,
                    self.offset,
                    self.blur.max(0) as u32,
                    SWATCHES[self.shadow_color.min(9)],
                    (self.shadow_opacity.clamp(0, 100) * 255 / 100) as u8,
                    bg,
                )
            }
            1 => fx::add_frame(
                src,
                self.thickness.max(0) as u32,
                SWATCHES[self.frame_color.min(9)],
                if self.bevel == 1 {
                    fx::FrameStyle::Bevel
                } else {
                    fx::FrameStyle::Solid
                },
            ),
            2 => fx::torn_edge(src, self.depth.max(0) as u32, self.seed, sides),
            3 => fx::fade_edge(src, self.fade.max(0) as u32, sides),
            _ => match mark {
                Some(m) => fx::watermark(
                    src,
                    m,
                    WM_POS[self.wm_pos.min(9)],
                    (self.wm_opacity.clamp(0, 100) * 255 / 100) as u8,
                    self.wm_margin.max(0) as u32,
                ),
                None => src.clone(),
            },
        }
    }

    pub fn compute(&self) -> Shot {
        let m = self.mark();
        self.compute_on(&self.pv.src, m.as_ref())
    }

    /// Use a picture chosen in the file picker as the watermark image.
    pub fn set_watermark_image(&mut self, p: PathBuf) -> Result<(), String> {
        let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
        let shot = crate::img::decode(&bytes)?;
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.wm_file = Some((name, shot));
        self.pv.dirty = true;
        Ok(())
    }

    fn show(&mut self, ui: &mut Ui, env: &Env) -> Out {
        let f = Form::open(ui, "Borda / marca d'água", 560.0, 440.0, true);
        let mut ch = false;
        let mut browse = None;
        let mut tab = self.tab;
        if ui.choice(
            f.x + 16.0,
            f.y + 40.0,
            f.w - 32.0,
            &[
                "Sombra",
                "Moldura",
                "Borda rasgada",
                "Desvanecer",
                "Marca d'água",
            ],
            &mut tab,
        ) {
            self.tab = tab;
            ch = true;
        }
        let r0 = 1.0;
        match self.tab {
            0 => {
                ch |= f.slider_i(ui, r0, "Distância", &mut self.offset, 1, 40, " px");
                ch |= f.slider_i(ui, r0 + 1.0, "Desfoque", &mut self.blur, 0, 40, " px");
                ch |= f.slider_i(
                    ui,
                    r0 + 2.0,
                    "Opacidade",
                    &mut self.shadow_opacity,
                    5,
                    100,
                    "%",
                );
                ch |= f.swatches(ui, r0 + 3.0, "Cor da sombra", &mut self.shadow_color);
                ch |= f.choice(
                    ui,
                    r0 + 4.0,
                    "Fundo",
                    &["Transparente", "Branco"],
                    &mut self.shadow_bg,
                );
            }
            1 => {
                ch |= f.slider_i(ui, r0, "Espessura", &mut self.thickness, 1, 80, " px");
                ch |= f.swatches(ui, r0 + 1.0, "Cor", &mut self.frame_color);
                ch |= f.choice(
                    ui,
                    r0 + 2.0,
                    "Estilo",
                    &["Sólida", "Chanfrada"],
                    &mut self.bevel,
                );
            }
            2 | 3 => {
                if self.tab == 2 {
                    ch |= f.slider_i(ui, r0, "Profundidade", &mut self.depth, 4, 120, " px");
                    if ui.button(
                        f.x + 16.0,
                        f.row_y(r0 + 1.0),
                        150.0,
                        26.0,
                        "Sortear outro padrão",
                        false,
                    ) {
                        self.seed = self
                            .seed
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        ch = true;
                    }
                } else {
                    ch |= f.slider_i(ui, r0, "Largura", &mut self.fade, 4, 200, " px");
                }
                f.label(ui, r0 + 2.0, "Lados");
                for (i, name) in ["Superior", "Direita", "Inferior", "Esquerda"]
                    .iter()
                    .enumerate()
                {
                    let x = f.input_x() + (i % 2) as f32 * 120.0;
                    let y = f.row_y(r0 + 2.0) + (i / 2) as f32 * 26.0;
                    ch |= ui.checkbox(x, y, name, &mut self.sides[i]);
                }
            }
            _ => {
                f.label(ui, r0, "Origem");
                let mut img = self.wm_image as usize;
                if ui.choice(
                    f.input_x(),
                    f.row_y(r0),
                    f.input_w(),
                    &["Texto", "Imagem"],
                    &mut img,
                ) {
                    self.wm_image = img == 1;
                    ch = true;
                }
                if self.wm_image {
                    if ui.button(
                        f.x + 16.0,
                        f.row_y(r0 + 1.0),
                        170.0,
                        26.0,
                        "Escolher imagem...",
                        false,
                    ) {
                        browse = Some(Browse::Watermark);
                    }
                    let name = self
                        .wm_file
                        .as_ref()
                        .map(|(n, _)| n.as_str())
                        .unwrap_or("nenhuma imagem escolhida");
                    ui.text(
                        name,
                        f.x + 200.0,
                        f.row_y(r0 + 1.0) + 13.0,
                        12.5,
                        ui.theme.dim,
                    );
                } else {
                    ch |= f.text(ui, 9251, r0 + 1.0, "Texto", &mut self.wm_text, false);
                    ch |= f.stepper(
                        ui,
                        r0 + 2.0,
                        "Tamanho da fonte",
                        &mut self.wm_size,
                        8,
                        200,
                        2,
                        " px",
                    );
                    ch |= f.swatches(ui, r0 + 3.0, "Cor", &mut self.wm_color);
                    let key = (self.wm_text.clone(), self.wm_size);
                    if self.wm_key.as_ref() != Some(&key) {
                        self.wm_mask = render_mask(env.font, &self.wm_text, self.wm_size as u16);
                        self.wm_key = Some(key);
                        ch = true;
                    }
                }
                let base = r0 + 4.0;
                f.label(ui, base, "Posição");
                for i in 0..9usize {
                    let (cx, cy) = (
                        f.input_x() + (i % 3) as f32 * 30.0,
                        f.row_y(base) + (i / 3) as f32 * 24.0,
                    );
                    let on = self.wm_pos == i;
                    ui.round_rect(
                        cx,
                        cy,
                        26.0,
                        20.0,
                        4.0,
                        if on { ui.theme.accent } else { ui.theme.panel2 },
                    );
                    if ui.hovered(cx, cy, 26.0, 20.0) && ui.pressed && !on {
                        self.wm_pos = i;
                        ch = true;
                    }
                }
                let mut tile = self.wm_pos == 9;
                if ui.checkbox(
                    f.input_x() + 110.0,
                    f.row_y(base) + 2.0,
                    "Lado a lado",
                    &mut tile,
                ) {
                    self.wm_pos = if tile { 9 } else { 8 };
                    ch = true;
                }
                ch |= f.slider_i(
                    ui,
                    base + 2.2,
                    "Opacidade",
                    &mut self.wm_opacity,
                    5,
                    100,
                    "%",
                );
                ch |= f.slider_i(ui, base + 3.2, "Margem", &mut self.wm_margin, 0, 100, " px");
            }
        }
        self.pv.dirty |= ch;
        let keep = if self.pv.dirty {
            self.pv.dirty = false;
            Out::Preview(self.compute())
        } else {
            Out::Keep
        };
        let out = finish(f.buttons(ui, "Aplicar"), || self.compute(), keep);
        match browse {
            Some(b) => {
                self.pv.dirty = true;
                Out::Browse(b)
            }
            None => out,
        }
    }
}

// ---------------------------------------------------------------------- Join images

pub struct JoinItem {
    pub label: String,
    pub src: JoinSrc,
    pub on: bool,
}

pub struct JoinDlg {
    pub items: Vec<JoinItem>,
    pub vertical: usize,
    pub gap: i32,
    pub align: usize,
    pub bg: usize,
    scroll: usize,
    cursor: usize,
}

const JOIN_ROWS: usize = 7;

/// Move item `i` one step up or down. Returns the new index.
pub fn move_item<T>(items: &mut [T], i: usize, up: bool) -> usize {
    if up && i > 0 {
        items.swap(i, i - 1);
        i - 1
    } else if !up && i + 1 < items.len() {
        items.swap(i, i + 1);
        i + 1
    } else {
        i
    }
}

impl JoinDlg {
    pub fn new(tabs: Vec<(usize, String)>) -> Self {
        let items = tabs
            .into_iter()
            .map(|(i, label)| JoinItem {
                label,
                src: JoinSrc::Tab(i),
                on: true,
            })
            .collect();
        JoinDlg {
            items,
            vertical: 0,
            gap: 0,
            align: 1,
            bg: 0,
            scroll: 0,
            cursor: 0,
        }
    }
    pub fn add_file(&mut self, p: PathBuf) {
        let label = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !self.items.iter().any(|i| i.src == JoinSrc::File(p.clone())) {
            self.items.push(JoinItem {
                label,
                src: JoinSrc::File(p),
                on: true,
            });
        }
    }
    pub fn request(&self) -> JoinReq {
        JoinReq {
            items: self
                .items
                .iter()
                .filter(|i| i.on)
                .map(|i| i.src.clone())
                .collect(),
            horizontal: self.vertical == 0,
            gap: self.gap.max(0) as u32,
            bg: fill_choice(self.bg, [0, 0, 0]),
            align: match self.align {
                0 => fx::Align::Start,
                1 => fx::Align::Center,
                _ => fx::Align::End,
            },
        }
    }
    fn show(&mut self, ui: &mut Ui, _env: &Env) -> Out {
        let f = Form::open(ui, "Juntar imagens lado a lado", 520.0, 560.0, false);
        let t = ui.theme;
        let mut browse = None;
        ui.text(
            "Imagens (na ordem em que serão unidas)",
            f.x + 16.0,
            f.row_y(0.0) + 6.0,
            12.5,
            t.dim,
        );
        let list_y = f.row_y(0.0) + 22.0;
        let hovering = ui.hovered(f.x + 16.0, list_y, f.w - 32.0, JOIN_ROWS as f32 * 26.0);
        if hovering && ui.wheel != 0.0 {
            if ui.wheel > 0.0 {
                self.scroll = self.scroll.saturating_sub(1);
            } else if self.scroll + JOIN_ROWS < self.items.len() {
                self.scroll += 1;
            }
        }
        self.scroll = self.scroll.min(self.items.len().saturating_sub(JOIN_ROWS));
        ui.round_rect(
            f.x + 16.0,
            list_y,
            f.w - 32.0,
            JOIN_ROWS as f32 * 26.0,
            6.0,
            t.panel2,
        );
        if self.items.is_empty() {
            ui.text(
                "Nenhuma imagem. Use \"Adicionar arquivos...\".",
                f.x + 28.0,
                list_y + 13.0,
                12.5,
                t.dim,
            );
        }
        for row in 0..JOIN_ROWS {
            let i = self.scroll + row;
            let Some(item) = self.items.get_mut(i) else {
                break;
            };
            let y = list_y + row as f32 * 26.0;
            if self.cursor == i {
                ui.round_rect(f.x + 18.0, y + 1.0, f.w - 36.0, 24.0, 5.0, t.hover);
            }
            let mut on = item.on;
            ui.checkbox(f.x + 26.0, y + 3.0, "", &mut on);
            item.on = on;
            let mut label = item.label.clone();
            while ui.text_width(&label, 12.5) > f.w - 110.0 && label.chars().count() > 6 {
                label.pop();
            }
            ui.text(&label, f.x + 54.0, y + 13.0, 12.5, t.text);
            if ui.hovered(f.x + 52.0, y, f.w - 90.0, 26.0) && ui.pressed {
                self.cursor = i;
            }
        }
        let by = list_y + JOIN_ROWS as f32 * 26.0 + 8.0;
        if ui.button(f.x + 16.0, by, 150.0, 26.0, "Adicionar arquivos...", false) {
            browse = Some(Browse::JoinAdd);
        }
        if ui.button(f.x + 174.0, by, 70.0, 26.0, "Subir", false) {
            self.cursor = move_item(&mut self.items, self.cursor, true);
        }
        if ui.button(f.x + 250.0, by, 70.0, 26.0, "Descer", false) {
            self.cursor = move_item(&mut self.items, self.cursor, false);
        }
        if ui.button(f.x + 326.0, by, 80.0, 26.0, "Remover", false)
            && self.cursor < self.items.len()
        {
            self.items.remove(self.cursor);
            self.cursor = self.cursor.min(self.items.len().saturating_sub(1));
        }
        let r = (by - f.y - 48.0) / 34.0 + 1.1;
        f.choice(
            ui,
            r,
            "Direção",
            &["Horizontal", "Vertical"],
            &mut self.vertical,
        );
        f.stepper(ui, r + 1.0, "Espaçamento", &mut self.gap, 0, 500, 2, " px");
        f.choice(
            ui,
            r + 2.0,
            "Alinhamento",
            &["Início", "Centro", "Fim"],
            &mut self.align,
        );
        f.choice(ui, r + 3.0, "Fundo", &FILL_LABELS[..3], &mut self.bg);
        let out = match f.buttons(ui, "Juntar") {
            Btn::Ok => {
                if self.items.iter().filter(|i| i.on).count() < 2 {
                    ui.toast("Marque pelo menos duas imagens", true);
                    Out::Keep
                } else {
                    Out::Join(self.request())
                }
            }
            Btn::Cancel => Out::Cancel,
            Btn::None => Out::Keep,
        };
        match browse {
            Some(b) => Out::Browse(b),
            None => out,
        }
    }
}

// ---------------------------------------------------------------------- dispatcher

pub enum Dialog {
    New(NewDlg),
    Jpeg(JpegDlg),
    Resize(ResizeDlg),
    Canvas(CanvasDlg),
    Expand(ExpandDlg),
    Rotate(RotateDlg),
    SelSize(SelSizeDlg),
    Caption(CaptionDlg),
    Adjust(AdjustDlg),
    SharpenBlur(SharpenBlurDlg),
    Transparent(TransparentDlg),
    Edge(EdgeDlg),
    Join(JoinDlg),
}

impl Dialog {
    /// Draw one frame of the dialog and report what to do.
    pub fn show(&mut self, ui: &mut Ui, env: &Env) -> Out {
        match self {
            Dialog::New(d) => d.show(ui, env),
            Dialog::Jpeg(d) => d.show(ui, env),
            Dialog::Resize(d) => d.show(ui, env),
            Dialog::Canvas(d) => d.show(ui, env),
            Dialog::Expand(d) => d.show(ui, env),
            Dialog::Rotate(d) => d.show(ui, env),
            Dialog::SelSize(d) => d.show(ui, env),
            Dialog::Caption(d) => d.show(ui, env),
            Dialog::Adjust(d) => d.show(ui, env),
            Dialog::SharpenBlur(d) => d.show(ui, env),
            Dialog::Transparent(d) => d.show(ui, env),
            Dialog::Edge(d) => d.show(ui, env),
            Dialog::Join(d) => d.show(ui, env),
        }
    }

    /// Dialogs that edit the open picture show a preview of it.
    pub fn previews(&self) -> bool {
        matches!(
            self,
            Dialog::Rotate(_)
                | Dialog::Caption(_)
                | Dialog::Adjust(_)
                | Dialog::SharpenBlur(_)
                | Dialog::Transparent(_)
                | Dialog::Edge(_)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32) -> Shot {
        Shot::filled(w, h, [100, 120, 140, 255])
    }

    #[test]
    fn parse_dim_bounds() {
        assert_eq!(parse_dim(" 640 "), Some(640));
        assert_eq!(parse_dim("0"), None);
        assert_eq!(parse_dim("16001"), None);
        assert_eq!(parse_dim("abc"), None);
        assert_eq!(parse_dim("-3"), None);
    }

    #[test]
    fn new_document_colours_and_validation() {
        let mut d = NewDlg::new(None);
        let s = d.build([1, 2, 3]).unwrap();
        assert_eq!((s.w, s.h), (800, 600));
        assert_eq!(s.px(0, 0), [255, 255, 255, 255]);
        d.color = 2;
        assert_eq!(d.build([1, 2, 3]).unwrap().px(5, 5)[3], 0);
        d.color = 3;
        assert_eq!(d.build([1, 2, 3]).unwrap().px(5, 5), [1, 2, 3, 255]);
        d.w = "0".into();
        assert!(d.build([0; 3]).is_err());
        let c = NewDlg::new(Some((321, 123)));
        assert_eq!((c.w.as_str(), c.h.as_str()), ("321", "123"));
    }

    #[test]
    fn resize_percent_pixels_and_aspect_lock() {
        let mut d = ResizeDlg::new(flat(400, 200));
        assert_eq!(d.target(), Some((400, 200)));
        d.pct = "50".into();
        assert_eq!(d.target(), Some((200, 100)));
        d.pct = "0".into();
        assert_eq!(d.target(), None);
        d.pct = "abc".into();
        assert_eq!(d.target(), None);
        d.mode = 1;
        d.w = "100".into();
        d.sync_pixels(true);
        assert_eq!(d.h, "50");
        d.h = "300".into();
        d.sync_pixels(false);
        assert_eq!(d.w, "600");
        d.lock = false;
        d.w = "10".into();
        d.sync_pixels(true);
        assert_eq!(d.h, "300", "unlocked: other side untouched");
        assert_eq!(d.target(), Some((10, 300)));
        d.pct = "100000".into();
        d.mode = 0;
        assert_eq!(d.target(), None, "over 16000 px is rejected");
    }

    #[test]
    fn canvas_dialog_anchor_grid() {
        let mut d = CanvasDlg::new(Shot::filled(2, 2, [9, 9, 9, 255]));
        d.w = "4".into();
        d.h = "4".into();
        d.anchor = 8; // bottom-right
        d.color = 1;
        let s = d.build([0; 3]).unwrap();
        assert_eq!((s.w, s.h), (4, 4));
        assert_eq!(s.px(3, 3), [9, 9, 9, 255]);
        assert_eq!(s.px(0, 0), [0, 0, 0, 255]);
        d.anchor = 0;
        assert_eq!(d.build([0; 3]).unwrap().px(0, 0), [9, 9, 9, 255]);
        d.h = "x".into();
        assert!(d.build([0; 3]).is_err());
    }

    #[test]
    fn expand_dialog_margins_and_colour() {
        let mut d = ExpandDlg::new(Shot::filled(2, 2, [9, 9, 9, 255]));
        d.m = [1, 2, 3, 4];
        d.color = 2;
        let s = d.build([0; 3]);
        assert_eq!((s.w, s.h), (6, 8));
        assert_eq!(s.px(1, 2), [9, 9, 9, 255]);
        assert_eq!(s.px(0, 0)[3], 0);
    }

    #[test]
    fn free_rotation_preview_matches_apply() {
        let mut d = RotateDlg::new(flat(20, 10));
        d.angle = 90;
        let s = d.compute([0; 3]);
        assert_eq!((s.w, s.h), (10, 20));
        d.expand = false;
        assert_eq!(d.compute([0; 3]).w, 20);
        d.angle = 0;
        assert_eq!(d.compute([0; 3]).rgba, d.pv.src.rgba);
    }

    #[test]
    fn selection_size_dialog_validates_against_image() {
        let mut d = SelSizeDlg::new(None, (100, 50));
        assert_eq!(d.rect(), Some((0, 0, 100, 50)));
        d.x = "-10".into();
        d.y = "5".into();
        d.w = "20".into();
        d.h = "20".into();
        assert_eq!(
            d.rect(),
            Some((-10, 5, 20, 20)),
            "partly outside is clamped later"
        );
        d.x = "500".into();
        assert_eq!(d.rect(), None);
        d.x = "0".into();
        d.w = "0".into();
        assert_eq!(d.rect(), None);
        let e = SelSizeDlg::new(Some((3, 4, 5, 6)), (100, 50));
        assert_eq!(e.rect(), Some((3, 4, 5, 6)));
    }

    #[test]
    fn caption_band_layout_and_alignment() {
        let mask = Shot::filled(10, 4, [255, 255, 255, 255]);
        let left = compose_band(&mask, 100, [255, 0, 0], [0, 0, 255, 255], 3, 0);
        assert_eq!((left.w, left.h), (100, 10));
        assert_eq!(left.px(3, 3), [255, 0, 0, 255]);
        assert_eq!(left.px(2, 3), [0, 0, 255, 255]);
        assert_eq!(left.px(13, 3), [0, 0, 255, 255]);
        let center = compose_band(&mask, 100, [255, 0, 0], [0, 0, 255, 255], 3, 1);
        assert_eq!(center.px(45, 5), [255, 0, 0, 255]);
        let right = compose_band(&mask, 100, [255, 0, 0], [0, 0, 255, 255], 3, 2);
        assert_eq!(right.px(96, 5), [255, 0, 0, 255]);
        assert_eq!(right.px(86, 5), [0, 0, 255, 255]);
        // a long text widens the band instead of being cut
        let wide = compose_band(&Shot::filled(200, 4, [255; 4]), 50, [0; 3], [255; 4], 5, 1);
        assert_eq!(wide.w, 210);
        // half-covered mask pixels blend
        let half = compose_band(
            &Shot::filled(1, 1, [128, 128, 128, 255]),
            1,
            [255, 255, 255],
            [0, 0, 0, 255],
            0,
            0,
        );
        assert!(half.px(0, 0)[0] > 120 && half.px(0, 0)[0] < 136);
    }

    #[test]
    fn caption_adds_band_above_or_below() {
        let mut d = CaptionDlg::new(flat(60, 40));
        assert_eq!(d.compute().h, 40, "no text: unchanged");
        d.mask = Some(Shot::filled(30, 8, [255; 4]));
        d.size = 24;
        d.bottom = 1;
        let s = d.compute();
        assert_eq!(s.w, 60);
        assert_eq!(s.h, 40 + 8 + 16);
        assert_eq!(
            s.px(0, 0),
            [100, 120, 140, 255],
            "picture on top, band below"
        );
        d.bottom = 0;
        let t = d.compute();
        assert_eq!(t.px(0, t.h - 1), [100, 120, 140, 255]);
        assert_eq!(t.px(0, 0), [255, 255, 255, 255], "white band on top");
    }

    #[test]
    fn stamp_uses_mask_as_alpha() {
        let mut m = Shot::new(2, 1);
        m.set(0, 0, [255, 255, 255, 255]);
        m.set(1, 0, [0, 0, 0, 255]);
        let s = stamp_from_mask(&m, [10, 20, 30]);
        assert_eq!(s.px(0, 0), [10, 20, 30, 255]);
        assert_eq!(s.px(1, 0)[3], 0);
    }

    #[test]
    fn adjust_dialog_default_is_identity_and_respects_selection() {
        let src = flat(10, 10);
        let d = AdjustDlg::new(src.clone(), None);
        assert_eq!(d.compute().rgba, src.rgba);
        let mut d = AdjustDlg::new(src.clone(), Selection::rect(10, 10, (0, 0, 5, 5)));
        d.a.brightness = 50;
        let out = d.compute();
        assert_ne!(out.px(1, 1), src.px(1, 1));
        assert_eq!(out.px(8, 8), src.px(8, 8));
        // every field of Adjust changes the picture
        for i in 0..8 {
            let mut d = AdjustDlg::new(Shot::filled(4, 4, [90, 140, 200, 255]), None);
            match i {
                0 => d.a.brightness = 40,
                1 => d.a.contrast = 40,
                2 => d.a.gamma = 2.0,
                3 => d.a.hue = 90,
                4 => d.a.saturation = -60,
                5 => d.a.red = 40,
                6 => d.a.green = 40,
                _ => d.a.blue = -40,
            }
            assert_ne!(d.compute().px(0, 0), [90, 140, 200, 255], "field {i}");
        }
    }

    #[test]
    fn sharpen_blur_dialog_modes() {
        let mut src = Shot::filled(9, 9, [0, 0, 0, 255]);
        src.set(4, 4, [255, 255, 255, 255]);
        let mut d = SharpenBlurDlg::new(src.clone(), None);
        d.mode = 1;
        d.blur = 3;
        let b = d.compute();
        assert!(
            b.px(4, 4)[0] < 255 && b.px(3, 4)[0] > 0,
            "blur spreads the dot"
        );
        d.mode = 0;
        let s = d.compute();
        assert_eq!(s.px(0, 0), [0, 0, 0, 255], "flat areas stay flat");
        assert_eq!(s.px(4, 4)[0], 255);
    }

    #[test]
    fn transparent_dialog_uses_corner_colour() {
        let mut src = Shot::filled(8, 8, [255, 255, 255, 255]);
        src.set(4, 4, [10, 10, 10, 255]);
        let d = TransparentDlg::new(src);
        assert_eq!(d.key(), [255, 255, 255]);
        let out = d.compute();
        assert_eq!(out.px(0, 0)[3], 0);
        assert_eq!(out.px(4, 4)[3], 255);
    }

    #[test]
    fn edge_dialog_every_tab_changes_the_picture_as_documented() {
        let src = flat(40, 30);
        let mut d = EdgeDlg::new(src.clone(), 0);
        let shadow = d.compute();
        assert!(shadow.w > 40 && shadow.h > 30);
        d.tab = 1;
        d.thickness = 5;
        let frame = d.compute();
        assert_eq!((frame.w, frame.h), (50, 40));
        d.bevel = 1;
        assert_ne!(d.compute().rgba, frame.rgba);
        d.tab = 2;
        d.depth = 8;
        let torn = d.compute();
        assert_eq!((torn.w, torn.h), (40, 30));
        assert!(torn.rgba.chunks_exact(4).any(|p| p[3] == 0));
        d.sides = [false; 4];
        assert_eq!(
            d.compute().rgba,
            src.rgba,
            "no sides selected: nothing torn"
        );
        d.tab = 3;
        d.sides = [true, false, false, false];
        d.fade = 10;
        let faded = d.compute();
        assert_eq!(faded.px(5, 0)[3], faded.px(5, 0)[3].min(30));
        assert_eq!(faded.px(5, 29)[3], 255, "bottom untouched");
        d.tab = 4;
        assert_eq!(d.compute().rgba, src.rgba, "no mark yet");
        let mark = Shot::filled(6, 6, [255, 0, 0, 255]);
        d.wm_pos = 0;
        d.wm_margin = 2;
        d.wm_opacity = 100;
        let w = d.compute_on(&src, Some(&mark));
        assert_eq!(w.px(2, 2), [255, 0, 0, 255]);
        assert_eq!(w.px(0, 0), [100, 120, 140, 255]);
        d.wm_pos = 9;
        let tiled = d.compute_on(&src, Some(&mark));
        assert_eq!(tiled.px(0, 0), [255, 0, 0, 255]);
        d.wm_opacity = 50;
        let half = d.compute_on(&src, Some(&mark));
        assert!(half.px(0, 0)[0] > 150 && half.px(0, 0)[0] < 200);
    }

    #[test]
    fn join_dialog_ordering_and_request() {
        let mut d = JoinDlg::new(vec![(0, "a".into()), (1, "b".into()), (2, "c".into())]);
        d.add_file(PathBuf::from("x\\d.png"));
        d.add_file(PathBuf::from("x\\d.png"));
        assert_eq!(d.items.len(), 4, "same file is not added twice");
        d.items[1].on = false;
        d.vertical = 1;
        d.gap = 7;
        d.align = 2;
        d.bg = 2;
        let r = d.request();
        assert_eq!(
            r.items,
            vec![
                JoinSrc::Tab(0),
                JoinSrc::Tab(2),
                JoinSrc::File(PathBuf::from("x\\d.png"))
            ]
        );
        assert!(!r.horizontal);
        assert_eq!(r.gap, 7);
        assert_eq!(r.bg, [0, 0, 0, 0]);
        assert_eq!(r.align, fx::Align::End);
        let mut v = vec![1, 2, 3];
        assert_eq!(move_item(&mut v, 2, true), 1);
        assert_eq!(v, [1, 3, 2]);
        assert_eq!(move_item(&mut v, 0, true), 0);
        assert_eq!(move_item(&mut v, 2, false), 2);
        assert_eq!(move_item(&mut v, 0, false), 1);
        assert_eq!(v, [3, 1, 2]);
    }
}
