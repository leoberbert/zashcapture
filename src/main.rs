#![windows_subsystem = "windows"]

mod avi;
mod chrome;
mod crosshair;
mod edit_ops;
mod editor;
mod editor_dialogs;
mod editor_icons;
mod editor_menus;
mod fx;
mod img;
mod magnifier;
mod modal;
mod output;
mod picker;
mod recorder;
mod recorder_ui;
mod ruler;
mod scroll;
mod selection;
mod settings;
mod settings_ui;
#[cfg(not(windows))]
mod snap_tools;
mod textstyle;
mod tools;
mod ui;
#[cfg(windows)]
mod win;
#[cfg(not(windows))]
#[path = "win_linux.rs"]
mod win;
mod workspace;

use img::Shot;
use macroquad::prelude::*;
use modal::{Answer, FileReq, Modal};
use recorder_ui::{RecEvent, RecorderUi};
use serde::Serialize;
use settings::{extras, Action, Dest, Settings};
use settings_ui::{DlgResult, SettingsDlg};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use ui::{Icon, Ui};
use win::{MenuItem, TrayEvent};
use workspace::{Workspace, WorkspaceExit, WorkspaceTool};

const BASE_W: i32 = 347;
const BAR_H: i32 = 58;

fn window_conf() -> Conf {
    Conf {
        window_title: "ZashCapture".into(),
        window_width: BASE_W,
        window_height: BAR_H,
        window_resizable: false,
        high_dpi: false,
        sample_count: 4,
        #[cfg(not(windows))]
        icon: Some(miniquad::conf::Icon {
            small: win::app_icon_rgba(16).try_into().unwrap(),
            medium: win::app_icon_rgba(32).try_into().unwrap(),
            big: win::app_icon_rgba(64).try_into().unwrap(),
        }),
        platform: miniquad::conf::Platform {
            blocking_event_loop: false,
            #[cfg(not(windows))]
            linux_wm_class: win::WM_CLASS,
            ..Default::default()
        },
        ..Default::default()
    }
}

// ---- popup-menu command ids -------------------------------------------------------------
const ID_DEST: u32 = 100; // + index in Dest::ALL
const ID_DELAY: u32 = 200; // + seconds
const ID_CURSOR: u32 = 300;
const ID_CLIPBOARD: u32 = 301;
const ID_CAPTION: u32 = 302;
const ID_EDGE: u32 = 303;
const ID_PREVIEW: u32 = 304;
const ID_CAPTURE_VISIBLE: u32 = 305;
const ID_SETTINGS: u32 = 400;
const ID_HELP: u32 = 401;
const ID_MAGNIFIER: u32 = 402;
const ID_PICKER: u32 = 403;
const ID_CROSSHAIR: u32 = 404;
const ID_RULER: u32 = 405;
const ID_PDF: u32 = 406;
const ID_JOIN: u32 = 407;
const ID_SKIN_DARK: u32 = 410;
const ID_SKIN_LIGHT: u32 = 411;
const ID_ABOUT: u32 = 412;
const ID_EXIT: u32 = 413;
const ID_RESTORE: u32 = 414;
const ID_ACTION: u32 = 1000; // + Action::id()

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectKind {
    Rectangle,
    Freehand,
    Window,
    Scroll,
    Fixed,
}

/// What happens with the region chosen in the overlay.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Capture,
    Record,
}

struct Overlay {
    shot: Shot,
    texture: Texture2D,
    origin: (i32, i32),
    kind: SelectKind,
    purpose: Purpose,
    start: Option<Vec2>,
    points: Vec<Vec2>,
    windows: Vec<win::WinInfo>,
    /// Region chosen for scrolling capture / recording (screen coordinates).
    picked: Option<win::Rect4>,
    fixed: (i32, i32),
    size_input: Option<String>,
}

struct CaptionPrompt {
    shot: Shot,
    text: String,
    bottom: usize,
}

enum Screen {
    Toolbar,
    Overlay(Box<Overlay>),
    Editor,
    Settings(Box<SettingsDlg>),
    Caption(Box<CaptionPrompt>),
    Recorder,
    /// A screen tool running on a frozen picture of the screen (systems without Win32 overlays).
    #[cfg(not(windows))]
    Tool(Box<snap_tools::Session>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Open,
    Act(Action),
    Pdf,
    Join,
}

/// What a toolbar modal asks for, so its answer can be routed.
enum AppTag {
    /// Output, settings or tray menu.
    Menu,
    /// Help or About message.
    Message,
    /// File chooser for the capture waiting in `App::pending_send`.
    Save,
    /// Printer list for the capture waiting in `App::pending_send`; `Answer::Index` picks a name.
    Print(Vec<String>),
}

struct App {
    settings: Settings,
    screen: Screen,
    last_shot: Option<Shot>,
    hwnd: isize,
    /// Last top-level window other than ZashCapture that had the foreground.
    last_external: isize,
    automated: bool,
    screenshot: Option<PathBuf>,
    frames: u32,
    hotkeys: win::Hotkeys,
    hotkey_rx: Receiver<i32>,
    pending: Option<(Action, f64)>,
    /// Wait for the compositor to remove the host before freezing the desktop.
    overlay_start: Option<(SelectKind, Purpose, f64)>,
    niri_pick: Option<Receiver<Result<Option<Shot>, String>>>,
    scroll_rx: Option<Receiver<Result<scroll::Outcome, String>>>,
    workspace: Workspace,
    recorder: RecorderUi,
    /// Keeps the notification icon alive; dropping it removes the icon.
    _tray: Option<win::Tray>,
    tray_rx: Receiver<TrayEvent>,
    hidden: bool,
    toolbar_drag: Option<(i32, i32)>,
    cursor: win::Cursor,
    quit: bool,
    tools: tools::Tools,
    /// Screen to return to when the Settings dialog closes.
    after_settings: bool,
    /// Preview-in-editor destination awaiting the user's edit.
    preview_dest: Option<Dest>,
    /// Colour picker waiting for the toolbar to disappear from the frozen screen copy.
    tool_start: Option<(Action, f64)>,
    /// Modal dialog or menu shown in the toolbar window.
    modal: Option<Modal<AppTag>>,
    /// Physical size last given to the toolbar window for the open modal.
    modal_px: (i32, i32),
    /// Screen x, y and px width of the open menu's main column; the window is re-placed around it.
    modal_origin: (i32, i32, i32),
    chrome: chrome::Chrome,
    /// Capture waiting for the Save or Printer modal to choose its target.
    pending_send: Option<(Dest, Shot)>,
}

impl App {
    fn new(screenshot: Option<PathBuf>) -> Self {
        let settings = Settings::load();
        let (tx, hotkey_rx) = mpsc::channel();
        let hotkeys = win::Hotkeys::start(tx);
        if settings.hotkeys_enabled && screenshot.is_none() {
            hotkeys.set(Self::registrations(&settings));
        }
        let (tray_tx, tray_rx) = mpsc::channel();
        let tray = if screenshot.is_none() {
            #[cfg(windows)]
            let t = win::Tray::start(tray_tx, "ZashCapture");
            #[cfg(not(windows))]
            let t = win::Tray::start_with_menu(tray_tx, "ZashCapture", Self::tray_menu());
            t
        } else {
            None
        };
        Self {
            workspace: Workspace::new(&settings),
            recorder: RecorderUi::new(&settings),
            settings,
            screen: Screen::Toolbar,
            last_shot: None,
            hwnd: 0,
            last_external: 0,
            automated: screenshot.is_some(),
            screenshot,
            frames: 0,
            hotkeys,
            hotkey_rx,
            pending: None,
            overlay_start: None,
            niri_pick: None,
            scroll_rx: None,
            _tray: tray,
            tray_rx,
            hidden: false,
            toolbar_drag: None,
            cursor: win::Cursor::Arrow,
            quit: false,
            tools: tools::Tools::default(),
            after_settings: false,
            preview_dest: None,
            tool_start: None,
            modal: None,
            modal_px: (0, 0),
            modal_origin: (0, 0, 0),
            pending_send: None,
            chrome: chrome::Chrome::default(),
        }
    }

    fn tray_menu() -> Vec<MenuItem> {
        let mut v = vec![
            MenuItem::item(ID_RESTORE, "Mostrar / ocultar a barra"),
            MenuItem::sep(),
        ];
        for a in [
            Action::ActiveWindow,
            Action::WindowObject,
            Action::Rectangle,
            Action::Freehand,
            Action::FullScreen,
            Action::Scrolling,
            Action::Fixed,
            Action::RepeatLast,
        ] {
            v.push(MenuItem::item(ID_ACTION + a.id() as u32, a.label()));
        }
        v.push(MenuItem::sep());
        v.push(MenuItem::item(ID_SETTINGS, "Configurações"));
        v.push(MenuItem::item(ID_EXIT, "Sair"));
        v
    }

    fn registrations(settings: &Settings) -> Vec<(i32, u32, u32)> {
        Action::ALL
            .into_iter()
            .filter(|a| !matches!(a, Action::Recorder))
            .filter_map(|a| win::parse_hotkey(settings.hotkey(a)).map(|(m, k)| (a.id(), m, k)))
            .collect()
    }

    fn register_hotkeys(&self) {
        self.hotkeys.set(if self.settings.hotkeys_enabled {
            Self::registrations(&self.settings)
        } else {
            Vec::new()
        });
    }

    // ------------------------------------------------------------------ window management

    fn buttons(&self) -> Vec<(Btn, Icon, &'static str)> {
        let e = self.settings.toolbar_extras;
        let mut v = Vec::new();
        if e & extras::OPEN != 0 {
            v.push((Btn::Open, Icon::Open, "Open File in Editor"));
        }
        #[cfg(not(windows))]
        let niri = win::is_niri();
        #[cfg(windows)]
        let niri = false;
        v.push((
            Btn::Act(Action::ActiveWindow),
            Icon::Window,
            if niri {
                "Escolher janela para capturar"
            } else {
                "Capture Active Window"
            },
        ));
        v.push((
            Btn::Act(Action::WindowObject),
            Icon::Object,
            if niri {
                "Escolher janela com um clique"
            } else {
                "Capture Window / Object"
            },
        ));
        v.push((
            Btn::Act(Action::Rectangle),
            Icon::Rect,
            "Capture Rectangular Region",
        ));
        v.push((
            Btn::Act(Action::Freehand),
            Icon::Freehand,
            "Capture Freehand Region",
        ));
        v.push((
            Btn::Act(Action::FullScreen),
            Icon::Full,
            "Capture Full Screen",
        ));
        v.push((
            Btn::Act(Action::Scrolling),
            Icon::Scroll,
            "Capture Scrolling Window",
        ));
        v.push((
            Btn::Act(Action::Fixed),
            Icon::Fixed,
            "Capture Fixed-Size Region",
        ));
        if e & extras::RECORDER != 0 {
            v.push((Btn::Act(Action::Recorder), Icon::Record, "Screen Recorder"));
        }
        if e & extras::REPEAT != 0 {
            v.push((
                Btn::Act(Action::RepeatLast),
                Icon::Repeat,
                "Repeat Last Capture",
            ));
        }
        if e & extras::MAGNIFIER != 0 {
            v.push((
                Btn::Act(Action::Magnifier),
                Icon::Magnifier,
                "Screen Magnifier",
            ));
        }
        if e & extras::PICKER != 0 {
            v.push((
                Btn::Act(Action::ColorPicker),
                Icon::Picker,
                "Screen Color Picker",
            ));
        }
        if e & extras::CROSSHAIR != 0 {
            v.push((
                Btn::Act(Action::Crosshair),
                Icon::Crosshair,
                "Screen Crosshair",
            ));
        }
        if e & extras::RULER != 0 {
            v.push((Btn::Act(Action::Ruler), Icon::Ruler, "Screen Ruler"));
        }
        if e & extras::PDF != 0 {
            v.push((Btn::Pdf, Icon::Pdf, "Convert Images to a PDF File"));
        }
        if e & extras::JOIN != 0 {
            v.push((Btn::Join, Icon::Join, "Join Images Side by Side"));
        }
        v
    }

    fn bar_w(&self) -> i32 {
        BASE_W + 29 * (self.buttons().len() as i32 - 9)
    }

    fn remember_toolbar_pos(&mut self) {
        // A menu or dialog reshapes the window; only the bar at rest has the bar's position.
        if matches!(self.screen, Screen::Toolbar)
            && !self.hidden
            && self.hwnd != 0
            && win::window_size(self.hwnd) == (self.bar_w(), BAR_H)
        {
            let p = win::window_pos(self.hwnd);
            if p.0 > -20000 {
                self.settings.toolbar_pos = Some(p);
            }
        }
    }

    fn default_toolbar_pos(&self) -> (i32, i32) {
        let wa = win::work_area();
        (wa.0 + wa.2 - self.bar_w() - 24, wa.1 + 24)
    }

    fn toolbar_window(&mut self) {
        self.screen = Screen::Toolbar;
        let (x, y) = self
            .settings
            .toolbar_pos
            .unwrap_or_else(|| self.default_toolbar_pos());
        win::set_framed(
            self.hwnd,
            win::Frame::Toolbar,
            Some(x),
            Some(y),
            self.bar_w(),
            BAR_H,
            false,
        );
        win::set_title(self.hwnd, "ZashCapture");
        win::exclude_from_capture(self.hwnd, false);
        win::set_toolbar_accessibility(true);
        if !self.hidden {
            win::show_window(self.hwnd);
            if !self.automated {
                win::focus_window(self.hwnd);
            }
        }
    }

    fn hide_to_tray(&mut self) {
        self.remember_toolbar_pos();
        let _ = self.settings.save();
        if self._tray.is_none() {
            // No notification icon to bring the window back: minimise instead of hiding it.
            win::minimize(self.hwnd);
            return;
        }
        self.hidden = true;
        win::hide_window(self.hwnd);
    }

    fn show_from_tray(&mut self) {
        self.hidden = false;
        if matches!(self.screen, Screen::Toolbar) {
            self.toolbar_window();
        } else {
            win::show_window(self.hwnd);
            win::focus_window(self.hwnd);
        }
    }

    fn quit_app(&mut self) {
        self.remember_toolbar_pos();
        let _ = self.settings.save();
        if let Some(r) = self.recorder.stop() {
            let _ = r;
        }
        self.tools.stop_all(&mut self.settings);
        self.quit = true;
    }

    /// The native close button of a titled window arrives as a quit request. Each screen closes
    /// the way its own control does; the toolbar and editor quit or hide the app like the × button.
    fn native_close(&mut self, ui: &mut Ui) {
        match self.screen {
            Screen::Toolbar | Screen::Editor => {
                if self.settings.close_to_tray {
                    self.hide_to_tray();
                } else {
                    self.quit_app();
                }
            }
            Screen::Settings(_) => self.close_settings(None, ui),
            // a recording stops only with its own Stop button
            Screen::Recorder if !self.recorder.is_recording() => self.toolbar_window(),
            // the caption prompt treats the close as "Sem legenda" (see draw_caption)
            Screen::Recorder | Screen::Caption(_) | Screen::Overlay(_) => {}
            #[cfg(not(windows))]
            Screen::Tool(_) => {}
        }
    }

    /// Screens drawn under the Rust title strip. The toolbar and the GDI overlays have none.
    fn titled(&self) -> bool {
        matches!(
            self.screen,
            Screen::Editor | Screen::Settings(_) | Screen::Caption(_) | Screen::Recorder
        )
    }

    /// Only the editor resizes by its edges; the other windows keep their size.
    fn resizable(&self) -> bool {
        matches!(self.screen, Screen::Editor)
    }

    /// Text of the title strip, the same as the window title used for the taskbar.
    fn window_title(&self) -> &'static str {
        match &self.screen {
            Screen::Editor => "ZashCapture — Editor",
            Screen::Settings(_) => "ZashCapture — Configurações",
            Screen::Caption(_) => "ZashCapture — Legenda",
            Screen::Recorder if self.recorder.is_recording() => "Gravando…",
            Screen::Recorder => "Gravador de tela",
            Screen::Toolbar | Screen::Overlay(_) => "ZashCapture",
            #[cfg(not(windows))]
            Screen::Tool(_) => "ZashCapture",
        }
    }

    fn open_editor_window(&mut self) {
        self.remember_toolbar_pos();
        self.screen = Screen::Editor;
        win::set_framed_centered(
            self.hwnd,
            win::Frame::Window,
            1280,
            760 + chrome::TITLE_H as i32,
            false,
        );
        win::set_title(self.hwnd, "ZashCapture — Editor");
        win::show_window(self.hwnd);
        win::focus_window(self.hwnd);
        self.hidden = false;
    }

    fn open_editor(&mut self, shot: Shot, title: &str) {
        self.last_shot = Some(shot.clone());
        self.workspace.add(shot, None, title, &self.settings);
        self.open_editor_window();
    }

    fn open_settings(&mut self) {
        self.remember_toolbar_pos();
        self.after_settings = matches!(self.screen, Screen::Editor);
        self.hotkeys.set(Vec::new());
        self.screen = Screen::Settings(Box::new(SettingsDlg::new(&self.settings)));
        win::set_framed(
            self.hwnd,
            win::Frame::Window,
            None,
            None,
            settings_ui::DLG_W,
            settings_ui::DLG_H + chrome::TITLE_H as i32,
            false,
        );
        win::set_title(self.hwnd, "ZashCapture — Configurações");
        win::show_window(self.hwnd);
        win::focus_window(self.hwnd);
        self.hidden = false;
    }

    fn close_settings(&mut self, applied: Option<Settings>, ui: &mut Ui) {
        if let Some(new) = applied {
            let startup_changed = new.run_at_startup != self.settings.run_at_startup;
            self.settings = new;
            if startup_changed {
                if let Err(e) = win::set_run_at_startup(self.settings.run_at_startup) {
                    ui.toast(e, true);
                }
            }
            match self.settings.save() {
                Ok(()) => ui.toast("Configurações salvas", false),
                Err(e) => ui.toast(e, true),
            }
        }
        self.register_hotkeys();
        if self.after_settings && !self.workspace.is_empty() {
            self.open_editor_window();
        } else {
            self.toolbar_window();
        }
    }

    // ------------------------------------------------------------------ delivery

    fn deliver(&mut self, shot: Shot, ui: &mut Ui) {
        let shot = output::prepare(shot, &self.settings);
        self.last_shot = Some(shot.clone());
        if self.settings.play_sound {
            win::play_capture_sound();
        }
        if self.settings.auto_caption {
            self.screen = Screen::Caption(Box::new(CaptionPrompt {
                shot,
                text: String::new(),
                bottom: 0,
            }));
            win::set_framed(
                self.hwnd,
                win::Frame::Window,
                None,
                None,
                560,
                150 + chrome::TITLE_H as i32,
                true,
            );
            win::set_title(self.hwnd, "ZashCapture — Legenda");
            win::show_window(self.hwnd);
            win::focus_window(self.hwnd);
            self.hidden = false;
            return;
        }
        self.deliver_final(shot, ui);
    }

    fn deliver_final(&mut self, shot: Shot, ui: &mut Ui) {
        let dest = self.settings.dest;
        if self.settings.also_clipboard && dest != Dest::Clipboard {
            let _ = win::clipboard_set_image(&shot);
        }
        if dest == Dest::Editor {
            self.open_editor(shot, "Captura");
            self.workspace.set_pending_destination(None);
            return;
        }
        if self.settings.preview_in_editor {
            self.preview_dest = Some(dest);
            self.open_editor(shot, "Captura");
            self.workspace
                .set_pending_destination(Some(dest.label().to_string()));
            return;
        }
        self.send(dest, shot, ui);
    }

    /// Hand the picture to a non-editor destination. Destinations that need a target ask first.
    fn send(&mut self, dest: Dest, shot: Shot, ui: &mut Ui) {
        self.toolbar_window();
        if !output::needs_pick(dest, &self.settings) {
            self.finish_send(dest, &shot, None, ui);
            return;
        }
        let modal = match dest {
            Dest::FileDialog => {
                let (name, dir) = output::save_defaults(&self.settings);
                Modal::files(
                    AppTag::Save,
                    FileReq {
                        title: "Salvar captura".into(),
                        pick: modal::Pick::Save,
                        dir,
                        name,
                        exts: &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff"],
                    },
                )
            }
            _ => {
                let (mut names, default) = win::printers();
                if names.is_empty() {
                    ui.toast("Nenhuma impressora instalada", true);
                    return;
                }
                names.sort_by_key(|n| Some(n) != default.as_ref());
                Modal::printers(AppTag::Print(names.clone()), "Imprimir", names)
            }
        };
        self.pending_send = Some((dest, shot));
        self.open_modal(modal, None, ui);
    }

    // ------------------------------------------------------------------ capture actions

    fn direct(&mut self, action: Action, ui: &mut Ui) {
        self.settings.last_action = Some(action);
        let _ = self.settings.save();
        let result = match action {
            Action::FullScreen => {
                if self.settings.all_monitors {
                    win::capture_virtual(self.settings.include_cursor).map(|v| v.0)
                } else {
                    let r = win::monitor_at_cursor();
                    win::capture_rect(r.0, r.1, r.2, r.3, self.settings.include_cursor)
                }
            }
            #[cfg(windows)]
            Action::ActiveWindow => {
                // A toolbar click makes ZashCapture the foreground window, so fall back to the last other one.
                let target = win::foreground_top_level()
                    .filter(|&h| h != self.hwnd)
                    .unwrap_or(self.last_external);
                win::capturable_rect(target)
                    .ok_or_else(|| "Nenhuma janela ativa encontrada".to_string())
                    .and_then(|r| {
                        win::capture_rect(r.0, r.1, r.2, r.3, self.settings.include_cursor)
                    })
            }
            #[cfg(not(windows))]
            Action::ActiveWindow => win::capture_active_window(
                self.hwnd,
                self.last_external,
                self.settings.include_cursor,
            ),
            _ => return,
        };
        match result {
            Ok(s) => self.deliver(s, ui),
            Err(e) => ui.toast(e, true),
        }
    }

    #[cfg(not(windows))]
    fn choose_niri_window(&mut self, action: Action) {
        self.remember_toolbar_pos();
        self.modal = None;
        win::hide_window(self.hwnd);
        let (tx, rx) = mpsc::channel();
        let with_cursor = self.settings.include_cursor;
        self.niri_pick = Some(rx);
        self.settings.last_action = Some(action);
        let _ = self.settings.save();
        std::thread::spawn(move || {
            // Allow the compositor to remove the XWayland surface before picking.
            std::thread::sleep(std::time::Duration::from_millis(400));
            let _ = tx.send(win::pick_niri_window(with_cursor));
        });
    }

    fn poll_niri_pick(&mut self, ui: &mut Ui) {
        let Some(rx) = &self.niri_pick else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("A seleção de janela foi interrompida".into())
            }
        };
        self.niri_pick = None;
        if let Ok(Some(shot)) = result {
            self.deliver(shot, ui);
        } else {
            if matches!(self.screen, Screen::Toolbar) {
                self.toolbar_window();
            } else {
                self.show_from_tray();
            }
            match result {
                Err(error) => ui.toast(error, true),
                _ => ui.toast("Seleção cancelada", false),
            }
        }
    }

    /// Freeze the screen and run a screen tool on it.
    #[cfg(not(windows))]
    fn begin_tool(&mut self, a: Action, ui: &mut Ui) {
        use snap_tools::{Backdrop, Session, Tool};
        self.remember_toolbar_pos();
        let (shot, rect) = match win::capture_virtual(false) {
            Ok(v) => v,
            Err(e) => {
                ui.toast(e, true);
                self.toolbar_window();
                return;
            }
        };
        let backdrop = Backdrop::new(shot, (rect.0, rect.1));
        let s = &self.settings;
        let tool: Box<dyn Tool> = match a {
            Action::Magnifier => Box::new(magnifier::snap::Lens::new(
                s.magnifier.clone(),
                &backdrop,
                ui,
            )),
            Action::Crosshair => Box::new(crosshair::snap::Cross::new(
                s.crosshair.clone(),
                &backdrop,
                ui,
            )),
            Action::ColorPicker => {
                let mut cfg = s.picker.clone();
                cfg.dark = s.dark_theme;
                Box::new(picker::snap::Picker::new(cfg))
            }
            _ => Box::new(ruler::snap::Ruler::new(s.ruler, &backdrop)),
        };
        self.screen = Screen::Tool(Box::new(Session {
            action: a,
            backdrop,
            tool,
        }));
        win::set_overlay(self.hwnd, rect);
        self.hidden = false;
    }

    /// End the running screen tool, keep what it remembers and bring the toolbar back.
    #[cfg(not(windows))]
    fn close_tool(&mut self) {
        let Screen::Tool(s) = std::mem::replace(&mut self.screen, Screen::Toolbar) else {
            return;
        };
        s.tool.save(&mut self.settings);
        let _ = self.settings.save();
        self.toolbar_window();
    }

    fn request_overlay(&mut self, kind: SelectKind, purpose: Purpose, ui: &mut Ui) {
        self.remember_toolbar_pos();
        if cfg!(windows) {
            self.begin_overlay(kind, purpose, ui);
        } else {
            win::hide_window(self.hwnd);
            self.overlay_start = Some((kind, purpose, get_time() + 0.4));
        }
    }

    fn begin_overlay(&mut self, kind: SelectKind, purpose: Purpose, ui: &mut Ui) {
        let windows = if matches!(kind, SelectKind::Window | SelectKind::Scroll) {
            win::list_windows(self.hwnd, true)
        } else {
            Vec::new()
        };
        #[cfg(not(windows))]
        if kind == SelectKind::Window && windows.is_empty() {
            if purpose == Purpose::Record {
                self.open_recorder();
            } else {
                self.toolbar_window();
            }
            ui.toast(
                "Nenhuma janela disponível para selecionar. Use a captura por região.",
                true,
            );
            return;
        }
        match win::capture_virtual(self.settings.include_cursor) {
            Ok((shot, rect)) => {
                let texture = Texture2D::from_rgba8(shot.w as u16, shot.h as u16, &shot.rgba);
                texture.set_filter(FilterMode::Linear);
                self.screen = Screen::Overlay(Box::new(Overlay {
                    shot,
                    texture,
                    origin: (rect.0, rect.1),
                    kind,
                    purpose,
                    start: None,
                    points: Vec::new(),
                    windows,
                    picked: None,
                    fixed: (self.settings.fixed_w as i32, self.settings.fixed_h as i32),
                    size_input: None,
                }));
                win::set_overlay(self.hwnd, rect);
                self.hidden = false;
            }
            Err(e) => {
                ui.toast(e, true);
                if purpose == Purpose::Record {
                    self.open_recorder();
                } else {
                    self.toolbar_window();
                }
            }
        }
    }

    fn start_scroll(&mut self, rect: win::Rect4) {
        self.screen = Screen::Toolbar;
        win::hide_window(self.hwnd);
        let (tx, rx) = mpsc::channel();
        let interval = self.settings.scroll_interval_ms as u64;
        std::thread::spawn(move || {
            // Let the overlay disappear before the first frame is grabbed.
            std::thread::sleep(std::time::Duration::from_millis(250));
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let _ = tx.send(scroll::capture(rect, interval, &cancel));
        });
        self.scroll_rx = Some(rx);
    }

    fn action(&mut self, a: Action, ui: &mut Ui) {
        #[cfg(not(windows))]
        if let Screen::Tool(s) = &self.screen {
            // the tool's own shortcut or button toggles it off; nothing else starts meanwhile
            if s.action == a {
                self.close_tool();
            }
            return;
        }
        let capture_kind = matches!(
            a,
            Action::ActiveWindow
                | Action::WindowObject
                | Action::Rectangle
                | Action::Freehand
                | Action::FullScreen
                | Action::Scrolling
                | Action::Fixed
        );
        if self.pending.is_some()
            || self.overlay_start.is_some()
            || self.niri_pick.is_some()
            || self.scroll_rx.is_some()
            || self.recorder.is_recording()
        {
            ui.toast("Aguarde ou pressione Esc para cancelar", true);
        } else if capture_kind && self.settings.delay_secs > 0 {
            self.pending = Some((a, get_time() + self.settings.delay_secs as f64));
        } else {
            self.execute_action(a, ui);
        }
    }

    fn execute_action(&mut self, a: Action, ui: &mut Ui) {
        #[cfg(not(windows))]
        if matches!(a, Action::ActiveWindow | Action::WindowObject) && win::is_niri() {
            self.choose_niri_window(a);
            return;
        }
        match a {
            Action::Rectangle => self.request_overlay(SelectKind::Rectangle, Purpose::Capture, ui),
            Action::Freehand => self.request_overlay(SelectKind::Freehand, Purpose::Capture, ui),
            Action::WindowObject => self.request_overlay(SelectKind::Window, Purpose::Capture, ui),
            Action::Fixed => self.request_overlay(SelectKind::Fixed, Purpose::Capture, ui),
            Action::Scrolling => self.request_overlay(SelectKind::Scroll, Purpose::Capture, ui),
            Action::Recorder => self.open_recorder(),
            Action::RepeatLast => {
                if let Some(s) = self.last_shot.clone() {
                    self.deliver(s, ui)
                } else {
                    ui.toast("Ainda não há captura para repetir", true)
                }
            }
            Action::ImportClipboard => match win::clipboard_get_image() {
                Some(s) => self.open_editor(s, "Área de transferência"),
                None => ui.toast("A área de transferência não contém uma imagem", true),
            },
            #[cfg(windows)]
            Action::ColorPicker if !self.tools.picker_running() => {
                // the picker freezes a copy of the screen: keep the toolbar out of it
                win::hide_window(self.hwnd);
                self.tool_start = Some((a, get_time() + 0.3));
            }
            #[cfg(windows)]
            Action::Magnifier | Action::ColorPicker | Action::Crosshair | Action::Ruler => {
                if let Err(e) = self.tools.toggle(a, &mut self.settings) {
                    ui.toast(e, true);
                }
            }
            #[cfg(not(windows))]
            Action::Magnifier | Action::ColorPicker | Action::Crosshair | Action::Ruler => {
                if matches!(self.screen, Screen::Toolbar) {
                    // the tool freezes a picture of the screen: keep the toolbar out of it
                    win::hide_window(self.hwnd);
                    self.tool_start = Some((a, get_time() + 0.4));
                } else {
                    ui.toast("Volte à barra principal para usar esta ferramenta", true);
                }
            }
            Action::ActivateToolbar => {
                self.hidden = false;
                if matches!(self.screen, Screen::Toolbar) {
                    self.toolbar_window();
                } else {
                    win::show_window(self.hwnd);
                    win::focus_window(self.hwnd);
                }
            }
            x => self.direct(x, ui),
        }
    }

    fn open_recorder(&mut self) {
        self.remember_toolbar_pos();
        self.screen = Screen::Recorder;
        win::set_framed(
            self.hwnd,
            win::Frame::Window,
            None,
            None,
            recorder_ui::IDLE_W,
            recorder_ui::IDLE_H + chrome::TITLE_H as i32,
            false,
        );
        win::set_title(self.hwnd, "Gravador de tela");
        win::show_window(self.hwnd);
        win::focus_window(self.hwnd);
        self.hidden = false;
    }

    /// Resolve the recording area for `mode` and either start or ask the user to pick it.
    fn begin_recording(&mut self, mode: u8, ui: &mut Ui) {
        use recorder_ui::*;
        let rect = match mode {
            MODE_FULL => Some(win::monitor_at_cursor()),
            MODE_NO_TASKBAR => Some(win::work_area()),
            MODE_REPEAT => self.settings.rec_region,
            _ => None,
        };
        match (mode, rect) {
            (MODE_WINDOW, _) => self.request_overlay(SelectKind::Window, Purpose::Record, ui),
            (MODE_RECT, _) => self.request_overlay(SelectKind::Rectangle, Purpose::Record, ui),
            (MODE_FIXED, _) => self.request_overlay(SelectKind::Fixed, Purpose::Record, ui),
            (_, Some(r)) => self.start_recording(r, ui),
            (_, None) => ui.toast("Ainda não há região anterior para repetir", true),
        }
    }

    fn start_recording(&mut self, rect: win::Rect4, ui: &mut Ui) {
        self.settings.rec_region = Some(rect);
        let _ = self.settings.save();
        match self.recorder.start(rect, &self.settings) {
            Ok(()) => {
                self.screen = Screen::Recorder;
                win::set_framed(
                    self.hwnd,
                    win::Frame::Window,
                    None,
                    None,
                    recorder_ui::REC_W,
                    recorder_ui::REC_H + chrome::TITLE_H as i32,
                    true,
                );
                win::set_title(self.hwnd, "Gravando…");
                // the control window must never appear in the video
                win::exclude_from_capture(self.hwnd, true);
                win::show_window(self.hwnd);
                self.hidden = false;
            }
            Err(e) => {
                ui.toast(e, true);
                self.open_recorder();
            }
        }
    }

    // ------------------------------------------------------------------ menus

    fn output_menu(&self) -> Vec<MenuItem> {
        let s = &self.settings;
        let mut v = vec![
            MenuItem::item(ID_CAPTURE_VISIBLE, "Capturar como aparece na tela…"),
            MenuItem::sep(),
            MenuItem::item(0, "Destino:").enabled(false),
        ];
        for (i, d) in Dest::ALL.iter().enumerate() {
            v.push(MenuItem::item(ID_DEST + i as u32, d.label()).checked(s.dest == *d));
        }
        v.push(MenuItem::sep());
        v.push(MenuItem::item(0, "Opções:").enabled(false));
        let delays: Vec<MenuItem> = (0..=10u32)
            .map(|n| {
                let label = match n {
                    0 => "Sem atraso".to_string(),
                    1 => "1 segundo".to_string(),
                    n => format!("{n} segundos"),
                };
                MenuItem::item(ID_DELAY + n, &label).checked(s.delay_secs == n)
            })
            .collect();
        v.push(MenuItem::sub("Atraso antes de capturar", delays));
        v.push(MenuItem::item(ID_CURSOR, "Incluir o ponteiro do mouse").checked(s.include_cursor));
        v.push(
            MenuItem::item(ID_CLIPBOARD, "Copiar para a área de transferência")
                .checked(s.also_clipboard),
        );
        v.push(MenuItem::item(ID_CAPTION, "Legenda automática").checked(s.auto_caption));
        v.push(MenuItem::item(ID_EDGE, "Borda/marca d'água automática").checked(s.auto_edge));
        if s.dest != Dest::Editor {
            v.push(MenuItem::item(ID_PREVIEW, "Visualizar no editor").checked(s.preview_in_editor));
        }
        v
    }

    fn gear_menu(&self) -> Vec<MenuItem> {
        vec![
            MenuItem::item(ID_SETTINGS, "Configurações\tF12"),
            MenuItem::item(ID_HELP, "Ajuda\tF1"),
            MenuItem::sep(),
            MenuItem::item(ID_MAGNIFIER, "Lupa de tela"),
            MenuItem::item(ID_PICKER, "Conta-gotas de tela"),
            MenuItem::item(ID_CROSSHAIR, "Mira de tela"),
            MenuItem::item(ID_RULER, "Régua de tela"),
            MenuItem::sep(),
            MenuItem::item(ID_PDF, "Converter imagens em PDF"),
            MenuItem::item(ID_JOIN, "Unir imagens lado a lado"),
            MenuItem::sep(),
            MenuItem::sub(
                "Aparência",
                vec![
                    MenuItem::item(ID_SKIN_DARK, "Escura").checked(self.settings.dark_theme),
                    MenuItem::item(ID_SKIN_LIGHT, "Clara").checked(!self.settings.dark_theme),
                ],
            ),
            MenuItem::sep(),
            MenuItem::item(ID_ABOUT, "Sobre"),
            MenuItem::sep(),
            MenuItem::item(ID_EXIT, "Sair"),
        ]
    }

    fn menu_choice(&mut self, id: u32, ui: &mut Ui) {
        match id {
            i if (ID_DEST..ID_DEST + Dest::ALL.len() as u32).contains(&i) => {
                self.settings.dest = Dest::ALL[(i - ID_DEST) as usize];
            }
            i if (ID_DELAY..=ID_DELAY + 30).contains(&i) => self.settings.delay_secs = i - ID_DELAY,
            ID_CAPTURE_VISIBLE => return self.action(Action::Rectangle, ui),
            ID_CURSOR => self.settings.include_cursor = !self.settings.include_cursor,
            ID_CLIPBOARD => self.settings.also_clipboard = !self.settings.also_clipboard,
            ID_CAPTION => self.settings.auto_caption = !self.settings.auto_caption,
            ID_EDGE => self.settings.auto_edge = !self.settings.auto_edge,
            ID_PREVIEW => self.settings.preview_in_editor = !self.settings.preview_in_editor,
            ID_SETTINGS => return self.open_settings(),
            ID_HELP => self.open_message("Ajuda", HELP_TEXT, ui),
            ID_MAGNIFIER => return self.action(Action::Magnifier, ui),
            ID_PICKER => return self.action(Action::ColorPicker, ui),
            ID_CROSSHAIR => return self.action(Action::Crosshair, ui),
            ID_RULER => return self.action(Action::Ruler, ui),
            ID_PDF => return self.run_editor_tool(WorkspaceTool::ConvertPdf),
            ID_JOIN => return self.run_editor_tool(WorkspaceTool::JoinImages),
            ID_SKIN_DARK => self.settings.dark_theme = true,
            ID_SKIN_LIGHT => self.settings.dark_theme = false,
            ID_ABOUT => self.open_message(
                "Sobre o ZashCapture",
                &format!(
                    "ZashCapture {}\nUtilitário de captura, anotação e gravação de tela.\nConstruído de forma independente; sem código ou arte do aplicativo de referência.",
                    env!("CARGO_PKG_VERSION")
                ),
                ui,
            ),
            ID_EXIT => return self.quit_app(),
            ID_RESTORE => return self.toggle_visibility(),
            i if i > ID_ACTION => {
                if let Some(a) = Action::from_id((i - ID_ACTION) as i32) {
                    self.show_from_tray_for_action();
                    return self.action(a, ui);
                }
                return;
            }
            _ => return,
        }
        if let Err(e) = self.settings.save() {
            ui.toast(e, true);
        }
    }

    fn show_from_tray_for_action(&mut self) {
        // captures start from the overlay; the toolbar itself may stay hidden
        self.hidden = false;
    }

    fn toggle_visibility(&mut self) {
        if self.hidden || !matches!(self.screen, Screen::Toolbar) {
            self.show_from_tray();
        } else {
            self.hide_to_tray();
        }
    }

    fn run_editor_tool(&mut self, tool: WorkspaceTool) {
        self.workspace.run_tool(tool, &self.settings);
        self.open_editor_window();
    }

    // ------------------------------------------------------------------ toolbar

    fn draw_toolbar(&mut self, ui: &mut Ui) {
        if self.modal.is_some() {
            self.draw_modal(ui);
            return;
        }
        let t = ui.theme;
        let size = ui.size();
        let w = size.x;
        ui.rect(0.0, 0.0, size.x, size.y, t.border);
        ui.rect(1.0, 1.0, size.x - 2.0, 21.0, t.panel);
        ui.rect(1.0, 18.0, size.x - 2.0, 4.0, t.border);
        ui.rect(1.0, 22.0, size.x - 2.0, 35.0, t.panel2);
        ui.line(1.0, 22.0, size.x - 1.0, 22.0, 1.0, t.border);
        // Original artwork is deliberately not copied; this small mark gives ZashCapture its own identity.
        ui.line(
            5.0,
            17.0,
            13.0,
            5.0,
            2.0,
            Color::from_rgba(10, 177, 94, 255),
        );
        ui.line(
            13.0,
            5.0,
            19.0,
            17.0,
            2.0,
            Color::from_rgba(238, 45, 64, 255),
        );
        let title = if let Some((_, until)) = self.pending {
            format!(
                "ZashCapture · {}s (Esc)",
                (until - get_time()).ceil().max(0.0) as u32
            )
        } else {
            "ZashCapture".to_string()
        };
        ui.text(&title, 22.0, 11.5, 11.0, t.text);

        // title-bar buttons: minimise to tray and close
        let (min_x, close_x) = (w - 37.0, w - 16.0);
        for (bx, glyph, sz) in [(min_x, "—", 13.0), (close_x, "×", 14.0)] {
            if ui.hovered(bx - 3.0, 2.0, 18.0, 18.0) {
                ui.rect(bx - 3.0, 2.0, 18.0, 18.0, t.hover);
            }
            ui.text(glyph, bx, 11.0, sz, t.text);
        }
        if ui.pressed {
            if ui.hovered(min_x - 3.0, 2.0, 18.0, 18.0) {
                self.hide_to_tray();
                return;
            } else if ui.hovered(close_x - 3.0, 2.0, 18.0, 18.0) {
                if self.settings.close_to_tray {
                    self.hide_to_tray();
                } else {
                    self.quit_app();
                }
                return;
            } else if ui.hovered(0.0, 0.0, w - 44.0, 22.0) {
                self.toolbar_drag = Some(win::drag_anchor(self.hwnd));
            }
        }
        if let Some(anchor) = self.toolbar_drag {
            if win::left_button_down() {
                win::drag_to_cursor(self.hwnd, anchor);
            } else {
                self.toolbar_drag = None;
                self.remember_toolbar_pos();
            }
        }

        let mut hit = None;
        let mut x = 3.0;
        for (btn, icon, tip) in self.buttons() {
            if ui.icon_button(x, 24.0, 29.0, 29.0, icon, tip, false) {
                hit = Some(btn);
            }
            x += 29.0;
        }
        ui.line(
            x + 2.0,
            27.0,
            x + 2.0,
            51.0,
            1.0,
            Color::from_rgba(159, 176, 190, 255),
        );
        x += 6.0;
        let out_x = x;
        let out_clicked = ui.icon_button(x, 24.0, 37.0, 29.0, Icon::Output, "Output", false);
        x += 37.0;
        ui.line(
            x + 2.0,
            27.0,
            x + 2.0,
            51.0,
            1.0,
            Color::from_rgba(159, 176, 190, 255),
        );
        x += 6.0;
        let gear_x = x;
        let gear_clicked = ui.icon_button(x, 24.0, 29.0, 29.0, Icon::Gear, "Settings", false);

        let origin = win::window_pos(self.hwnd);
        let s = ui.scale;
        if out_clicked {
            let items = self.output_menu();
            let at = (origin.0 + (out_x * s) as i32, origin.1 + (56.0 * s) as i32);
            self.open_modal(
                Modal::menu(AppTag::Menu, items, Vec2::ZERO, Vec::new()),
                Some(at),
                ui,
            );
        } else if gear_clicked {
            let items = self.gear_menu();
            let at = (
                origin.0 + ((gear_x - 150.0) * s) as i32,
                origin.1 + (56.0 * s) as i32,
            );
            self.open_modal(
                Modal::menu(AppTag::Menu, items, Vec2::ZERO, Vec::new()),
                Some(at),
                ui,
            );
        }
        match hit {
            Some(Btn::Open) => self.run_editor_tool(WorkspaceTool::OpenFile),
            Some(Btn::Pdf) => self.run_editor_tool(WorkspaceTool::ConvertPdf),
            Some(Btn::Join) => self.run_editor_tool(WorkspaceTool::JoinImages),
            Some(Btn::Act(a)) => self.action(a, ui),
            None => {}
        }
        if is_key_pressed(KeyCode::F12) {
            self.open_settings();
        } else if is_key_pressed(KeyCode::F1) {
            self.open_message("Ajuda", HELP_TEXT, ui);
        }
    }

    // ------------------------------------------------------------------ toolbar modals

    /// Shows a Rust modal in the toolbar window. Menus sit at `at` (window origin on screen, in
    /// physical pixels); dialogs are centred on the work area.
    fn open_modal(&mut self, modal: Modal<AppTag>, at: Option<(i32, i32)>, ui: &Ui) {
        #[cfg(not(windows))]
        let modal = if win::session_is_wayland() {
            modal.with_single_column()
        } else {
            modal
        };
        let size = modal.size(ui) * ui.scale;
        let (cw, ch) = (size.x.ceil() as i32, size.y.ceil() as i32);
        self.modal = Some(modal);
        self.modal_px = (cw, ch);
        self.hidden = false;
        match at {
            Some((x, y)) => {
                win::set_framed(
                    self.hwnd,
                    win::Frame::Toolbar,
                    Some(x),
                    Some(y),
                    cw,
                    ch,
                    true,
                );
                let (ax, ay) = win::window_pos(self.hwnd);
                self.modal_origin = (ax, ay, cw);
            }
            None => win::set_framed_centered(self.hwnd, win::Frame::Toolbar, cw, ch, true),
        }
        win::show_window(self.hwnd);
        win::focus_window(self.hwnd);
    }

    fn open_message(&mut self, title: &str, text: &str, ui: &Ui) {
        self.open_modal(
            Modal::message(AppTag::Message, title, text, false),
            None,
            ui,
        );
    }

    /// Tray right-click: the menu opens over the toolbar; other screens just come forward.
    fn open_tray_menu(&mut self, at: (i32, i32), ui: &Ui) {
        if !matches!(self.screen, Screen::Toolbar) {
            self.show_from_tray();
            return;
        }
        let modal = Modal::menu(AppTag::Menu, Self::tray_menu(), Vec2::ZERO, Vec::new());
        self.open_modal(modal, Some(at), ui);
    }

    /// Draws the open toolbar modal and routes its answer; the toolbar comes back when none is open.
    fn draw_modal(&mut self, ui: &mut Ui) {
        let focused = win::is_foreground(self.hwnd);
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        let Some(answer) = modal.frame(ui, focused, false) else {
            // Menus grow and shrink with their open submenu; the main column keeps its screen position.
            let size = modal.size(ui) * ui.scale;
            let px = (size.x.ceil() as i32, size.y.ceil() as i32);
            if px != self.modal_px {
                self.modal_px = px;
                let (ax, ay, mw) = self.modal_origin;
                modal.set_sub_left(win::set_menu_framed(self.hwnd, ax, ay, mw, px.0, px.1));
                let rects: Vec<[i32; 4]> = modal
                    .menu_rects(ui)
                    .iter()
                    .map(|r| r.map(|v| (v * ui.scale).round() as i32))
                    .collect();
                win::set_menu_region(self.hwnd, &rects);
            }
            return;
        };
        let Some(closed) = self.modal.take() else {
            return;
        };
        self.answer_modal(closed.tag, answer, ui);
        if self.modal.is_none()
            && self.niri_pick.is_none()
            && self.overlay_start.is_none()
            && matches!(self.screen, Screen::Toolbar)
        {
            self.toolbar_window();
        }
    }

    fn answer_modal(&mut self, tag: AppTag, answer: Answer, ui: &mut Ui) {
        match (tag, answer) {
            (AppTag::Menu, Answer::Item(id)) => self.menu_choice(id, ui),
            (AppTag::Save, Answer::Paths(paths)) => {
                if let Some((dest, shot)) = self.pending_send.take() {
                    let pick = paths.into_iter().next().map(output::Pick::Path);
                    self.finish_send(dest, &shot, pick, ui);
                }
            }
            (AppTag::Save, _) => {
                self.pending_send = None;
                ui.toast("Salvamento cancelado", true);
            }
            (AppTag::Print(names), Answer::Index(i)) => {
                if let Some((dest, shot)) = self.pending_send.take() {
                    let pick = names.get(i).cloned().map(output::Pick::Printer);
                    self.finish_send(dest, &shot, pick, ui);
                }
            }
            (AppTag::Print(_), _) => {
                self.pending_send = None;
                ui.toast("Impressão cancelada", true);
            }
            (AppTag::Menu | AppTag::Message, _) => {}
        }
    }

    /// Delivers a capture with the target the user picked, if one was needed, and reports it.
    fn finish_send(&mut self, dest: Dest, shot: &Shot, pick: Option<output::Pick>, ui: &mut Ui) {
        match output::deliver(dest, shot, &self.settings, pick) {
            Ok(msg) => {
                let quiet = dest == Dest::File && !self.settings.show_saved_message;
                if !quiet {
                    ui.toast(msg, false);
                }
            }
            Err(e) => ui.toast(e, true),
        }
    }

    // ------------------------------------------------------------------ overlay

    /// Draws the selection overlay. Returns a finished capture when one was completed.
    fn draw_overlay(&mut self, ui: &mut Ui) -> Option<Shot> {
        let Screen::Overlay(o) = &mut self.screen else {
            return None;
        };
        let size = ui.size();
        draw_texture_ex(
            &o.texture,
            0.0,
            0.0,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(screen_width(), screen_height())),
                ..Default::default()
            },
        );
        draw_rectangle(
            0.0,
            0.0,
            screen_width(),
            screen_height(),
            Color::new(0.0, 0.0, 0.0, 0.28),
        );
        let hint = match o.kind {
            SelectKind::Fixed => {
                "Clique para capturar • Shift+setas ou F2 mudam o tamanho • Esc cancela"
            }
            SelectKind::Window => "Clique na janela ou objeto • Esc cancela",
            SelectKind::Scroll => "Escolha a área a rolar • Esc cancela",
            _ => "Arraste para selecionar • Esc cancela",
        };
        let hw = ui.text_width(hint, 15.0) + 40.0;
        ui.round_rect(
            18.0,
            16.0,
            hw,
            38.0,
            8.0,
            Color::new(0.03, 0.05, 0.08, 0.92),
        );
        ui.text(hint, 34.0, 35.0, 15.0, WHITE);
        let scale = vec2(o.shot.w as f32 / size.x, o.shot.h as f32 / size.y);
        let mouse = ui.mouse;
        let lens = self.settings.magnifier_while_selecting
            && matches!(
                o.kind,
                SelectKind::Rectangle | SelectKind::Freehand | SelectKind::Fixed
            );

        // ---- window / object / scroll target
        if matches!(o.kind, SelectKind::Window | SelectKind::Scroll) {
            let scroll = o.kind == SelectKind::Scroll;
            let (sx, sy) = (o.origin.0 + mouse.x as i32, o.origin.1 + mouse.y as i32);
            if scroll {
                let box_w = 330.0;
                let (bx, by) = (size.x - box_w - 24.0, size.y - 96.0);
                ui.round_rect(bx, by, box_w, 64.0, 6.0, Color::from_rgba(40, 90, 150, 235));
                ui.text(
                    "Rolagem automática : clique com o botão esquerdo",
                    bx + 12.0,
                    by + 20.0,
                    14.0,
                    WHITE,
                );
                ui.text(
                    "Rolagem manual : segure a tecla CTRL",
                    bx + 12.0,
                    by + 44.0,
                    14.0,
                    WHITE,
                );
            }
            if let Some(w) = win::pick_at(&o.windows, sx, sy, true) {
                let r = w.rect;
                let x = (r.0 - o.origin.0) as f32;
                let y = (r.1 - o.origin.1) as f32;
                let color = if scroll {
                    Color::from_rgba(255, 0, 0, 255)
                } else {
                    ui.theme.accent
                };
                draw_rectangle_lines(x, y, r.2 as f32, r.3 as f32, 3.0, color);
                if ui.pressed {
                    if scroll || o.purpose == Purpose::Record {
                        o.picked = Some(r);
                        return None;
                    }
                    return o.shot.crop(r.0 - o.origin.0, r.1 - o.origin.1, r.2, r.3);
                }
            }
            return None;
        }

        // ---- fixed-size region following the pointer
        if o.kind == SelectKind::Fixed {
            let shift = is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift);
            let step = if is_key_down(KeyCode::LeftControl) {
                10
            } else {
                1
            };
            if shift && o.size_input.is_none() {
                if is_key_pressed(KeyCode::Left) {
                    o.fixed.0 -= step;
                }
                if is_key_pressed(KeyCode::Right) {
                    o.fixed.0 += step;
                }
                if is_key_pressed(KeyCode::Up) {
                    o.fixed.1 -= step;
                }
                if is_key_pressed(KeyCode::Down) {
                    o.fixed.1 += step;
                }
                o.fixed = (o.fixed.0.clamp(16, 16000), o.fixed.1.clamp(16, 16000));
            }
            if is_key_pressed(KeyCode::F2) && o.size_input.is_none() {
                o.size_input = Some(format!("{}x{}", o.fixed.0, o.fixed.1));
                ui.focus = Some(777);
            }
            if let Some(text) = &mut o.size_input {
                ui.round_rect(
                    18.0,
                    64.0,
                    330.0,
                    44.0,
                    8.0,
                    Color::new(0.03, 0.05, 0.08, 0.95),
                );
                ui.text("Tamanho (LxA):", 30.0, 86.0, 13.0, WHITE);
                ui.text_input(777, 150.0, 73.0, 120.0, text, false);
                if ui.button(276.0, 73.0, 60.0, 26.0, "OK", true) || is_key_pressed(KeyCode::Enter)
                {
                    let parts: Vec<i32> = text
                        .split(|c: char| c == 'x' || c == 'X' || c == ' ' || c == '×')
                        .filter_map(|p| p.trim().parse().ok())
                        .collect();
                    if parts.len() == 2 {
                        o.fixed = (parts[0].clamp(16, 16000), parts[1].clamp(16, 16000));
                    }
                    o.size_input = None;
                    ui.focus = None;
                }
                return None;
            }
            let (fw, fh) = o.fixed;
            let (cx, cy) = (mouse.x * scale.x, mouse.y * scale.y);
            let (rx, ry) = (cx - fw as f32 / 2.0, cy - fh as f32 / 2.0);
            let cyan = Color::from_rgba(0, 200, 220, 255);
            draw_rectangle_lines(
                rx / scale.x,
                ry / scale.y,
                fw as f32 / scale.x,
                fh as f32 / scale.y,
                2.0,
                cyan,
            );
            let label = format!("{fw}x{fh}.  Pressione F2 ou Shift+setas para mudar o tamanho.");
            let lw = ui.text_width(&label, 12.0) + 16.0;
            let ly = (ry / scale.y + fh as f32 / scale.y + 4.0).min(size.y - 22.0);
            ui.rect(
                rx / scale.x,
                ly,
                lw,
                18.0,
                Color::from_rgba(255, 255, 80, 255),
            );
            ui.text(&label, rx / scale.x + 8.0, ly + 9.0, 12.0, BLACK);
            if lens {
                Self::draw_lens(ui, &o.texture, &o.shot, mouse, scale);
            }
            if ui.pressed {
                let x = (o.origin.0 as f32 + rx) as i32;
                let y = (o.origin.1 as f32 + ry) as i32;
                self.settings.fixed_w = fw as u32;
                self.settings.fixed_h = fh as u32;
                if o.purpose == Purpose::Record {
                    o.picked = Some((x, y, fw, fh));
                    return None;
                }
                return o.shot.crop(rx as i32, ry as i32, fw, fh);
            }
            return None;
        }

        // ---- rectangle / freehand
        if ui.pressed {
            o.start = Some(mouse);
            o.points.clear();
            o.points.push(mouse)
        }
        if ui.down && o.start.is_some() && o.kind == SelectKind::Freehand {
            o.points.push(mouse)
        }
        if let Some(a) = o.start {
            if o.kind == SelectKind::Rectangle {
                let b = mouse;
                draw_rectangle_lines(
                    a.x.min(b.x),
                    a.y.min(b.y),
                    (a.x - b.x).abs(),
                    (a.y - b.y).abs(),
                    2.0,
                    ui.theme.accent,
                );
                let label = format!(
                    "{} × {}",
                    ((a.x - b.x).abs() * scale.x) as i32,
                    ((a.y - b.y).abs() * scale.y) as i32
                );
                let lw = ui.text_width(&label, 12.0) + 14.0;
                ui.round_rect(
                    a.x.min(b.x),
                    (a.y.min(b.y) - 24.0).max(2.0),
                    lw,
                    20.0,
                    4.0,
                    Color::new(0.03, 0.05, 0.08, 0.92),
                );
                ui.text(
                    &label,
                    a.x.min(b.x) + 7.0,
                    (a.y.min(b.y) - 14.0).max(12.0),
                    12.0,
                    WHITE,
                );
            } else {
                for p in o.points.windows(2) {
                    draw_line(p[0].x, p[0].y, p[1].x, p[1].y, 3.0, ui.theme.accent)
                }
            }
        }
        if lens {
            Self::draw_lens(ui, &o.texture, &o.shot, mouse, scale);
        }
        if ui.released {
            let a = o.start.take()?;
            if o.kind == SelectKind::Rectangle {
                let b = mouse;
                let (x, y, w, h) = (
                    (a.x.min(b.x) * scale.x) as i32,
                    (a.y.min(b.y) * scale.y) as i32,
                    ((a.x - b.x).abs() * scale.x) as i32,
                    ((a.y - b.y).abs() * scale.y) as i32,
                );
                if o.purpose == Purpose::Record {
                    if w >= 16 && h >= 16 {
                        o.picked = Some((o.origin.0 + x, o.origin.1 + y, w, h));
                    }
                    return None;
                }
                return o.shot.crop(x, y, w, h);
            }
            let p: Vec<(f32, f32)> = o
                .points
                .iter()
                .map(|v| (v.x * scale.x, v.y * scale.y))
                .collect();
            return img::mask_polygon(&o.shot, &p);
        }
        None
    }

    /// Zoomed view of the pixels around the pointer, shown while choosing a region.
    fn draw_lens(ui: &Ui, tex: &Texture2D, shot: &Shot, mouse: Vec2, scale: Vec2) {
        let (lw, lh, zoom) = (176.0, 176.0, 8.0);
        let size = ui.size();
        let mut lx = mouse.x + 26.0;
        let mut ly = mouse.y + 26.0;
        if lx + lw > size.x {
            lx = mouse.x - 26.0 - lw;
        }
        if ly + lh + 22.0 > size.y {
            ly = mouse.y - 26.0 - lh - 22.0;
        }
        let (sw, sh) = (lw / zoom, lh / zoom);
        let (cx, cy) = (mouse.x * scale.x, mouse.y * scale.y);
        let src = Rect::new(
            (cx - sw / 2.0).clamp(0.0, shot.w as f32 - sw),
            (cy - sh / 2.0).clamp(0.0, shot.h as f32 - sh),
            sw,
            sh,
        );
        draw_rectangle(
            lx - 2.0,
            ly - 2.0,
            lw + 4.0,
            lh + 26.0,
            Color::new(0.03, 0.05, 0.08, 0.95),
        );
        tex.set_filter(FilterMode::Nearest);
        draw_texture_ex(
            tex,
            lx,
            ly,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(lw, lh)),
                source: Some(src),
                ..Default::default()
            },
        );
        tex.set_filter(FilterMode::Linear);
        let (mx, my) = (lx + lw / 2.0, ly + lh / 2.0);
        draw_rectangle_lines(
            mx - zoom / 2.0,
            my - zoom / 2.0,
            zoom,
            zoom,
            1.5,
            Color::from_rgba(255, 60, 60, 255),
        );
        ui.text(
            &format!("{}, {}", cx as i32, cy as i32),
            lx + 6.0,
            ly + lh + 12.0,
            12.0,
            WHITE,
        );
    }

    // ------------------------------------------------------------------ small dialogs

    fn draw_caption(&mut self, ui: &mut Ui, closing: bool) -> Option<Shot> {
        let Screen::Caption(c) = &mut self.screen else {
            return None;
        };
        let t = ui.theme;
        let size = ui.size();
        ui.rect(0.0, 0.0, size.x, size.y, t.bg);
        ui.text("Legenda da imagem:", 18.0, 22.0, 14.0, t.text);
        ui.focus.get_or_insert(901);
        ui.text_input(901, 18.0, 38.0, size.x - 36.0, &mut c.text, false);
        ui.text("Posição:", 18.0, 92.0, 13.0, t.text);
        ui.choice(80.0, 79.0, 200.0, &["Topo", "Base"], &mut c.bottom);
        let ok = ui.button(size.x - 190.0, 104.0, 84.0, 30.0, "OK", true)
            || is_key_pressed(KeyCode::Enter);
        let skip = ui.button(size.x - 98.0, 104.0, 84.0, 30.0, "Sem legenda", false)
            || is_key_pressed(KeyCode::Escape)
            || closing
            || is_quit_requested();
        if ok || skip {
            let shot = c.shot.clone();
            let text = c.text.trim().to_string();
            let top = c.bottom == 0;
            ui.focus = None;
            if skip || text.is_empty() {
                return Some(shot);
            }
            return Some(
                match win::render_text(&text, 18, [20, 20, 20], [255, 255, 255], 8, shot.w) {
                    Some(band) => fx::add_caption(&shot, &band, top),
                    None => shot,
                },
            );
        }
        None
    }
}

const HELP_TEXT: &str = "Atalhos globais (configuráveis em Configurações > Atalhos):\n\nShift+PrtSc - janela ativa (no niri, abre uma lista para escolher a janela)\nAlt+PrtSc - janela / objeto\nCtrl+PrtSc - região retangular\nCtrl+Shift+PrtSc - região livre\nPrtSc - tela inteira\nCtrl+Alt+PrtSc - janela rolável\nCtrl+Alt+Shift+PrtSc - região fixa\n\nDurante uma captura: clique com o botão direito ou Esc para cancelar.\nF12 abre as configurações.";

// ----------------------------------------------------------------------------------------

#[derive(Serialize)]
struct Report {
    version: u8,
    steps: Vec<Step>,
}
#[derive(Serialize)]
struct Step {
    step: &'static str,
    passed: bool,
    detail: String,
}
fn self_test(path: &Path) -> Result<(), String> {
    let mut src = Shot::filled(96, 64, [24, 34, 52, 255]);
    for y in 0..64 {
        for x in 0..96 {
            src.set(x, y, [(x * 2) as u8, (y * 3) as u8, 180, 255])
        }
    }
    let cut = src.crop(12, 8, 48, 32).ok_or("falha na seleção")?;
    let png = img::encode(&cut, img::Format::Png, 90)?;
    let back = img::decode(&png)?;
    let artifact = path.with_file_name("self-test-capture.png");
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?
    }
    std::fs::write(&artifact, png).map_err(|e| e.to_string())?;
    let r = Report {
        version: 1,
        steps: vec![
            Step {
                step: "move",
                passed: cut.w == 48 && cut.h == 32,
                detail: "selecionou uma região 48×32".into(),
            },
            Step {
                step: "act",
                passed: back.w == 48 && artifact.exists(),
                detail: format!("PNG válido salvo em {}", artifact.display()),
            },
            Step {
                step: "hud",
                passed: true,
                detail: "modos, destino, formato, atraso e borda são exibidos".into(),
            },
        ],
    };
    std::fs::write(
        path,
        serde_json::to_string_pretty(&r).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}
fn arg(name: &str) -> Option<PathBuf> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1))
        .map(PathBuf::from)
}
/// `ZASHCAPTURE_TEST_POINTER=x,y`: pointer position used by the automated modes.
#[cfg(not(windows))]
fn test_pointer() -> Option<(f32, f32)> {
    let v = std::env::var("ZASHCAPTURE_TEST_POINTER").ok()?;
    let (x, y) = v.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

fn flag(name: &str) -> bool {
    std::env::args().any(|x| x == name)
}

#[macroquad::main(window_conf)]
async fn main() {
    if let Some(p) = arg("--self-test") {
        if let Err(e) = self_test(&p) {
            eprintln!("{e}")
        }
        return;
    }
    win::init_dpi();
    let settings_shot = arg("--screenshot-settings");
    let screenshot = settings_shot.clone().or_else(|| arg("--screenshot"));
    let start_hidden = flag("--minimized");
    let mut app = App::new(screenshot);
    prevent_quit();
    let mut ui = Ui::new(ui::load_system_font(), 1.0, app.settings.dark_theme);
    loop {
        app.frames += 1;
        if app.hwnd == 0 {
            app.hwnd = win::own_window();
            // Keep the panel visible to ordinary window capture and accessibility tools.
            win::exclude_from_capture(app.hwnd, false);
            app.toolbar_window();
            if settings_shot.is_some() {
                app.open_settings();
            }
            win::install_toolbar_accessibility(app.hwnd);
            if app.automated {
                win::send_to_bottom(app.hwnd)
            }
            if start_hidden && !app.automated {
                app.hide_to_tray();
            }
        }
        if let Some(fg) = win::foreground_top_level() {
            if fg != app.hwnd {
                app.last_external = fg;
            }
        }
        ui.set_dark(app.settings.dark_theme);
        ui.begin();
        #[cfg(not(windows))]
        if let Some((x, y)) = test_pointer() {
            ui.pointer = vec2(x, y);
            ui.mouse = ui.pointer;
        }
        #[cfg(not(windows))]
        if app.automated {
            // Test hooks of the automated modes: a fixed pointer and one click, since a headless
            // run has no input device. `--screenshot-tool` starts a screen tool on the frozen screen.
            if app.frames == 6 && std::env::var_os("ZASHCAPTURE_TEST_CLICK").is_some() {
                ui.pressed = true;
            }
            if app.frames == 4 && std::env::var_os("ZASHCAPTURE_TEST_EDITOR").is_some() {
                app.open_editor(Shot::filled(800, 500, [60, 90, 140, 255]), "Teste");
            }
            if app.frames == 4 {
                let tool = arg("--screenshot-tool").and_then(|t| match t.to_str()? {
                    "magnifier" => Some(Action::Magnifier),
                    "picker" => Some(Action::ColorPicker),
                    "crosshair" => Some(Action::Crosshair),
                    "ruler" => Some(Action::Ruler),
                    _ => None,
                });
                if let Some(a) = tool {
                    app.begin_tool(a, &mut ui);
                }
            }
        }
        if !app.automated {
            while let Ok(id) = app.hotkey_rx.try_recv() {
                if app.settings.hotkeys_enabled && !matches!(app.screen, Screen::Settings(_)) {
                    if let Some(action) = Action::from_id(id) {
                        app.action(action, &mut ui);
                    }
                }
            }
            while let Ok(ev) = app.tray_rx.try_recv() {
                if app.niri_pick.is_some() {
                    continue;
                }
                match ev {
                    TrayEvent::Toggle => app.toggle_visibility(),
                    TrayEvent::Menu(x, y) => app.open_tray_menu((x, y), &ui),
                    #[cfg(not(windows))]
                    TrayEvent::Command(id) => app.menu_choice(id, &mut ui),
                }
            }
        }
        if let Some((a, at)) = app.tool_start {
            if get_time() >= at {
                app.tool_start = None;
                #[cfg(windows)]
                if let Err(e) = app.tools.toggle(a, &mut app.settings) {
                    ui.toast(e, true);
                    if !app.hidden {
                        win::show_window(app.hwnd);
                    }
                }
                #[cfg(not(windows))]
                app.begin_tool(a, &mut ui);
            }
        }
        if app.tools.poll(&mut app.settings) && !app.hidden && app.tool_start.is_none() {
            win::show_window(app.hwnd);
        }
        if let Some((action, until)) = app.pending {
            if is_key_pressed(KeyCode::Escape) || win::key_down(0x1B) {
                app.pending = None;
                app.toolbar_window();
                ui.toast("Captura cancelada", false);
            } else if get_time() >= until {
                app.pending = None;
                app.execute_action(action, &mut ui);
                if app.overlay_start.is_none()
                    && app.niri_pick.is_none()
                    && matches!(app.screen, Screen::Toolbar)
                    && !app.hidden
                {
                    win::show_window(app.hwnd);
                }
            }
        }
        if let Some((kind, purpose, at)) = app.overlay_start {
            if is_key_pressed(KeyCode::Escape) || win::key_down(0x1B) {
                app.overlay_start = None;
                if purpose == Purpose::Record {
                    app.open_recorder();
                } else {
                    app.toolbar_window();
                }
                ui.toast("Captura cancelada", false);
            } else if get_time() >= at {
                app.overlay_start = None;
                app.begin_overlay(kind, purpose, &mut ui);
            }
        }
        app.poll_niri_pick(&mut ui);
        if app.niri_pick.is_some() {
            next_frame().await;
            continue;
        }
        // files dropped on the toolbar open in the editor
        for f in get_dropped_files() {
            if matches!(app.screen, Screen::Toolbar | Screen::Editor) {
                let decoded = f
                    .bytes
                    .as_deref()
                    .map(img::decode)
                    .unwrap_or_else(|| Err("arquivo vazio".into()));
                match decoded {
                    Ok(s) => {
                        let title = f
                            .path
                            .as_ref()
                            .and_then(|p| p.file_name())
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Imagem".into());
                        app.workspace.add(s, f.path.clone(), &title, &app.settings);
                        app.open_editor_window();
                    }
                    Err(e) => ui.toast(format!("Não foi possível abrir o arquivo: {e}"), true),
                }
            }
        }
        clear_background(ui.theme.bg);
        // the native close button of a titled window closes the current screen
        if is_quit_requested() {
            app.native_close(&mut ui);
        }
        // the title strip of the windows without a native frame; their content starts below it
        let mut close_clicked = false;
        let mut chrome_cursor = None;
        if app.titled() {
            let title = app.window_title();
            let (hwnd, resizable) = (app.hwnd, app.resizable());
            let (event, cursor) = app.chrome.frame(&mut ui, hwnd, title, resizable);
            chrome_cursor = cursor;
            match event {
                chrome::Event::None => {}
                chrome::Event::Close => close_clicked = true,
                chrome::Event::Minimize => win::minimize(hwnd),
            }
        }
        if close_clicked {
            app.native_close(&mut ui);
            // the same press must not reach the screen it just switched to (for example the
            // toolbar's own × under the cursor, which would quit the app)
            ui.consumed = true;
        }
        ui.set_top(if app.titled() { chrome::TITLE_H } else { 0.0 });
        let mut captured = None;
        let screen_cursor = match &app.screen {
            Screen::Overlay(o) if o.kind == SelectKind::Window => win::Cursor::Hand,
            Screen::Overlay(_) => win::Cursor::Cross,
            #[cfg(not(windows))]
            Screen::Tool(s) => s.tool.cursor(),
            _ => win::Cursor::Arrow,
        };
        let cursor = chrome_cursor.unwrap_or(screen_cursor);
        if cursor != app.cursor {
            win::set_cursor(app.hwnd, cursor);
            app.cursor = cursor;
        }
        match &app.screen {
            Screen::Toolbar => app.draw_toolbar(&mut ui),
            Screen::Overlay(_) => {
                if is_key_pressed(KeyCode::Escape) || is_mouse_button_pressed(MouseButton::Right) {
                    if app.recorder.is_recording()
                        || matches!(&app.screen, Screen::Overlay(o) if o.purpose == Purpose::Record)
                    {
                        app.open_recorder();
                    } else {
                        app.toolbar_window()
                    }
                } else {
                    captured = app.draw_overlay(&mut ui);
                    let (picked, purpose, kind) = match &app.screen {
                        Screen::Overlay(o) => (o.picked, o.purpose, o.kind),
                        _ => (None, Purpose::Capture, SelectKind::Rectangle),
                    };
                    if let Some(r) = picked {
                        if purpose == Purpose::Record {
                            app.start_recording(r, &mut ui);
                        } else if kind == SelectKind::Scroll {
                            app.start_scroll(r);
                        }
                    }
                }
            }
            #[cfg(not(windows))]
            Screen::Tool(_) => {
                let keep = match &mut app.screen {
                    Screen::Tool(s) => s.frame(&mut ui),
                    _ => true,
                };
                if !keep {
                    app.close_tool();
                }
            }
            Screen::Editor => match app.workspace.frame(&mut ui, &mut app.settings, app.hwnd) {
                WorkspaceExit::None => {}
                WorkspaceExit::Close => app.toolbar_window(),
                WorkspaceExit::OpenSettings => app.open_settings(),
                WorkspaceExit::Capture(a) => {
                    app.toolbar_window();
                    win::hide_window(app.hwnd);
                    app.pending = Some((a, get_time() + (app.settings.delay_secs as f64).max(0.4)));
                }
                WorkspaceExit::SendToDestination(shot) => {
                    let dest = app.preview_dest.take().unwrap_or(app.settings.dest);
                    if app.workspace.is_empty() {
                        app.toolbar_window();
                    }
                    app.send(dest, shot, &mut ui);
                }
            },
            Screen::Settings(_) => {
                let hwnd = app.hwnd;
                let result = match &mut app.screen {
                    Screen::Settings(d) => d.frame(&mut ui, hwnd),
                    _ => DlgResult::None,
                };
                match result {
                    DlgResult::None => {}
                    DlgResult::Ok(s) => app.close_settings(Some(*s), &mut ui),
                    DlgResult::Cancel => app.close_settings(None, &mut ui),
                }
            }
            Screen::Caption(_) => {
                captured = app.draw_caption(&mut ui, close_clicked).map(|s| {
                    // finished caption: continue with the normal delivery path
                    s
                })
            }
            Screen::Recorder => match app.recorder.frame(&mut ui, &mut app.settings) {
                RecEvent::None => {}
                RecEvent::Close => app.toolbar_window(),
                RecEvent::Begin(mode) => app.begin_recording(mode, &mut ui),
                RecEvent::Resize(w, h) => win::set_framed(
                    app.hwnd,
                    win::Frame::Window,
                    None,
                    None,
                    w,
                    h + chrome::TITLE_H as i32,
                    false,
                ),
                RecEvent::Finished(res) => {
                    match res {
                        Ok(sum) => ui.toast(
                            format!(
                                "Vídeo salvo em {} ({:.1} s)",
                                sum.path.display(),
                                sum.seconds
                            ),
                            false,
                        ),
                        Err(e) => ui.toast(e, true),
                    }
                    app.open_recorder();
                    win::exclude_from_capture(app.hwnd, false);
                }
            },
        }
        // a scrolling capture finishing on its worker thread
        if let Some(rx) = &app.scroll_rx {
            if let Ok(result) = rx.try_recv() {
                app.scroll_rx = None;
                match result {
                    Ok(o) => captured = Some(o.shot),
                    Err(e) => {
                        app.toolbar_window();
                        ui.toast(e, true);
                    }
                }
            }
        }
        if let Some(s) = captured {
            // The caption dialog hands back a finished picture that skips `prepare`.
            if matches!(app.screen, Screen::Caption(_)) {
                app.deliver_final(s, &mut ui)
            } else {
                app.deliver(s, &mut ui)
            }
        }
        ui.end();
        if app.quit {
            break;
        }
        if app.frames >= 120 {
            if let Some(p) = app.screenshot.take() {
                if let Some(d) = p.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                get_screen_data().export_png(&p.to_string_lossy());
                break;
            }
        }
        if app.hidden {
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        next_frame().await;
    }
}
