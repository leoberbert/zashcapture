//! Modal panels drawn with the Rust toolkit: message boxes, file and printer choosers
//! and popup menus. They replace the Win32 dialogs and menus so every window shows the
//! same controls.
//!
//! A host keeps at most one `Modal<T>` open. Each frame it sets `ui.consumed` before
//! drawing its own widgets (so they ignore the pointer), then calls `Modal::frame`,
//! which clears the flag and draws on top. `T` is the host's tag that says what to do
//! with the answer.

use crate::ui::Ui;
use crate::win::MenuItem;
use macroquad::prelude::*;
use std::path::{Path, PathBuf};

const TITLE_H: f32 = 34.0;
const PAD: f32 = 14.0;
const ROW_H: f32 = 24.0;
const SEP_H: f32 = 9.0;
const BTN_H: f32 = 30.0;
const BTN_W: f32 = 120.0;
const OK_W: f32 = 140.0;
const LINE_H: f32 = 18.0;
const TEXT_SIZE: f32 = 13.0;
const LIST_ROWS: usize = 12;
const MSG_W: f32 = 460.0;
const MSG_MAX_W: f32 = 900.0;
const FILES_W: f32 = 640.0;
const FILES_H: f32 = 480.0;
const PRINT_W: f32 = 460.0;
const MENU_MIN_W: f32 = 200.0;
const DOUBLE_CLICK: f64 = 0.45;
const TEXT_ID: u64 = 0x5A5F_0001;

/// What a file chooser selects.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    File,
    Files,
    Save,
    Folder,
}

pub struct FileReq {
    pub title: String,
    pub pick: Pick,
    pub dir: PathBuf,
    /// Default file name for `Pick::Save`.
    pub name: String,
    /// Lowercase extensions without the dot that listed files must have; empty lists all files.
    pub exts: &'static [&'static str],
}

/// Image types the file pickers list by default.
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff"];

/// The result a host receives when a modal closes.
pub enum Answer {
    /// Confirm button, or Enter on a message.
    Ok,
    Cancel,
    /// Chosen file or folder paths.
    Paths(Vec<PathBuf>),
    /// Chosen printer index.
    Index(usize),
    /// Chosen menu item id.
    Item(u32),
    /// Pointer moved onto another menu-bar header; the value is that header's index.
    Hop(usize),
}

pub struct Modal<T> {
    pub tag: T,
    title: String,
    body: Body,
    /// Menus close when their window loses activation after having had it.
    was_focused: bool,
}

enum Body {
    Message { text: String, confirm: bool },
    Files(Files),
    Printers(Printers),
    Menu(Menu),
}

struct Entry {
    name: String,
    path: PathBuf,
    dir: bool,
}

struct Files {
    pick: Pick,
    dir: PathBuf,
    exts: &'static [&'static str],
    drives: Vec<char>,
    list: Vec<Entry>,
    sel: Vec<usize>,
    first: usize,
    name: String,
    /// Existing file waiting for the user to confirm an overwrite.
    overwrite: Option<PathBuf>,
    last: Option<(usize, f64)>,
}

struct Printers {
    names: Vec<String>,
    sel: usize,
    last: Option<(usize, f64)>,
}

struct Menu {
    items: Vec<MenuItem>,
    /// Top-left corner in UI units; hosts that place the menu window use (0, 0).
    at: Vec2,
    /// Index of the item whose children column is open.
    sub: Option<usize>,
    /// Keyboard or hover highlight, index into `items`.
    key: Option<usize>,
    /// Other menu-bar headers as (index, [x, y, w, h]) in UI units.
    hops: Vec<(usize, [f32; 4])>,
    /// Set by a host whose window is sized to the open submenu: the main column sits at the
    /// right edge of the window and the submenu opens to its left.
    sub_left: bool,
    single_column: bool,
    parents: Vec<(Vec<MenuItem>, usize)>,
}

impl Menu {
    fn open_child(&mut self, row: usize) {
        let mut children = std::mem::take(&mut self.items[row].children);
        children.insert(0, MenuItem::item(0, "‹ Voltar\tEsc"));
        self.parents
            .push((std::mem::replace(&mut self.items, children), row));
        self.key = None;
    }

    fn back(&mut self) {
        if let Some((items, row)) = self.parents.pop() {
            let mut children = std::mem::replace(&mut self.items, items);
            children.remove(0);
            self.items[row].children = children;
            self.key = Some(row);
        }
    }
}

/// Measured popup column: width, height, and the top offset of every item.
struct Col {
    w: f32,
    h: f32,
    rows: Vec<f32>,
}

impl<T> Modal<T> {
    pub fn message(tag: T, title: &str, text: &str, confirm: bool) -> Self {
        Self::new(
            tag,
            title,
            Body::Message {
                text: text.to_string(),
                confirm,
            },
        )
    }

    pub fn files(tag: T, req: FileReq) -> Self {
        let mut files = Files {
            pick: req.pick,
            dir: req.dir,
            exts: req.exts,
            drives: drives(),
            list: Vec::new(),
            sel: Vec::new(),
            first: 0,
            name: req.name,
            overwrite: None,
            last: None,
        };
        files.reload();
        Self::new(tag, &req.title, Body::Files(files))
    }

    pub fn printers(tag: T, title: &str, names: Vec<String>) -> Self {
        Self::new(
            tag,
            title,
            Body::Printers(Printers {
                names,
                sel: 0,
                last: None,
            }),
        )
    }

    /// A popup menu at `at` (UI units). `hops` lists menu-bar headers that switch menus on hover.
    pub fn menu(tag: T, items: Vec<MenuItem>, at: Vec2, hops: Vec<(usize, [f32; 4])>) -> Self {
        Self::new(
            tag,
            "",
            Body::Menu(Menu {
                items,
                at,
                sub: None,
                sub_left: false,
                key: None,
                single_column: false,
                parents: Vec::new(),
                hops,
            }),
        )
    }

    #[cfg(not(windows))]
    pub(crate) fn with_single_column(mut self) -> Self {
        if let Body::Menu(m) = &mut self.body {
            m.single_column = true;
        }
        self
    }

    /// Sets whether the open submenu opens to the left (see `Menu::sub_left`). No-op for other bodies.
    pub fn set_sub_left(&mut self, left: bool) {
        if let Body::Menu(m) = &mut self.body {
            m.sub_left = left;
        }
    }

    /// Rectangles [x, y, w, h] (UI units) the open menu columns cover inside its own window;
    /// empty for other bodies. The window is clipped to their union.
    pub fn menu_rects(&self, ui: &Ui) -> Vec<[f32; 4]> {
        let Body::Menu(m) = &self.body else {
            return Vec::new();
        };
        let (col, ox, oy, sub) = menu_layout(ui, m, menu_size(ui, m));
        let mut rects = vec![[ox, oy, col.w, col.h]];
        if let Some((_, c, sx, sy)) = sub {
            rects.push([sx, sy, c.w, c.h]);
        }
        rects
    }

    fn new(tag: T, title: &str, body: Body) -> Self {
        Self {
            tag,
            title: title.to_string(),
            body,
            was_focused: false,
        }
    }

    /// Size of the panel (or of the whole menu, including an open child column) in UI units.
    /// Hosts that give the modal its own window resize it to this.
    pub fn size(&self, ui: &Ui) -> Vec2 {
        match &self.body {
            Body::Message { text, .. } => message_size(ui, text),
            Body::Files(_) => vec2(FILES_W, FILES_H),
            Body::Printers(p) => vec2(
                PRINT_W,
                TITLE_H + PAD + p.names.len().max(1) as f32 * ROW_H + PAD + BTN_H + PAD,
            ),
            Body::Menu(m) => menu_size(ui, m),
        }
    }

    /// Draws the modal and returns its answer once it closes. `focused` says whether the
    /// host window is active; `scrim` dims the host content behind a panel.
    pub fn frame(&mut self, ui: &mut Ui, focused: bool, scrim: bool) -> Option<Answer> {
        ui.consumed = false;
        let esc = is_key_pressed(KeyCode::Escape);
        if let Body::Menu(m) = &mut self.body {
            if focused {
                self.was_focused = true;
            } else if self.was_focused {
                return Some(Answer::Cancel);
            }
            return draw_menu(m, ui, esc);
        }

        let size = ui.size();
        if scrim {
            ui.rect(0.0, 0.0, size.x, size.y, Color::new(0.0, 0.0, 0.0, 0.4));
        }
        let s = self.size(ui);
        let x = ((size.x - s.x) / 2.0).max(0.0).floor();
        let y = ((size.y - s.y) / 2.0).max(0.0).floor();
        let (w, h) = (s.x, s.y);
        let t = ui.theme;
        ui.round_rect(x, y, w, h, 8.0, t.panel);
        ui.rect(x + 1.0, y + 1.0, w - 2.0, TITLE_H - 1.0, t.panel2);
        ui.frame(x, y, w, h, 1.0, t.border);
        ui.text(&self.title, x + PAD, y + TITLE_H / 2.0, TEXT_SIZE, t.text);
        if ui.button(x + w - TITLE_H, y, TITLE_H, TITLE_H, "×", false) {
            return Some(Answer::Cancel);
        }
        match &mut self.body {
            Body::Message { text, confirm } => draw_message(ui, text, *confirm, (x, y, w, h), esc),
            Body::Files(f) => f.draw(ui, (x, y, w, h), esc),
            Body::Printers(p) => draw_printers(ui, p, (x, y, w, h), esc),
            Body::Menu(_) => None,
        }
    }
}

// ------------------------------------------------------------------ message box

fn message_size(ui: &Ui, text: &str) -> Vec2 {
    let lines = text.lines().count().max(1) as f32;
    let widest = text
        .lines()
        .map(|l| ui.text_width(l, TEXT_SIZE))
        .fold(0.0, f32::max);
    let w = (widest + 2.0 * PAD).clamp(MSG_W, MSG_MAX_W);
    vec2(w, TITLE_H + PAD + lines * LINE_H + PAD + BTN_H + PAD)
}

fn draw_message(
    ui: &mut Ui,
    text: &str,
    confirm: bool,
    (x, y, w, h): (f32, f32, f32, f32),
    esc: bool,
) -> Option<Answer> {
    let t = ui.theme;
    for (i, line) in text.lines().enumerate() {
        let cy = y + TITLE_H + PAD + LINE_H * i as f32 + LINE_H / 2.0;
        ui.text(line, x + PAD, cy, TEXT_SIZE, t.text);
    }
    let by = y + h - PAD - BTN_H;
    let right = x + w - PAD;
    let enter = enter_pressed();
    if confirm {
        let no = ui.button(right - BTN_W, by, BTN_W, BTN_H, "Não", false);
        let yes = ui.button(right - 2.0 * BTN_W - 10.0, by, BTN_W, BTN_H, "Sim", true);
        if yes || enter {
            return Some(Answer::Ok);
        }
        if no || esc {
            return Some(Answer::Cancel);
        }
    } else {
        let ok = ui.button(right - BTN_W, by, BTN_W, BTN_H, "OK", true);
        if ok || enter || esc {
            return Some(Answer::Ok);
        }
    }
    None
}

// ------------------------------------------------------------------ printer list

fn draw_printers(
    ui: &mut Ui,
    p: &mut Printers,
    (x, y, w, h): (f32, f32, f32, f32),
    esc: bool,
) -> Option<Answer> {
    let t = ui.theme;
    let top = y + TITLE_H + PAD;
    let cw = w - 2.0 * PAD;
    if p.names.is_empty() {
        ui.text(
            "Nenhuma impressora instalada.",
            x + PAD,
            top + ROW_H / 2.0,
            TEXT_SIZE,
            t.dim,
        );
    }
    let mut clicked = None;
    for (i, name) in p.names.iter().enumerate() {
        let ry = top + i as f32 * ROW_H;
        let hov = ui.hovered(x + PAD, ry, cw, ROW_H);
        let on = i == p.sel;
        if on {
            ui.round_rect(x + PAD, ry, cw, ROW_H, 4.0, t.accent);
        } else if hov {
            ui.round_rect(x + PAD, ry, cw, ROW_H, 4.0, t.hover);
        }
        let fg = if on { t.accent_text } else { t.text };
        ui.text(name, x + PAD + 10.0, ry + ROW_H / 2.0, TEXT_SIZE, fg);
        if hov && ui.pressed {
            clicked = Some((i, is_double(&mut p.last, i, ui.time)));
        }
    }
    if let Some((i, dbl)) = clicked {
        p.sel = i;
        if dbl {
            return Some(Answer::Index(i));
        }
    }
    let by = y + h - PAD - BTN_H;
    let right = x + w - PAD;
    let print = ui.button(right - BTN_W, by, BTN_W, BTN_H, "Imprimir", true);
    let cancel = ui.button(
        right - 2.0 * BTN_W - 10.0,
        by,
        BTN_W,
        BTN_H,
        "Cancelar",
        false,
    );
    if (print || enter_pressed()) && !p.names.is_empty() {
        return Some(Answer::Index(p.sel));
    }
    if cancel || esc {
        return Some(Answer::Cancel);
    }
    None
}

// ------------------------------------------------------------------ file chooser

impl Files {
    fn reload(&mut self) {
        self.list = read_entries(&self.dir, self.pick, self.exts);
        self.sel.clear();
        self.first = 0;
        self.last = None;
    }

    fn go(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.reload();
    }

    /// Result of the primary button for the current selection, or None when nothing is chosen yet.
    fn confirm(&mut self) -> Option<Answer> {
        match self.pick {
            Pick::File | Pick::Files => {
                let paths: Vec<PathBuf> = self
                    .sel
                    .iter()
                    .filter_map(|&i| self.list.get(i))
                    .filter(|e| !e.dir)
                    .map(|e| e.path.clone())
                    .collect();
                (!paths.is_empty()).then_some(Answer::Paths(paths))
            }
            Pick::Save => {
                let name = self.name.trim();
                if name.is_empty() {
                    return None;
                }
                let path = self.dir.join(name);
                if path.exists() {
                    self.overwrite = Some(path);
                    None
                } else {
                    Some(Answer::Paths(vec![path]))
                }
            }
            Pick::Folder => {
                let path = self
                    .sel
                    .first()
                    .and_then(|&i| self.list.get(i))
                    .filter(|e| e.dir)
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| self.dir.clone());
                Some(Answer::Paths(vec![path]))
            }
        }
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        (x, y, w, h): (f32, f32, f32, f32),
        esc: bool,
    ) -> Option<Answer> {
        let t = ui.theme;
        let cx = x + PAD;
        let cw = w - 2.0 * PAD;
        let ctrl = is_key_down(KeyCode::LeftControl) || is_key_down(KeyCode::RightControl);
        let mut answer = None;
        let mut go_to: Option<PathBuf> = None;

        // Path row: parent button and the current folder.
        let py = y + TITLE_H + 10.0;
        if ui.button(cx, py, 64.0, 26.0, "Subir", false) {
            go_to = self.dir.parent().map(Path::to_path_buf);
        }
        let shown = fit_left(ui, &self.dir.display().to_string(), cw - 76.0);
        ui.text(&shown, cx + 76.0, py + 13.0, TEXT_SIZE, t.dim);

        // Drive row.
        let dy = py + 34.0;
        for i in 0..self.drives.len() {
            let bx = cx + i as f32 * 42.0;
            if bx + 38.0 > cx + cw {
                break;
            }
            let drive = self.drives[i];
            if ui.button(bx, dy, 38.0, 24.0, &format!("{drive}:"), false) {
                go_to = Some(PathBuf::from(format!("{drive}:\\")));
            }
        }

        // Entry list.
        let ly = dy + 34.0;
        let lh = LIST_ROWS as f32 * ROW_H;
        ui.round_rect(cx, ly, cw, lh, 5.0, t.panel2);
        let n = self.list.len();
        if ui.hovered(cx, ly, cw, lh) && ui.wheel != 0.0 {
            let step: i64 = if ui.wheel > 0.0 { -3 } else { 3 };
            let max_first = n.saturating_sub(LIST_ROWS) as i64;
            self.first = (self.first as i64 + step).clamp(0, max_first) as usize;
        }
        let mut clicked: Option<(usize, bool)> = None;
        let end = (self.first + LIST_ROWS).min(n);
        for i in self.first..end {
            let ry = ly + (i - self.first) as f32 * ROW_H;
            let hov = ui.hovered(cx, ry, cw, ROW_H);
            let on = self.sel.contains(&i);
            let e = &self.list[i];
            if on {
                ui.round_rect(cx + 2.0, ry, cw - 4.0, ROW_H, 4.0, t.accent);
            } else if hov {
                ui.round_rect(cx + 2.0, ry, cw - 4.0, ROW_H, 4.0, t.hover);
            }
            let label = if e.dir {
                format!("{}\\", e.name)
            } else {
                e.name.clone()
            };
            let fg = if on { t.accent_text } else { t.text };
            ui.text(&label, cx + 10.0, ry + ROW_H / 2.0, TEXT_SIZE, fg);
            if hov && ui.pressed {
                clicked = Some((i, is_double(&mut self.last, i, ui.time)));
            }
        }
        if let Some((i, dbl)) = clicked {
            let e = &self.list[i];
            let (is_dir, path, name) = (e.dir, e.path.clone(), e.name.clone());
            if is_dir {
                if dbl {
                    go_to = Some(path);
                } else {
                    self.sel = vec![i];
                }
            } else if dbl {
                match self.pick {
                    Pick::Folder => {}
                    Pick::Save => {
                        self.name = name;
                        answer = self.confirm();
                    }
                    Pick::File | Pick::Files => answer = Some(Answer::Paths(vec![path])),
                }
            } else if ctrl && self.pick == Pick::Files {
                match self.sel.iter().position(|&s| s == i) {
                    Some(p) => {
                        self.sel.remove(p);
                    }
                    None => self.sel.push(i),
                }
            } else {
                self.sel = vec![i];
                if self.pick == Pick::Save {
                    self.name = name;
                }
            }
        }

        // File name (save) and the bottom row.
        if self.pick == Pick::Save {
            ui.text_input(TEXT_ID, cx, ly + lh + 8.0, cw, &mut self.name, false);
        }
        let by = y + h - PAD - BTN_H;
        let right = x + w - PAD;
        let (ok_label, cancel_label) = match (self.overwrite.is_some(), self.pick) {
            (true, _) => ("Substituir", "Voltar"),
            (false, Pick::File | Pick::Files) => ("Abrir", "Cancelar"),
            (false, Pick::Save) => ("Salvar", "Cancelar"),
            (false, Pick::Folder) => ("Selecionar", "Cancelar"),
        };
        let (note, note_fg) = match (&self.overwrite, self.pick) {
            (Some(p), _) => (
                format!(
                    "Substituir {}?",
                    p.file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                ),
                t.danger,
            ),
            (None, Pick::Folder) => (String::new(), t.dim),
            (None, _) => (types_note(self.exts), t.dim),
        };
        ui.text(&note, cx, by + BTN_H / 2.0, TEXT_SIZE, note_fg);
        let ok = ui.button(right - OK_W, by, OK_W, BTN_H, ok_label, true);
        let cancel = ui.button(
            right - OK_W - 10.0 - BTN_W,
            by,
            BTN_W,
            BTN_H,
            cancel_label,
            false,
        );
        if (ok || enter_pressed()) && answer.is_none() {
            answer = match self.overwrite.take() {
                Some(p) => Some(Answer::Paths(vec![p])),
                None => self.confirm(),
            };
        }
        if (cancel || esc) && self.overwrite.take().is_none() {
            answer = answer.or(Some(Answer::Cancel));
        }
        if let Some(p) = go_to {
            self.go(p);
        }
        answer
    }
}

fn types_note(exts: &[&str]) -> String {
    if exts.is_empty() {
        "Todos os arquivos".to_string()
    } else {
        let list: Vec<String> = exts.iter().map(|e| e.to_uppercase()).collect();
        format!("Tipos: {}", list.join(", "))
    }
}

fn enter_pressed() -> bool {
    is_key_pressed(KeyCode::Enter)
}

/// True when the second click on the same row lands within the double-click window.
fn is_double(last: &mut Option<(usize, f64)>, i: usize, now: f64) -> bool {
    let double = matches!(*last, Some((j, t)) if j == i && now - t < DOUBLE_CLICK);
    *last = Some((i, now));
    double
}

/// Trailing part of `s` that fits in `maxw`, prefixed with an ellipsis.
fn fit_left(ui: &Ui, s: &str, maxw: f32) -> String {
    if ui.text_width(s, TEXT_SIZE) <= maxw {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    for start in 1..chars.len() {
        let tail: String = std::iter::once('…')
            .chain(chars[start..].iter().copied())
            .collect();
        if ui.text_width(&tail, TEXT_SIZE) <= maxw {
            return tail;
        }
    }
    String::new()
}

fn drives() -> Vec<char> {
    ('A'..='Z')
        .filter(|c| Path::new(&format!("{c}:\\")).exists())
        .collect()
}

/// Folders first, then files; files are filtered by extension (folders always pass).
fn read_entries(dir: &Path, pick: Pick, exts: &[&str]) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let keep = if dir {
                true
            } else if pick == Pick::Folder {
                false
            } else if exts.is_empty() {
                true
            } else {
                path.extension()
                    .and_then(|x| x.to_str())
                    .map(|x| exts.contains(&x.to_ascii_lowercase().as_str()))
                    .unwrap_or(false)
            };
            keep.then(|| Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                path,
                dir,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

// ------------------------------------------------------------------ popup menus

/// Label without mnemonic markers (`&&` is a literal ampersand).
fn plain(label: &str) -> String {
    label
        .replace("&&", "\u{1}")
        .replace('&', "")
        .replace('\u{1}', "&")
}

fn column(ui: &Ui, items: &[MenuItem]) -> Col {
    let mut w = MENU_MIN_W;
    let mut y = 4.0;
    let mut rows = Vec::with_capacity(items.len());
    for it in items {
        rows.push(y);
        if it.separator {
            y += SEP_H;
            continue;
        }
        let (label, sc) = split_label(&it.label);
        let mut iw = 40.0 + ui.text_width(&plain(label), TEXT_SIZE);
        if !sc.is_empty() {
            iw += 32.0 + ui.text_width(sc, TEXT_SIZE);
        }
        if !it.children.is_empty() {
            iw += 20.0;
        }
        w = w.max(iw + 16.0);
        y += ROW_H;
    }
    Col {
        w,
        h: y + 4.0,
        rows,
    }
}

/// Splits `Label\tShortcut` into its two parts.
fn split_label(label: &str) -> (&str, &str) {
    label.split_once('\t').unwrap_or((label, ""))
}

fn menu_size(ui: &Ui, m: &Menu) -> Vec2 {
    let col = column(ui, &m.items);
    let open = m
        .sub
        .and_then(|i| m.items.get(i))
        .filter(|it| !it.children.is_empty());
    let Some(it) = open else {
        return vec2(col.w, col.h);
    };
    let c = column(ui, &it.children);
    vec2(col.w + c.w - 2.0, col.h.max(c.h))
}

fn inside(p: Vec2, r: [f32; 4]) -> bool {
    p.x >= r[0] && p.y >= r[1] && p.x < r[0] + r[2] && p.y < r[1] + r[3]
}

/// Next enabled, selectable item from `from` in direction `dir`, wrapping around.
fn step(items: &[MenuItem], from: Option<usize>, dir: i32) -> Option<usize> {
    let n = items.len() as i32;
    if n == 0 {
        return None;
    }
    let mut i = match from {
        Some(f) => f as i32,
        None if dir > 0 => -1,
        None => n,
    };
    for _ in 0..n {
        i = (i + dir).rem_euclid(n);
        let it = &items[i as usize];
        if !it.separator && it.enabled {
            return Some(i as usize);
        }
    }
    None
}

/// Draws one popup column. Returns (hovered row, clicked row) among enabled items.
fn draw_column(
    ui: &mut Ui,
    items: &[MenuItem],
    col: &Col,
    (ox, oy): (f32, f32),
    key: Option<usize>,
) -> (Option<usize>, Option<usize>) {
    let t = ui.theme;
    let (mut hovered, mut clicked) = (None, None);
    ui.round_rect(ox, oy, col.w, col.h, 6.0, t.panel);
    ui.frame(ox, oy, col.w, col.h, 1.0, t.border);
    for (i, it) in items.iter().enumerate() {
        let ry = oy + col.rows[i];
        if it.separator {
            ui.rect(ox + 10.0, ry + SEP_H / 2.0, col.w - 20.0, 1.0, t.border);
            continue;
        }
        let cy = ry + ROW_H / 2.0;
        let hov = it.enabled && ui.hovered(ox + 4.0, ry, col.w - 8.0, ROW_H);
        if it.enabled && (hov || key == Some(i)) {
            ui.round_rect(ox + 4.0, ry, col.w - 8.0, ROW_H, 4.0, t.hover);
        }
        if it.checked {
            ui.circle(ox + 14.0, cy, 3.5, t.accent);
        }
        let fg = if it.enabled { t.text } else { t.dim };
        let (label, sc) = split_label(&it.label);
        ui.text(&plain(label), ox + 26.0, cy, TEXT_SIZE, fg);
        if !sc.is_empty() {
            let right = ox + col.w - if it.children.is_empty() { 12.0 } else { 26.0 };
            ui.text_r(sc, right, cy, TEXT_SIZE, t.dim);
        }
        if !it.children.is_empty() {
            ui.text_r("›", ox + col.w - 12.0, cy, TEXT_SIZE, fg);
        }
        if hov {
            hovered = Some(i);
            if ui.pressed {
                clicked = Some(i);
            }
        }
    }
    (hovered, clicked)
}

/// Geometry of an open menu inside a window of `size`: main column, its origin, and the open
/// child column as (item index, column, x, y).
fn menu_layout(ui: &Ui, m: &Menu, size: Vec2) -> (Col, f32, f32, Option<(usize, Col, f32, f32)>) {
    let col = column(ui, &m.items);
    let ox = if m.sub_left {
        (size.x - col.w).max(0.0)
    } else {
        m.at.x.clamp(0.0, (size.x - col.w).max(0.0))
    };
    let oy = m.at.y.clamp(0.0, (size.y - col.h).max(0.0));
    let mut sub_geo = None;
    if let Some(i) = m.sub {
        if !m.items[i].children.is_empty() {
            let c = column(ui, &m.items[i].children);
            let mut sx = ox + col.w - 2.0;
            if m.sub_left || sx + c.w > size.x {
                sx = (ox - c.w + 2.0).max(0.0);
            }
            let sy = (oy + col.rows[i] - 4.0).clamp(0.0, (size.y - c.h).max(0.0));
            sub_geo = Some((i, c, sx, sy));
        }
    }
    (col, ox, oy, sub_geo)
}

fn draw_menu(m: &mut Menu, ui: &mut Ui, esc: bool) -> Option<Answer> {
    let mouse = ui.mouse;
    for &(j, r) in &m.hops {
        if inside(mouse, r) {
            return Some(Answer::Hop(j));
        }
    }
    let size = ui.size();
    let (col, ox, oy, sub_geo) = menu_layout(ui, m, size);

    let (hov_main, clk_main) = draw_column(ui, &m.items, &col, (ox, oy), m.key);
    let mut clk_sub = None;
    if let Some((i, c, sx, sy)) = &sub_geo {
        clk_sub = draw_column(ui, &m.items[*i].children, c, (*sx, *sy), None).1;
    }

    let main_rect = [ox, oy, col.w, col.h];
    if m.single_column {
        if !m.parents.is_empty() && (esc || is_key_pressed(KeyCode::Left)) {
            m.back();
            return None;
        }
        if esc || (ui.pressed && !inside(mouse, main_rect)) {
            return Some(Answer::Cancel);
        }
        if let Some(i) = hov_main {
            m.key = Some(i);
        }
        if is_key_pressed(KeyCode::Down) {
            m.key = step(&m.items, m.key, 1);
        } else if is_key_pressed(KeyCode::Up) {
            m.key = step(&m.items, m.key, -1);
        }
        let selected = clk_main.or_else(|| {
            m.key.filter(|&i| {
                enter_pressed()
                    || (!m.items[i].children.is_empty() && is_key_pressed(KeyCode::Right))
            })
        });
        if let Some(i) = selected {
            if i == 0 && !m.parents.is_empty() {
                m.back();
            } else if m.items[i].children.is_empty() {
                return Some(Answer::Item(m.items[i].id));
            } else {
                m.open_child(i);
            }
        }
        return None;
    }
    let sub_rect = sub_geo.as_ref().map(|(_, c, sx, sy)| [*sx, *sy, c.w, c.h]);

    if let Some(i) = hov_main {
        m.key = Some(i);
        m.sub = (!m.items[i].children.is_empty()).then_some(i);
    }
    if let Some(i) = clk_main {
        if m.items[i].children.is_empty() {
            return Some(Answer::Item(m.items[i].id));
        }
        m.sub = Some(i);
    }
    if let (Some(k), Some((i, ..))) = (clk_sub, &sub_geo) {
        return Some(Answer::Item(m.items[*i].children[k].id));
    }

    if is_key_pressed(KeyCode::Down) {
        m.key = step(&m.items, m.key, 1);
    }
    if is_key_pressed(KeyCode::Up) {
        m.key = step(&m.items, m.key, -1);
    }
    if let Some(i) = m.key {
        let has_children = !m.items[i].children.is_empty();
        if has_children && is_key_pressed(KeyCode::Right) {
            m.sub = Some(i);
        }
        if enter_pressed() {
            if has_children {
                m.sub = Some(i);
            } else {
                return Some(Answer::Item(m.items[i].id));
            }
        }
    }

    // Menus with a menu bar: a press on the bar belongs to the bar (hover already switched
    // the menu), so it must not count as an outside click.
    let on_bar = m
        .hops
        .first()
        .is_some_and(|(_, r)| mouse.y >= r[1] && mouse.y < r[1] + r[3]);
    let outside = !inside(mouse, main_rect) && !sub_rect.is_some_and(|r| inside(mouse, r));
    if esc || (ui.pressed && outside && !on_bar) {
        return Some(Answer::Cancel);
    }
    None
}
