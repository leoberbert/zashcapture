//! The editor window: menu bar, toolbar, tab strip, drawing palette, status bar and the open
//! documents (one [`Editor`] per tab). Menus are native popups built from `editor_menus`;
//! every action funnels through [`Cmd`], whether it comes from a menu, a button or a shortcut.

use crate::editor::{Editor, Tool, ToolState, PALETTE};
use crate::editor_dialogs::{
    AdjustDlg, Browse, CanvasDlg, CaptionDlg, Dialog, EdgeDlg, Env, ExpandDlg, JoinDlg, JoinReq,
    JoinSrc, JpegDlg, NewDlg, Out, ResizeDlg, RotateDlg, SelSizeDlg, SharpenBlurDlg,
    TransparentDlg,
};
use crate::editor_icons::{self, TbIcon};
use crate::editor_menus::{self as menus, Cmd, MenuState, ALT, CTRL, SHIFT};
use crate::fx;
use crate::img::Shot;
use crate::modal::{Answer, FileReq, Modal, Pick as FileKind, IMAGE_EXTS};
use crate::output::Pick as Target;
use crate::selection::SelShape;
use crate::settings::{Action, Dest, Settings};
use crate::textstyle;
use crate::ui::{rgb, Icon, Ui};
use crate::win::{self, MenuItem};
use macroquad::prelude::*;
use std::path::PathBuf;

pub enum WorkspaceExit {
    None,
    /// All tabs closed, or File > Close.
    Close,
    /// A Capture menu item was chosen: the host hides the window and runs the action.
    Capture(Action),
    OpenSettings,
    /// The 'send to destination' button of a preview tab: carries the flattened picture; the tab is closed.
    SendToDestination(Shot),
}

/// Editor tools that can be started without an open document.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkspaceTool {
    ConvertPdf,
    JoinImages,
    OpenFile,
}

/// What an in-window modal was opened for; carries whatever its answer needs.
enum WsTag {
    /// Menu-bar header, dropdown or palette list: the answer runs a command.
    Menu,
    /// Help, About and colour count: no answer.
    Message,
    Open,
    SaveAs {
        tab: usize,
        selection: bool,
    },
    /// Untitled tabs still to save, in order; `saved` counts those already saved.
    SaveAll {
        rest: Vec<usize>,
        saved: usize,
    },
    PdfPick,
    PdfOut(Vec<Shot>),
    Print {
        shot: Shot,
        names: Vec<String>,
    },
    SendFile(Shot),
    /// Modified tabs still to confirm (`asks`), tabs to close (`all`), and whether to exit.
    Discard {
        all: Vec<usize>,
        asks: Vec<usize>,
        exit: bool,
    },
    Browse(Browse),
}

const MENU_H: f32 = 26.0;
const TOOLBAR_H: f32 = 58.0;
const TAB_H: f32 = 28.0;
const PALETTE_H: f32 = 46.0;
const STATUS_H: f32 = 26.0;
const MAX_RECENT: usize = 10;

fn palette_height(width: f32) -> f32 {
    if width < 740.0 {
        82.0
    } else {
        PALETTE_H
    }
}

/// Keep the original string borrowed unless it actually needs shortening.
fn elide<'a>(ui: &Ui, text: &'a str, width: f32, size: f32) -> std::borrow::Cow<'a, str> {
    if ui.text_width(text, size) <= width {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut shortened = text.to_string();
    while !shortened.is_empty() {
        shortened.pop();
        shortened.push('…');
        if ui.text_width(&shortened, size) <= width {
            return std::borrow::Cow::Owned(shortened);
        }
        shortened.pop();
    }
    std::borrow::Cow::Borrowed("")
}

// ---------------------------------------------------------------------- pure helpers

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CloseKind {
    This,
    Others,
    Left,
    Right,
    All,
}

/// Indices closed by a Tabs-menu command, ascending.
pub fn close_targets(kind: CloseKind, len: usize, active: usize) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    let a = active.min(len - 1);
    match kind {
        CloseKind::This => vec![a],
        CloseKind::Others => (0..len).filter(|i| *i != a).collect(),
        CloseKind::Left => (0..a).collect(),
        CloseKind::Right => (a + 1..len).collect(),
        CloseKind::All => (0..len).collect(),
    }
}

/// Active index after removing `removed` (ascending, may include the active tab) from `len` tabs.
pub fn active_after_close(active: usize, len: usize, removed: &[usize]) -> usize {
    let left = len - removed.len().min(len);
    if left == 0 {
        return 0;
    }
    let before = removed.iter().filter(|i| **i < active).count();
    (active - before.min(active)).min(left - 1)
}

/// Most-recently-used list of file paths, newest first, no duplicates (case-insensitive).
pub fn push_recent(list: &mut Vec<String>, path: &str) {
    list.retain(|p| !p.eq_ignore_ascii_case(path));
    list.insert(0, path.to_string());
    list.truncate(MAX_RECENT);
}

/// Width of each tab and the scroll offset that keeps the active tab visible.
pub fn tab_layout(n: usize, active: usize, avail: f32) -> (f32, f32) {
    if n == 0 {
        return (0.0, 0.0);
    }
    let tw = (avail / n as f32).clamp(64.0, 190.0);
    let total = tw * n as f32;
    let scroll = if total > avail {
        ((active as f32 + 1.0) * tw - avail).clamp(0.0, total - avail)
    } else {
        0.0
    };
    (tw, scroll)
}

/// Size of the canvas that joining pictures of the given sizes produces (`None` for no pictures).
pub fn join_size(dims: &[(u32, u32)], horizontal: bool, gap: u32) -> Option<(u64, u64)> {
    if dims.is_empty() {
        return None;
    }
    let main: u64 = dims
        .iter()
        .map(|d| if horizontal { d.0 } else { d.1 } as u64)
        .sum::<u64>()
        + gap as u64 * (dims.len() as u64 - 1);
    let cross: u64 = dims
        .iter()
        .map(|d| if horizontal { d.1 } else { d.0 } as u64)
        .max()
        .unwrap_or(0);
    Some(if horizontal {
        (main, cross)
    } else {
        (cross, main)
    })
}

/// All keyboard shortcuts of the menus, two per line so the message box stays short.
pub fn help_text() -> String {
    fn walk(items: &[MenuItem], out: &mut Vec<String>) {
        for i in items {
            if let Some((label, key)) = i.label.split_once('\t') {
                // 2..9 are summarised by the 1 entry
                if !(label.ends_with('%') && label != "100%") {
                    out.push(format!("{key}  {label}"));
                }
            }
            walk(&i.children, out);
        }
    }
    let state = MenuState {
        has_doc: true,
        ..Default::default()
    };
    let mut lines = Vec::new();
    for (idx, title) in menus::MENU_TITLES.iter().enumerate() {
        let mut v = Vec::new();
        walk(&menus::menu(idx, &state), &mut v);
        if idx != 1 && !v.is_empty() {
            lines.push(format!("\n[{title}]"));
            for pair in v.chunks(2) {
                lines.push(pair.join("        "));
            }
        }
    }
    lines.push("\n[Geral]".into());
    lines.push("2 .. 9  zoom de 200% a 900%        Esc  cancelar / fechar o editor".into());
    lines.push("Enter  confirmar o trecho colado        Ctrl+Tab  próxima aba".into());
    lines.push("Espaço ou botão do meio  arrastar a imagem".into());
    lines.join("\n")
}

// ---------------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drop {
    Shape,
    Zoom,
    Paint,
    Tabs,
    Menus,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Cmd(Cmd),
    Menu(usize),
    Drop(Drop, f32, f32),
    Tab(usize),
    CloseTab(usize),
    SetTool(Tool),
    Color([u8; 3]),
    ClosePopover,
}

#[derive(Clone, Copy, Debug)]
enum Popover {
    Colors { x: f32, y: f32 },
}

pub struct Workspace {
    tabs: Vec<Editor>,
    active: usize,
    ts: ToolState,
    dialog: Option<Dialog>,
    modal: Option<Modal<WsTag>>,
    popover: Option<Popover>,
    pending_label: Option<String>,
    pending_id: Option<u64>,
    pending_wait: bool,
    dither: bool,
    next_id: u64,
    counter: u32,
    armed: bool,
    toasts: Vec<(String, bool)>,
    new_recent: Vec<String>,
    title_x: Vec<(f32, f32)>,
    last_title: String,
    /// Copy or cut asked by Ctrl+C / Ctrl+X, waiting for the key to be released.
    clip_key: Option<(Cmd, f64)>,
    clip: (f64, bool),
    tip: Option<(u64, f64)>,
    tip_text: Option<(String, Vec2)>,
    tip_seen: bool,
}

impl Workspace {
    pub fn new(settings: &Settings) -> Self {
        Workspace {
            tabs: Vec::new(),
            active: 0,
            ts: ToolState::new(settings),
            dialog: None,
            modal: None,
            popover: None,
            pending_label: None,
            pending_id: None,
            pending_wait: false,
            dither: false,
            next_id: 1,
            counter: 0,
            armed: false,
            toasts: Vec::new(),
            new_recent: Vec::new(),
            title_x: Vec::new(),
            last_title: String::new(),
            clip_key: None,
            clip: (-10.0, false),
            tip: None,
            tip_text: None,
            tip_seen: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Open a picture in a new tab and make it the active one.
    pub fn add(&mut self, shot: Shot, path: Option<PathBuf>, title: &str, _settings: &Settings) {
        self.counter += 1;
        let title = if title.trim().is_empty() {
            format!("Imagem {}", self.counter)
        } else {
            title.to_string()
        };
        if let Some(p) = &path {
            self.new_recent.push(p.to_string_lossy().into_owned());
        }
        let mut ed = Editor::new(shot, path, title);
        ed.id = self.next_id;
        self.next_id += 1;
        if self.pending_wait {
            self.pending_id = Some(ed.id);
            self.pending_wait = false;
        }
        self.tabs.push(ed);
        self.active = self.tabs.len() - 1;
        self.armed = true;
        self.ts.tool = if self.ts.draw_open {
            self.ts.tool
        } else {
            Tool::Marquee
        };
    }

    /// Show an extra 'Enviar: <label>' button while the most recently added tab is active.
    pub fn set_pending_destination(&mut self, label: Option<String>) {
        match label {
            Some(l) => {
                self.pending_id = self.tabs.last().map(|e| e.id);
                self.pending_wait = self.pending_id.is_none();
                self.pending_label = Some(l);
            }
            None => {
                self.pending_wait = false;
                self.pending_id = None;
                self.pending_label = None;
            }
        }
    }

    /// Start one of the editor's document-independent tools (same flow as the matching menu item).
    pub fn run_tool(&mut self, tool: WorkspaceTool, settings: &Settings) {
        self.armed = true;
        match tool {
            WorkspaceTool::OpenFile => self.cmd_open(settings),
            WorkspaceTool::ConvertPdf => self.cmd_convert_pdf(settings),
            WorkspaceTool::JoinImages => self.cmd_join_dialog(),
        }
    }

    /// True when the host should leave the editor: something was opened (or a tool started),
    /// every tab is gone and no dialog is pending.
    pub fn wants_close(&self) -> bool {
        self.armed && self.tabs.is_empty() && self.dialog.is_none() && self.modal.is_none()
    }

    #[cfg(test)]
    fn arm(&mut self) {
        self.armed = true;
    }

    fn tab_titles(&self) -> Vec<String> {
        self.tabs.iter().map(|e| e.display_title()).collect()
    }

    fn toast(&mut self, msg: impl Into<String>, err: bool) {
        self.toasts.push((msg.into(), err));
    }

    // ------------------------------------------------------------------ tabs

    /// Close the given tabs, asking `confirm` once per modified tab first; nothing is closed if
    /// the user declines any prompt. Returns whether the tabs were closed.
    fn close_tabs(&mut self, targets: &[usize], confirm: &mut dyn FnMut(&Editor) -> bool) -> bool {
        let mut targets: Vec<usize> = targets
            .iter()
            .copied()
            .filter(|i| *i < self.tabs.len())
            .collect();
        targets.sort_unstable();
        targets.dedup();
        if targets.is_empty() {
            return false;
        }
        if !targets
            .iter()
            .all(|i| !self.tabs[*i].dirty || confirm(&self.tabs[*i]))
        {
            return false;
        }
        let len = self.tabs.len();
        let new_active = active_after_close(self.active, len, &targets);
        for i in targets.iter().rev() {
            self.tabs.remove(*i);
        }
        self.active = new_active;
        if let Some(id) = self.pending_id {
            if !self.tabs.iter().any(|e| e.id == id) {
                self.pending_id = None;
                self.pending_label = None;
            }
        }
        true
    }

    fn close_kind(&mut self, kind: CloseKind, exit: bool) -> Option<WorkspaceExit> {
        let t = close_targets(kind, self.tabs.len(), self.active);
        self.request_close(&t, exit)
    }

    /// Close the given tabs. Modified ones are confirmed one at a time in a modal; nothing
    /// closes if the user declines any of them. `exit` leaves the editor once they are gone.
    fn request_close(&mut self, targets: &[usize], exit: bool) -> Option<WorkspaceExit> {
        let mut all: Vec<usize> = targets
            .iter()
            .copied()
            .filter(|i| *i < self.tabs.len())
            .collect();
        all.sort_unstable();
        all.dedup();
        let asks: Vec<usize> = all
            .iter()
            .copied()
            .filter(|i| self.tabs[*i].dirty)
            .collect();
        if asks.is_empty() {
            return self.finish_close(&all, exit);
        }
        self.ask_discard(all, asks, exit);
        None
    }

    fn finish_close(&mut self, all: &[usize], exit: bool) -> Option<WorkspaceExit> {
        let closed = all.is_empty() || self.close_tabs(all, &mut |_| true);
        if exit && closed {
            self.armed = false;
            return Some(WorkspaceExit::Close);
        }
        None
    }

    fn ask_discard(&mut self, all: Vec<usize>, asks: Vec<usize>, exit: bool) {
        let name = self.tabs[asks[0]].display_title();
        let text = format!("\"{name}\" foi modificada e não foi salva.\n\nFechar sem salvar?");
        self.modal = Some(Modal::message(
            WsTag::Discard { all, asks, exit },
            "ZashCapture",
            &text,
            true,
        ));
    }

    fn ed(&mut self) -> Option<&mut Editor> {
        self.tabs.get_mut(self.active)
    }

    // ------------------------------------------------------------------ menu state

    fn menu_state(&mut self, st: &Settings, now: f64) -> MenuState {
        self.clip = (now, win::clipboard_has_image());
        let mut m = MenuState {
            clipboard_image: self.clip.1,
            tab_count: self.tabs.len(),
            active_tab: self.active,
            tab_titles: self.tab_titles(),
            recent: st.recent_files.clone(),
            external_editors: st.external_editors.iter().map(|(n, _)| n.clone()).collect(),
            dither: self.dither,
            delay_secs: st.delay_secs,
            include_cursor: st.include_cursor,
            also_clipboard: st.also_clipboard,
            auto_caption: st.auto_caption,
            auto_edge: st.auto_edge,
            hotkeys: st.hotkeys.clone(),
            ..Default::default()
        };
        if let Some(e) = self.tabs.get(self.active) {
            m.has_doc = true;
            m.has_selection = e.has_selection();
            m.can_invert = e.can_invert();
            m.can_undo = e.can_undo();
            m.can_redo = e.can_redo();
            m.floating = e.has_floating();
            m.has_path = e.path.is_some();
        }
        m
    }

    // ------------------------------------------------------------------ frame

    pub fn frame(&mut self, ui: &mut Ui, st: &mut Settings, hwnd: isize) -> WorkspaceExit {
        let size = ui.size();
        let t = ui.theme;
        let font = ui.font.clone();
        for (m, e) in self.toasts.drain(..) {
            ui.toast(m, e);
        }
        for p in self.new_recent.drain(..) {
            push_recent(&mut st.recent_files, &p);
        }
        if ui.time - self.clip.0 > 0.7 {
            self.clip = (ui.time, win::clipboard_has_image());
        }
        let modal = self.dialog.is_some() || self.modal.is_some();
        let popover = self.popover.is_some();
        let palette_h = if self.ts.draw_open && !self.tabs.is_empty() {
            palette_height(size.x)
        } else {
            0.0
        };
        let top = MENU_H + TOOLBAR_H + TAB_H + palette_h;
        let canvas = Rect::new(0.0, top, size.x, (size.y - top - STATUS_H).max(10.0));
        let mut acts: Vec<Act> = Vec::new();

        // ---- document area first; the bars are drawn over it
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        // floating text-style panel: shown for the text tool and for a selected text annotation
        let text_target = self.tabs.get(self.active).and_then(|e| e.text_target());
        let panel_on = self.ts.draw_open
            && !self.tabs.is_empty()
            && (self.ts.tool == Tool::Text
                || (self.ts.tool == Tool::Select && text_target.is_some()));
        let over_panel = panel_on
            && (self.ts.text_panel.dragging()
                || textstyle::rect(&self.ts.text_panel, canvas).contains(ui.mouse));
        if let Some(e) = self.tabs.get_mut(self.active) {
            let draw_tools = self.ts.draw_open;
            if !draw_tools && self.ts.tool != Tool::Marquee {
                self.ts.tool = Tool::Marquee;
            }
            let was_consumed = ui.consumed;
            ui.consumed |= over_panel;
            e.canvas_frame(ui, &mut self.ts, canvas, !modal && !popover);
            ui.consumed = was_consumed;
        } else {
            ui.rect(canvas.x, canvas.y, canvas.w, canvas.h, t.bg);
            let stacked = canvas.w < 560.0;
            let content_h = if stacked { 270.0 } else { 190.0 };
            let y = canvas.y + ((canvas.h - content_h) / 2.0).max(12.0);
            let cx = canvas.x + canvas.w / 2.0;
            ui.icon(Icon::Crop, cx, y + 18.0, 32.0, t.accent, false);
            ui.text_c("Pronto para editar", cx, y + 60.0, 22.0, t.text);
            ui.text_c(
                "Abra, cole ou capture uma imagem.",
                cx,
                y + 88.0,
                13.0,
                t.dim,
            );
            let bw = if stacked {
                (canvas.w - 32.0).min(300.0)
            } else {
                144.0
            };
            let consumed = ui.consumed;
            ui.consumed |= modal || popover;
            for (i, (label, action)) in [
                ("Abrir imagem", Act::Cmd(Cmd::Open)),
                ("Colar imagem", Act::Cmd(Cmd::ImportClipboard)),
                ("Capturar...", Act::Menu(1)),
            ]
            .into_iter()
            .enumerate()
            {
                let bx = if stacked {
                    cx - bw / 2.0
                } else {
                    cx - 224.0 + i as f32 * 152.0
                };
                let by = y + 116.0 + if stacked { i as f32 * 44.0 } else { 0.0 };
                if ui.button(bx, by, bw, 36.0, label, i == 0) {
                    acts.push(action);
                }
            }
            ui.consumed = consumed;
            let hint = "Ctrl+O para abrir · Ctrl+V para colar";
            let hint = elide(ui, hint, canvas.w - 24.0, 11.5);
            ui.text_c(
                &hint,
                cx,
                y + if stacked { 258.0 } else { 176.0 },
                11.5,
                t.dim,
            );
        }

        // ---- bars
        if modal || popover {
            ui.consumed = true;
        }
        self.draw_menu_bar(ui, size.x, &mut acts);
        self.draw_toolbar(ui, st, size.x, &mut acts);
        self.draw_tab_strip(ui, size.x, &mut acts);
        if palette_h > 0.0 {
            self.draw_palette(ui, MENU_H + TOOLBAR_H + TAB_H, size.x, &mut acts);
        }
        if panel_on {
            let (cur, color) = text_target.unwrap_or((self.ts.text, self.ts.color));
            let (new, pick) = textstyle::show(ui, &mut self.ts.text_panel, canvas, &cur, color);
            if let Some(n) = new {
                self.ts.text = n;
                if text_target.is_some() {
                    if let Some(e) = self.tabs.get_mut(self.active) {
                        e.apply_text_style(n);
                    }
                }
            }
            if let Some(p) = pick {
                self.popover = Some(Popover::Colors { x: p.x, y: p.y });
            }
        }
        self.draw_status(ui, size);
        ui.consumed = false;

        // ---- popovers and dialogs
        if let Some(Popover::Colors { x, y }) = self.popover {
            if !modal {
                self.draw_color_popover(ui, x, y, &mut acts);
            }
        }
        if modal {
            ui.consumed = self.modal.is_some();
            self.run_dialog(ui, st, font.as_ref());
            ui.consumed = false;
        }
        let modal_exit = self.run_modal(ui, st, hwnd, font.as_ref());
        self.draw_tip(ui);

        // ---- keyboard
        if !modal && !popover {
            if let Some(a) = self.keyboard(ui) {
                acts.push(a);
            }
        } else if popover && is_key_pressed(KeyCode::Escape) {
            acts.push(Act::ClosePopover);
        }

        // ---- title
        let title = match self.tabs.get(self.active) {
            Some(e) => format!(
                "{}{} — ZashCapture Editor",
                e.display_title(),
                if e.dirty { " *" } else { "" }
            ),
            None => "ZashCapture — Editor".to_string(),
        };
        if title != self.last_title {
            win::set_title(hwnd, &title);
            self.last_title = title;
        }

        // ---- run what was requested
        let mut exit = modal_exit;
        if matches!(exit, WorkspaceExit::None) {
            for a in acts {
                if let Some(e) = self.handle(a, ui, st) {
                    exit = e;
                    break;
                }
            }
        }
        if matches!(exit, WorkspaceExit::None) && self.wants_close() {
            self.armed = false;
            exit = WorkspaceExit::Close;
        }
        exit
    }

    fn run_dialog(&mut self, ui: &mut Ui, st: &mut Settings, font: Option<&Font>) {
        let Some(mut d) = self.dialog.take() else {
            return;
        };
        let paint = self.ts.color;
        let out = {
            let env = Env { font, paint };
            d.show(ui, &env)
        };
        match out {
            Out::Keep => self.dialog = Some(d),
            Out::Cancel => {
                ui.focus = None;
                if let Some(e) = self.ed() {
                    e.clear_preview();
                }
            }
            Out::Preview(s) => {
                if let Some(e) = self.ed() {
                    e.set_preview(Some(s));
                }
                self.dialog = Some(d);
            }
            Out::Apply(s) => {
                ui.focus = None;
                if let Some(e) = self.ed() {
                    e.clear_preview();
                    e.apply_result(s);
                }
            }
            Out::NewDoc(s) => {
                ui.focus = None;
                self.add(s, None, "Novo", st);
            }
            Out::Save {
                path,
                quality,
                selection,
            } => {
                ui.focus = None;
                self.do_save(self.active, path, Some(quality), selection, st, font);
            }
            Out::Join(req) => {
                ui.focus = None;
                self.do_join(req, st, font);
            }
            Out::Selection(r) => {
                ui.focus = None;
                if let Some(e) = self.ed() {
                    e.commit_floating(font);
                    e.set_selection(SelShape::Rect, r);
                }
            }
            Out::Browse(b) => {
                self.dialog = Some(d);
                self.ask_browse(b, st);
            }
        }
    }

    // ------------------------------------------------------------------ in-window modal

    /// Draw the in-window modal on top of the editor and act on its answer.
    fn run_modal(
        &mut self,
        ui: &mut Ui,
        st: &mut Settings,
        hwnd: isize,
        font: Option<&Font>,
    ) -> WorkspaceExit {
        let Some(mut m) = self.modal.take() else {
            return WorkspaceExit::None;
        };
        let scrim = !matches!(m.tag, WsTag::Menu);
        let focused = win::is_foreground(hwnd);
        match m.frame(ui, focused, scrim) {
            None => {
                self.modal = Some(m);
                WorkspaceExit::None
            }
            Some(answer) => self
                .answer(m.tag, answer, ui, st, font)
                .unwrap_or(WorkspaceExit::None),
        }
    }

    /// Act on the answer to an in-window modal; `tag` says what the modal was opened for.
    fn answer(
        &mut self,
        tag: WsTag,
        answer: Answer,
        ui: &mut Ui,
        st: &mut Settings,
        font: Option<&Font>,
    ) -> Option<WorkspaceExit> {
        match (tag, answer) {
            (WsTag::Menu, Answer::Hop(j)) => self.open_menu(j, ui, st),
            (WsTag::Menu, Answer::Item(id)) => {
                return Cmd::from_id(id).and_then(|c| self.exec(c, ui, st));
            }
            (WsTag::Open, Answer::Paths(paths)) => {
                for p in paths {
                    self.open_path(p, st);
                }
            }
            (WsTag::SaveAs { tab, selection }, Answer::Paths(mut paths)) => {
                if let Some(p) = paths.pop() {
                    self.save_picked(tab, p, selection, st);
                }
            }
            (
                WsTag::SaveAll {
                    mut rest,
                    mut saved,
                },
                answer,
            ) => {
                let tab = rest.remove(0);
                if let Answer::Paths(mut paths) = answer {
                    if let Some(p) = paths.pop() {
                        self.do_save(tab, p, None, false, st, font);
                        saved += 1;
                    }
                }
                self.ask_save_all(rest, saved, st);
            }
            (WsTag::PdfPick, Answer::Paths(files)) => self.pdf_picked(&files, st),
            (WsTag::PdfOut(shots), Answer::Paths(mut paths)) => {
                if let Some(out) = paths.pop() {
                    self.pdf_write(&shots, out, st);
                }
            }
            (WsTag::Print { shot, names }, Answer::Index(i)) => {
                if let Some(name) = names.get(i) {
                    self.deliver(
                        Dest::Printer,
                        &shot,
                        st,
                        Some(Target::Printer(name.clone())),
                    );
                }
            }
            (WsTag::SendFile(shot), Answer::Paths(mut paths)) => {
                if let Some(p) = paths.pop() {
                    self.deliver(Dest::FileDialog, &shot, st, Some(Target::Path(p)));
                }
            }
            (WsTag::Discard { all, asks, exit }, Answer::Ok) => {
                if asks.len() == 1 {
                    return self.finish_close(&all, exit);
                }
                self.ask_discard(all, asks[1..].to_vec(), exit);
            }
            (WsTag::Browse(Browse::Watermark), Answer::Paths(mut paths)) => {
                if let Some(p) = paths.pop() {
                    let res = match &mut self.dialog {
                        Some(Dialog::Edge(d)) => d.set_watermark_image(p),
                        _ => return None,
                    };
                    if let Err(m) = res {
                        self.toast(format!("Não foi possível abrir a imagem: {m}"), true);
                    }
                }
            }
            (WsTag::Browse(Browse::JoinAdd), Answer::Paths(paths)) => {
                if let Some(Dialog::Join(d)) = &mut self.dialog {
                    for p in paths {
                        d.add_file(p);
                    }
                }
            }
            _ => {}
        }
        None
    }

    fn open_message(&mut self, title: &str, text: &str) {
        self.modal = Some(Modal::message(WsTag::Message, title, text, false));
    }

    fn ask_browse(&mut self, b: Browse, st: &Settings) {
        let (title, pick) = match b {
            Browse::Watermark => ("Escolher imagem", FileKind::File),
            Browse::JoinAdd => ("Escolha as imagens", FileKind::Files),
        };
        let req = FileReq {
            title: title.into(),
            pick,
            dir: PathBuf::from(&st.save_dir),
            name: String::new(),
            exts: IMAGE_EXTS,
        };
        self.modal = Some(Modal::files(WsTag::Browse(b), req));
    }

    fn deliver(&mut self, dest: Dest, shot: &Shot, st: &Settings, pick: Option<Target>) {
        match crate::output::deliver(dest, shot, st, pick) {
            Ok(m) => self.toast(m, false),
            Err(m) => self.toast(m, true),
        }
    }

    // ------------------------------------------------------------------ keyboard

    fn keyboard(&mut self, ui: &Ui) -> Option<Act> {
        let typing = ui.focus.is_some()
            || self
                .tabs
                .get(self.active)
                .map(|e| e.is_typing())
                .unwrap_or(false);
        if typing {
            self.clip_key = None;
            return None;
        }
        // Macroquad's built-in UI writes an empty string to the clipboard on every frame in
        // which Ctrl and C or X are held, replacing a picture copied at the first frame. So
        // copy and cut run once the key is up, after its last write.
        if let Some((cmd, since)) = self.clip_key {
            if !(is_key_down(KeyCode::C) || is_key_down(KeyCode::X)) || ui.time - since > 2.0 {
                self.clip_key = None;
                return Some(Act::Cmd(cmd));
            }
            return None;
        }
        let down = |a: KeyCode, b: KeyCode| is_key_down(a) || is_key_down(b);
        let mut mods = 0u8;
        if down(KeyCode::LeftControl, KeyCode::RightControl) {
            mods |= CTRL;
        }
        if down(KeyCode::LeftShift, KeyCode::RightShift) {
            mods |= SHIFT;
        }
        if down(KeyCode::LeftAlt, KeyCode::RightAlt) {
            mods |= ALT;
        }
        if is_key_pressed(KeyCode::Tab) && mods & CTRL != 0 && self.tabs.len() > 1 {
            let n = self.tabs.len();
            let to = if mods & SHIFT != 0 {
                (self.active + n - 1) % n
            } else {
                (self.active + 1) % n
            };
            return Some(Act::Tab(to));
        }
        let pressed: Vec<KeyCode> = menus::SHORTCUTS
            .iter()
            .map(|(_, k, _)| *k)
            .filter(|k| is_key_pressed(*k))
            .collect();
        if let Some(c) = menus::match_shortcut(&pressed, mods) {
            if matches!(c, Cmd::Copy | Cmd::Cut)
                && (is_key_down(KeyCode::C) || is_key_down(KeyCode::X))
            {
                self.clip_key = Some((c, ui.time));
                return None;
            }
            return Some(Act::Cmd(c));
        }
        if self.ts.draw_open && mods == 0 {
            for (k, tool) in [
                (KeyCode::V, Tool::Select),
                (KeyCode::P, Tool::Pen),
                (KeyCode::L, Tool::Line),
                (KeyCode::A, Tool::Arrow),
                (KeyCode::R, Tool::Rect),
                (KeyCode::E, Tool::Ellipse),
                (KeyCode::H, Tool::Highlight),
                (KeyCode::N, Tool::Number),
                (KeyCode::M, Tool::Mosaic),
            ] {
                if is_key_pressed(k) {
                    return Some(Act::SetTool(tool));
                }
            }
        }
        if is_key_pressed(KeyCode::Escape) && !self.tabs.is_empty() {
            let cancelled = self
                .tabs
                .get_mut(self.active)
                .map(|e| e.cancel())
                .unwrap_or(false);
            if cancelled {
                return None;
            }
            if self.ts.draw_open {
                return Some(Act::Cmd(Cmd::Draw));
            }
            return Some(Act::Cmd(Cmd::Close));
        }
        None
    }

    // ------------------------------------------------------------------ drawing: menu bar

    fn draw_menu_bar(&mut self, ui: &mut Ui, w: f32, acts: &mut Vec<Act>) {
        let t = ui.theme;
        ui.rect(0.0, 0.0, w, MENU_H, t.panel);
        let mut x = 6.0;
        let titles_w: f32 = menus::MENU_TITLES
            .iter()
            .map(|title| ui.text_width(title, 13.0) + 20.0)
            .sum();
        self.title_x.clear();
        if titles_w + 70.0 > w {
            if ui.button(6.0, 2.0, 78.0, MENU_H - 4.0, "Menu", false) {
                acts.push(Act::Drop(Drop::Menus, 6.0, MENU_H));
            }
            self.title_x.resize(menus::MENU_TITLES.len(), (6.0, 0.0));
            x = 90.0;
        } else {
            for (i, title) in menus::MENU_TITLES.iter().enumerate() {
                let tw = ui.text_width(title, 13.0) + 20.0;
                if ui.hovered(x, 1.0, tw, MENU_H - 2.0) {
                    ui.round_rect(x, 2.0, tw, MENU_H - 4.0, 4.0, t.hover);
                    if ui.pressed {
                        acts.push(Act::Menu(i));
                    }
                }
                ui.text(title, x + 10.0, MENU_H / 2.0, 13.0, t.text);
                self.title_x.push((x, tw));
                x += tw;
            }
        }
        // undo / redo arrows at the right edge
        let (can_undo, can_redo) = self
            .tabs
            .get(self.active)
            .map(|e| (e.can_undo(), e.can_redo()))
            .unwrap_or((false, false));
        for (k, (icon, cmd, on, tip)) in [
            (Icon::Redo, Cmd::Redo, can_redo, "Refazer (Ctrl+Y)"),
            (Icon::Undo, Cmd::Undo, can_undo, "Desfazer (Ctrl+Z)"),
        ]
        .into_iter()
        .enumerate()
        {
            let bx = w - 30.0 - k as f32 * 28.0;
            if bx < x + 4.0 {
                continue;
            }
            let hov = on && ui.hovered(bx, 2.0, 24.0, MENU_H - 4.0);
            if hov {
                ui.round_rect(bx, 2.0, 24.0, MENU_H - 4.0, 4.0, t.hover);
                if ui.pressed {
                    acts.push(Act::Cmd(cmd));
                }
                self.hover_tip(ui, 100 + k as u64, tip, bx, MENU_H);
            }
            let c = if on {
                t.text
            } else {
                Color { a: 0.35, ..t.dim }
            };
            ui.icon(icon, bx + 12.0, MENU_H / 2.0, 14.0, c, false);
        }
    }

    // ------------------------------------------------------------------ drawing: toolbar

    fn draw_toolbar(&mut self, ui: &mut Ui, _st: &Settings, w: f32, acts: &mut Vec<Act>) {
        let t = ui.theme;
        ui.rect(0.0, MENU_H, w, TOOLBAR_H, t.panel);
        ui.rect(0.0, MENU_H, w, 1.0, t.border);
        let (has_doc, has_sel, floating, zoom) = match self.tabs.get(self.active) {
            Some(e) => (true, e.has_selection(), e.has_floating(), e.zoom_percent()),
            None => (false, false, false, 100),
        };
        let pending_here = self
            .tabs
            .get(self.active)
            .is_some_and(|e| self.pending_id == Some(e.id));
        let pending_label = self
            .pending_label
            .as_ref()
            .filter(|_| pending_here)
            .map(|label| format!("Enviar: {label}"));
        let (shape_icon, shape_label) = match self.ts.shape {
            SelShape::Rect => (Icon::Rect, "Retângulo"),
            SelShape::Ellipse => (Icon::Ellipse, "Elipse"),
            SelShape::Freehand => (Icon::Freehand, "Mão livre"),
        };
        let zoom_label = format!("{zoom}%");
        // The first four actions remain in view before secondary editing tools.
        // Every omitted tool remains available in the menus under Mais.
        let buttons = [
            (
                TbIcon::Base(Icon::Open),
                "Abrir",
                Cmd::Open,
                None,
                true,
                false,
            ),
            (
                TbIcon::Base(Icon::Save),
                "Salvar",
                Cmd::SaveAs,
                None,
                has_doc,
                false,
            ),
            (
                TbIcon::Base(Icon::Copy),
                "Copiar",
                Cmd::Copy,
                None,
                has_doc,
                false,
            ),
            (
                TbIcon::Zoom,
                zoom_label.as_str(),
                Cmd::ActualSize,
                Some(Drop::Zoom),
                has_doc,
                false,
            ),
            (
                TbIcon::ZoomOut,
                "Reduzir",
                Cmd::ZoomOut,
                None,
                has_doc,
                false,
            ),
            (TbIcon::ZoomIn, "Ampliar", Cmd::ZoomIn, None, has_doc, false),
            (
                TbIcon::Base(Icon::Pen),
                "Desenhar",
                Cmd::Draw,
                None,
                has_doc,
                self.ts.draw_open,
            ),
            (
                TbIcon::Base(shape_icon),
                shape_label,
                Cmd::SelShape(self.ts.shape.u8_shape()),
                Some(Drop::Shape),
                has_doc,
                has_doc && self.ts.tool == Tool::Marquee,
            ),
            (
                TbIcon::Base(Icon::Crop),
                "Recortar",
                Cmd::Crop,
                None,
                has_sel,
                false,
            ),
            (
                TbIcon::Base(Icon::Resize),
                "Redimens.",
                Cmd::Resize,
                None,
                has_doc,
                false,
            ),
            (TbIcon::Paste, "Colar", Cmd::Paste, None, self.clip.1, false),
            (
                TbIcon::Caption,
                "Legenda",
                Cmd::Caption,
                None,
                has_doc,
                false,
            ),
            (
                TbIcon::Edge,
                "Borda",
                Cmd::EdgeWatermark,
                None,
                has_doc,
                false,
            ),
            (
                TbIcon::Base(Icon::Mosaic),
                "Desfocar",
                Cmd::BlurSelection,
                None,
                has_sel,
                false,
            ),
            (
                TbIcon::Spotlight,
                "Holofote",
                Cmd::Spotlight,
                None,
                has_sel,
                false,
            ),
            (
                TbIcon::Paint(self.ts.color),
                "Pintar",
                Cmd::PaintFill,
                Some(Drop::Paint),
                has_sel,
                false,
            ),
            (
                TbIcon::Cut,
                "Cortar",
                Cmd::Cut,
                None,
                has_sel || floating,
                false,
            ),
            (TbIcon::Print, "Imprimir", Cmd::Print, None, has_doc, false),
        ];
        let close_w = 40.0;
        let pending_w = pending_label.as_ref().map_or(0.0, |label| {
            if w < 600.0 {
                76.0
            } else {
                (ui.text_width(label, 13.0) + 24.0).clamp(100.0, 180.0)
            }
        });
        let right_w = close_w
            + if pending_w > 0.0 {
                pending_w + 8.0
            } else {
                0.0
            };
        let available = (w - 12.0 - right_w - 6.0).max(0.0);
        let mut widths = [0.0; 18];
        let mut labels = [true; 18];
        let gap_before = |cmd| matches!(cmd, Cmd::ActualSize | Cmd::Draw | Cmd::Paste);
        for (i, (_, label, cmd, drop, _, _)) in buttons.iter().enumerate() {
            widths[i] = (ui.text_width(label, 11.5) + 12.0).max(50.0)
                + if drop.is_some() { 14.0 } else { 0.0 }
                + if gap_before(*cmd) { 8.0 } else { 0.0 }
                + 2.0;
        }
        if widths.iter().sum::<f32>() > available {
            for (i, (_, label, cmd, drop, _, _)) in buttons.iter().enumerate() {
                labels[i] = matches!(cmd, Cmd::SaveAs | Cmd::Copy | Cmd::ActualSize | Cmd::Draw);
                let main_w = if labels[i] {
                    (ui.text_width(label, 11.5) + 10.0).max(50.0)
                } else {
                    34.0
                };
                widths[i] = main_w
                    + if drop.is_some() { 14.0 } else { 0.0 }
                    + if gap_before(*cmd) { 8.0 } else { 0.0 }
                    + 2.0;
            }
        }
        let overflow = widths.iter().sum::<f32>() > available;
        let more_w = if overflow { 50.0 } else { 0.0 };
        let limit = 6.0 + (available - more_w).max(0.0);
        let mut x = 6.0;
        let y = MENU_H + 4.0;
        let h = TOOLBAR_H - 8.0;
        for (i, &(icon, label, cmd, drop, on, active)) in buttons.iter().enumerate() {
            if x + widths[i] > limit {
                break;
            }
            if gap_before(cmd) {
                ui.rect(x + 3.0, y + 7.0, 1.0, h - 14.0, t.border);
                x += 8.0;
            }
            let dw = if drop.is_some() { 14.0 } else { 0.0 };
            let main_w = widths[i] - dw - 2.0 - if gap_before(cmd) { 8.0 } else { 0.0 };
            let hov_main = ui.hovered(x, y, main_w, h);
            let drop_on = on || (has_doc && drop.is_some());
            let hov_drop = dw > 0.0 && ui.hovered(x + main_w, y, dw, h);
            let primary = cmd == Cmd::SaveAs && on;
            let bg = if primary {
                t.accent
            } else if active {
                mix(t.panel, t.accent, 0.25)
            } else {
                t.panel
            };
            ui.round_rect(x, y, main_w + dw, h, 5.0, bg);
            if hov_main && on {
                ui.round_rect(
                    x,
                    y,
                    main_w,
                    h,
                    5.0,
                    if primary {
                        mix(t.accent, t.text, 0.12)
                    } else {
                        t.hover
                    },
                );
            }
            if hov_drop && drop_on {
                ui.round_rect(x + main_w, y, dw, h, 5.0, t.hover);
            }
            let c = if !on {
                Color { a: 0.4, ..t.dim }
            } else if primary {
                t.accent_text
            } else {
                t.text
            };
            let icon_y = y + if labels[i] { 16.0 } else { h / 2.0 };
            editor_icons::draw(ui, icon, x + main_w / 2.0, icon_y, 21.0, c);
            if labels[i] {
                ui.text_c(label, x + main_w / 2.0, y + 38.0, 11.5, c);
            }
            if dw > 0.0 {
                editor_icons::draw(
                    ui,
                    TbIcon::Chevron,
                    x + main_w + dw / 2.0,
                    y + h / 2.0,
                    9.0,
                    if drop_on {
                        t.text
                    } else {
                        Color { a: 0.4, ..t.dim }
                    },
                );
            }
            if hov_main && on && ui.pressed {
                acts.push(Act::Cmd(cmd));
            }
            if hov_drop && drop_on && ui.pressed {
                if let Some(d) = drop {
                    acts.push(Act::Drop(d, x, y + h));
                }
            }
            if hov_main || hov_drop {
                let key = menus::shortcut_label(cmd)
                    .map(|key| format!(" ({key})"))
                    .unwrap_or_default();
                let mut text = format!("{}{}", tooltip_name(cmd, label), key);
                if !on
                    && matches!(
                        cmd,
                        Cmd::Crop | Cmd::BlurSelection | Cmd::Spotlight | Cmd::PaintFill | Cmd::Cut
                    )
                {
                    text.push_str(" — selecione uma área");
                }
                self.hover_tip(ui, 200 + i as u64, &text, x, y + h);
            }
            x += main_w + dw + 2.0;
        }
        if overflow {
            let mx = 6.0 + available - more_w;
            if ui.button(mx, y + 7.0, more_w - 2.0, h - 14.0, "Mais", false) {
                acts.push(Act::Drop(Drop::Menus, mx, y + h));
            }
            if ui.hovered(mx, y, more_w, h) {
                self.hover_tip(ui, 299, "Todas as ferramentas e comandos", mx, y + h);
            }
        }
        let rx = w - 6.0 - close_w;
        if ui.icon_button(
            rx,
            y,
            close_w,
            h,
            Icon::Close,
            "Fechar o editor (Alt+X)",
            false,
        ) {
            acts.push(Act::Cmd(Cmd::Close));
        }
        if let Some(label) = pending_label {
            let px = rx - pending_w - 8.0;
            let visible = if w < 600.0 {
                std::borrow::Cow::Borrowed("Enviar")
            } else {
                elide(ui, &label, pending_w - 18.0, 13.0)
            };
            if ui.button(px, y + 7.0, pending_w, h - 14.0, &visible, true) {
                acts.push(Act::Cmd(Cmd::SendPending));
            }
            if ui.hovered(px, y, pending_w, h) {
                self.hover_tip(ui, 300, &label, px, y + h);
            }
        }
    }

    fn hover_tip(&mut self, ui: &Ui, id: u64, text: &str, x: f32, y: f32) {
        self.tip_seen = true;
        match self.tip {
            Some((tid, since)) if tid == id => {
                if ui.time - since > 0.5 {
                    self.tip_text = Some((text.to_string(), vec2(x, y + 6.0)));
                }
            }
            _ => self.tip = Some((id, ui.time)),
        }
    }

    fn draw_tip(&mut self, ui: &Ui) {
        if !self.tip_seen {
            self.tip = None;
        }
        self.tip_seen = false;
        let Some((text, pos)) = self.tip_text.take() else {
            return;
        };
        let size = ui.size();
        let text = elide(ui, &text, size.x - 18.0, 12.0);
        let w = ui.text_width(&text, 12.0) + 14.0;
        let x = pos.x.min(size.x - w - 2.0).max(2.0);
        let y = pos.y.min(size.y - 26.0).max(2.0);
        ui.round_rect(x, y, w, 22.0, 5.0, rgb(10, 12, 18));
        ui.text(&text, x + 7.0, y + 11.0, 12.0, rgb(240, 244, 250));
    }

    // ------------------------------------------------------------------ drawing: tabs

    fn draw_tab_strip(&mut self, ui: &mut Ui, w: f32, acts: &mut Vec<Act>) {
        let t = ui.theme;
        let y = MENU_H + TOOLBAR_H;
        ui.rect(0.0, y, w, TAB_H, t.panel2);
        ui.rect(0.0, y + TAB_H - 1.0, w, 1.0, t.border);
        let plus_w = 30.0;
        let chev_w = 24.0;
        let avail = (w - plus_w - chev_w - 8.0).max(60.0);
        let n = self.tabs.len();
        let (tw, scroll) = tab_layout(n, self.active, avail);
        for i in 0..n {
            let x = 4.0 + i as f32 * tw - scroll;
            if x + tw < 0.0 || x > avail + 4.0 {
                continue;
            }
            let active = i == self.active;
            let (title, dirty) = (self.tabs[i].display_title(), self.tabs[i].dirty);
            let hov = ui.hovered(x, y + 2.0, tw - 2.0, TAB_H - 2.0) && x + tw <= avail + 8.0;
            let bg = if active {
                t.bg
            } else if hov {
                t.hover
            } else {
                t.panel2
            };
            ui.round_rect(x, y + 3.0, tw - 2.0, TAB_H - 3.0, 5.0, bg);
            if active {
                ui.rect(x + 2.0, y + TAB_H - 3.0, tw - 6.0, 2.0, t.accent);
            }
            let mut label = if dirty { format!("{title} *") } else { title };
            while ui.text_width(&label, 12.5) > tw - 34.0 && label.chars().count() > 3 {
                label.pop();
            }
            ui.text(
                &label,
                x + 9.0,
                y + TAB_H / 2.0 + 1.0,
                12.5,
                if active { t.text } else { t.dim },
            );
            let cx = x + tw - 18.0;
            let hov_x = ui.hovered(cx - 3.0, y + 5.0, 18.0, TAB_H - 8.0);
            if hov_x {
                ui.round_rect(cx - 2.0, y + 6.0, 16.0, 16.0, 4.0, t.danger);
            }
            ui.icon(
                Icon::Close,
                cx + 6.0,
                y + TAB_H / 2.0 + 1.0,
                9.0,
                if hov_x { rgb(255, 255, 255) } else { t.dim },
                false,
            );
            if hov && ui.pressed {
                acts.push(if hov_x { Act::CloseTab(i) } else { Act::Tab(i) });
            } else if hov && is_mouse_button_pressed(MouseButton::Middle) {
                acts.push(Act::CloseTab(i));
            }
        }
        let px = (4.0 + n as f32 * tw - scroll).min(avail + 4.0);
        let hov = ui.hovered(px, y + 3.0, plus_w, TAB_H - 4.0);
        if hov {
            ui.round_rect(px, y + 3.0, plus_w, TAB_H - 5.0, 5.0, t.hover);
            if ui.pressed {
                acts.push(Act::Cmd(Cmd::Open));
            }
            self.hover_tip(
                ui,
                400,
                "Abrir imagem em nova aba (Ctrl+O)",
                px,
                y + TAB_H - 4.0,
            );
        }
        editor_icons::draw(
            ui,
            TbIcon::Plus,
            px + plus_w / 2.0,
            y + TAB_H / 2.0 + 1.0,
            14.0,
            t.text,
        );
        let cx = w - chev_w - 2.0;
        let hov = n > 0 && ui.hovered(cx, y + 3.0, chev_w, TAB_H - 5.0);
        if hov {
            ui.round_rect(cx, y + 3.0, chev_w, TAB_H - 5.0, 5.0, t.hover);
            if ui.pressed {
                acts.push(Act::Drop(Drop::Tabs, cx, y + TAB_H));
            }
        }
        editor_icons::draw(
            ui,
            TbIcon::Chevron,
            cx + chev_w / 2.0,
            y + TAB_H / 2.0 + 1.0,
            12.0,
            t.text,
        );
    }

    // ------------------------------------------------------------------ drawing: draw palette

    fn draw_palette(&mut self, ui: &mut Ui, y: f32, w: f32, acts: &mut Vec<Act>) {
        let t = ui.theme;
        let height = palette_height(w);
        ui.rect(0.0, y, w, height, t.panel);
        ui.rect(0.0, y + height - 1.0, w, 1.0, t.border);
        let by = y + 6.0;
        let bw = if height > PALETTE_H {
            ((w - 20.0) / 11.0 - 2.0).min(34.0)
        } else {
            34.0
        };
        let mut x = 10.0;
        let tools = [
            (Tool::Marquee, Icon::Rect, "Selecionar área"),
            (Tool::Select, Icon::Select, "Mover anotação (V)"),
            (Tool::Pen, Icon::Pen, "Caneta (P)"),
            (Tool::Line, Icon::Line, "Linha (L)"),
            (Tool::Arrow, Icon::Arrow, "Seta (A)"),
            (Tool::Rect, Icon::Square, "Retângulo (R)"),
            (Tool::Ellipse, Icon::Ellipse, "Elipse (E)"),
            (Tool::Highlight, Icon::Highlight, "Marca-texto (H)"),
            (Tool::Text, Icon::Text, "Texto"),
            (Tool::Number, Icon::Number, "Numeração (N)"),
            (Tool::Mosaic, Icon::Mosaic, "Pixelar (M)"),
        ];
        for (tool, icon, tip) in tools {
            if ui.icon_button(x, by, bw, bw, icon, tip, self.ts.tool == tool) {
                acts.push(Act::SetTool(tool));
            }
            x += bw + 2.0;
        }
        let color_y = if height > PALETTE_H { y + 42.0 } else { by };
        x = if height > PALETTE_H { 10.0 } else { x + 10.0 };
        let picker_x = x;
        ui.round_rect(
            x,
            color_y + 5.0,
            28.0,
            24.0,
            4.0,
            rgb(self.ts.color[0], self.ts.color[1], self.ts.color[2]),
        );
        ui.frame(x - 1.0, color_y + 4.0, 30.0, 26.0, 1.0, t.border);
        if ui.hovered(x, color_y + 3.0, 30.0, 28.0) {
            self.hover_tip(ui, 500, "Escolher cor da anotação", x, color_y + 32.0);
            if ui.pressed {
                acts.push(Act::Drop(Drop::Paint, x, color_y + 32.0));
            }
        }
        x += 38.0;
        for c in PALETTE {
            if x + 20.0 > w - 122.0 {
                break;
            }
            let hov = ui.hovered(x, color_y + 4.0, 20.0, 26.0);
            ui.round_rect(x, color_y + 6.0, 20.0, 22.0, 5.0, rgb(c[0], c[1], c[2]));
            if self.ts.color == c {
                ui.frame(x - 1.0, color_y + 5.0, 22.0, 24.0, 1.0, t.text);
            }
            if hov && ui.pressed {
                acts.push(Act::Color(c));
            }
            x += 23.0;
        }
        let step_x = (x + 8.0).min(w - 110.0).max(picker_x + 38.0);
        let mut wv = self.ts.width as i32;
        if ui.stepper(step_x, color_y + 4.0, 100.0, &mut wv, 1, 40, 1, " px") {
            self.ts.width = wv as f32;
        }
    }

    fn draw_color_popover(&mut self, ui: &mut Ui, x: f32, y: f32, acts: &mut Vec<Act>) {
        let t = ui.theme;
        let size = ui.size();
        let cols = 8usize;
        let grid = color_grid();
        let rows = grid.len().div_ceil(cols);
        let (w, h) = (cols as f32 * 26.0 + 12.0, rows as f32 * 26.0 + 12.0);
        let px = x.min(size.x - w - 4.0).max(4.0);
        let y = y.min(size.y - h - STATUS_H - 4.0).max(4.0);
        ui.round_rect(px, y, w, h, 8.0, t.panel2);
        ui.frame(px, y, w, h, 0.5, t.border);
        for (i, c) in grid.iter().enumerate() {
            let cx = px + 8.0 + (i % cols) as f32 * 26.0;
            let cy = y + 8.0 + (i / cols) as f32 * 26.0;
            ui.round_rect(cx, cy, 22.0, 22.0, 4.0, rgb(c[0], c[1], c[2]));
            if self.ts.color == *c {
                ui.frame(cx - 1.0, cy - 1.0, 24.0, 24.0, 1.0, t.text);
            }
            if ui.hovered(cx, cy, 22.0, 22.0) && ui.pressed {
                acts.push(Act::Color(*c));
                acts.push(Act::ClosePopover);
                return;
            }
        }
        if ui.pressed && !ui.hovered(px, y, w, h) {
            acts.push(Act::ClosePopover);
        }
    }

    // ------------------------------------------------------------------ drawing: status bar

    fn draw_status(&mut self, ui: &Ui, size: Vec2) {
        let t = ui.theme;
        let y = size.y - STATUS_H;
        ui.rect(0.0, y, size.x, STATUS_H, t.panel);
        ui.rect(0.0, y, size.x, 1.0, t.border);
        let Some(e) = self.tabs.get(self.active) else {
            ui.text(
                "Abra uma imagem ou use o menu Capturar",
                10.0,
                y + STATUS_H / 2.0,
                12.0,
                t.dim,
            );
            return;
        };
        let (w, h) = e.size();
        let mut details = format!(
            "Imagem {} de {}   {} × {} px   Zoom {}%",
            self.active + 1,
            self.tabs.len(),
            w,
            h,
            e.zoom_percent()
        );
        if let Some(sel) = e.selection() {
            details.push_str(&format!("   Seleção {} × {} px", sel.rect.2, sel.rect.3));
        }
        let right = if size.x >= 800.0 {
            e.hover
                .map(|(px, py, c)| format!("({px}, {py})   RGB {} {} {}", c[0], c[1], c[2]))
        } else {
            None
        };
        let right = right
            .as_deref()
            .unwrap_or(if e.dirty { "Modificada" } else { "" });
        let right_w = if right.is_empty() {
            0.0
        } else {
            ui.text_width(right, 12.0) + 18.0
        };
        let left = elide(ui, &details, size.x - right_w - 20.0, 12.0);
        ui.text(&left, 10.0, y + STATUS_H / 2.0, 12.0, t.dim);
        ui.text_r(right, size.x - 10.0, y + STATUS_H / 2.0, 12.0, t.dim);
        if ui.hovered(0.0, y, size.x - right_w, STATUS_H) {
            self.hover_tip(ui, 501, &details, 10.0, y - 30.0);
        }
    }

    // ------------------------------------------------------------------ actions

    fn handle(&mut self, a: Act, ui: &mut Ui, st: &mut Settings) -> Option<WorkspaceExit> {
        match a {
            Act::Cmd(c) => self.exec(c, ui, st),
            Act::Menu(i) => {
                self.open_menu(i, ui, st);
                None
            }
            Act::Drop(d, x, y) => {
                self.dropdown(d, x, y, ui, st);
                None
            }
            Act::Tab(i) => {
                if i < self.tabs.len() {
                    self.active = i;
                }
                None
            }
            Act::CloseTab(i) => self.request_close(&[i], false),
            Act::SetTool(tool) => {
                self.set_tool(tool);
                None
            }
            Act::Color(c) => {
                self.ts.color = c;
                st.editor_color = c;
                if let Some(e) = self.ed() {
                    e.recolor_selected(c);
                }
                None
            }
            Act::ClosePopover => {
                self.popover = None;
                None
            }
        }
    }

    fn set_tool(&mut self, tool: Tool) {
        if let Some(e) = self.tabs.get_mut(self.active) {
            e.finish_text();
        }
        self.ts.tool = tool;
    }

    /// Include the ribbon-only selection commands when the ribbon is compacted.
    fn menu_items(&self, index: usize, state: &MenuState) -> Vec<MenuItem> {
        let mut items = menus::menu(index, state);
        if index == 2 {
            items.push(MenuItem::sep());
            items.push(
                MenuItem::sub(
                    "Forma da seleção",
                    menus::shape_menu(self.ts.shape.u8_shape()),
                )
                .enabled(state.has_doc),
            );
            items.push(
                MenuItem::item(Cmd::PaintFill.id(), "Pintar seleção").enabled(state.has_selection),
            );
        }
        items
    }

    /// Open the menu under a menu-bar header; the other headers switch menus while it is open.
    fn open_menu(&mut self, idx: usize, ui: &Ui, st: &Settings) {
        let Some(&(tx, _)) = self.title_x.get(idx) else {
            return;
        };
        let state = self.menu_state(st, ui.time);
        let items = self.menu_items(idx, &state);
        let hops: Vec<(usize, [f32; 4])> = self
            .title_x
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != idx)
            .map(|(i, (x, w))| (i, [*x, 0.0, *w, MENU_H]))
            .collect();
        self.modal = Some(Modal::menu(WsTag::Menu, items, vec2(tx, MENU_H), hops));
    }

    fn dropdown(&mut self, d: Drop, x: f32, y: f32, ui: &Ui, st: &Settings) {
        match d {
            Drop::Menus => {
                let state = self.menu_state(st, ui.time);
                let items = menus::MENU_TITLES
                    .iter()
                    .enumerate()
                    .map(|(i, title)| MenuItem::sub(title, self.menu_items(i, &state)))
                    .collect();
                self.modal = Some(Modal::menu(WsTag::Menu, items, vec2(x, y), Vec::new()));
            }
            Drop::Paint => self.popover = Some(Popover::Colors { x, y: y + 2.0 }),
            Drop::Shape => {
                let items = menus::shape_menu(self.ts.shape.u8_shape());
                self.modal = Some(Modal::menu(WsTag::Menu, items, vec2(x, y), Vec::new()));
            }
            Drop::Zoom => {
                let state = self.menu_state(st, ui.time);
                let mut items = menus::zoom_list(&state);
                items.insert(0, MenuItem::sep());
                items.insert(
                    0,
                    MenuItem::item(Cmd::FitWidth.id(), "Ajustar à largura\tK")
                        .enabled(state.has_doc),
                );
                items.insert(
                    0,
                    MenuItem::item(Cmd::FitWindow.id(), "Ajustar à janela\t0")
                        .enabled(state.has_doc),
                );
                self.modal = Some(Modal::menu(WsTag::Menu, items, vec2(x, y), Vec::new()));
            }
            Drop::Tabs => {
                let state = self.menu_state(st, ui.time);
                let items = menus::tabs_menu(&state);
                let nav = items
                    .into_iter()
                    .find(|i| !i.children.is_empty())
                    .map(|i| i.children)
                    .unwrap_or_default();
                // The tab list opens to the left of its button.
                let at = vec2(x - 160.0 / ui.scale, y);
                self.modal = Some(Modal::menu(WsTag::Menu, nav, at, Vec::new()));
            }
        }
    }

    fn open_dialog(&mut self, d: Dialog) {
        self.armed = true;
        self.popover = None;
        if d.previews() {
            if let Some(e) = self.tabs.get_mut(self.active) {
                e.clear_preview();
            }
        }
        self.dialog = Some(d);
    }

    // ------------------------------------------------------------------ command execution

    fn exec(&mut self, cmd: Cmd, ui: &mut Ui, st: &mut Settings) -> Option<WorkspaceExit> {
        let font = ui.font.clone();
        let font = font.as_ref();
        let has_doc = !self.tabs.is_empty();
        // commands that make no sense without a document
        let doc_only = !matches!(
            cmd,
            Cmd::New
                | Cmd::Open
                | Cmd::ImportClipboard
                | Cmd::Recent(_)
                | Cmd::ClearRecent
                | Cmd::Close
                | Cmd::Capture(_)
                | Cmd::ToggleCursor
                | Cmd::ToggleClipboard
                | Cmd::ToggleAutoCaption
                | Cmd::ToggleAutoEdge
                | Cmd::Delay(_)
                | Cmd::ColorPicker
                | Cmd::ConvertPdf
                | Cmd::JoinImages
                | Cmd::OpenSettings
                | Cmd::Help
                | Cmd::About
                | Cmd::ReduceDither
                | Cmd::SelShape(_)
                | Cmd::CloseAll
        );
        if cmd == Cmd::Paste && !has_doc {
            self.cmd_import_clipboard(st);
            return None;
        }
        if doc_only && !has_doc {
            return None;
        }
        match cmd {
            // ---------------- file
            Cmd::New => {
                let clip = win::clipboard_get_image().map(|s| (s.w, s.h));
                self.open_dialog(Dialog::New(NewDlg::new(clip)));
            }
            Cmd::Open => self.cmd_open(st),
            Cmd::ImportClipboard => self.cmd_import_clipboard(st),
            Cmd::SaveAs => self.save_flow(false, st),
            Cmd::SaveSelection => self.save_flow(true, st),
            Cmd::SaveAll => self.save_all(st, font),
            Cmd::Recent(i) => {
                if let Some(p) = st.recent_files.get(i as usize).cloned() {
                    self.open_path(PathBuf::from(p), st);
                }
            }
            Cmd::ClearRecent => {
                st.recent_files.clear();
                let _ = st.save();
            }
            Cmd::OpenLocation => {
                if let Some(p) = self.tabs.get(self.active).and_then(|e| e.path.clone()) {
                    if let Err(e) = reveal_in_explorer(&p) {
                        self.toast(e, true);
                    }
                }
            }
            Cmd::Print => self.send(Dest::Printer, st, font),
            Cmd::SendPending => {
                let id = self.pending_id?;
                let idx = self.tabs.iter().position(|e| e.id == id)?;
                let shot = self.tabs[idx].flat(font);
                self.tabs[idx].dirty = false;
                self.close_tabs(&[idx], &mut |_| true);
                self.pending_id = None;
                self.pending_label = None;
                return Some(WorkspaceExit::SendToDestination(shot));
            }
            Cmd::Close => {
                let all: Vec<usize> = (0..self.tabs.len()).collect();
                return self.request_close(&all, true);
            }
            // ---------------- capture
            Cmd::Capture(a) => return Some(WorkspaceExit::Capture(a)),
            Cmd::ColorPicker => return Some(WorkspaceExit::Capture(Action::ColorPicker)),
            Cmd::ToggleCursor => {
                st.include_cursor = !st.include_cursor;
                let _ = st.save();
            }
            Cmd::ToggleClipboard => {
                st.also_clipboard = !st.also_clipboard;
                let _ = st.save();
            }
            Cmd::ToggleAutoCaption => {
                st.auto_caption = !st.auto_caption;
                let _ = st.save();
            }
            Cmd::ToggleAutoEdge => {
                st.auto_edge = !st.auto_edge;
                let _ = st.save();
            }
            Cmd::Delay(s) => {
                st.delay_secs = s as u32;
                let _ = st.save();
            }
            // ---------------- edit
            Cmd::Undo => self.with_ed(|e| e.do_undo()),
            Cmd::Redo => self.with_ed(|e| e.do_redo()),
            Cmd::External(i) => self.edit_external(i, st, font),
            Cmd::SelectAll => self.with_ed(|e| {
                e.commit_floating(font);
                e.select_all();
            }),
            Cmd::SelectNone => self.with_ed(|e| {
                e.commit_floating(font);
                e.select_none();
            }),
            Cmd::SetSelectionSize => {
                let e = self.ed()?;
                e.commit_floating(font);
                let d = SelSizeDlg::new(e.selection().map(|s| s.rect), e.size());
                self.open_dialog(Dialog::SelSize(d));
            }
            Cmd::InvertSelection => {
                let ok = self.ed().map(|e| e.invert_selection()).unwrap_or(false);
                if !ok {
                    self.toast(
                        "Não há o que inverter: a seleção cobre a imagem inteira",
                        true,
                    );
                }
            }
            Cmd::Crop => {
                let ok = self
                    .ed()
                    .map(|e| e.crop_to_selection(font))
                    .unwrap_or(false);
                if !ok {
                    self.toast("Selecione uma área para recortar", true);
                }
            }
            Cmd::Cut => {
                let shot = self.ed().and_then(|e| e.cut(font));
                match shot {
                    Some(s) => self.to_clipboard(&s, "Seleção recortada e copiada"),
                    None => self.toast("Selecione uma área para cortar", true),
                }
            }
            Cmd::Copy => {
                let shot = self.ed().and_then(|e| e.copy_shot(font));
                if let Some(s) = shot {
                    self.to_clipboard(&s, "Imagem copiada para a área de transferência");
                }
            }
            Cmd::Paste => match win::clipboard_get_image() {
                Some(s) => self.with_ed(|e| e.paste_shot(s, font)),
                None => self.toast("Não há imagem na área de transferência", true),
            },
            Cmd::Delete => {
                let ok = self.ed().map(|e| e.delete_key(font)).unwrap_or(false);
                if !ok {
                    self.toast("Nada para excluir: selecione uma área", true);
                }
            }
            Cmd::RemoveStripH | Cmd::RemoveStripV | Cmd::InsertStripH | Cmd::InsertStripV => {
                let (vertical, remove) = match cmd {
                    Cmd::RemoveStripH => (false, true),
                    Cmd::RemoveStripV => (true, true),
                    Cmd::InsertStripH => (false, false),
                    _ => (true, false),
                };
                if let Some(Err(m)) = self.ed().map(|e| e.strip(font, vertical, remove)) {
                    self.toast(m, true);
                }
            }
            Cmd::RotateRight => self.with_ed(|e| e.rotate90(font, true)),
            Cmd::RotateLeft => self.with_ed(|e| e.rotate90(font, false)),
            Cmd::Rotate180 => self.with_ed(|e| e.rotate180(font)),
            Cmd::FlipH => self.with_ed(|e| e.flip(font, true)),
            Cmd::FlipV => self.with_ed(|e| e.flip(font, false)),
            Cmd::RotateFree => {
                let src = self.flat_active(font)?;
                self.open_dialog(Dialog::Rotate(RotateDlg::new(src)));
            }
            Cmd::Resize => {
                let src = self.flat_active(font)?;
                self.open_dialog(Dialog::Resize(ResizeDlg::new(src)));
            }
            Cmd::CanvasSize => {
                let src = self.flat_active(font)?;
                self.open_dialog(Dialog::Canvas(CanvasDlg::new(src)));
            }
            Cmd::ExpandCanvas => {
                let src = self.flat_active(font)?;
                self.open_dialog(Dialog::Expand(ExpandDlg::new(src)));
            }
            Cmd::Draw => {
                self.ts.draw_open = !self.ts.draw_open;
                self.ts.tool = if self.ts.draw_open {
                    Tool::Pen
                } else {
                    Tool::Marquee
                };
                if !self.ts.draw_open {
                    self.with_ed(|e| e.finish_text());
                }
            }
            Cmd::Caption => {
                let src = self.flat_active(font)?;
                self.open_dialog(Dialog::Caption(CaptionDlg::new(src)));
            }
            Cmd::MakeTransparent => {
                let src = self.flat_active(font)?;
                self.open_dialog(Dialog::Transparent(TransparentDlg::new(src)));
            }
            // ---------------- colors
            Cmd::AdjustColors => {
                let src = self.flat_active(font)?;
                let sel = self.ed().and_then(|e| e.selection().cloned());
                self.open_dialog(Dialog::Adjust(AdjustDlg::new(src, sel)));
            }
            Cmd::Reduce(i) => {
                use fx::ColorDepth::*;
                let depth = [Colors256, Colors16, Colors2, Gray256, Gray16][(i as usize).min(4)];
                let dither = self.dither;
                self.effect(move |s| fx::reduce_colors(s, depth, dither), font);
            }
            Cmd::ReduceDither => self.dither = !self.dither,
            Cmd::CountColors => {
                let shot = self
                    .ed()
                    .and_then(|e| e.selection_shot(font).or_else(|| Some(e.flat(font))));
                if let Some(s) = shot {
                    let n = fx::count_colors(&s);
                    self.open_message(
                        "Contar cores",
                        &format!("A imagem tem {n} cores diferentes."),
                    );
                }
            }
            // ---------------- effects
            Cmd::EdgeWatermark => {
                let src = self.flat_active(font)?;
                self.open_dialog(Dialog::Edge(EdgeDlg::new(src, 0)));
            }
            Cmd::Reflection => {
                if let Some(e) = self.ed() {
                    e.apply_whole(font, |s| fx::reflection(s, 40, 2, 170));
                }
            }
            Cmd::Grayscale => self.effect(|s| fx::grayscale(s, None), font),
            Cmd::Sepia => self.effect(|s| fx::sepia(s, None), font),
            Cmd::Negative => self.effect(|s| fx::negative(s, None), font),
            Cmd::Sketch => self.effect(|s| fx::sketch(s, None, 8), font),
            Cmd::OilPainting => self.effect(|s| fx::oil_painting(s, 3, 24), font),
            Cmd::SharpenBlur => {
                let src = self.flat_active(font)?;
                let sel = self.ed().and_then(|e| e.selection().cloned());
                self.open_dialog(Dialog::SharpenBlur(SharpenBlurDlg::new(src, sel)));
            }
            Cmd::BlurSelection => {
                if self.ed()?.has_selection() {
                    self.effect(|s| fx::blur(s, None, 8), font);
                } else {
                    self.toast("Selecione uma área para desfocar", true);
                }
            }
            Cmd::Spotlight => {
                if let Some(Err(m)) = self.ed().map(|e| e.spotlight(font, 60)) {
                    self.toast(m, true);
                }
            }
            // ---------------- view
            Cmd::ZoomIn => self.with_ed(|e| e.zoom_step(true)),
            Cmd::ZoomOut => self.with_ed(|e| e.zoom_step(false)),
            Cmd::ActualSize => self.with_ed(|e| e.set_zoom(1.0)),
            Cmd::Zoom(n) => self.with_ed(|e| e.set_zoom(n.clamp(1, 9) as f32)),
            Cmd::FitWindow => self.with_ed(|e| e.fit_window()),
            Cmd::FitWidth => self.with_ed(|e| e.fit_width()),
            Cmd::ZoomSelection => self.with_ed(|e| {
                e.zoom_selection();
            }),
            // ---------------- tabs
            Cmd::CloseTab => return self.close_kind(CloseKind::This, false),
            Cmd::CloseOthers => return self.close_kind(CloseKind::Others, false),
            Cmd::CloseLeft => return self.close_kind(CloseKind::Left, false),
            Cmd::CloseRight => return self.close_kind(CloseKind::Right, false),
            Cmd::CloseAll => return self.close_kind(CloseKind::All, true),
            Cmd::Navigate(i) => {
                if (i as usize) < self.tabs.len() {
                    self.active = i as usize;
                }
            }
            // ---------------- tools / settings / help
            Cmd::ConvertPdf => self.cmd_convert_pdf(st),
            Cmd::JoinImages => self.cmd_join_dialog(),
            Cmd::OpenSettings => return Some(WorkspaceExit::OpenSettings),
            Cmd::Help => self.open_message("Ajuda — atalhos do editor", &help_text()),
            Cmd::About => self.open_message(
                "Sobre o ZashCapture",
                &format!(
                    "ZashCapture {}\nCaptura de tela, edição e gravação para Windows.",
                    env!("CARGO_PKG_VERSION")
                ),
            ),
            // ---------------- toolbar only
            Cmd::SelShape(i) => {
                self.ts.shape = match i {
                    1 => SelShape::Ellipse,
                    2 => SelShape::Freehand,
                    _ => SelShape::Rect,
                };
                self.ts.tool = Tool::Marquee;
                self.ts.draw_open = false;
            }
            Cmd::PaintFill => {
                let c = self.ts.color;
                let ok = self
                    .ed()
                    .map(|e| e.fill_selection(font, c))
                    .unwrap_or(false);
                if !ok {
                    self.toast("Selecione uma área para pintar", true);
                }
            }
        }
        None
    }

    fn with_ed(&mut self, f: impl FnOnce(&mut Editor)) {
        if let Some(e) = self.tabs.get_mut(self.active) {
            f(e);
        }
    }

    fn flat_active(&mut self, font: Option<&Font>) -> Option<Shot> {
        self.ed().map(|e| e.flat(font))
    }

    /// Same-size filter on the selection (or the whole picture).
    fn effect(&mut self, f: impl FnOnce(&Shot) -> Shot, font: Option<&Font>) {
        if let Some(Err(m)) = self.ed().map(|e| e.apply_fx(font, f)) {
            self.toast(m, true);
        }
    }

    fn to_clipboard(&mut self, s: &Shot, ok: &str) {
        match win::clipboard_set_image(s) {
            Ok(()) => self.toast(ok, false),
            Err(e) => self.toast(e, true),
        }
    }

    // ------------------------------------------------------------------ files

    fn remember(&mut self, path: &std::path::Path, st: &mut Settings) {
        self.new_recent.push(path.to_string_lossy().into_owned());
        push_recent(&mut st.recent_files, &path.to_string_lossy());
        let _ = st.save();
    }

    fn open_path(&mut self, p: PathBuf, st: &mut Settings) {
        if let Some(i) = self.tabs.iter().position(|e| e.path.as_ref() == Some(&p)) {
            self.active = i;
            return;
        }
        match std::fs::read(&p)
            .map_err(|e| e.to_string())
            .and_then(|b| crate::img::decode(&b))
        {
            Ok(shot) => {
                let title = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.remember(&p, st);
                self.add(shot, Some(p), &title, st);
            }
            Err(e) => self.toast(format!("Não foi possível abrir {}: {e}", p.display()), true),
        }
    }

    fn cmd_open(&mut self, st: &Settings) {
        let dir = self
            .tabs
            .get(self.active)
            .and_then(|e| e.path.as_ref())
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(&st.save_dir));
        let req = FileReq {
            title: "Abrir imagens".into(),
            pick: FileKind::Files,
            dir,
            name: String::new(),
            exts: IMAGE_EXTS,
        };
        self.modal = Some(Modal::files(WsTag::Open, req));
    }

    fn cmd_import_clipboard(&mut self, st: &Settings) {
        match win::clipboard_get_image() {
            Some(s) => self.add(s, None, "Área de transferência", st),
            None => self.toast("Não há imagem na área de transferência", true),
        }
    }

    fn save_flow(&mut self, selection: bool, st: &Settings) {
        let Some(e) = self.tabs.get(self.active) else {
            return;
        };
        let name = if selection {
            format!("selecao.{}", st.format.ext())
        } else {
            e.path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("{}.{}", st.file_prefix, st.format.ext()))
        };
        let dir = e
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(&st.save_dir));
        let req = FileReq {
            title: "Salvar imagem".into(),
            pick: FileKind::Save,
            dir,
            name,
            exts: IMAGE_EXTS,
        };
        let tab = self.active;
        self.modal = Some(Modal::files(WsTag::SaveAs { tab, selection }, req));
    }

    /// Save to a path chosen in the dialog; JPEG asks for its quality first.
    fn save_picked(&mut self, tab: usize, mut p: PathBuf, selection: bool, st: &mut Settings) {
        if p.extension().is_none() {
            p.set_extension(st.format.ext());
        }
        let jpeg = p
            .extension()
            .and_then(|x| x.to_str())
            .map(|x| x.eq_ignore_ascii_case("jpg") || x.eq_ignore_ascii_case("jpeg"))
            .unwrap_or(false);
        if jpeg {
            self.open_dialog(Dialog::Jpeg(JpegDlg::new(p, st.jpeg_quality, selection)));
        } else {
            self.do_save(tab, p, None, selection, st, None);
        }
    }

    fn do_save(
        &mut self,
        idx: usize,
        path: PathBuf,
        quality: Option<u8>,
        selection: bool,
        st: &mut Settings,
        font: Option<&Font>,
    ) {
        let Some(e) = self.tabs.get_mut(idx) else {
            return;
        };
        match e.save_to(path.clone(), st, font, quality, selection) {
            Ok(()) => {
                self.toast(format!("Salvo em {}", path.display()), false);
                if !selection {
                    self.remember(&path, st);
                }
            }
            Err(m) => self.toast(format!("Falha ao salvar: {m}"), true),
        }
    }

    fn save_all(&mut self, st: &mut Settings, font: Option<&Font>) {
        let mut saved = 0;
        let mut untitled = Vec::new();
        for i in 0..self.tabs.len() {
            let (path, dirty) = (self.tabs[i].path.clone(), self.tabs[i].dirty);
            match path {
                Some(p) if dirty => {
                    self.do_save(i, p, None, false, st, font);
                    saved += 1;
                }
                Some(_) => {}
                None => untitled.push(i),
            }
        }
        self.ask_save_all(untitled, saved, st);
    }

    /// Ask for a file name for the next untitled tab; with none left, report when nothing was saved.
    fn ask_save_all(&mut self, rest: Vec<usize>, saved: usize, st: &Settings) {
        let Some(&i) = rest.first() else {
            if saved == 0 {
                self.toast("Nenhuma alteração para salvar", false);
            }
            return;
        };
        let req = FileReq {
            title: "Salvar imagem".into(),
            pick: FileKind::Save,
            dir: PathBuf::from(&st.save_dir),
            name: format!("{}-{}.{}", st.file_prefix, i + 1, st.format.ext()),
            exts: IMAGE_EXTS,
        };
        self.modal = Some(Modal::files(WsTag::SaveAll { rest, saved }, req));
    }

    fn send(&mut self, dest: Dest, st: &Settings, font: Option<&Font>) {
        let Some(e) = self.tabs.get_mut(self.active) else {
            return;
        };
        let shot = e.flat(font);
        if !crate::output::needs_pick(dest, st) {
            self.deliver(dest, &shot, st, None);
            return;
        }
        match dest {
            Dest::Printer => {
                let (mut names, default) = win::printers();
                if names.is_empty() {
                    self.toast("Nenhuma impressora instalada", true);
                    return;
                }
                if let Some(d) = default {
                    names.sort_by_key(|n| *n != d);
                }
                let tag = WsTag::Print {
                    shot,
                    names: names.clone(),
                };
                self.modal = Some(Modal::printers(tag, "Imprimir", names));
            }
            _ => {
                let req = FileReq {
                    title: "Salvar imagem".into(),
                    pick: FileKind::Save,
                    dir: PathBuf::from(&st.save_dir),
                    name: format!("{}.{}", st.file_prefix, st.format.ext()),
                    exts: IMAGE_EXTS,
                };
                self.modal = Some(Modal::files(WsTag::SendFile(shot), req));
            }
        }
    }

    fn edit_external(&mut self, idx: u8, st: &Settings, font: Option<&Font>) {
        let (program, name) = if idx == 0 {
            ("mspaint.exe".to_string(), "Paint".to_string())
        } else {
            match st.external_editors.get(idx as usize - 1) {
                Some((n, p)) => (p.clone(), n.clone()),
                None => return,
            }
        };
        let Some(e) = self.tabs.get_mut(self.active) else {
            return;
        };
        let flat = e.flat(font);
        let result = crate::img::encode(&flat, crate::img::Format::Png, 90).and_then(|bytes| {
            let path = std::env::temp_dir().join(format!(
                "zashcapture-{}.png",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
            std::process::Command::new(&program)
                .arg(&path)
                .spawn()
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        match result {
            Ok(()) => self.toast(format!("Imagem aberta em {name}"), false),
            Err(m) => self.toast(format!("Não foi possível abrir {name}: {m}"), true),
        }
    }

    // ------------------------------------------------------------------ tools

    fn cmd_convert_pdf(&mut self, st: &Settings) {
        let req = FileReq {
            title: "Escolha as imagens para o PDF".into(),
            pick: FileKind::Files,
            dir: PathBuf::from(&st.save_dir),
            name: String::new(),
            exts: IMAGE_EXTS,
        };
        self.modal = Some(Modal::files(WsTag::PdfPick, req));
    }

    /// Decode the chosen pictures and ask where the PDF goes.
    fn pdf_picked(&mut self, files: &[PathBuf], st: &Settings) {
        let mut shots = Vec::new();
        for f in files {
            match std::fs::read(f)
                .map_err(|e| e.to_string())
                .and_then(|b| crate::img::decode(&b))
            {
                Ok(s) => shots.push(s),
                Err(m) => {
                    self.toast(format!("Não foi possível abrir {}: {m}", f.display()), true);
                    return;
                }
            }
        }
        let name = files
            .first()
            .and_then(|p| p.file_stem())
            .map(|s| format!("{}.pdf", s.to_string_lossy()))
            .unwrap_or_else(|| "imagens.pdf".into());
        let req = FileReq {
            title: "Salvar PDF".into(),
            pick: FileKind::Save,
            dir: PathBuf::from(&st.save_dir),
            name,
            exts: &["pdf"],
        };
        self.modal = Some(Modal::files(WsTag::PdfOut(shots), req));
    }

    fn pdf_write(&mut self, shots: &[Shot], mut out: PathBuf, st: &Settings) {
        if out.extension().is_none() {
            out.set_extension("pdf");
        }
        let result = fx::make_pdf_multi(shots, st.jpeg_quality)
            .and_then(|bytes| std::fs::write(&out, bytes).map_err(|e| e.to_string()));
        match result {
            Ok(()) => self.toast(
                format!("PDF criado em {} ({} páginas)", out.display(), shots.len()),
                false,
            ),
            Err(m) => self.toast(format!("Falha ao criar o PDF: {m}"), true),
        }
    }

    fn cmd_join_dialog(&mut self) {
        let tabs: Vec<(usize, String)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, e)| (i, e.display_title()))
            .collect();
        self.open_dialog(Dialog::Join(JoinDlg::new(tabs)));
    }

    fn do_join(&mut self, req: JoinReq, st: &Settings, font: Option<&Font>) {
        // cheap size check before any big allocation
        let dims: Vec<(u32, u32)> = req
            .items
            .iter()
            .filter_map(|it| match it {
                JoinSrc::Tab(i) => self.tabs.get(*i).map(|e| e.size()),
                JoinSrc::File(_) => None,
            })
            .collect();
        if let Some((w, h)) = join_size(&dims, req.horizontal, req.gap) {
            if w > 32000 || h > 32000 || w * h > 150_000_000 {
                self.toast("A imagem resultante é grande demais", true);
                return;
            }
        }
        let mut shots = Vec::new();
        for it in &req.items {
            let s = match it {
                JoinSrc::Tab(i) => match self.tabs.get_mut(*i) {
                    Some(e) => e.flat(font),
                    None => continue,
                },
                JoinSrc::File(p) => match std::fs::read(p)
                    .map_err(|e| e.to_string())
                    .and_then(|b| crate::img::decode(&b))
                {
                    Ok(s) => s,
                    Err(m) => {
                        self.toast(format!("Não foi possível abrir {}: {m}", p.display()), true);
                        return;
                    }
                },
            };
            shots.push(s);
        }
        if shots.len() < 2 {
            self.toast("Escolha pelo menos duas imagens", true);
            return;
        }
        let real: Vec<(u32, u32)> = shots.iter().map(|s| (s.w, s.h)).collect();
        if let Some((w, h)) = join_size(&real, req.horizontal, req.gap) {
            if w > 32000 || h > 32000 || w * h > 150_000_000 {
                self.toast("A imagem resultante é grande demais", true);
                return;
            }
        }
        let joined = fx::join_side_by_side(&shots, req.horizontal, req.gap, req.bg, req.align);
        self.add(joined, None, "Junção", st);
    }
}

/// File manager showing the file: the FileManager1 D-Bus service selects it, `xdg-open` opens
/// the folder otherwise.
#[cfg(not(windows))]
fn reveal_in_explorer(p: &std::path::Path) -> Result<(), String> {
    let abs = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let uri = format!("file://{}", abs.display());
    let shown = std::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("['{uri}']"),
            "",
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if shown || crate::win::open_with_shell("open", &abs.parent().unwrap_or(&abs).to_string_lossy())
    {
        Ok(())
    } else {
        Err("Não foi possível abrir o gerenciador de arquivos".into())
    }
}

/// Native explorer window with the file selected.
#[cfg(windows)]
fn reveal_in_explorer(p: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", p.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Não foi possível abrir o Explorer: {e}"))
}

fn mix(a: Color, b: Color, k: f32) -> Color {
    Color::new(
        a.r + (b.r - a.r) * k,
        a.g + (b.g - a.g) * k,
        a.b + (b.b - a.b) * k,
        1.0,
    )
}

fn tooltip_name(cmd: Cmd, label: &str) -> String {
    match cmd {
        Cmd::SelShape(_) => "Selecionar área (clique na seta para escolher a forma)".into(),
        Cmd::Draw => "Desenhar texto, linhas e formas".into(),
        Cmd::BlurSelection => "Desfocar seleção".into(),
        Cmd::PaintFill => "Pintar a seleção com a cor (seta: escolher a cor)".into(),
        Cmd::ActualSize => "Zoom: tamanho real (seta: lista de zoom)".into(),
        Cmd::SaveAs => "Salvar como".into(),
        Cmd::Resize => "Redimensionar".into(),
        _ => label.to_string(),
    }
}

/// 24 swatches offered by the Paint colour dropdown.
fn color_grid() -> Vec<[u8; 3]> {
    let mut v: Vec<[u8; 3]> = PALETTE.to_vec();
    v.extend([
        [0, 0, 0],
        [64, 64, 64],
        [128, 128, 128],
        [192, 192, 192],
        [255, 255, 255],
        [127, 29, 29],
        [154, 52, 18],
        [133, 77, 14],
        [63, 98, 18],
        [21, 94, 117],
        [30, 64, 175],
        [88, 28, 135],
        [244, 114, 182],
        [251, 146, 60],
        [163, 230, 53],
        [103, 232, 249],
    ]);
    v
}

trait ShapeId {
    fn u8_shape(self) -> u8;
}
impl ShapeId for SelShape {
    fn u8_shape(self) -> u8 {
        match self {
            SelShape::Rect => 0,
            SelShape::Ellipse => 1,
            SelShape::Freehand => 2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws() -> Workspace {
        Workspace::new(&Settings::default())
    }
    fn add(w: &mut Workspace, name: &str) {
        w.add(
            Shot::filled(8, 6, [1, 2, 3, 255]),
            None,
            name,
            &Settings::default(),
        );
    }
    fn titles(w: &Workspace) -> Vec<String> {
        w.tabs.iter().map(|e| e.title.clone()).collect()
    }

    #[test]
    fn close_targets_per_command() {
        assert_eq!(close_targets(CloseKind::This, 4, 2), [2]);
        assert_eq!(close_targets(CloseKind::Others, 4, 2), [0, 1, 3]);
        assert_eq!(close_targets(CloseKind::Left, 4, 2), [0, 1]);
        assert_eq!(close_targets(CloseKind::Right, 4, 2), [3]);
        assert_eq!(close_targets(CloseKind::All, 3, 1), [0, 1, 2]);
        assert!(close_targets(CloseKind::Left, 4, 0).is_empty());
        assert!(close_targets(CloseKind::Right, 4, 3).is_empty());
        assert!(close_targets(CloseKind::Others, 1, 0).is_empty());
        assert!(close_targets(CloseKind::All, 0, 0).is_empty());
        // stale active index is clamped
        assert_eq!(close_targets(CloseKind::This, 2, 9), [1]);
    }

    #[test]
    fn active_index_after_closing() {
        assert_eq!(active_after_close(2, 4, &[3]), 2);
        assert_eq!(
            active_after_close(2, 4, &[0]),
            1,
            "tab left of the active one closed"
        );
        assert_eq!(
            active_after_close(2, 4, &[2]),
            2,
            "the neighbour takes its place"
        );
        assert_eq!(
            active_after_close(3, 4, &[3]),
            2,
            "last tab closed: previous one"
        );
        assert_eq!(
            active_after_close(1, 4, &[0, 2, 3]),
            0,
            "others closed: the kept tab"
        );
        assert_eq!(active_after_close(0, 2, &[0, 1]), 0);
    }

    #[test]
    fn recent_files_are_most_recently_used() {
        let mut l: Vec<String> = Vec::new();
        for i in 0..12 {
            push_recent(&mut l, &format!("C:\\f{i}.png"));
        }
        assert_eq!(l.len(), 10);
        assert_eq!(l[0], "C:\\f11.png");
        assert_eq!(l[9], "C:\\f2.png");
        push_recent(&mut l, "c:\\F5.PNG");
        assert_eq!(l.len(), 10);
        assert_eq!(
            l[0], "c:\\F5.PNG",
            "re-opened file moves to the front without duplicating"
        );
        assert_eq!(
            l.iter()
                .filter(|p| p.eq_ignore_ascii_case("C:\\f5.png"))
                .count(),
            1
        );
        push_recent(&mut l, "C:\\new.png");
        assert_eq!(l.len(), 10);
        assert!(!l.contains(&"C:\\f2.png".to_string()), "oldest falls off");
    }

    #[test]
    fn tab_strip_layout_scrolls_to_active() {
        let (tw, sc) = tab_layout(3, 0, 900.0);
        assert_eq!(tw, 190.0);
        assert_eq!(sc, 0.0);
        let (tw, sc) = tab_layout(30, 29, 600.0);
        assert_eq!(tw, 64.0);
        assert!(
            (sc - (30.0 * 64.0 - 600.0)).abs() < 1e-3,
            "last tab fully visible"
        );
        assert_eq!(tab_layout(30, 0, 600.0).1, 0.0);
        assert_eq!(tab_layout(0, 0, 600.0), (0.0, 0.0));
    }

    #[test]
    fn help_lists_the_shortcuts() {
        let h = help_text();
        for needle in [
            "Ctrl+S",
            "Ctrl+Shift+S",
            "Alt+Q",
            "F12",
            "Ctrl+J",
            "Ctrl+H",
            "Esc",
        ] {
            assert!(h.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn add_activates_new_tab_and_numbers_untitled() {
        let mut w = ws();
        assert!(w.is_empty());
        add(&mut w, "A");
        add(&mut w, "");
        assert_eq!(w.tabs.len(), 2);
        assert_eq!(w.active, 1);
        assert_eq!(titles(&w), ["A", "Imagem 2"]);
        assert_ne!(w.tabs[0].id, w.tabs[1].id);
    }

    #[test]
    fn closing_tabs_by_kind_keeps_the_right_ones() {
        let mut w = ws();
        for n in ["a", "b", "c", "d", "e"] {
            add(&mut w, n);
        }
        w.active = 2;
        let t = close_targets(CloseKind::Left, w.tabs.len(), w.active);
        assert!(w.close_tabs(&t, &mut |_| true));
        assert_eq!(titles(&w), ["c", "d", "e"]);
        assert_eq!(w.active, 0);
        let t = close_targets(CloseKind::Right, w.tabs.len(), w.active);
        assert!(w.close_tabs(&t, &mut |_| true));
        assert_eq!(titles(&w), ["c"]);
        add(&mut w, "x");
        add(&mut w, "y");
        w.active = 1;
        let t = close_targets(CloseKind::Others, w.tabs.len(), w.active);
        assert!(w.close_tabs(&t, &mut |_| true));
        assert_eq!(titles(&w), ["x"]);
        assert_eq!(w.active, 0);
        assert!(
            !w.close_tabs(&[7], &mut |_| true),
            "unknown index closes nothing"
        );
    }

    #[test]
    fn modified_tabs_ask_before_closing_and_decline_keeps_everything() {
        let mut w = ws();
        for n in ["a", "b", "c"] {
            add(&mut w, n);
        }
        w.tabs[0].dirty = true;
        w.tabs[2].dirty = true;
        let mut asked = Vec::new();
        let closed = w.close_tabs(&[0, 1, 2], &mut |e| {
            asked.push(e.title.clone());
            false
        });
        assert!(!closed);
        assert_eq!(w.tabs.len(), 3, "declining one prompt closes nothing");
        assert_eq!(asked, ["a"], "stops at the first refusal");
        let mut asked = Vec::new();
        assert!(w.close_tabs(&[0, 1, 2], &mut |e| {
            asked.push(e.title.clone());
            true
        }));
        assert_eq!(asked, ["a", "c"], "clean tab b is not prompted");
        assert!(w.is_empty());
        // a clean tab never prompts
        add(&mut w, "z");
        assert!(w.close_tabs(&[0], &mut |_| panic!("must not prompt")));
    }

    #[test]
    fn close_rule_after_last_tab_and_for_fresh_workspace() {
        let mut w = ws();
        assert!(
            !w.wants_close(),
            "a workspace nothing was opened in does not close itself"
        );
        add(&mut w, "a");
        assert!(!w.wants_close());
        w.close_tabs(&[0], &mut |_| true);
        assert!(w.wants_close(), "closing the last tab leaves the editor");
    }

    #[test]
    fn run_tool_with_dialog_keeps_editor_open_until_cancelled() {
        let mut w = ws();
        w.run_tool(WorkspaceTool::JoinImages, &Settings::default());
        assert!(w.is_empty());
        assert!(w.dialog.is_some());
        assert!(
            !w.wants_close(),
            "zero tabs right after run_tool must not close the editor"
        );
        // the user cancels the dialog and no tab exists: now the editor closes
        w.dialog = None;
        assert!(w.wants_close());
    }

    #[test]
    fn cancelled_tool_flow_without_tabs_closes() {
        let mut w = ws();
        w.arm(); // what run_tool does before a file dialog that the user then cancels
        assert!(w.wants_close());
        add(&mut w, "a");
        assert!(!w.wants_close());
    }

    #[test]
    fn join_dialog_lists_open_tabs() {
        let mut w = ws();
        add(&mut w, "uno");
        add(&mut w, "dos");
        w.cmd_join_dialog();
        match &w.dialog {
            Some(Dialog::Join(d)) => {
                assert_eq!(d.items.len(), 2);
                assert_eq!(d.items[1].label, "dos");
            }
            _ => panic!("join dialog expected"),
        }
    }

    #[test]
    fn join_size_adds_main_axis_and_maxes_cross_axis() {
        assert_eq!(join_size(&[(10, 5), (20, 8)], true, 3), Some((33, 8)));
        assert_eq!(join_size(&[(10, 5), (20, 8)], false, 3), Some((20, 16)));
        assert_eq!(join_size(&[], true, 0), None);
    }

    #[test]
    fn huge_join_is_refused_before_allocating() {
        let mut w = ws();
        for _ in 0..2 {
            w.add(Shot::new(16000, 1), None, "", &Settings::default());
        }
        w.add(Shot::new(1, 16000), None, "", &Settings::default());
        let req = JoinReq {
            items: vec![JoinSrc::Tab(0), JoinSrc::Tab(1), JoinSrc::Tab(2)],
            horizontal: true,
            gap: 0,
            bg: [0; 4],
            align: fx::Align::Start,
        };
        w.do_join(req, &Settings::default(), None);
        assert_eq!(w.tabs.len(), 3, "nothing was added");
        assert!(w.toasts.last().unwrap().1);
    }

    #[test]
    fn join_creates_a_new_tab_from_tabs() {
        let mut w = ws();
        add(&mut w, "uno");
        add(&mut w, "dos");
        let req = JoinReq {
            items: vec![JoinSrc::Tab(0), JoinSrc::Tab(1)],
            horizontal: true,
            gap: 2,
            bg: [0, 0, 0, 255],
            align: fx::Align::Center,
        };
        w.do_join(req, &Settings::default(), None);
        assert_eq!(w.tabs.len(), 3);
        assert_eq!(w.tabs[2].size(), (8 + 2 + 8, 6));
        assert_eq!(w.active, 2);
        // a single image is refused
        let one = JoinReq {
            items: vec![JoinSrc::Tab(0)],
            horizontal: true,
            gap: 0,
            bg: [0; 4],
            align: fx::Align::Start,
        };
        w.do_join(one, &Settings::default(), None);
        assert_eq!(w.tabs.len(), 3);
        assert!(w.toasts.last().unwrap().1, "error toast queued");
    }

    #[test]
    fn pending_destination_follows_the_preview_tab() {
        let mut w = ws();
        add(&mut w, "a");
        add(&mut w, "preview");
        w.set_pending_destination(Some("Impressora".into()));
        assert_eq!(w.pending_id, Some(w.tabs[1].id));
        w.close_tabs(&[1], &mut |_| true);
        assert!(
            w.pending_label.is_none() && w.pending_id.is_none(),
            "closing the preview tab clears the button"
        );
        // announcing before the tab exists attaches to the next tab
        let mut w = ws();
        w.set_pending_destination(Some("Arquivo".into()));
        add(&mut w, "p");
        assert_eq!(w.pending_id, Some(w.tabs[0].id));
        w.set_pending_destination(None);
        assert!(w.pending_id.is_none());
    }

    #[test]
    fn menu_state_reflects_active_document() {
        let mut w = ws();
        let st = Settings::default();
        let m = w.menu_state(&st, 0.0);
        assert!(!m.has_doc && !m.has_selection && m.tab_count == 0);
        add(&mut w, "a");
        add(&mut w, "b");
        w.tabs[1].set_selection(SelShape::Rect, (1, 1, 3, 3));
        w.tabs[1].rotate90(None, true);
        w.tabs[1].set_selection(SelShape::Rect, (1, 1, 3, 3));
        let m = w.menu_state(&st, 1.0);
        assert!(m.has_doc && m.has_selection && m.can_invert && m.can_undo && !m.can_redo);
        assert_eq!((m.tab_count, m.active_tab), (2, 1));
        assert_eq!(m.tab_titles, ["a", "b"]);
        w.tabs[1].select_all();
        assert!(
            !w.menu_state(&st, 2.0).can_invert,
            "full selection cannot be inverted"
        );
    }

    #[test]
    fn color_grid_offers_the_palette_first() {
        let g = color_grid();
        assert_eq!(g.len(), 24);
        assert_eq!(&g[..8], &PALETTE[..]);
    }
}
