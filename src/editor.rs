//! One open document: a raster base with editable vector annotations on top, a selection
//! (rectangle / ellipse / freehand / inverted), a floating pasted layer, undo history and the view.
//! Annotations stay editable until the picture is flattened by a destructive operation.
//!
//! Everything that changes pixels is a plain method on [`Editor`] working on `Shot`s, so it can be
//! unit-tested without a window. Only `canvas_frame`, `flatten` (with annotations) and the lazily
//! created textures need the GL context.

use crate::edit_ops;
use crate::img::{Format, Shot};
use crate::selection::{self, IRect, SelShape, Selection};
use crate::settings::Settings;
use crate::textstyle::{self, PanelState, TextStyle};
use crate::ui::{rgb, Ui};
use macroquad::prelude::*;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// Select an area of the picture (default).
    Marquee,
    /// Select / move an annotation.
    Select,
    Pen,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Highlight,
    Text,
    Number,
    Mosaic,
}

#[derive(Clone)]
pub enum Kind {
    Pen(Vec<Vec2>),
    Line(Vec2, Vec2),
    Arrow(Vec2, Vec2),
    Rect(Vec2, Vec2),
    Ellipse(Vec2, Vec2),
    Highlight(Vec2, Vec2),
    Text(Vec2, String, TextStyle),
    Number(Vec2, u32),
    Mosaic(Vec2, Vec2, Texture2D),
}

#[derive(Clone)]
pub struct Ann {
    pub kind: Kind,
    pub color: [u8; 3],
    pub width: f32,
}

#[derive(Clone)]
struct Snap {
    base: Rc<Shot>,
    anns: Vec<Ann>,
}

/// Tool settings shared by every open document.
#[derive(Clone, Debug)]
pub struct ToolState {
    pub tool: Tool,
    pub shape: SelShape,
    pub color: [u8; 3],
    pub width: f32,
    /// The drawing palette row is visible.
    pub draw_open: bool,
    /// Style for the next text annotation.
    pub text: TextStyle,
    pub text_panel: PanelState,
}

impl ToolState {
    pub fn new(s: &Settings) -> Self {
        Self {
            tool: Tool::Marquee,
            shape: SelShape::Rect,
            color: s.editor_color,
            width: s.editor_width,
            draw_open: false,
            text: TextStyle::default(),
            text_panel: PanelState::default(),
        }
    }
}

/// How the view follows the window size.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    Free,
    /// Shrink to fit, never enlarge.
    Window,
    /// Fit the window, enlarging small pictures too.
    WindowUp,
    Width,
}

/// Pointer state of one frame, as seen by the selection tool.
struct Pointer {
    pressed: bool,
    down: bool,
    mouse: Vec2,
    over: bool,
    shift: bool,
}

enum SelDrag {
    New {
        shape: SelShape,
        start: Vec2,
        start_mouse: Vec2,
        pts: Vec<(f32, f32)>,
    },
    Move {
        from: Vec2,
        orig: Selection,
    },
    Resize {
        handle: u8,
        orig: IRect,
        shape: SelShape,
    },
    Float {
        grab: Vec2,
    },
}

/// A pasted image that can be moved before it is merged into the base.
struct Floating {
    shot: Shot,
    tex: Option<Texture2D>,
    pos: Vec2,
}

impl Floating {
    fn rect(&self) -> (Vec2, Vec2) {
        (
            self.pos,
            self.pos + vec2(self.shot.w as f32, self.shot.h as f32),
        )
    }
    fn contains(&self, p: Vec2) -> bool {
        let (a, b) = self.rect();
        p.x >= a.x && p.y >= a.y && p.x < b.x && p.y < b.y
    }
}

struct Preview {
    shot: Shot,
    tex: Option<Texture2D>,
}

pub struct Editor {
    pub id: u64,
    pub title: String,
    base: Rc<Shot>,
    tex: Option<Texture2D>,
    alpha: Option<bool>,
    pub anns: Vec<Ann>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    zoom: f32,
    offset: Vec2,
    pub fit: Fit,
    selection: Option<Selection>,
    sel_drag: Option<SelDrag>,
    floating: Option<Floating>,
    preview: Option<Preview>,
    drag: Option<Vec2>,
    pan_from: Option<(Vec2, Vec2)>,
    move_from: Option<(Vec2, usize)>,
    ann_sel: Option<usize>,
    editing_text: Option<usize>,
    /// Time and annotation of the last Select-tool press, to spot a double click.
    last_click: (f64, Option<usize>),
    pub path: Option<PathBuf>,
    pub dirty: bool,
    number: u32,
    canvas: Rect,
    /// Pixel under the pointer (x, y, rgba) while it is over the picture.
    pub hover: Option<(i32, i32, [u8; 4])>,
}

pub const PALETTE: [[u8; 3]; 8] = [
    [230, 57, 70],
    [245, 158, 11],
    [250, 204, 21],
    [34, 197, 94],
    [45, 212, 191],
    [59, 130, 246],
    [168, 85, 247],
    [20, 20, 20],
];

fn tex_from(s: &Shot) -> Texture2D {
    let t = Texture2D::from_rgba8(s.w.min(65535) as u16, s.h.min(65535) as u16, &s.rgba);
    t.set_filter(FilterMode::Linear);
    t
}

fn col(c: [u8; 3], a: f32) -> Color {
    Color::new(
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        a,
    )
}

fn norm(a: Vec2, b: Vec2) -> (Vec2, Vec2) {
    (
        vec2(a.x.min(b.x), a.y.min(b.y)),
        vec2(a.x.max(b.x), a.y.max(b.y)),
    )
}

// ---------------------------------------------------------------------- zoom math

pub const ZOOM_STEPS: [f32; 19] = [
    0.05, 0.1, 0.15, 0.2, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0,
    16.0, 32.0,
];
pub const MIN_ZOOM: f32 = 0.02;
pub const MAX_ZOOM: f32 = 32.0;

/// Next preset zoom above (`up`) or below the current one.
pub fn step_zoom(z: f32, up: bool) -> f32 {
    if up {
        ZOOM_STEPS
            .iter()
            .copied()
            .find(|s| *s > z * 1.001)
            .unwrap_or(MAX_ZOOM)
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|s| *s < z / 1.001)
            .unwrap_or(ZOOM_STEPS[0])
    }
}

/// Zoom that fits an `iw` x `ih` picture in a `cw` x `ch` area with `margin` px around it.
pub fn fit_zoom(cw: f32, ch: f32, iw: f32, ih: f32, margin: f32, enlarge: bool) -> f32 {
    let z = ((cw - 2.0 * margin) / iw.max(1.0)).min((ch - 2.0 * margin) / ih.max(1.0));
    let z = if enlarge { z } else { z.min(1.0) };
    z.clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Zoom that makes a picture `iw` wide fill the area width.
pub fn fit_width_zoom(cw: f32, iw: f32, margin: f32, enlarge: bool) -> f32 {
    let z = (cw - 2.0 * margin) / iw.max(1.0);
    let z = if enlarge { z } else { z.min(1.0) };
    z.clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Offset (relative to the canvas origin) that centres an `iw` x `ih` picture shown at `z`.
pub fn centered_offset(cw: f32, ch: f32, iw: f32, ih: f32, z: f32) -> Vec2 {
    vec2((cw - iw * z) / 2.0, (ch - ih * z) / 2.0)
}

// ---------------------------------------------------------------------- impl

impl Editor {
    pub fn new(shot: Shot, path: Option<PathBuf>, title: String) -> Editor {
        Editor {
            id: 0,
            title,
            base: Rc::new(shot),
            tex: None,
            alpha: None,
            anns: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            zoom: 1.0,
            offset: Vec2::ZERO,
            fit: Fit::Window,
            selection: None,
            sel_drag: None,
            floating: None,
            preview: None,
            drag: None,
            pan_from: None,
            move_from: None,
            ann_sel: None,
            editing_text: None,
            last_click: (0.0, None),
            path,
            dirty: false,
            number: 1,
            canvas: Rect::new(0.0, 0.0, 100.0, 100.0),
            hover: None,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.base.w, self.base.h)
    }
    #[cfg(test)]
    pub fn base(&self) -> &Shot {
        &self.base
    }
    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }
    pub fn has_selection(&self) -> bool {
        self.selection.is_some()
    }
    pub fn can_invert(&self) -> bool {
        self.selection
            .as_ref()
            .map(|s| !s.covers(self.base.w, self.base.h))
            .unwrap_or(false)
    }
    pub fn has_floating(&self) -> bool {
        self.floating.is_some()
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn is_typing(&self) -> bool {
        self.editing_text.is_some()
    }
    #[cfg(test)]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }
    pub fn zoom_percent(&self) -> u32 {
        (self.zoom * 100.0).round() as u32
    }
    /// Name shown on the tab.
    pub fn display_title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.title.clone())
    }

    // ------------------------------------------------------------------ history

    fn snap(&self) -> Snap {
        Snap {
            base: self.base.clone(),
            anns: self.anns.clone(),
        }
    }
    fn push_undo(&mut self) {
        self.undo.push(self.snap());
        if self.undo.len() > 40 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }
    fn restore(&mut self, s: Snap) {
        if !Rc::ptr_eq(&s.base, &self.base) {
            let same = (s.base.w, s.base.h) == (self.base.w, self.base.h);
            self.tex = None;
            self.alpha = None;
            self.base = s.base;
            if !same {
                self.selection = None;
                self.fit = Fit::Window;
            }
        }
        self.anns = s.anns;
        self.ann_sel = None;
        self.editing_text = None;
        self.preview = None;
    }
    pub fn do_undo(&mut self) {
        if self.floating.take().is_some() {
            return;
        }
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snap());
            self.restore(s);
            self.dirty = true;
        }
    }
    pub fn do_redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snap());
            self.restore(s);
            self.dirty = true;
        }
    }

    // ------------------------------------------------------------------ flatten / export

    fn texture(&mut self) -> Texture2D {
        if self.tex.is_none() {
            self.tex = Some(tex_from(&self.base));
        }
        self.tex.clone().unwrap()
    }

    fn has_alpha(&mut self) -> bool {
        if self.alpha.is_none() {
            self.alpha = Some(self.base.has_alpha());
        }
        self.alpha.unwrap_or(false)
    }

    fn draw_all(&self, m: &dyn Fn(Vec2) -> Vec2, k: f32, font: Option<&Font>) {
        for a in &self.anns {
            draw_ann(a, m, k, font);
        }
    }

    /// Base picture with every annotation burned in. Needs the GL context when annotations exist.
    pub fn flatten(&mut self, font: Option<&Font>) -> Shot {
        if self.anns.is_empty() {
            return (*self.base).clone();
        }
        let (w, h) = (self.base.w, self.base.h);
        let base_tex = self.texture();
        let rt = render_target(w, h);
        rt.texture.set_filter(FilterMode::Nearest);
        let mut cam = Camera2D::from_display_rect(Rect::new(0.0, 0.0, w as f32, h as f32));
        cam.render_target = Some(rt.clone());
        set_camera(&cam);
        clear_background(Color::new(0.0, 0.0, 0.0, 0.0));
        draw_texture_ex(
            &base_tex,
            0.0,
            0.0,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(w as f32, h as f32)),
                ..Default::default()
            },
        );
        self.draw_all(&|p| p, 1.0, font);
        set_default_camera();
        let img = rt.texture.get_texture_data();
        // Render targets come back bottom-up; flip to image order.
        Shot {
            w,
            h,
            rgba: img.bytes,
        }
        .flip(false)
    }

    /// Commit the floating layer, finish text editing and return the flattened picture.
    pub fn flat(&mut self, font: Option<&Font>) -> Shot {
        self.commit_floating(font);
        self.finish_text();
        self.flatten(font)
    }

    fn set_base(&mut self, s: Shot) {
        let same = (s.w, s.h) == (self.base.w, self.base.h);
        self.tex = None;
        self.alpha = None;
        self.base = Rc::new(s);
        self.anns.clear();
        self.ann_sel = None;
        self.preview = None;
        if !same {
            self.selection = None;
            self.fit = Fit::Window;
        }
    }

    /// Replace the picture by `shot` (already flattened) as one undo step.
    pub fn apply_result(&mut self, shot: Shot) {
        self.push_undo();
        self.set_base(shot);
    }

    /// Flatten, transform and record one undo step. `false` when `f` declined.
    fn apply_with(&mut self, font: Option<&Font>, f: impl FnOnce(&Shot) -> Option<Shot>) -> bool {
        let flat = self.flat(font);
        match f(&flat) {
            Some(n) => {
                self.apply_result(n);
                true
            }
            None => false,
        }
    }

    // ------------------------------------------------------------------ preview (dialogs)

    pub fn set_preview(&mut self, shot: Option<Shot>) {
        self.preview = shot.map(|shot| Preview { shot, tex: None });
    }
    pub fn clear_preview(&mut self) {
        self.preview = None;
    }

    // ------------------------------------------------------------------ selection

    pub fn select_all(&mut self) {
        self.selection = Selection::all(self.base.w, self.base.h);
    }
    pub fn select_none(&mut self) {
        self.selection = None;
        self.sel_drag = None;
    }
    pub fn set_selection(&mut self, shape: SelShape, r: IRect) -> bool {
        self.selection = Selection::of_shape(shape, self.base.w, self.base.h, r);
        self.selection.is_some()
    }
    pub fn invert_selection(&mut self) -> bool {
        match self
            .selection
            .as_ref()
            .and_then(|s| s.invert(self.base.w, self.base.h))
        {
            Some(n) => {
                self.selection = Some(n);
                true
            }
            None => false,
        }
    }

    /// Pixels a copy / save-selection would take (annotations burned in).
    pub fn selection_shot(&mut self, font: Option<&Font>) -> Option<Shot> {
        let sel = self.selection.clone()?;
        let flat = self.flat(font);
        sel.extract(&flat)
    }

    /// What Copy puts on the clipboard: the floating layer, the selection or the whole picture.
    pub fn copy_shot(&mut self, font: Option<&Font>) -> Option<Shot> {
        if let Some(f) = &self.floating {
            return Some(f.shot.clone());
        }
        if self.selection.is_some() {
            return self.selection_shot(font);
        }
        Some(self.flat(font))
    }

    fn erase_color(&self, flat: &Shot) -> [u8; 4] {
        edit_ops::background_for(flat)
    }

    /// Fill the selection with the background (white, or transparent for pictures with alpha).
    /// With a floating layer, discards the layer instead. `false` when there was nothing to delete.
    pub fn delete_selection(&mut self, font: Option<&Font>) -> bool {
        if self.floating.take().is_some() {
            return true;
        }
        let Some(sel) = self.selection.clone() else {
            return false;
        };
        let flat = self.flat(font);
        let c = self.erase_color(&flat);
        self.apply_result(sel.fill(&flat, c));
        true
    }

    /// Copy + delete. Returns what was copied.
    pub fn cut(&mut self, font: Option<&Font>) -> Option<Shot> {
        let copied = self.copy_shot(font);
        if self.floating.is_some() || self.selection.is_some() {
            self.delete_selection(font);
            copied
        } else {
            None
        }
    }

    /// Fill the selection with a solid colour.
    pub fn fill_selection(&mut self, font: Option<&Font>, c: [u8; 3]) -> bool {
        let Some(sel) = self.selection.clone() else {
            return false;
        };
        let flat = self.flat(font);
        self.apply_result(sel.fill(&flat, [c[0], c[1], c[2], 255]));
        true
    }

    /// Crop to the selection's bounding box; pixels outside a non-rectangular selection turn transparent.
    pub fn crop_to_selection(&mut self, font: Option<&Font>) -> bool {
        let Some(sel) = self.selection.clone() else {
            return false;
        };
        let done = self.apply_with(font, |s| sel.extract(s));
        if done {
            self.selection = None;
        }
        done
    }

    /// Apply a same-size filter to the selection (or the whole picture without one).
    pub fn apply_fx(
        &mut self,
        font: Option<&Font>,
        f: impl FnOnce(&Shot) -> Shot,
    ) -> Result<(), String> {
        let sel = self.selection.clone();
        let flat = self.flat(font);
        let out = match &sel {
            Some(s) => s
                .apply(&flat, f)
                .ok_or("O efeito alterou o tamanho da região")?,
            None => f(&flat),
        };
        self.apply_result(out);
        Ok(())
    }

    /// Filter applied to the whole picture, ignoring any selection.
    pub fn apply_whole(&mut self, font: Option<&Font>, f: impl FnOnce(&Shot) -> Shot) {
        let flat = self.flat(font);
        let out = f(&flat);
        self.apply_result(out);
    }

    /// Spotlight: dim everything outside the selection.
    pub fn spotlight(&mut self, font: Option<&Font>, dim: u8) -> Result<(), String> {
        let sel = self
            .selection
            .clone()
            .ok_or("Selecione uma área primeiro")?;
        let flat = self.flat(font);
        let out = if sel.is_plain_rect() {
            crate::fx::spotlight(&flat, sel.rect, dim)
        } else {
            sel.keep_inside(&flat, |s| crate::fx::spotlight(s, (0, 0, 0, 0), dim))
                .ok_or("Falha ao aplicar o holofote")?
        };
        self.apply_result(out);
        Ok(())
    }

    // ------------------------------------------------------------------ strips

    /// Remove (or insert) the horizontal (`vertical == false`: rows) or vertical strip covered by the selection.
    pub fn strip(
        &mut self,
        font: Option<&Font>,
        vertical: bool,
        remove: bool,
    ) -> Result<(), String> {
        let sel = self
            .selection
            .clone()
            .ok_or("Selecione uma área primeiro")?;
        let (x, y, w, h) = sel.rect;
        let done = self.apply_with(font, |s| {
            let fill = edit_ops::background_for(s);
            match (vertical, remove) {
                (false, true) => edit_ops::remove_rows(s, y, h),
                (true, true) => edit_ops::remove_cols(s, x, w),
                (false, false) => edit_ops::insert_rows(s, y, h, fill),
                (true, false) => edit_ops::insert_cols(s, x, w, fill),
            }
        });
        if !done {
            return Err("A faixa não pode ser removida (ocuparia a imagem inteira)".into());
        }
        self.selection = None;
        Ok(())
    }

    // ------------------------------------------------------------------ geometry

    pub fn rotate90(&mut self, font: Option<&Font>, clockwise: bool) {
        self.apply_with(font, |s| Some(s.rotate90(clockwise)));
    }
    pub fn rotate180(&mut self, font: Option<&Font>) {
        self.apply_with(font, |s| Some(s.rotate90(true).rotate90(true)));
    }
    pub fn flip(&mut self, font: Option<&Font>, horizontal: bool) {
        self.apply_with(font, |s| Some(s.flip(horizontal)));
    }
    // ------------------------------------------------------------------ paste / floating layer

    /// Paste an image as a floating layer. It is placed at the selection's corner, or at the
    /// top-left of the visible area, and merged by [`commit_floating`].
    pub fn paste_shot(&mut self, shot: Shot, font: Option<&Font>) {
        self.commit_floating(font);
        if shot.is_empty() {
            return;
        }
        let (iw, ih) = (self.base.w as f32, self.base.h as f32);
        let mut pos = match &self.selection {
            Some(s) => vec2(s.rect.0 as f32, s.rect.1 as f32),
            None => self
                .to_image(vec2(self.canvas.x, self.canvas.y))
                .max(Vec2::ZERO),
        };
        pos.x = pos.x.min(iw - shot.w as f32).max(0.0).round();
        pos.y = pos.y.min(ih - shot.h as f32).max(0.0).round();
        self.selection = None;
        self.floating = Some(Floating {
            shot,
            tex: None,
            pos,
        });
    }

    #[cfg(test)]
    pub fn floating_pos(&self) -> Option<(i32, i32)> {
        self.floating
            .as_ref()
            .map(|f| (f.pos.x.round() as i32, f.pos.y.round() as i32))
    }
    #[cfg(test)]
    pub fn move_floating(&mut self, dx: i32, dy: i32) {
        if let Some(f) = &mut self.floating {
            f.pos += vec2(dx as f32, dy as f32);
        }
    }

    /// Merge the floating layer into the picture (one undo step).
    pub fn commit_floating(&mut self, font: Option<&Font>) {
        let Some(f) = self.floating.take() else {
            return;
        };
        self.finish_text();
        let mut flat = self.flatten(font);
        edit_ops::composite(
            &mut flat,
            &f.shot,
            f.pos.x.round() as i32,
            f.pos.y.round() as i32,
        );
        self.selection = Selection::rect(
            flat.w,
            flat.h,
            (
                f.pos.x.round() as i32,
                f.pos.y.round() as i32,
                f.shot.w as i32,
                f.shot.h as i32,
            ),
        );
        self.push_undo();
        self.set_base(flat);
    }

    // ------------------------------------------------------------------ file operations

    pub fn save_to(
        &mut self,
        path: PathBuf,
        st: &Settings,
        font: Option<&Font>,
        quality: Option<u8>,
        selection_only: bool,
    ) -> Result<(), String> {
        let flat = self.flat(font);
        let img = if selection_only {
            let sel = self.selection.as_ref().ok_or("Nenhuma seleção")?;
            sel.extract(&flat).ok_or("Seleção vazia")?
        } else {
            flat
        };
        let fmt = path
            .extension()
            .and_then(|e| e.to_str())
            .and_then(Format::from_ext)
            .unwrap_or(Format::Png);
        let bytes = crate::img::encode(&img, fmt, quality.unwrap_or(st.jpeg_quality))?;
        if let Some(d) = path.parent() {
            if !d.as_os_str().is_empty() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
        }
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        if !selection_only {
            self.path = Some(path);
            self.dirty = false;
        }
        Ok(())
    }

    fn to_screen(&self, p: Vec2) -> Vec2 {
        vec2(self.canvas.x, self.canvas.y) + self.offset + p * self.zoom
    }
    fn to_image(&self, s: Vec2) -> Vec2 {
        (s - vec2(self.canvas.x, self.canvas.y) - self.offset) / self.zoom
    }
    fn canvas_center(&self) -> Vec2 {
        vec2(
            self.canvas.x + self.canvas.w / 2.0,
            self.canvas.y + self.canvas.h / 2.0,
        )
    }

    fn apply_fit(&mut self) {
        let (iw, ih) = match &self.preview {
            Some(p) => (p.shot.w as f32, p.shot.h as f32),
            None => (self.base.w as f32, self.base.h as f32),
        };
        let (cw, ch) = (self.canvas.w, self.canvas.h);
        match self.fit {
            Fit::Free => {}
            Fit::Window | Fit::WindowUp => {
                self.zoom = fit_zoom(cw, ch, iw, ih, 12.0, self.fit == Fit::WindowUp);
                self.offset = centered_offset(cw, ch, iw, ih, self.zoom);
            }
            Fit::Width => {
                self.zoom = fit_width_zoom(cw, iw, 12.0, true);
                let o = centered_offset(cw, ch, iw, ih, self.zoom);
                self.offset = vec2(o.x, if ih * self.zoom > ch { 12.0 } else { o.y });
            }
        }
    }

    pub fn zoom_at(&mut self, factor: f32, at: Vec2) {
        self.set_zoom_at((self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM), at);
    }
    fn set_zoom_at(&mut self, z: f32, at: Vec2) {
        let before = self.to_image(at);
        self.zoom = z.clamp(MIN_ZOOM, MAX_ZOOM);
        self.fit = Fit::Free;
        let after = self.to_screen(before);
        self.offset += at - after;
    }
    /// Set an absolute zoom around the centre of the canvas.
    pub fn set_zoom(&mut self, z: f32) {
        let c = self.canvas_center();
        self.set_zoom_at(z, c);
    }
    pub fn zoom_step(&mut self, up: bool) {
        self.set_zoom(step_zoom(self.zoom, up));
    }
    pub fn fit_window(&mut self) {
        self.fit = Fit::WindowUp;
    }
    pub fn fit_width(&mut self) {
        self.fit = Fit::Width;
    }
    /// Zoom so the selection fills the canvas, centred.
    pub fn zoom_selection(&mut self) -> bool {
        let Some(s) = &self.selection else {
            return false;
        };
        let (x, y, w, h) = s.rect;
        let z = fit_zoom(self.canvas.w, self.canvas.h, w as f32, h as f32, 12.0, true);
        self.zoom = z;
        self.fit = Fit::Free;
        let centre = vec2(x as f32 + w as f32 / 2.0, y as f32 + h as f32 / 2.0);
        self.offset = vec2(self.canvas.w / 2.0, self.canvas.h / 2.0) - centre * z;
        true
    }
    #[cfg(test)]
    pub fn set_canvas(&mut self, r: Rect) {
        self.canvas = r;
    }

    // ------------------------------------------------------------------ tool helpers

    pub fn finish_text(&mut self) {
        if let Some(i) = self.editing_text.take() {
            if let Some(Ann {
                kind: Kind::Text(_, s, _),
                ..
            }) = self.anns.get(i)
            {
                if s.trim().is_empty() {
                    self.anns.remove(i);
                    self.ann_sel = match self.ann_sel {
                        Some(j) if j == i => None,
                        Some(j) if j > i => Some(j - 1),
                        other => other,
                    };
                }
            }
        }
    }

    /// Escape: cancel the innermost pending thing. `false` when there was nothing to cancel.
    pub fn cancel(&mut self) -> bool {
        if self.sel_drag.take().is_some() {
            return true;
        }
        if self.floating.take().is_some() {
            return true;
        }
        if self.ann_sel.take().is_some() {
            return true;
        }
        if self.selection.take().is_some() {
            return true;
        }
        false
    }

    /// Delete key: selected annotation, floating layer or the selected pixels.
    pub fn delete_key(&mut self, font: Option<&Font>) -> bool {
        if let Some(i) = self.ann_sel.take() {
            if i < self.anns.len() {
                self.push_undo();
                self.anns.remove(i);
                return true;
            }
        }
        self.delete_selection(font)
    }

    pub fn recolor_selected(&mut self, c: [u8; 3]) {
        if let Some(i) = self.ann_sel {
            if i < self.anns.len() {
                self.push_undo();
                self.anns[i].color = c;
            }
        }
    }

    /// Style and colour of the text annotation being typed or selected.
    pub fn text_target(&self) -> Option<(TextStyle, [u8; 3])> {
        let i = self.editing_text.or(self.ann_sel)?;
        match self.anns.get(i) {
            Some(Ann {
                kind: Kind::Text(_, _, st),
                color,
                ..
            }) => Some((*st, *color)),
            _ => None,
        }
    }

    /// Restyle the text annotation being typed or selected.
    pub fn apply_text_style(&mut self, style: TextStyle) {
        let Some(i) = self.editing_text.or(self.ann_sel) else {
            return;
        };
        if !matches!(
            self.anns.get(i),
            Some(Ann {
                kind: Kind::Text(..),
                ..
            })
        ) {
            return;
        }
        // a text still being typed was already recorded when it was created
        if self.editing_text != Some(i) {
            self.push_undo();
        }
        if let Some(Ann {
            kind: Kind::Text(_, _, st),
            ..
        }) = self.anns.get_mut(i)
        {
            *st = style;
        }
    }

    /// Topmost annotation under `p` (image coordinates).
    fn hit_ann(&self, p: Vec2, font: Option<&Font>, text_only: bool) -> Option<usize> {
        self.anns
            .iter()
            .enumerate()
            .rev()
            .find(|(_, a)| {
                if text_only && !matches!(a.kind, Kind::Text(..)) {
                    return false;
                }
                let (lo, hi) = bbox(a, font);
                let pad = 5.0 / self.zoom + a.width / 2.0;
                p.x >= lo.x - pad && p.x <= hi.x + pad && p.y >= lo.y - pad && p.y <= hi.y + pad
            })
            .map(|(i, _)| i)
    }

    // ------------------------------------------------------------------ canvas frame

    /// Draw the picture and handle pointer interaction inside `canvas`. `live` is false while a
    /// modal dialog is open (no interaction then).
    pub fn canvas_frame(&mut self, ui: &mut Ui, ts: &mut ToolState, canvas: Rect, live: bool) {
        self.canvas = canvas;
        self.apply_fit();
        let t = ui.theme;
        let font = ui.font.clone();
        let s = ui.scale;
        ui.rect(canvas.x, canvas.y, canvas.w, canvas.h, t.bg);

        // ---- picture (preview replaces base + annotations while a dialog is open)
        let previewing = self.preview.is_some();
        let (pw, ph, tex) = if let Some(p) = &mut self.preview {
            if p.tex.is_none() {
                p.tex = Some(tex_from(&p.shot));
            }
            (p.shot.w, p.shot.h, p.tex.clone().unwrap())
        } else {
            let (w, h) = (self.base.w, self.base.h);
            (w, h, self.texture())
        };
        let tl = self.to_screen(Vec2::ZERO);
        let (iw, ih) = (pw as f32 * self.zoom, ph as f32 * self.zoom);
        ui.rect(tl.x - 1.0, tl.y - 1.0, iw + 2.0, ih + 2.0, t.border);
        let transparent = previewing || self.has_alpha();
        if transparent {
            draw_checker(ui, tl, vec2(iw, ih), canvas);
        }
        tex.set_filter(if self.zoom >= 1.0 {
            FilterMode::Nearest
        } else {
            FilterMode::Linear
        });
        draw_texture_ex(
            &tex,
            (tl.x * s).round(),
            (tl.y * s).round(),
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2((iw * s).round(), (ih * s).round())),
                ..Default::default()
            },
        );
        let z = self.zoom;
        let off = tl;
        let m = move |p: Vec2| (off + p * z) * s;
        if !previewing {
            self.draw_all(&m, z * s, font.as_ref());
        }

        // ---- floating layer
        if let Some(f) = &mut self.floating {
            if f.tex.is_none() {
                let tx = tex_from(&f.shot);
                tx.set_filter(FilterMode::Nearest);
                f.tex = Some(tx);
            }
            let p0 = m(f.pos);
            let p1 = m(f.pos + vec2(f.shot.w as f32, f.shot.h as f32));
            draw_texture_ex(
                f.tex.as_ref().unwrap(),
                p0.x.round(),
                p0.y.round(),
                WHITE,
                DrawTextureParams {
                    dest_size: Some(p1 - p0),
                    ..Default::default()
                },
            );
            dashed_polyline(
                &[(p0.x, p0.y), (p1.x, p0.y), (p1.x, p1.y), (p0.x, p1.y)],
                s,
                ui.time,
            );
        }

        // ---- annotation selection box
        if let Some(i) = self.ann_sel {
            if let Some(a) = self.anns.get(i) {
                let (a0, b0) = bbox(a, font.as_ref());
                let (p0, p1) = (m(a0), m(b0));
                draw_rectangle_lines(
                    p0.x - 4.0,
                    p0.y - 4.0,
                    p1.x - p0.x + 8.0,
                    p1.y - p0.y + 8.0,
                    1.5 * s,
                    rgb(80, 160, 255),
                );
            }
        }

        // ---- caret while typing
        if let Some(i) = self.editing_text {
            if let Some(Ann {
                kind: Kind::Text(p, txt, st),
                color,
                ..
            }) = self.anns.get(i)
            {
                if !txt.is_empty() && ((ui.time * 1.8) as u64).is_multiple_of(2) {
                    let lay = textstyle::layout(txt, st, st.size * z * s, font.as_ref());
                    let last = lay.lines.len() - 1;
                    let q = m(*p);
                    let x = q.x + lay.offset(last, st.align) + lay.lines[last].1 + 1.0;
                    let y = q.y + lay.line_h * last as f32;
                    draw_line(x, y, x, y + lay.size, 2.0, col(*color, 1.0));
                }
            }
        }

        // ---- pixel selection: marching ants (+ freehand in progress) and resize handles
        if let Some(sel) = &self.selection {
            for poly in sel.outline() {
                let pts: Vec<(f32, f32)> = poly
                    .iter()
                    .map(|p| {
                        let q = m(vec2(p.0, p.1));
                        (q.x, q.y)
                    })
                    .collect();
                dashed_polyline(&pts, s, ui.time);
            }
            if sel.is_parametric() && ts.tool == Tool::Marquee && live {
                let (x, y, w, h) = sel.rect;
                let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
                let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                for (hx, hy) in [
                    (x0, y0),
                    (mx, y0),
                    (x1, y0),
                    (x1, my),
                    (x1, y1),
                    (mx, y1),
                    (x0, y1),
                    (x0, my),
                ] {
                    let q = m(vec2(hx, hy));
                    draw_rectangle(q.x - 3.0 * s, q.y - 3.0 * s, 6.0 * s, 6.0 * s, WHITE);
                    draw_rectangle_lines(q.x - 3.0 * s, q.y - 3.0 * s, 6.0 * s, 6.0 * s, s, BLACK);
                }
            }
        }
        if let Some(SelDrag::New {
            shape: SelShape::Freehand,
            pts,
            ..
        }) = &self.sel_drag
        {
            let v: Vec<(f32, f32)> = pts
                .iter()
                .map(|p| {
                    let q = m(vec2(p.0, p.1));
                    (q.x, q.y)
                })
                .collect();
            dashed_polyline_open(&v, s, ui.time);
        }

        // ---- pointer interaction
        let over_canvas = live
            && ui.mouse.x >= canvas.x
            && ui.mouse.x < canvas.x + canvas.w
            && ui.mouse.y >= canvas.y
            && ui.mouse.y < canvas.y + canvas.h
            && !ui.consumed;
        let mouse_img = self.to_image(ui.mouse);
        self.hover = None;
        if over_canvas
            && mouse_img.x >= 0.0
            && mouse_img.y >= 0.0
            && mouse_img.x < self.base.w as f32
            && mouse_img.y < self.base.h as f32
        {
            let (x, y) = (mouse_img.x as u32, mouse_img.y as u32);
            self.hover = Some((x as i32, y as i32, self.base.px(x, y)));
        }
        let typing = self.editing_text.is_some() || ui.focus.is_some();
        if over_canvas && ui.wheel != 0.0 {
            self.zoom_at(if ui.wheel > 0.0 { 1.12 } else { 1.0 / 1.12 }, ui.mouse);
        }
        let pan_btn = is_mouse_button_down(MouseButton::Middle)
            || is_mouse_button_down(MouseButton::Right)
            || (is_key_down(KeyCode::Space) && !typing);
        if over_canvas || self.pan_from.is_some() {
            if pan_btn
                && (ui.pressed
                    || is_mouse_button_pressed(MouseButton::Middle)
                    || is_mouse_button_pressed(MouseButton::Right)
                    || self.pan_from.is_none())
                && over_canvas
                && self.pan_from.is_none()
            {
                self.pan_from = Some((ui.mouse, self.offset));
                self.fit = Fit::Free;
            }
            if let Some((from, off0)) = self.pan_from {
                if pan_btn {
                    self.offset = off0 + (ui.mouse - from);
                } else {
                    self.pan_from = None;
                }
            }
        }
        if self.pan_from.is_none() && live {
            self.canvas_tools(ui, ts, over_canvas, mouse_img, font.as_ref());
        }
        if live && !typing && self.floating.is_some() && is_key_pressed(KeyCode::Enter) {
            self.commit_floating(font.as_ref());
        }
    }

    fn canvas_tools(
        &mut self,
        ui: &mut Ui,
        ts: &mut ToolState,
        over: bool,
        p: Vec2,
        font: Option<&Font>,
    ) {
        // text typing
        if let Some(i) = self.editing_text.filter(|_| ui.focus.is_none()) {
            while let Some(c) = get_char_pressed() {
                if let Some(Ann {
                    kind: Kind::Text(_, s, _),
                    ..
                }) = self.anns.get_mut(i)
                {
                    if c == '\r' || c == '\n' {
                        s.push('\n');
                    } else if !c.is_control() {
                        s.push(c);
                    }
                }
            }
            if let Some(Ann {
                kind: Kind::Text(_, s, _),
                ..
            }) = self.anns.get_mut(i)
            {
                if is_key_pressed(KeyCode::Backspace)
                    || (is_key_down(KeyCode::Backspace)
                        && (ui.time * 20.0) as u64 % 3 == 0
                        && ui.time.fract() > 0.5)
                {
                    s.pop();
                }
            }
            if is_key_pressed(KeyCode::Escape) || (ui.pressed && over && ts.tool != Tool::Text) {
                self.finish_text();
            }
        }
        if !over && self.drag.is_none() && self.move_from.is_none() && self.sel_drag.is_none() {
            return;
        }
        let (iw, ih) = (self.base.w as f32, self.base.h as f32);
        let pc = vec2(p.x.clamp(0.0, iw), p.y.clamp(0.0, ih));
        match ts.tool {
            Tool::Marquee => {
                let shift = is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift);
                let ptr = Pointer {
                    pressed: ui.pressed,
                    down: ui.down,
                    mouse: ui.mouse,
                    over,
                    shift,
                };
                self.marquee(&ptr, ts.shape, p, pc, font)
            }
            Tool::Select => {
                if ui.pressed && over {
                    self.finish_text();
                    self.ann_sel = self.hit_ann(p, font, false);
                    let double = self.ann_sel.is_some()
                        && self.last_click.1 == self.ann_sel
                        && ui.time - self.last_click.0 < 0.4;
                    self.last_click = (ui.time, self.ann_sel);
                    if let Some(i) = self.ann_sel {
                        self.push_undo();
                        if double && matches!(self.anns[i].kind, Kind::Text(..)) {
                            self.editing_text = Some(i);
                        } else {
                            self.move_from = Some((p, i));
                        }
                    } else {
                        self.pan_from = Some((ui.mouse, self.offset));
                        self.fit = Fit::Free;
                    }
                }
                if let Some((from, i)) = self.move_from {
                    if ui.down {
                        let d = p - from;
                        if let Some(a) = self.anns.get_mut(i) {
                            translate(a, d);
                        }
                        self.move_from = Some((p, i));
                    } else {
                        self.move_from = None;
                    }
                }
            }
            Tool::Text => {
                if ui.pressed && over {
                    let hit = self.hit_ann(p, font, true);
                    // a click inside the text being typed just keeps typing
                    if hit.is_none() || hit != self.editing_text {
                        self.finish_text();
                        self.push_undo();
                        let i = match self.hit_ann(p, font, true) {
                            Some(i) => i,
                            None => {
                                self.anns.push(Ann {
                                    kind: Kind::Text(p, String::new(), ts.text),
                                    color: ts.color,
                                    width: ts.width,
                                });
                                self.anns.len() - 1
                            }
                        };
                        self.editing_text = Some(i);
                        self.ann_sel = Some(i);
                    }
                }
            }
            Tool::Number => {
                if ui.pressed && over {
                    self.push_undo();
                    self.anns.push(Ann {
                        kind: Kind::Number(p, self.number),
                        color: ts.color,
                        width: ts.width,
                    });
                    self.number += 1;
                }
            }
            tool => {
                if ui.pressed && over {
                    self.finish_text();
                    self.drag = Some(pc);
                    self.push_undo();
                    let kind = match tool {
                        Tool::Pen => Kind::Pen(vec![pc]),
                        Tool::Line => Kind::Line(pc, pc),
                        Tool::Arrow => Kind::Arrow(pc, pc),
                        Tool::Ellipse => Kind::Ellipse(pc, pc),
                        Tool::Highlight => Kind::Highlight(pc, pc),
                        _ => Kind::Rect(pc, pc),
                    };
                    self.anns.push(Ann {
                        kind,
                        color: ts.color,
                        width: ts.width,
                    });
                }
                if let Some(start) = self.drag {
                    if let Some(a) = self.anns.last_mut() {
                        match &mut a.kind {
                            Kind::Pen(v) => {
                                if v.last()
                                    .map(|l| (*l - pc).length() > 1.0 / self.zoom)
                                    .unwrap_or(true)
                                {
                                    v.push(pc);
                                }
                            }
                            Kind::Line(_, b)
                            | Kind::Arrow(_, b)
                            | Kind::Rect(_, b)
                            | Kind::Ellipse(_, b)
                            | Kind::Highlight(_, b) => {
                                *b = if is_key_down(KeyCode::LeftShift)
                                    && matches!(tool, Tool::Line | Tool::Arrow)
                                {
                                    snap45(start, pc)
                                } else {
                                    pc
                                }
                            }
                            _ => {}
                        }
                    }
                    if !ui.down {
                        self.drag = None;
                        self.finish_shape(tool == Tool::Mosaic, ts.width);
                    }
                }
            }
        }
    }

    /// Area selection, selection move/resize and floating-layer dragging.
    fn marquee(
        &mut self,
        ptr: &Pointer,
        shape_tool: SelShape,
        p: Vec2,
        pc: Vec2,
        font: Option<&Font>,
    ) {
        let (iw, ih) = (self.base.w, self.base.h);
        if ptr.pressed && ptr.over && self.sel_drag.is_none() {
            self.finish_text();
            if let Some(f) = &self.floating {
                if f.contains(p) {
                    let grab = p - f.pos;
                    self.sel_drag = Some(SelDrag::Float { grab });
                } else {
                    self.commit_floating(font);
                }
            } else {
                let tol = 7.0 / self.zoom;
                let mut started = false;
                if let Some(sel) = &self.selection {
                    if sel.is_parametric() {
                        if let Some(h) = selection::hit_handle(sel.rect, (p.x, p.y), tol) {
                            self.sel_drag = Some(SelDrag::Resize {
                                handle: h,
                                orig: sel.rect,
                                shape: sel.shape(),
                            });
                            started = true;
                        } else if sel.contains(p.x.floor() as i32, p.y.floor() as i32) {
                            self.sel_drag = Some(SelDrag::Move {
                                from: p,
                                orig: sel.clone(),
                            });
                            started = true;
                        }
                    } else if sel.contains(p.x.floor() as i32, p.y.floor() as i32) {
                        // a freehand / inverted selection cannot be moved: swallow the click
                        started = true;
                    }
                }
                if !started {
                    self.sel_drag = Some(SelDrag::New {
                        shape: shape_tool,
                        start: pc,
                        start_mouse: ptr.mouse,
                        pts: vec![(pc.x, pc.y)],
                    });
                }
            }
        }
        let Some(drag) = self.sel_drag.take() else {
            return;
        };
        let shift = ptr.shift;
        let next = match drag {
            SelDrag::Float { grab } => {
                if let Some(f) = &mut self.floating {
                    f.pos = (p - grab).round();
                }
                ptr.down.then_some(SelDrag::Float { grab })
            }
            SelDrag::Move { from, orig } => {
                let d = (p - from).round();
                if let Some(n) = orig.moved(d.x as i32, d.y as i32, iw, ih) {
                    self.selection = Some(n);
                }
                ptr.down.then_some(SelDrag::Move { from, orig })
            }
            SelDrag::Resize {
                handle,
                orig,
                shape,
            } => {
                let r = selection::drag_handle(orig, handle, (pc.x.round(), pc.y.round()));
                if let Some(n) = Selection::of_shape(shape, iw, ih, r) {
                    self.selection = Some(n);
                }
                ptr.down.then_some(SelDrag::Resize {
                    handle,
                    orig,
                    shape,
                })
            }
            SelDrag::New {
                shape,
                start,
                start_mouse,
                mut pts,
            } => {
                let moved = (ptr.mouse - start_mouse).abs().max_element() >= 4.0;
                if shape == SelShape::Freehand {
                    if pts
                        .last()
                        .map(|l| (vec2(l.0, l.1) - pc).length() > 1.0 / self.zoom)
                        .unwrap_or(true)
                    {
                        pts.push((pc.x, pc.y));
                    }
                } else if moved {
                    let mut end = pc;
                    if shift {
                        let d = end - start;
                        let side = d.x.abs().max(d.y.abs());
                        end = start + vec2(side.copysign(d.x), side.copysign(d.y));
                    }
                    let r = selection::rect_from_points((start.x, start.y), (end.x, end.y));
                    self.selection = Selection::of_shape(shape, iw, ih, r);
                }
                if ptr.down {
                    Some(SelDrag::New {
                        shape,
                        start,
                        start_mouse,
                        pts,
                    })
                } else {
                    if !moved {
                        self.selection = None;
                    } else if shape == SelShape::Freehand {
                        self.selection = Selection::polygon(iw, ih, &pts);
                    }
                    None
                }
            }
        };
        self.sel_drag = next;
    }

    fn finish_shape(&mut self, mosaic: bool, width: f32) {
        let Some(a) = self.anns.last().cloned() else {
            return;
        };
        let tiny = match &a.kind {
            Kind::Pen(v) => v.len() < 2,
            Kind::Line(p, q)
            | Kind::Arrow(p, q)
            | Kind::Rect(p, q)
            | Kind::Ellipse(p, q)
            | Kind::Highlight(p, q) => (*p - *q).length() < 3.0,
            _ => false,
        };
        if tiny {
            self.anns.pop();
            self.undo.pop();
            return;
        }
        if mosaic {
            if let Kind::Rect(p, q) = a.kind {
                let (lo, hi) = norm(p, q);
                self.anns.pop();
                let mut px = (*self.base).clone();
                let block = (width * 2.0).max(6.0) as u32;
                px.pixelate(
                    lo.x as i32,
                    lo.y as i32,
                    (hi.x - lo.x) as i32,
                    (hi.y - lo.y) as i32,
                    block,
                );
                if let Some(c) = px.crop(
                    lo.x as i32,
                    lo.y as i32,
                    (hi.x - lo.x) as i32,
                    (hi.y - lo.y) as i32,
                ) {
                    let t = Texture2D::from_rgba8(c.w as u16, c.h as u16, &c.rgba);
                    t.set_filter(FilterMode::Nearest);
                    self.anns.push(Ann {
                        kind: Kind::Mosaic(lo, vec2(lo.x + c.w as f32, lo.y + c.h as f32), t),
                        color: a.color,
                        width: a.width,
                    });
                }
            }
        }
    }
}

// ---------------------------------------------------------------------- drawing helpers

fn snap45(a: Vec2, b: Vec2) -> Vec2 {
    let d = b - a;
    let ang = (d.y.atan2(d.x) / std::f32::consts::FRAC_PI_4).round() * std::f32::consts::FRAC_PI_4;
    a + vec2(ang.cos(), ang.sin()) * d.length()
}

/// Closed dashed outline (screen pixels): black and white dashes that crawl over time.
fn dashed_polyline(pts: &[(f32, f32)], s: f32, time: f64) {
    if pts.len() < 2 {
        return;
    }
    let mut closed = pts.to_vec();
    closed.push(pts[0]);
    dashed_polyline_open(&closed, s, time);
}

fn dashed_polyline_open(pts: &[(f32, f32)], s: f32, time: f64) {
    let dash = 5.0 * s;
    let mut dist = -((time * 20.0) as f32 * s) % (dash * 2.0);
    for w in pts.windows(2) {
        let (a, b) = (vec2(w[0].0, w[0].1), vec2(w[1].0, w[1].1));
        let len = (b - a).length();
        if len < 0.01 {
            continue;
        }
        let dir = (b - a) / len;
        let mut t = 0.0f32;
        while t < len {
            let phase = ((dist + t).rem_euclid(dash * 2.0) < dash) as u8;
            let rest = dash - (dist + t).rem_euclid(dash);
            let seg = rest.min(len - t).max(0.5);
            let (p, q) = (a + dir * t, a + dir * (t + seg));
            draw_line(
                p.x,
                p.y,
                q.x,
                q.y,
                s.max(1.0),
                if phase == 1 { BLACK } else { WHITE },
            );
            t += seg;
        }
        dist += len;
    }
}

/// Checkerboard behind transparent pixels, limited to the visible part of the canvas.
fn draw_checker(ui: &Ui, tl: Vec2, size: Vec2, canvas: Rect) {
    let c1 = rgb(200, 200, 200);
    let c2 = rgb(235, 235, 235);
    ui.rect(tl.x, tl.y, size.x, size.y, c2);
    let n = 10.0;
    let x_lo = (canvas.x - tl.x).max(0.0);
    let x_hi = (canvas.x + canvas.w - tl.x).min(size.x);
    let y_lo = (canvas.y - tl.y).max(0.0);
    let y_hi = (canvas.y + canvas.h - tl.y).min(size.y);
    if x_hi <= x_lo || y_hi <= y_lo {
        return;
    }
    let mut row = (y_lo / n) as i32;
    let mut y = row as f32 * n;
    while y < y_hi {
        let first = (x_lo / n) as i32;
        let mut col = if (first + row) % 2 == 0 {
            first
        } else {
            first + 1
        };
        while (col as f32) * n < x_hi {
            let x = col as f32 * n;
            ui.rect(tl.x + x, tl.y + y, n.min(size.x - x), n.min(size.y - y), c1);
            col += 2;
        }
        y += n;
        row += 1;
    }
}

pub fn bbox(a: &Ann, font: Option<&Font>) -> (Vec2, Vec2) {
    match &a.kind {
        Kind::Pen(v) => {
            let mut lo = v[0];
            let mut hi = v[0];
            for p in v {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
            (lo, hi)
        }
        Kind::Line(p, q)
        | Kind::Arrow(p, q)
        | Kind::Rect(p, q)
        | Kind::Ellipse(p, q)
        | Kind::Highlight(p, q)
        | Kind::Mosaic(p, q, _) => norm(*p, *q),
        Kind::Text(p, s, st) => {
            let lay = textstyle::layout(s, st, st.size, font);
            (*p, *p + vec2(lay.width, lay.height()))
        }
        Kind::Number(p, _) => {
            let r = number_radius(a.width);
            (*p - vec2(r, r), *p + vec2(r, r))
        }
    }
}

fn number_radius(width: f32) -> f32 {
    8.0 + width * 1.6
}

fn translate(a: &mut Ann, d: Vec2) {
    match &mut a.kind {
        Kind::Pen(v) => v.iter_mut().for_each(|p| *p += d),
        Kind::Line(p, q)
        | Kind::Arrow(p, q)
        | Kind::Rect(p, q)
        | Kind::Ellipse(p, q)
        | Kind::Highlight(p, q)
        | Kind::Mosaic(p, q, _) => {
            *p += d;
            *q += d;
        }
        Kind::Text(p, _, _) | Kind::Number(p, _) => *p += d,
    }
}

/// Draw one annotation. `m` maps image coordinates to target pixels, `k` scales sizes.
pub fn draw_ann(a: &Ann, m: &dyn Fn(Vec2) -> Vec2, k: f32, font: Option<&Font>) {
    let c = col(a.color, 1.0);
    let th = (a.width * k).max(1.0);
    match &a.kind {
        Kind::Pen(v) => {
            for w in v.windows(2) {
                let (p, q) = (m(w[0]), m(w[1]));
                draw_line(p.x, p.y, q.x, q.y, th, c);
                if th > 3.0 {
                    draw_circle(q.x, q.y, th / 2.0, c);
                }
            }
            if v.len() == 1 {
                let p = m(v[0]);
                draw_circle(p.x, p.y, th / 2.0, c);
            }
        }
        Kind::Line(p, q) => {
            let (p, q) = (m(*p), m(*q));
            draw_line(p.x, p.y, q.x, q.y, th, c);
        }
        Kind::Arrow(p, q) => {
            let (p, q) = (m(*p), m(*q));
            let d = (q - p).normalize_or_zero();
            let n = vec2(-d.y, d.x);
            let head = (th * 4.5).max(12.0 * k.min(1.5));
            let base = q - d * head * 0.8;
            draw_line(p.x, p.y, base.x, base.y, th, c);
            draw_triangle(q, base + n * head * 0.5, base - n * head * 0.5, c);
        }
        Kind::Rect(p, q) => {
            let (lo, hi) = norm(m(*p), m(*q));
            draw_rectangle_lines(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y, th * 2.0, c);
        }
        Kind::Ellipse(p, q) => {
            let (lo, hi) = norm(m(*p), m(*q));
            let (cx, cy) = ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
            draw_ellipse_lines(cx, cy, (hi.x - lo.x) / 2.0, (hi.y - lo.y) / 2.0, 0.0, th, c);
        }
        Kind::Highlight(p, q) => {
            let (lo, hi) = norm(m(*p), m(*q));
            draw_rectangle(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y, col(a.color, 0.4));
        }
        Kind::Mosaic(p, q, tex) => {
            let (lo, hi) = norm(m(*p), m(*q));
            draw_texture_ex(
                tex,
                lo.x,
                lo.y,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(hi - lo),
                    ..Default::default()
                },
            );
        }
        Kind::Text(p, s, st) => textstyle::draw(s, m(*p), st, st.size * k, c, font),
        Kind::Number(p, n) => {
            let q = m(*p);
            let r = number_radius(a.width) * k;
            draw_circle(q.x, q.y, r, c);
            let label = n.to_string();
            let fs = (r * 1.15).round().max(6.0) as u16;
            let dim = measure_text(&label, font, fs, 1.0);
            draw_text_ex(
                &label,
                q.x - dim.width / 2.0,
                q.y + fs as f32 * 0.35,
                TextParams {
                    font,
                    font_size: fs,
                    color: WHITE,
                    ..Default::default()
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(w: u32, h: u32) -> Shot {
        let mut s = Shot::new(w, h);
        for y in 0..h {
            for x in 0..w {
                s.set(x, y, [x as u8, y as u8, 50, 255]);
            }
        }
        s
    }
    fn ed(w: u32, h: u32) -> Editor {
        Editor::new(grid(w, h), None, "t".into())
    }

    #[test]
    fn zoom_steps_walk_the_preset_list() {
        assert_eq!(step_zoom(1.0, true), 1.25);
        assert_eq!(step_zoom(1.0, false), 0.75);
        assert_eq!(step_zoom(32.0, true), 32.0);
        assert_eq!(step_zoom(0.05, false), 0.05);
        assert_eq!(step_zoom(0.9, true), 1.0);
        assert_eq!(step_zoom(0.9, false), 0.75);
    }

    #[test]
    fn fit_zoom_respects_margin_and_enlarge() {
        // 1000x500 canvas, 2000x1000 picture, margin 0 -> 0.5
        assert!((fit_zoom(1000.0, 500.0, 2000.0, 1000.0, 0.0, false) - 0.5).abs() < 1e-6);
        // small picture: only enlarged on request
        assert_eq!(fit_zoom(1000.0, 500.0, 100.0, 100.0, 0.0, false), 1.0);
        assert!((fit_zoom(1000.0, 500.0, 100.0, 100.0, 0.0, true) - 5.0).abs() < 1e-6);
        assert!((fit_width_zoom(800.0, 1600.0, 0.0, false) - 0.5).abs() < 1e-6);
        assert!((fit_width_zoom(800.0, 400.0, 0.0, true) - 2.0).abs() < 1e-6);
        let o = centered_offset(1000.0, 500.0, 100.0, 100.0, 2.0);
        assert_eq!((o.x, o.y), (400.0, 150.0));
    }

    #[test]
    fn zoom_selection_centres_the_selection() {
        let mut e = ed(400, 400);
        assert!(!e.zoom_selection());
        e.set_canvas(Rect::new(0.0, 0.0, 200.0, 200.0));
        e.set_selection(SelShape::Rect, (100, 100, 50, 50));
        assert!(e.zoom_selection());
        let z = e.zoom();
        assert!((z - (200.0 - 24.0) / 50.0).abs() < 1e-4);
        // selection centre (125,125) must map to the canvas centre (100,100)
        let c = e.to_screen(vec2(125.0, 125.0));
        assert!((c.x - 100.0).abs() < 1e-3 && (c.y - 100.0).abs() < 1e-3);
        assert_eq!(e.fit, Fit::Free);
    }

    #[test]
    fn set_zoom_keeps_canvas_centre() {
        let mut e = ed(100, 100);
        e.set_canvas(Rect::new(0.0, 50.0, 400.0, 300.0));
        e.offset = vec2(10.0, 20.0);
        let c = e.canvas_center();
        let img_before = e.to_image(c);
        e.set_zoom(2.0);
        let img_after = e.to_image(c);
        assert!((img_before - img_after).length() < 1e-3);
        assert_eq!(e.zoom_percent(), 200);
        e.zoom_step(true);
        assert_eq!(e.zoom(), 3.0);
    }

    #[test]
    fn undo_redo_across_effects() {
        let mut e = ed(8, 8);
        let orig = e.base().rgba.clone();
        e.apply_fx(None, |s| crate::fx::negative(s, None)).unwrap();
        let neg = e.base().rgba.clone();
        assert_ne!(neg, orig);
        e.apply_fx(None, |s| crate::fx::grayscale(s, None)).unwrap();
        let gray = e.base().rgba.clone();
        assert_ne!(gray, neg);
        e.rotate90(None, true);
        assert!(e.dirty);
        e.do_undo(); // rotate
        assert_eq!(e.base().rgba, gray);
        e.do_undo(); // grayscale
        assert_eq!(e.base().rgba, neg);
        e.do_undo(); // negative
        assert_eq!(e.base().rgba, orig);
        assert!(!e.can_undo());
        e.do_redo();
        e.do_redo();
        assert_eq!(e.base().rgba, gray);
        // a new action clears redo
        e.apply_fx(None, |s| crate::fx::sepia(s, None)).unwrap();
        assert!(!e.can_redo());
    }

    #[test]
    fn effect_with_selection_only_touches_it() {
        let mut e = ed(10, 10);
        e.set_selection(SelShape::Rect, (2, 2, 3, 3));
        let before = e.base().clone();
        e.apply_fx(None, |s| crate::fx::negative(s, None)).unwrap();
        assert_ne!(e.base().px(3, 3), before.px(3, 3));
        assert_eq!(e.base().px(0, 0), before.px(0, 0));
        assert_eq!(e.base().px(5, 5), before.px(5, 5));
        // the selection survives a same-size effect
        assert!(e.has_selection());
        e.do_undo();
        assert_eq!(e.base().rgba, before.rgba);
    }

    #[test]
    fn effect_with_inverted_selection_touches_the_rest() {
        let mut e = ed(10, 10);
        e.set_selection(SelShape::Rect, (2, 2, 3, 3));
        assert!(e.invert_selection());
        let before = e.base().clone();
        e.apply_fx(None, |s| crate::fx::negative(s, None)).unwrap();
        assert_eq!(e.base().px(3, 3), before.px(3, 3));
        assert_ne!(e.base().px(0, 0), before.px(0, 0));
    }

    #[test]
    fn ellipse_selection_effect_leaves_corners() {
        let mut e = ed(20, 20);
        e.set_selection(SelShape::Ellipse, (0, 0, 20, 20));
        let before = e.base().clone();
        e.apply_fx(None, |s| crate::fx::negative(s, None)).unwrap();
        assert_eq!(e.base().px(0, 0), before.px(0, 0));
        assert_ne!(e.base().px(10, 10), before.px(10, 10));
    }

    #[test]
    fn selection_commands() {
        let mut e = ed(10, 10);
        assert!(!e.can_invert());
        e.select_all();
        assert_eq!(e.selection().unwrap().rect, (0, 0, 10, 10));
        assert!(
            !e.can_invert(),
            "inverting a full selection selects nothing"
        );
        assert!(!e.invert_selection());
        e.set_selection(SelShape::Rect, (1, 1, 2, 2));
        assert!(e.can_invert());
        e.select_none();
        assert!(!e.has_selection());
        assert!(!e.set_selection(SelShape::Rect, (50, 50, 5, 5)));
    }

    #[test]
    fn crop_to_selection_extracts_region() {
        let mut e = ed(10, 10);
        assert!(!e.crop_to_selection(None));
        e.set_selection(SelShape::Rect, (2, 3, 4, 5));
        assert!(e.crop_to_selection(None));
        assert_eq!(e.size(), (4, 5));
        assert_eq!(e.base().px(0, 0), [2, 3, 50, 255]);
        assert!(!e.has_selection());
        e.do_undo();
        assert_eq!(e.size(), (10, 10));
    }

    #[test]
    fn crop_to_ellipse_makes_corners_transparent() {
        let mut e = ed(10, 10);
        e.set_selection(SelShape::Ellipse, (0, 0, 10, 10));
        assert!(e.crop_to_selection(None));
        assert_eq!(e.base().px(0, 0)[3], 0);
        assert_eq!(e.base().px(5, 5)[3], 255);
    }

    #[test]
    fn copy_and_cut_semantics() {
        let mut e = ed(10, 10);
        // no selection: copy = whole picture, cut does nothing
        assert_eq!(e.copy_shot(None).unwrap().w, 10);
        assert!(e.cut(None).is_none());
        assert!(!e.dirty);
        e.set_selection(SelShape::Rect, (1, 1, 3, 3));
        let c = e.copy_shot(None).unwrap();
        assert_eq!((c.w, c.h), (3, 3));
        assert!(!e.dirty, "copy does not modify");
        let cut = e.cut(None).unwrap();
        assert_eq!(cut.rgba, c.rgba);
        // cut area is filled with white (opaque picture)
        assert_eq!(e.base().px(2, 2), [255, 255, 255, 255]);
        assert_eq!(e.base().px(0, 0), [0, 0, 50, 255]);
        assert!(e.dirty);
        e.do_undo();
        assert_eq!(e.base().px(2, 2), [2, 2, 50, 255]);
    }

    #[test]
    fn delete_uses_transparent_for_pictures_with_alpha() {
        let mut s = grid(6, 6);
        s.set(5, 5, [0, 0, 0, 0]);
        let mut e = Editor::new(s, None, "a".into());
        e.set_selection(SelShape::Rect, (1, 1, 2, 2));
        assert!(e.delete_selection(None));
        assert_eq!(e.base().px(1, 1), [0, 0, 0, 0]);
        e.select_none();
        assert!(!e.delete_selection(None));
    }

    #[test]
    fn paste_is_floating_until_committed() {
        let mut e = ed(10, 10);
        let clip = Shot::filled(3, 3, [255, 0, 0, 255]);
        e.paste_shot(clip, None);
        assert!(e.has_floating());
        assert!(!e.can_undo(), "floating layer is not in history yet");
        assert_eq!(e.floating_pos(), Some((0, 0)));
        e.move_floating(4, 5);
        assert_eq!(e.floating_pos(), Some((4, 5)));
        assert_eq!(e.base().px(4, 5), [4, 5, 50, 255]);
        e.commit_floating(None);
        assert!(!e.has_floating());
        assert_eq!(e.base().px(4, 5), [255, 0, 0, 255]);
        assert_eq!(e.base().px(6, 7), [255, 0, 0, 255]);
        assert_eq!(e.base().px(7, 7), [7, 7, 50, 255]);
        assert_eq!(e.selection().unwrap().rect, (4, 5, 3, 3));
        e.do_undo();
        assert_eq!(e.base().px(4, 5), [4, 5, 50, 255]);
    }

    #[test]
    fn paste_lands_at_selection_corner_and_stays_inside() {
        let mut e = ed(10, 10);
        e.set_selection(SelShape::Rect, (8, 8, 2, 2));
        e.paste_shot(Shot::filled(4, 4, [1, 2, 3, 255]), None);
        assert_eq!(e.floating_pos(), Some((6, 6)));
        assert!(!e.has_selection());
        // pasting bigger than the picture clips on commit but never panics
        let mut e2 = ed(4, 4);
        e2.paste_shot(Shot::filled(9, 9, [9, 9, 9, 255]), None);
        e2.commit_floating(None);
        assert_eq!(e2.size(), (4, 4));
        assert_eq!(e2.base().px(3, 3), [9, 9, 9, 255]);
        e2.paste_shot(Shot::new(0, 0), None);
        assert!(!e2.has_floating());
    }

    #[test]
    fn floating_layer_cut_copy_delete_and_cancel() {
        let mut e = ed(10, 10);
        e.paste_shot(Shot::filled(2, 2, [7, 7, 7, 255]), None);
        assert_eq!(e.copy_shot(None).unwrap().w, 2);
        let cut = e.cut(None).unwrap();
        assert_eq!(cut.w, 2);
        assert!(!e.has_floating());
        assert!(!e.can_undo());
        e.paste_shot(Shot::filled(2, 2, [7, 7, 7, 255]), None);
        assert!(e.cancel());
        assert!(!e.has_floating());
        e.paste_shot(Shot::filled(2, 2, [7, 7, 7, 255]), None);
        assert!(e.delete_selection(None));
        assert!(!e.has_floating());
        // a second paste commits the first one
        e.paste_shot(Shot::filled(2, 2, [1, 1, 1, 255]), None);
        e.paste_shot(Shot::filled(2, 2, [2, 2, 2, 255]), None);
        assert_eq!(e.base().px(0, 0), [1, 1, 1, 255]);
    }

    #[test]
    fn strip_remove_and_insert_within_selection() {
        let mut e = ed(10, 10);
        assert!(e.strip(None, false, true).is_err());
        e.set_selection(SelShape::Rect, (2, 3, 4, 2));
        e.strip(None, false, true).unwrap(); // remove rows 3..5
        assert_eq!(e.size(), (10, 8));
        assert_eq!(e.base().px(0, 3), [0, 5, 50, 255]);
        assert!(!e.has_selection());
        e.do_undo();
        e.set_selection(SelShape::Rect, (2, 3, 4, 2));
        e.strip(None, true, true).unwrap(); // remove cols 2..6
        assert_eq!(e.size(), (6, 10));
        assert_eq!(e.base().px(2, 0), [6, 0, 50, 255]);
        e.do_undo();
        e.set_selection(SelShape::Rect, (2, 3, 4, 2));
        e.strip(None, false, false).unwrap(); // insert 2 blank rows at y=3
        assert_eq!(e.size(), (10, 12));
        assert_eq!(e.base().px(1, 3), [255, 255, 255, 255]);
        assert_eq!(e.base().px(1, 5), [1, 3, 50, 255]);
        e.do_undo();
        e.set_selection(SelShape::Rect, (2, 3, 4, 2));
        e.strip(None, true, false).unwrap(); // insert 4 blank cols at x=2
        assert_eq!(e.size(), (14, 10));
        assert_eq!(e.base().px(2, 0), [255, 255, 255, 255]);
        assert_eq!(e.base().px(6, 0), [2, 0, 50, 255]);
        // removing a strip as wide as the picture is refused
        let mut f = ed(5, 5);
        f.select_all();
        assert!(f.strip(None, false, true).is_err());
        assert_eq!(f.size(), (5, 5));
    }

    #[test]
    fn geometry_ops_and_selection_reset() {
        let mut e = ed(6, 4);
        e.set_selection(SelShape::Rect, (0, 0, 2, 2));
        e.rotate90(None, true);
        assert_eq!(e.size(), (4, 6));
        assert!(!e.has_selection(), "size change drops the selection");
        e.rotate180(None);
        assert_eq!(e.size(), (4, 6));
        e.flip(None, true);
    }

    #[test]
    fn rotate180_is_its_own_inverse() {
        let mut e = ed(5, 3);
        let orig = e.base().rgba.clone();
        e.rotate180(None);
        assert_ne!(e.base().rgba, orig);
        e.rotate180(None);
        assert_eq!(e.base().rgba, orig);
    }

    #[test]
    fn spotlight_requires_selection_and_dims_outside() {
        let mut e = ed(10, 10);
        assert!(e.spotlight(None, 50).is_err());
        e.set_selection(SelShape::Rect, (3, 3, 4, 4));
        e.spotlight(None, 50).unwrap();
        assert_eq!(e.base().px(4, 4), [4, 4, 50, 255]);
        assert_eq!(e.base().px(0, 9), [0, 5, 25, 255]);
        let mut f = ed(10, 10);
        f.set_selection(SelShape::Ellipse, (2, 2, 6, 6));
        f.spotlight(None, 100).unwrap();
        assert_eq!(f.base().px(5, 5), [5, 5, 50, 255]);
        assert_eq!(f.base().px(2, 2), [0, 0, 0, 255]);
    }

    #[test]
    fn fill_selection_paints_colour() {
        let mut e = ed(6, 6);
        assert!(!e.fill_selection(None, [1, 2, 3]));
        e.set_selection(SelShape::Rect, (1, 1, 2, 2));
        assert!(e.fill_selection(None, [9, 8, 7]));
        assert_eq!(e.base().px(1, 1), [9, 8, 7, 255]);
        assert_eq!(e.base().px(3, 3), [3, 3, 50, 255]);
    }

    #[test]
    fn save_to_writes_formats_and_clears_dirty() {
        let dir = std::env::temp_dir().join(format!("zash-ed-test-{}", std::process::id()));
        let st = Settings::default();
        let mut e = ed(12, 9);
        e.apply_fx(None, |s| crate::fx::negative(s, None)).unwrap();
        assert!(e.dirty);
        for ext in ["png", "jpg", "bmp", "gif", "tif", "pdf"] {
            let p = dir.join(format!("a.{ext}"));
            e.save_to(p.clone(), &st, None, Some(80), false).unwrap();
            assert!(std::fs::metadata(&p).unwrap().len() > 50, "{ext}");
        }
        assert!(!e.dirty);
        assert_eq!(e.path.as_ref().unwrap().extension().unwrap(), "pdf");
        let png = dir.join("a.png");
        let back = crate::img::decode(&std::fs::read(&png).unwrap()).unwrap();
        assert_eq!((back.w, back.h), (12, 9));
        assert_eq!(back.px(0, 0), e.base().px(0, 0));
        // selection-only save does not change path / dirty and writes the cropped size
        e.set_selection(SelShape::Rect, (1, 1, 5, 4));
        e.dirty = true;
        let sp = dir.join("sel.png");
        e.save_to(sp.clone(), &st, None, None, true).unwrap();
        let s = crate::img::decode(&std::fs::read(&sp).unwrap()).unwrap();
        assert_eq!((s.w, s.h), (5, 4));
        assert!(e.dirty);
        assert_ne!(e.path.as_ref().unwrap(), &sp);
        e.select_none();
        assert!(e.save_to(dir.join("x.png"), &st, None, None, true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn ptr(pressed: bool, down: bool, x: f32, y: f32) -> Pointer {
        Pointer {
            pressed,
            down,
            mouse: vec2(x, y),
            over: true,
            shift: false,
        }
    }
    /// Press at `a`, drag through `via`, release at `b`; zoom 1 and no pan, so image == screen coordinates.
    fn drag(
        e: &mut Editor,
        shape: SelShape,
        a: (f32, f32),
        via: &[(f32, f32)],
        b: (f32, f32),
        shift: bool,
    ) {
        let pt = |x: f32, y: f32| vec2(x, y);
        let mut p = ptr(true, true, a.0, a.1);
        p.shift = shift;
        e.marquee(&p, shape, pt(a.0, a.1), pt(a.0, a.1), None);
        for v in via.iter().chain(std::iter::once(&b)) {
            let mut p = ptr(false, true, v.0, v.1);
            p.shift = shift;
            e.marquee(&p, shape, pt(v.0, v.1), pt(v.0, v.1), None);
        }
        let mut p = ptr(false, false, b.0, b.1);
        p.shift = shift;
        e.marquee(&p, shape, pt(b.0, b.1), pt(b.0, b.1), None);
    }

    #[test]
    fn dragging_creates_rect_and_ellipse_selections() {
        let mut e = ed(100, 80);
        drag(
            &mut e,
            SelShape::Rect,
            (10.0, 10.0),
            &[(30.0, 20.0)],
            (60.0, 50.0),
            false,
        );
        let s = e.selection().unwrap();
        assert_eq!(s.rect, (10, 10, 50, 40));
        assert!(s.is_plain_rect());
        drag(
            &mut e,
            SelShape::Ellipse,
            (70.0, 5.0),
            &[],
            (95.0, 30.0),
            false,
        );
        let s = e.selection().unwrap();
        assert_eq!(s.rect, (70, 5, 25, 25));
        assert_eq!(s.shape(), SelShape::Ellipse);
        assert!(e.sel_drag.is_none(), "drag finished");
    }

    #[test]
    fn dragging_backwards_and_outside_is_clamped() {
        let mut e = ed(100, 80);
        drag(
            &mut e,
            SelShape::Rect,
            (60.0, 50.0),
            &[],
            (10.0, 10.0),
            false,
        );
        assert_eq!(e.selection().unwrap().rect, (10, 10, 50, 40));
        // the pointer leaves the picture: callers pass the clamped point as `pc`
        let mut e = ed(100, 80);
        let a = vec2(50.0, 40.0);
        e.marquee(&ptr(true, true, 50.0, 40.0), SelShape::Rect, a, a, None);
        e.marquee(
            &ptr(false, true, 300.0, 300.0),
            SelShape::Rect,
            vec2(300.0, 300.0),
            vec2(100.0, 80.0),
            None,
        );
        e.marquee(
            &ptr(false, false, 300.0, 300.0),
            SelShape::Rect,
            vec2(300.0, 300.0),
            vec2(100.0, 80.0),
            None,
        );
        assert_eq!(e.selection().unwrap().rect, (50, 40, 50, 40));
    }

    #[test]
    fn shift_makes_the_selection_square() {
        let mut e = ed(100, 80);
        drag(
            &mut e,
            SelShape::Rect,
            (10.0, 10.0),
            &[],
            (50.0, 25.0),
            true,
        );
        assert_eq!(e.selection().unwrap().rect, (10, 10, 40, 40));
        drag(
            &mut e,
            SelShape::Rect,
            (60.0, 60.0),
            &[],
            (50.0, 40.0),
            true,
        );
        assert_eq!(
            e.selection().unwrap().rect,
            (40, 40, 20, 20),
            "square grows in the dragged direction"
        );
    }

    #[test]
    fn a_click_without_dragging_clears_the_selection() {
        let mut e = ed(100, 80);
        e.set_selection(SelShape::Rect, (10, 10, 20, 20));
        drag(
            &mut e,
            SelShape::Rect,
            (70.0, 60.0),
            &[],
            (70.0, 60.0),
            false,
        );
        assert!(!e.has_selection());
        // clicking inside the existing selection keeps it
        e.set_selection(SelShape::Rect, (10, 10, 20, 20));
        drag(
            &mut e,
            SelShape::Rect,
            (20.0, 20.0),
            &[],
            (20.0, 20.0),
            false,
        );
        assert_eq!(e.selection().unwrap().rect, (10, 10, 20, 20));
    }

    #[test]
    fn dragging_inside_moves_and_handles_resize() {
        let mut e = ed(100, 80);
        e.set_selection(SelShape::Rect, (10, 10, 20, 20));
        drag(
            &mut e,
            SelShape::Rect,
            (20.0, 20.0),
            &[(30.0, 25.0)],
            (40.0, 30.0),
            false,
        );
        assert_eq!(
            e.selection().unwrap().rect,
            (30, 20, 20, 20),
            "moved by (20, 10)"
        );
        // bottom-right handle at (50, 40)
        drag(
            &mut e,
            SelShape::Rect,
            (50.0, 40.0),
            &[],
            (70.0, 60.0),
            false,
        );
        assert_eq!(e.selection().unwrap().rect, (30, 20, 40, 40));
        // top-left handle at (30, 20) dragged past the opposite corner flips the rectangle
        drag(
            &mut e,
            SelShape::Rect,
            (30.0, 20.0),
            &[],
            (90.0, 70.0),
            false,
        );
        assert_eq!(e.selection().unwrap().rect, (70, 60, 20, 10));
        // moves never leave the picture
        e.set_selection(SelShape::Rect, (10, 10, 20, 20));
        drag(
            &mut e,
            SelShape::Rect,
            (20.0, 20.0),
            &[],
            (500.0, 500.0),
            false,
        );
        assert_eq!(e.selection().unwrap().rect, (80, 60, 20, 20));
    }

    #[test]
    fn ellipse_selection_can_be_resized_keeping_its_shape() {
        let mut e = ed(100, 80);
        e.set_selection(SelShape::Ellipse, (10, 10, 20, 20));
        drag(
            &mut e,
            SelShape::Rect,
            (30.0, 20.0),
            &[],
            (50.0, 20.0),
            false,
        ); // east handle
        let s = e.selection().unwrap();
        assert_eq!(s.rect, (10, 10, 40, 20));
        assert_eq!(s.shape(), SelShape::Ellipse);
    }

    #[test]
    fn freehand_drag_builds_a_polygon_that_cannot_be_moved() {
        let mut e = ed(100, 80);
        drag(
            &mut e,
            SelShape::Freehand,
            (10.0, 10.0),
            &[(50.0, 10.0), (50.0, 50.0)],
            (10.0, 50.0),
            false,
        );
        let s = e.selection().unwrap().clone();
        assert_eq!(s.shape(), SelShape::Freehand);
        assert!(s.contains(30, 30) && !s.contains(70, 30));
        // pressing inside does not start a move
        drag(
            &mut e,
            SelShape::Rect,
            (30.0, 30.0),
            &[],
            (60.0, 60.0),
            false,
        );
        assert_eq!(e.selection().unwrap().rect, s.rect);
        // a degenerate path selects nothing
        let mut f = ed(100, 80);
        drag(
            &mut f,
            SelShape::Freehand,
            (10.0, 10.0),
            &[(10.0, 11.0)],
            (10.0, 12.0),
            false,
        );
        assert!(!f.has_selection());
    }

    #[test]
    fn floating_layer_is_dragged_and_committed_by_clicking_away() {
        let mut e = ed(100, 80);
        e.paste_shot(Shot::filled(10, 10, [255, 0, 0, 255]), None);
        assert_eq!(e.floating_pos(), Some((0, 0)));
        drag(&mut e, SelShape::Rect, (5.0, 5.0), &[], (45.0, 35.0), false);
        assert_eq!(
            e.floating_pos(),
            Some((40, 30)),
            "grabbed at (5,5) inside the layer"
        );
        assert!(e.has_floating());
        // click outside the layer merges it
        let a = vec2(90.0, 70.0);
        e.marquee(&ptr(true, true, 90.0, 70.0), SelShape::Rect, a, a, None);
        e.marquee(&ptr(false, false, 90.0, 70.0), SelShape::Rect, a, a, None);
        assert!(!e.has_floating());
        assert_eq!(e.base().px(45, 35), [255, 0, 0, 255]);
        assert_eq!(e.base().px(39, 35), [39, 35, 50, 255]);
        e.do_undo();
        assert_eq!(e.base().px(45, 35), [45, 35, 50, 255]);
    }

    #[test]
    fn pointer_outside_the_canvas_never_starts_a_selection() {
        let mut e = ed(100, 80);
        let mut p = ptr(true, true, 10.0, 10.0);
        p.over = false;
        e.marquee(&p, SelShape::Rect, vec2(10.0, 10.0), vec2(10.0, 10.0), None);
        assert!(e.sel_drag.is_none() && !e.has_selection());
    }

    #[test]
    fn preview_never_affects_history() {
        let mut e = ed(4, 4);
        e.set_preview(Some(Shot::filled(8, 8, [1, 1, 1, 255])));
        assert!(!e.can_undo() && !e.dirty);
        e.clear_preview();
        e.set_preview(Some(Shot::filled(2, 2, [1, 1, 1, 255])));
        e.apply_result(Shot::filled(2, 2, [1, 1, 1, 255]));
        assert_eq!(e.size(), (2, 2));
        assert!(e.can_undo());
    }
}
