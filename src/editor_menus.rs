//! Editor commands, keyboard shortcuts and menu definitions as pure data.
//! The in-window menus (`modal::Modal::menu`) are built from these lists, so labels, shortcuts,
//! separators and enabled states can be asserted without a window.

use crate::settings::Action;
use crate::win::MenuItem;
use macroquad::prelude::KeyCode;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    // File
    New,
    Open,
    ImportClipboard,
    SaveAs,
    SaveSelection,
    SaveAll,
    Recent(u8),
    ClearRecent,
    OpenLocation,
    Print,
    Close,
    // Capture
    Capture(Action),
    ToggleCursor,
    ToggleClipboard,
    ToggleAutoCaption,
    ToggleAutoEdge,
    Delay(u8),
    // Edit
    Undo,
    Redo,
    External(u8),
    SelectAll,
    SelectNone,
    SetSelectionSize,
    InvertSelection,
    Crop,
    Cut,
    Copy,
    Paste,
    Delete,
    RemoveStripH,
    RemoveStripV,
    InsertStripH,
    InsertStripV,
    RotateRight,
    RotateLeft,
    Rotate180,
    FlipH,
    FlipV,
    RotateFree,
    Resize,
    CanvasSize,
    ExpandCanvas,
    Draw,
    Caption,
    MakeTransparent,
    // Colors
    AdjustColors,
    Reduce(u8),
    ReduceDither,
    CountColors,
    ColorPicker,
    // Effects
    EdgeWatermark,
    Reflection,
    Grayscale,
    Sepia,
    Negative,
    Sketch,
    OilPainting,
    SharpenBlur,
    BlurSelection,
    Spotlight,
    // View
    ZoomIn,
    ZoomOut,
    ActualSize,
    FitWindow,
    FitWidth,
    ZoomSelection,
    Zoom(u8),
    // Tabs
    CloseTab,
    CloseOthers,
    CloseLeft,
    CloseRight,
    CloseAll,
    Navigate(u8),
    // Tools / settings / help
    ConvertPdf,
    JoinImages,
    OpenSettings,
    Help,
    About,
    // Toolbar only
    SelShape(u8),
    PaintFill,
    SendPending,
}

/// Commands without a parameter, in a fixed order: the position defines the menu id.
const UNITS: &[Cmd] = &[
    Cmd::New,
    Cmd::Open,
    Cmd::ImportClipboard,
    Cmd::SaveAs,
    Cmd::SaveSelection,
    Cmd::SaveAll,
    Cmd::ClearRecent,
    Cmd::OpenLocation,
    Cmd::Print,
    Cmd::Close,
    Cmd::ToggleCursor,
    Cmd::ToggleClipboard,
    Cmd::ToggleAutoCaption,
    Cmd::ToggleAutoEdge,
    Cmd::Undo,
    Cmd::Redo,
    Cmd::SelectAll,
    Cmd::SelectNone,
    Cmd::SetSelectionSize,
    Cmd::InvertSelection,
    Cmd::Crop,
    Cmd::Cut,
    Cmd::Copy,
    Cmd::Paste,
    Cmd::Delete,
    Cmd::RemoveStripH,
    Cmd::RemoveStripV,
    Cmd::InsertStripH,
    Cmd::InsertStripV,
    Cmd::RotateRight,
    Cmd::RotateLeft,
    Cmd::Rotate180,
    Cmd::FlipH,
    Cmd::FlipV,
    Cmd::RotateFree,
    Cmd::Resize,
    Cmd::CanvasSize,
    Cmd::ExpandCanvas,
    Cmd::Draw,
    Cmd::Caption,
    Cmd::MakeTransparent,
    Cmd::AdjustColors,
    Cmd::ReduceDither,
    Cmd::CountColors,
    Cmd::ColorPicker,
    Cmd::EdgeWatermark,
    Cmd::Reflection,
    Cmd::Grayscale,
    Cmd::Sepia,
    Cmd::Negative,
    Cmd::Sketch,
    Cmd::OilPainting,
    Cmd::SharpenBlur,
    Cmd::BlurSelection,
    Cmd::Spotlight,
    Cmd::ZoomIn,
    Cmd::ZoomOut,
    Cmd::ActualSize,
    Cmd::FitWindow,
    Cmd::FitWidth,
    Cmd::ZoomSelection,
    Cmd::CloseTab,
    Cmd::CloseOthers,
    Cmd::CloseLeft,
    Cmd::CloseRight,
    Cmd::CloseAll,
    Cmd::ConvertPdf,
    Cmd::JoinImages,
    Cmd::OpenSettings,
    Cmd::Help,
    Cmd::About,
    Cmd::PaintFill,
    Cmd::SendPending,
];

// Id layout: units 1..=UNITS.len(); parameterised commands live at kind * 0x100 + parameter.
const RECENT: u32 = 0x100;
const CAPTURE: u32 = 0x200;
const DELAY: u32 = 0x300;
const EXTERNAL: u32 = 0x400;
const REDUCE: u32 = 0x500;
const ZOOM: u32 = 0x600;
const NAVIGATE: u32 = 0x700;
const SHAPE: u32 = 0x800;

impl Cmd {
    /// Menu id of the command (never 0).
    pub fn id(self) -> u32 {
        match self {
            Cmd::Recent(i) => RECENT + i as u32,
            Cmd::Capture(a) => {
                CAPTURE + Action::ALL.iter().position(|x| *x == a).unwrap_or(0) as u32
            }
            Cmd::Delay(s) => DELAY + s as u32,
            Cmd::External(i) => EXTERNAL + i as u32,
            Cmd::Reduce(i) => REDUCE + i as u32,
            Cmd::Zoom(n) => ZOOM + n as u32,
            Cmd::Navigate(i) => NAVIGATE + i as u32,
            Cmd::SelShape(i) => SHAPE + i as u32,
            unit => UNITS
                .iter()
                .position(|c| *c == unit)
                .map(|p| p as u32 + 1)
                .unwrap_or(0),
        }
    }

    pub fn from_id(id: u32) -> Option<Cmd> {
        let (kind, n) = (id & !0xFF, (id & 0xFF) as u8);
        Some(match kind {
            0 => return UNITS.get((id as usize).checked_sub(1)?).copied(),
            RECENT => Cmd::Recent(n),
            CAPTURE => Cmd::Capture(*Action::ALL.get(n as usize)?),
            DELAY => Cmd::Delay(n),
            EXTERNAL => Cmd::External(n),
            REDUCE => Cmd::Reduce(n),
            ZOOM => Cmd::Zoom(n),
            NAVIGATE => Cmd::Navigate(n),
            SHAPE => Cmd::SelShape(n),
            _ => return None,
        })
    }
}

// ---------------------------------------------------------------------- shortcuts

pub const CTRL: u8 = 1;
pub const SHIFT: u8 = 2;
pub const ALT: u8 = 4;

/// Keyboard shortcuts of the editor. A command may appear several times (alternative keys);
/// the first entry is the one shown in menus.
pub const SHORTCUTS: &[(Cmd, KeyCode, u8)] = &[
    (Cmd::New, KeyCode::N, CTRL),
    (Cmd::Open, KeyCode::O, CTRL),
    (Cmd::ImportClipboard, KeyCode::V, CTRL | SHIFT),
    (Cmd::SaveAs, KeyCode::S, CTRL),
    (Cmd::SaveSelection, KeyCode::S, ALT),
    (Cmd::SaveAll, KeyCode::S, CTRL | SHIFT),
    (Cmd::OpenLocation, KeyCode::W, 0),
    (Cmd::Print, KeyCode::P, CTRL),
    (Cmd::Close, KeyCode::X, ALT),
    (Cmd::Undo, KeyCode::Z, CTRL),
    (Cmd::Redo, KeyCode::Y, CTRL),
    (Cmd::SelectAll, KeyCode::A, CTRL),
    (Cmd::SelectNone, KeyCode::D, CTRL),
    (Cmd::SetSelectionSize, KeyCode::J, CTRL),
    (Cmd::InvertSelection, KeyCode::I, CTRL | SHIFT),
    (Cmd::Crop, KeyCode::X, 0),
    (Cmd::Cut, KeyCode::X, CTRL),
    (Cmd::Copy, KeyCode::C, CTRL),
    (Cmd::Paste, KeyCode::V, CTRL),
    (Cmd::Delete, KeyCode::Delete, 0),
    (Cmd::Resize, KeyCode::R, CTRL),
    (Cmd::CanvasSize, KeyCode::K, CTRL),
    (Cmd::ExpandCanvas, KeyCode::Q, CTRL),
    (Cmd::Draw, KeyCode::D, 0),
    (Cmd::Caption, KeyCode::T, 0),
    (Cmd::MakeTransparent, KeyCode::T, CTRL),
    (Cmd::AdjustColors, KeyCode::E, CTRL),
    (Cmd::CountColors, KeyCode::O, CTRL | SHIFT),
    (Cmd::ColorPicker, KeyCode::P, CTRL | SHIFT),
    (Cmd::EdgeWatermark, KeyCode::G, 0),
    (Cmd::Reflection, KeyCode::F, 0),
    (Cmd::Negative, KeyCode::I, CTRL),
    (Cmd::SharpenBlur, KeyCode::U, 0),
    (Cmd::BlurSelection, KeyCode::B, 0),
    (Cmd::Spotlight, KeyCode::O, 0),
    (Cmd::ZoomIn, KeyCode::Equal, 0),
    (Cmd::ZoomIn, KeyCode::KpAdd, 0),
    (Cmd::ZoomIn, KeyCode::Equal, SHIFT),
    (Cmd::ZoomOut, KeyCode::Minus, 0),
    (Cmd::ZoomOut, KeyCode::KpSubtract, 0),
    (Cmd::ActualSize, KeyCode::Key1, 0),
    (Cmd::ActualSize, KeyCode::Kp1, 0),
    (Cmd::FitWindow, KeyCode::Key0, 0),
    (Cmd::FitWindow, KeyCode::Kp0, 0),
    (Cmd::FitWidth, KeyCode::K, 0),
    (Cmd::ZoomSelection, KeyCode::Z, 0),
    (Cmd::Zoom(1), KeyCode::Key1, 0),
    (Cmd::Zoom(2), KeyCode::Key2, 0),
    (Cmd::Zoom(3), KeyCode::Key3, 0),
    (Cmd::Zoom(4), KeyCode::Key4, 0),
    (Cmd::Zoom(5), KeyCode::Key5, 0),
    (Cmd::Zoom(6), KeyCode::Key6, 0),
    (Cmd::Zoom(7), KeyCode::Key7, 0),
    (Cmd::Zoom(8), KeyCode::Key8, 0),
    (Cmd::Zoom(9), KeyCode::Key9, 0),
    (Cmd::Zoom(2), KeyCode::Kp2, 0),
    (Cmd::Zoom(3), KeyCode::Kp3, 0),
    (Cmd::Zoom(4), KeyCode::Kp4, 0),
    (Cmd::Zoom(5), KeyCode::Kp5, 0),
    (Cmd::Zoom(6), KeyCode::Kp6, 0),
    (Cmd::Zoom(7), KeyCode::Kp7, 0),
    (Cmd::Zoom(8), KeyCode::Kp8, 0),
    (Cmd::Zoom(9), KeyCode::Kp9, 0),
    (Cmd::CloseTab, KeyCode::Q, ALT),
    (Cmd::CloseAll, KeyCode::Q, CTRL | SHIFT),
    (Cmd::ConvertPdf, KeyCode::G, CTRL),
    (Cmd::JoinImages, KeyCode::H, CTRL),
    (Cmd::OpenSettings, KeyCode::F12, 0),
    (Cmd::Help, KeyCode::F1, 0),
];

fn key_name(k: KeyCode) -> String {
    let s = match k {
        KeyCode::Delete => "Del",
        KeyCode::Equal | KeyCode::KpAdd => "+",
        KeyCode::Minus | KeyCode::KpSubtract => "-",
        KeyCode::F1 => "F1",
        KeyCode::F12 => "F12",
        KeyCode::Key0 => "0",
        KeyCode::Key1 => "1",
        KeyCode::Key2 => "2",
        KeyCode::Key3 => "3",
        KeyCode::Key4 => "4",
        KeyCode::Key5 => "5",
        KeyCode::Key6 => "6",
        KeyCode::Key7 => "7",
        KeyCode::Key8 => "8",
        KeyCode::Key9 => "9",
        other => return format!("{:?}", other),
    };
    s.to_string()
}

/// Text shown next to a menu item ("Ctrl+Shift+S"), if the command has a shortcut.
pub fn shortcut_label(cmd: Cmd) -> Option<String> {
    let (_, key, mods) = SHORTCUTS.iter().find(|(c, _, _)| *c == cmd)?;
    let mut s = String::new();
    for (bit, name) in [(CTRL, "Ctrl+"), (SHIFT, "Shift+"), (ALT, "Alt+")] {
        if mods & bit != 0 {
            s.push_str(name);
        }
    }
    s.push_str(&key_name(*key));
    Some(s)
}

/// First command whose shortcut matches the pressed key with exactly these modifiers.
pub fn match_shortcut(pressed: &[KeyCode], mods: u8) -> Option<Cmd> {
    SHORTCUTS
        .iter()
        .find(|(_, k, m)| *m == mods && pressed.contains(k))
        .map(|(c, _, _)| *c)
}

// ---------------------------------------------------------------------- menu model

/// Everything the menus need to know about the application, gathered once when a menu opens.
#[derive(Clone, Debug, Default)]
pub struct MenuState {
    pub has_selection: bool,
    pub can_invert: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub clipboard_image: bool,
    pub floating: bool,
    pub has_path: bool,
    pub tab_count: usize,
    pub active_tab: usize,
    pub tab_titles: Vec<String>,
    pub recent: Vec<String>,
    pub external_editors: Vec<String>,
    pub dither: bool,
    pub delay_secs: u32,
    pub include_cursor: bool,
    pub also_clipboard: bool,
    pub auto_caption: bool,
    pub auto_edge: bool,
    pub hotkeys: Vec<(Action, String)>,
    pub has_doc: bool,
}

/// Titles of the menu bar, in order.
pub const MENU_TITLES: [&str; 10] = [
    "Arquivo",
    "Capturar",
    "Editar",
    "Cores",
    "Efeitos",
    "Exibir",
    "Abas",
    "Ferramentas",
    "Configurações",
    "Ajuda",
];

pub fn menu(index: usize, s: &MenuState) -> Vec<MenuItem> {
    match index {
        0 => file_menu(s),
        1 => capture_menu(s),
        2 => edit_menu(s),
        3 => colors_menu(s),
        4 => effects_menu(s),
        5 => view_menu(s),
        6 => tabs_menu(s),
        7 => tools_menu(s),
        8 => settings_menu(s),
        _ => help_menu(s),
    }
}

/// Menu entry for `cmd` with its shortcut appended after a tab (native accelerator column).
fn it(cmd: Cmd, label: &str) -> MenuItem {
    let text = match shortcut_label(cmd) {
        Some(k) => format!("{label}\t{k}"),
        None => label.to_string(),
    };
    MenuItem::item(cmd.id(), &text)
}

fn needs_doc(item: MenuItem, s: &MenuState) -> MenuItem {
    let on = item.enabled && s.has_doc;
    item.enabled(on)
}

pub fn file_menu(s: &MenuState) -> Vec<MenuItem> {
    let recent: Vec<MenuItem> = if s.recent.is_empty() {
        vec![MenuItem::item(0, "(vazio)").enabled(false)]
    } else {
        let mut v: Vec<MenuItem> = s
            .recent
            .iter()
            .take(10)
            .enumerate()
            .map(|(i, p)| {
                MenuItem::item(
                    Cmd::Recent(i as u8).id(),
                    &menu_escape(&format!("{} {}", i + 1, short_path(p))),
                )
            })
            .collect();
        v.push(MenuItem::sep());
        v.push(MenuItem::item(Cmd::ClearRecent.id(), "Limpar lista"));
        v
    };
    vec![
        it(Cmd::New, "Novo..."),
        it(Cmd::Open, "Abrir..."),
        it(Cmd::ImportClipboard, "Importar da área de transferência").enabled(s.clipboard_image),
        MenuItem::sep(),
        needs_doc(it(Cmd::SaveAs, "Salvar como..."), s),
        it(Cmd::SaveSelection, "Salvar seleção como...").enabled(s.has_selection),
        needs_doc(it(Cmd::SaveAll, "Salvar tudo"), s),
        MenuItem::sep(),
        MenuItem::sub("Arquivos recentes", recent),
        it(Cmd::OpenLocation, "Abrir local do último arquivo").enabled(s.has_path),
        MenuItem::sep(),
        needs_doc(it(Cmd::Print, "Imprimir..."), s),
        MenuItem::sep(),
        it(Cmd::Close, "Fechar"),
    ]
}

/// `&` introduces a mnemonic in native menus; double it so file names show literally.
fn menu_escape(s: &str) -> String {
    s.replace('&', "&&")
}

/// File name plus parent folder, shortened for the Recent Files list.
pub fn short_path(p: &str) -> String {
    let n = p.chars().count();
    if n <= 60 {
        return p.to_string();
    }
    let tail: String = p.chars().skip(n - 56).collect();
    format!("...{tail}")
}

fn capture_item(a: Action, label: &str, s: &MenuState) -> MenuItem {
    let key = s
        .hotkeys
        .iter()
        .find(|(x, _)| *x == a)
        .map(|(_, k)| k.replace("PrintScreen", "PrtSc"))
        .filter(|k| !k.is_empty());
    let text = match key {
        Some(k) => format!("{label}\t{k}"),
        None => label.to_string(),
    };
    MenuItem::item(Cmd::Capture(a).id(), &text)
}

pub const DELAYS: [u32; 10] = [0, 1, 2, 3, 4, 5, 10, 15, 20, 30];

pub fn capture_menu(s: &MenuState) -> Vec<MenuItem> {
    let delays: Vec<MenuItem> = DELAYS
        .iter()
        .map(|d| {
            let label = if *d == 0 {
                "Sem atraso".to_string()
            } else {
                format!("{d} s")
            };
            MenuItem::item(Cmd::Delay(*d as u8).id(), &label).checked(s.delay_secs == *d)
        })
        .collect();
    vec![
        capture_item(Action::ActiveWindow, "Capturar janela ativa", s),
        capture_item(Action::WindowObject, "Capturar janela / objeto", s),
        capture_item(Action::Rectangle, "Capturar região retangular", s),
        capture_item(Action::Freehand, "Capturar região à mão livre", s),
        capture_item(Action::FullScreen, "Capturar tela inteira", s),
        capture_item(Action::Scrolling, "Capturar janela com rolagem", s),
        capture_item(Action::Fixed, "Capturar região de tamanho fixo", s),
        capture_item(Action::RepeatLast, "Repetir última captura", s),
        MenuItem::sep(),
        MenuItem::sub("Atraso antes da captura", delays),
        it(Cmd::ToggleCursor, "Incluir ponteiro do mouse").checked(s.include_cursor),
        it(Cmd::ToggleClipboard, "Copiar para a área de transferência").checked(s.also_clipboard),
        it(Cmd::ToggleAutoCaption, "Legenda automática").checked(s.auto_caption),
        it(Cmd::ToggleAutoEdge, "Borda/marca d'água automática").checked(s.auto_edge),
    ]
}

pub fn edit_menu(s: &MenuState) -> Vec<MenuItem> {
    let mut externals = vec![MenuItem::item(Cmd::External(0).id(), "Paint")];
    for (i, name) in s.external_editors.iter().enumerate().take(30) {
        externals.push(MenuItem::item(
            Cmd::External(i as u8 + 1).id(),
            &menu_escape(name),
        ));
    }
    let sel = s.has_selection;
    let strip = vec![
        it(Cmd::RemoveStripH, "Remover faixa horizontal"),
        it(Cmd::RemoveStripV, "Remover faixa vertical"),
        MenuItem::sep(),
        it(Cmd::InsertStripH, "Inserir faixa horizontal"),
        it(Cmd::InsertStripV, "Inserir faixa vertical"),
    ];
    let rotate = vec![
        it(Cmd::RotateRight, "90° para a direita"),
        it(Cmd::RotateLeft, "90° para a esquerda"),
        it(Cmd::Rotate180, "180°"),
        MenuItem::sep(),
        it(Cmd::FlipH, "Espelhar horizontalmente"),
        it(Cmd::FlipV, "Espelhar verticalmente"),
        MenuItem::sep(),
        it(Cmd::RotateFree, "Ângulo livre..."),
    ];
    vec![
        it(Cmd::Undo, "Desfazer").enabled(s.can_undo),
        it(Cmd::Redo, "Refazer").enabled(s.can_redo),
        MenuItem::sep(),
        needs_doc(MenuItem::sub("Editar com programas externos", externals), s),
        MenuItem::sep(),
        needs_doc(it(Cmd::SelectAll, "Selecionar tudo"), s),
        it(Cmd::SelectNone, "Selecionar nada").enabled(sel),
        needs_doc(
            it(Cmd::SetSelectionSize, "Definir tamanho da seleção..."),
            s,
        ),
        it(Cmd::InvertSelection, "Inverter seleção").enabled(sel && s.can_invert),
        MenuItem::sep(),
        it(Cmd::Crop, "Recortar").enabled(sel),
        it(Cmd::Cut, "Cortar").enabled(sel || s.floating),
        needs_doc(it(Cmd::Copy, "Copiar"), s),
        it(Cmd::Paste, "Colar").enabled(s.clipboard_image && s.has_doc),
        it(Cmd::Delete, "Excluir").enabled(sel || s.floating),
        MenuItem::sub("Remover faixa / Inserir faixa", strip).enabled(sel),
        MenuItem::sep(),
        needs_doc(MenuItem::sub("Girar", rotate), s),
        needs_doc(it(Cmd::Resize, "Redimensionar..."), s),
        needs_doc(it(Cmd::CanvasSize, "Tamanho da tela..."), s),
        needs_doc(it(Cmd::ExpandCanvas, "Expandir tela..."), s),
        MenuItem::sep(),
        needs_doc(it(Cmd::Draw, "Desenhar texto, linha..."), s),
        needs_doc(it(Cmd::Caption, "Legenda..."), s),
        MenuItem::sep(),
        needs_doc(it(Cmd::MakeTransparent, "Tornar o fundo transparente"), s),
    ]
}

pub fn colors_menu(s: &MenuState) -> Vec<MenuItem> {
    let reduce = vec![
        MenuItem::item(Cmd::Reduce(0).id(), "256 cores"),
        MenuItem::item(Cmd::Reduce(1).id(), "16 cores"),
        MenuItem::item(Cmd::Reduce(2).id(), "2 cores (preto e branco)"),
        MenuItem::item(Cmd::Reduce(3).id(), "Tons de cinza (256 níveis)"),
        MenuItem::item(Cmd::Reduce(4).id(), "Tons de cinza (16 níveis)"),
        MenuItem::sep(),
        MenuItem::item(Cmd::ReduceDither.id(), "Usar pontilhado (dither)").checked(s.dither),
    ];
    vec![
        needs_doc(it(Cmd::AdjustColors, "Ajustar cores..."), s),
        MenuItem::sep(),
        needs_doc(MenuItem::sub("Reduzir cores", reduce), s),
        needs_doc(it(Cmd::CountColors, "Contar cores"), s),
        it(Cmd::ColorPicker, "Seletor de cor da tela"),
    ]
}

pub fn effects_menu(s: &MenuState) -> Vec<MenuItem> {
    vec![
        needs_doc(it(Cmd::EdgeWatermark, "Borda / marca d'água..."), s),
        needs_doc(it(Cmd::Reflection, "Reflexo"), s),
        MenuItem::sep(),
        needs_doc(it(Cmd::Grayscale, "Tons de cinza (preto e branco)"), s),
        needs_doc(it(Cmd::Sepia, "Sépia"), s),
        needs_doc(it(Cmd::Negative, "Negativo"), s),
        MenuItem::sep(),
        needs_doc(it(Cmd::Sketch, "Esboço"), s),
        needs_doc(it(Cmd::OilPainting, "Pintura a óleo"), s),
        MenuItem::sep(),
        needs_doc(it(Cmd::SharpenBlur, "Nitidez / desfoque..."), s),
        it(Cmd::BlurSelection, "Desfocar seleção").enabled(s.has_selection),
        it(Cmd::Spotlight, "Holofote").enabled(s.has_selection),
    ]
}

pub fn view_menu(s: &MenuState) -> Vec<MenuItem> {
    let mut v = vec![
        needs_doc(it(Cmd::ZoomIn, "Ampliar"), s),
        needs_doc(it(Cmd::ZoomOut, "Reduzir"), s),
        MenuItem::sep(),
        needs_doc(it(Cmd::ActualSize, "Tamanho real (100%)"), s),
        needs_doc(it(Cmd::FitWindow, "Ajustar à janela"), s),
        needs_doc(it(Cmd::FitWidth, "Ajustar à largura"), s),
        MenuItem::sep(),
        it(Cmd::ZoomSelection, "Ampliar seleção").enabled(s.has_selection),
        MenuItem::sep(),
    ];
    v.extend(zoom_list(s));
    v
}

/// "100%".."900%" entries, shared by the View menu and the toolbar zoom dropdown.
pub fn zoom_list(s: &MenuState) -> Vec<MenuItem> {
    (1..=9u8)
        .map(|n| needs_doc(it(Cmd::Zoom(n), &format!("{}%", n as u32 * 100)), s))
        .collect()
}

pub fn tabs_menu(s: &MenuState) -> Vec<MenuItem> {
    let n = s.tab_count;
    let a = s.active_tab;
    let nav: Vec<MenuItem> = if s.tab_titles.is_empty() {
        vec![MenuItem::item(0, "(nenhuma aba)").enabled(false)]
    } else {
        s.tab_titles
            .iter()
            .enumerate()
            .take(60)
            .map(|(i, t)| {
                MenuItem::item(Cmd::Navigate(i as u8).id(), &menu_escape(t)).checked(i == a)
            })
            .collect()
    };
    vec![
        it(Cmd::CloseTab, "Fechar esta aba").enabled(n > 0),
        it(Cmd::CloseOthers, "Fechar outras abas").enabled(n > 1),
        it(Cmd::CloseLeft, "Fechar abas à esquerda").enabled(n > 0 && a > 0),
        it(Cmd::CloseRight, "Fechar abas à direita").enabled(n > 0 && a + 1 < n),
        it(Cmd::CloseAll, "Fechar todas as abas").enabled(n > 0),
        MenuItem::sep(),
        MenuItem::sub("Ir para", nav).enabled(n > 0),
    ]
}

pub fn tools_menu(_s: &MenuState) -> Vec<MenuItem> {
    vec![
        it(Cmd::ConvertPdf, "Converter imagens em um arquivo PDF..."),
        it(Cmd::JoinImages, "Juntar imagens lado a lado..."),
    ]
}

pub fn settings_menu(_s: &MenuState) -> Vec<MenuItem> {
    vec![it(Cmd::OpenSettings, "Configurações...")]
}

pub fn help_menu(_s: &MenuState) -> Vec<MenuItem> {
    vec![
        it(Cmd::Help, "Ajuda"),
        MenuItem::sep(),
        it(Cmd::About, "Sobre o ZashCapture"),
    ]
}

/// Native menu for the toolbar shape dropdown.
pub fn shape_menu(current: u8) -> Vec<MenuItem> {
    ["Retângulo", "Elipse", "Mão livre"]
        .iter()
        .enumerate()
        .map(|(i, l)| MenuItem::item(Cmd::SelShape(i as u8).id(), l).checked(current as usize == i))
        .collect()
}

/// Find an item (searching submenus) by command.
#[cfg(test)]
pub fn find(items: &[MenuItem], cmd: Cmd) -> Option<&MenuItem> {
    let id = cmd.id();
    for i in items {
        if !i.separator && i.id == id && i.children.is_empty() {
            return Some(i);
        }
        if let Some(f) = find(&i.children, cmd) {
            return Some(f);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> MenuState {
        MenuState {
            has_doc: true,
            tab_count: 1,
            tab_titles: vec!["A".into()],
            ..Default::default()
        }
    }

    #[test]
    fn ids_round_trip_and_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (i, c) in UNITS.iter().enumerate() {
            assert!(i < 0xFF, "too many unit commands");
            assert_eq!(Cmd::from_id(c.id()), Some(*c), "{c:?}");
            assert!(seen.insert(c.id()), "duplicate id for {c:?}");
        }
        for c in [
            Cmd::Recent(9),
            Cmd::Capture(Action::Fixed),
            Cmd::Delay(30),
            Cmd::External(3),
            Cmd::Reduce(4),
            Cmd::Zoom(9),
            Cmd::Navigate(12),
            Cmd::SelShape(2),
        ] {
            assert_eq!(Cmd::from_id(c.id()), Some(c));
            assert!(seen.insert(c.id()), "duplicate id for {c:?}");
        }
        assert_eq!(Cmd::from_id(0), None);
        assert_eq!(Cmd::from_id(0xFFFF), None);
    }

    #[test]
    fn every_unit_command_is_in_the_table() {
        // A command missing from UNITS would get id 0 and be unreachable from menus.
        for c in [
            Cmd::New,
            Cmd::Spotlight,
            Cmd::PaintFill,
            Cmd::SendPending,
            Cmd::About,
            Cmd::ZoomSelection,
        ] {
            assert_ne!(c.id(), 0, "{c:?}");
        }
    }

    #[test]
    fn shortcut_labels_match_reference() {
        assert_eq!(shortcut_label(Cmd::SaveAs).as_deref(), Some("Ctrl+S"));
        assert_eq!(
            shortcut_label(Cmd::SaveAll).as_deref(),
            Some("Ctrl+Shift+S")
        );
        assert_eq!(shortcut_label(Cmd::SaveSelection).as_deref(), Some("Alt+S"));
        assert_eq!(shortcut_label(Cmd::Close).as_deref(), Some("Alt+X"));
        assert_eq!(shortcut_label(Cmd::Crop).as_deref(), Some("X"));
        assert_eq!(shortcut_label(Cmd::Delete).as_deref(), Some("Del"));
        assert_eq!(shortcut_label(Cmd::ZoomIn).as_deref(), Some("+"));
        assert_eq!(shortcut_label(Cmd::ZoomOut).as_deref(), Some("-"));
        assert_eq!(shortcut_label(Cmd::Zoom(7)).as_deref(), Some("7"));
        assert_eq!(shortcut_label(Cmd::OpenSettings).as_deref(), Some("F12"));
        assert_eq!(
            shortcut_label(Cmd::CloseAll).as_deref(),
            Some("Ctrl+Shift+Q")
        );
        assert_eq!(
            shortcut_label(Cmd::InvertSelection).as_deref(),
            Some("Ctrl+Shift+I")
        );
        assert_eq!(shortcut_label(Cmd::Undo).as_deref(), Some("Ctrl+Z"));
        assert_eq!(shortcut_label(Cmd::RotateFree), None);
    }

    #[test]
    fn shortcut_matching_requires_exact_modifiers() {
        assert_eq!(match_shortcut(&[KeyCode::S], CTRL), Some(Cmd::SaveAs));
        assert_eq!(
            match_shortcut(&[KeyCode::S], CTRL | SHIFT),
            Some(Cmd::SaveAll)
        );
        assert_eq!(match_shortcut(&[KeyCode::S], ALT), Some(Cmd::SaveSelection));
        assert_eq!(match_shortcut(&[KeyCode::X], 0), Some(Cmd::Crop));
        assert_eq!(match_shortcut(&[KeyCode::X], CTRL), Some(Cmd::Cut));
        assert_eq!(match_shortcut(&[KeyCode::X], ALT), Some(Cmd::Close));
        assert_eq!(match_shortcut(&[KeyCode::KpAdd], 0), Some(Cmd::ZoomIn));
        assert_eq!(match_shortcut(&[KeyCode::Equal], SHIFT), Some(Cmd::ZoomIn));
        assert_eq!(match_shortcut(&[KeyCode::Q], CTRL), Some(Cmd::ExpandCanvas));
        assert_eq!(match_shortcut(&[KeyCode::Q], ALT), Some(Cmd::CloseTab));
        assert_eq!(match_shortcut(&[KeyCode::J], SHIFT | ALT), None);
    }

    #[test]
    fn shortcuts_are_not_ambiguous() {
        for (i, (c1, k1, m1)) in SHORTCUTS.iter().enumerate() {
            for (c2, k2, m2) in &SHORTCUTS[i + 1..] {
                if k1 == k2 && m1 == m2 {
                    // only the 100% alias may share a key with Actual Size
                    assert!(
                        matches!((c1, c2), (Cmd::ActualSize, Cmd::Zoom(1))),
                        "{c1:?} and {c2:?} share a shortcut"
                    );
                }
            }
        }
    }

    #[test]
    fn file_menu_follows_reference_order() {
        let m = file_menu(&st());
        let labels: Vec<String> = m
            .iter()
            .map(|i| {
                if i.separator {
                    "-".into()
                } else {
                    i.label.split('\t').next().unwrap().to_string()
                }
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Novo...",
                "Abrir...",
                "Importar da área de transferência",
                "-",
                "Salvar como...",
                "Salvar seleção como...",
                "Salvar tudo",
                "-",
                "Arquivos recentes",
                "Abrir local do último arquivo",
                "-",
                "Imprimir...",
                "-",
                "Fechar"
            ]
        );
        assert!(find(&m, Cmd::SaveAs).unwrap().label.ends_with("\tCtrl+S"));
    }

    #[test]
    fn file_menu_enabled_states() {
        let mut s = st();
        let m = file_menu(&s);
        assert!(!find(&m, Cmd::ImportClipboard).unwrap().enabled);
        assert!(!find(&m, Cmd::SaveSelection).unwrap().enabled);
        assert!(!find(&m, Cmd::OpenLocation).unwrap().enabled);
        assert!(find(&m, Cmd::New).unwrap().enabled);
        s.clipboard_image = true;
        s.has_selection = true;
        s.has_path = true;
        let m = file_menu(&s);
        assert!(find(&m, Cmd::ImportClipboard).unwrap().enabled);
        assert!(find(&m, Cmd::SaveSelection).unwrap().enabled);
        assert!(find(&m, Cmd::OpenLocation).unwrap().enabled);
        // without a document nothing can be saved or sent
        let m = file_menu(&MenuState::default());
        assert!(!find(&m, Cmd::SaveAs).unwrap().enabled);
        assert!(!find(&m, Cmd::Print).unwrap().enabled);
        assert!(find(&m, Cmd::Open).unwrap().enabled);
        assert!(find(&m, Cmd::Close).unwrap().enabled);
    }

    #[test]
    fn recent_files_submenu() {
        let mut s = st();
        let m = file_menu(&s);
        let sub = m.iter().find(|i| i.label == "Arquivos recentes").unwrap();
        assert!(!sub.children[0].enabled);
        s.recent = (0..12).map(|i| format!("C:\\a\\b&{i}.png")).collect();
        let m = file_menu(&s);
        let sub = m.iter().find(|i| i.label == "Arquivos recentes").unwrap();
        assert_eq!(sub.children.len(), 12); // 10 files + separator + clear
        assert_eq!(sub.children[0].id, Cmd::Recent(0).id());
        assert!(
            sub.children[0].label.contains("&&0"),
            "ampersand must be escaped"
        );
        assert!(sub.children.last().unwrap().label == "Limpar lista");
    }

    #[test]
    fn edit_menu_states_follow_selection_and_history() {
        let mut s = st();
        let m = edit_menu(&s);
        for c in [
            Cmd::Undo,
            Cmd::Redo,
            Cmd::SelectNone,
            Cmd::InvertSelection,
            Cmd::Crop,
            Cmd::Cut,
            Cmd::Delete,
            Cmd::Paste,
        ] {
            assert!(!find(&m, c).unwrap().enabled, "{c:?} should be disabled");
        }
        for c in [
            Cmd::SelectAll,
            Cmd::SetSelectionSize,
            Cmd::Copy,
            Cmd::Resize,
            Cmd::CanvasSize,
            Cmd::ExpandCanvas,
            Cmd::Caption,
            Cmd::MakeTransparent,
        ] {
            assert!(find(&m, c).unwrap().enabled, "{c:?} should be enabled");
        }
        assert!(
            !m.iter()
                .find(|i| i.label == "Remover faixa / Inserir faixa")
                .unwrap()
                .enabled
        );
        s.has_selection = true;
        s.can_invert = true;
        s.can_undo = true;
        s.clipboard_image = true;
        let m = edit_menu(&s);
        for c in [
            Cmd::Undo,
            Cmd::SelectNone,
            Cmd::InvertSelection,
            Cmd::Crop,
            Cmd::Cut,
            Cmd::Delete,
            Cmd::Paste,
        ] {
            assert!(find(&m, c).unwrap().enabled, "{c:?} should be enabled");
        }
        assert!(!find(&m, Cmd::Redo).unwrap().enabled);
        assert!(
            m.iter()
                .find(|i| i.label == "Remover faixa / Inserir faixa")
                .unwrap()
                .enabled
        );
        // inverting a selection that covers the whole image is meaningless
        s.can_invert = false;
        assert!(!find(&edit_menu(&s), Cmd::InvertSelection).unwrap().enabled);
        // a floating pasted layer can be cut/deleted even without a selection
        let f = MenuState {
            floating: true,
            has_doc: true,
            ..Default::default()
        };
        assert!(find(&edit_menu(&f), Cmd::Delete).unwrap().enabled);
    }

    #[test]
    fn edit_menu_external_editors_list_paint_first() {
        let mut s = st();
        s.external_editors = vec!["GIMP".into(), "Paint.NET".into()];
        let m = edit_menu(&s);
        let sub = m
            .iter()
            .find(|i| i.label == "Editar com programas externos")
            .unwrap();
        let ids: Vec<u32> = sub.children.iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [
                Cmd::External(0).id(),
                Cmd::External(1).id(),
                Cmd::External(2).id()
            ]
        );
        assert_eq!(sub.children[0].label, "Paint");
        assert_eq!(sub.children[2].label, "Paint.NET");
    }

    #[test]
    fn colors_effects_menus() {
        let mut s = st();
        let m = colors_menu(&s);
        assert!(find(&m, Cmd::AdjustColors)
            .unwrap()
            .label
            .ends_with("Ctrl+E"));
        assert!(find(&m, Cmd::CountColors)
            .unwrap()
            .label
            .ends_with("Ctrl+Shift+O"));
        assert!(find(&m, Cmd::ColorPicker)
            .unwrap()
            .label
            .ends_with("Ctrl+Shift+P"));
        assert!(find(&m, Cmd::ColorPicker).unwrap().enabled);
        assert!(!find(&m, Cmd::ReduceDither).unwrap().checked);
        s.dither = true;
        assert!(find(&colors_menu(&s), Cmd::ReduceDither).unwrap().checked);
        assert_eq!(
            (0..5)
                .filter(|i| find(&colors_menu(&s), Cmd::Reduce(*i)).is_some())
                .count(),
            5
        );
        let e = effects_menu(&s);
        assert!(find(&e, Cmd::Negative).unwrap().label.ends_with("Ctrl+I"));
        assert!(find(&e, Cmd::EdgeWatermark).unwrap().label.ends_with("\tG"));
        assert!(
            !find(&e, Cmd::Spotlight).unwrap().enabled,
            "spotlight needs a selection"
        );
        s.has_selection = true;
        assert!(find(&effects_menu(&s), Cmd::Spotlight).unwrap().enabled);
        assert!(find(&effects_menu(&s), Cmd::BlurSelection).unwrap().enabled);
        assert_eq!(effects_menu(&s).iter().filter(|i| i.separator).count(), 3);
    }

    #[test]
    fn view_menu_has_nine_zoom_levels_and_selection_zoom_state() {
        let mut s = st();
        let m = view_menu(&s);
        for n in 1..=9u8 {
            let it = find(&m, Cmd::Zoom(n)).unwrap();
            assert!(it.label.starts_with(&format!("{}%", n as u32 * 100)));
            assert!(it.label.ends_with(&format!("\t{n}")));
        }
        assert!(!find(&m, Cmd::ZoomSelection).unwrap().enabled);
        s.has_selection = true;
        assert!(find(&view_menu(&s), Cmd::ZoomSelection).unwrap().enabled);
        assert!(find(&m, Cmd::FitWidth).unwrap().label.ends_with("\tK"));
        assert!(find(&m, Cmd::FitWindow).unwrap().label.ends_with("\t0"));
        assert_eq!(zoom_list(&s).len(), 9);
    }

    #[test]
    fn tabs_menu_enabled_states() {
        let mut s = MenuState {
            tab_count: 1,
            active_tab: 0,
            tab_titles: vec!["A".into()],
            ..Default::default()
        };
        let m = tabs_menu(&s);
        assert!(find(&m, Cmd::CloseTab).unwrap().enabled);
        assert!(!find(&m, Cmd::CloseOthers).unwrap().enabled);
        assert!(!find(&m, Cmd::CloseLeft).unwrap().enabled);
        assert!(!find(&m, Cmd::CloseRight).unwrap().enabled);
        assert!(find(&m, Cmd::CloseAll)
            .unwrap()
            .label
            .ends_with("Ctrl+Shift+Q"));
        s.tab_count = 3;
        s.active_tab = 1;
        s.tab_titles = vec!["A".into(), "B".into(), "C".into()];
        let m = tabs_menu(&s);
        for c in [Cmd::CloseOthers, Cmd::CloseLeft, Cmd::CloseRight] {
            assert!(find(&m, c).unwrap().enabled);
        }
        assert!(find(&m, Cmd::Navigate(1)).unwrap().checked);
        assert!(!find(&m, Cmd::Navigate(0)).unwrap().checked);
        s.active_tab = 2;
        assert!(!find(&tabs_menu(&s), Cmd::CloseRight).unwrap().enabled);
        s.active_tab = 0;
        assert!(!find(&tabs_menu(&s), Cmd::CloseLeft).unwrap().enabled);
    }

    #[test]
    fn capture_menu_reflects_settings() {
        let mut s = st();
        s.delay_secs = 3;
        s.include_cursor = true;
        s.hotkeys = vec![
            (Action::Scrolling, "Ctrl+Alt+PrintScreen".into()),
            (Action::Fixed, String::new()),
        ];
        let m = capture_menu(&s);
        assert_eq!(
            m.iter()
                .filter(|i| !i.separator && i.children.is_empty())
                .count(),
            8 + 4
        );
        assert!(find(&m, Cmd::Capture(Action::Scrolling))
            .unwrap()
            .label
            .ends_with("\tCtrl+Alt+PrtSc"));
        assert!(!find(&m, Cmd::Capture(Action::Fixed))
            .unwrap()
            .label
            .contains('\t'));
        assert!(find(&m, Cmd::Delay(3)).unwrap().checked);
        assert!(!find(&m, Cmd::Delay(0)).unwrap().checked);
        assert!(find(&m, Cmd::ToggleCursor).unwrap().checked);
        assert!(!find(&m, Cmd::ToggleAutoEdge).unwrap().checked);
        assert!(find(&m, Cmd::Capture(Action::RepeatLast)).unwrap().enabled);
    }

    #[test]
    fn small_menus_and_title_list() {
        assert_eq!(MENU_TITLES.len(), 10);
        for i in 0..MENU_TITLES.len() {
            assert!(!menu(i, &st()).is_empty());
        }
        assert!(find(&settings_menu(&st()), Cmd::OpenSettings)
            .unwrap()
            .label
            .ends_with("F12"));
        assert!(find(&help_menu(&st()), Cmd::Help)
            .unwrap()
            .label
            .ends_with("F1"));
        assert!(find(&tools_menu(&st()), Cmd::ConvertPdf)
            .unwrap()
            .label
            .ends_with("Ctrl+G"));
        assert!(find(&tools_menu(&st()), Cmd::JoinImages)
            .unwrap()
            .label
            .ends_with("Ctrl+H"));
        assert!(find(&shape_menu(1), Cmd::SelShape(1)).unwrap().checked);
    }

    #[test]
    fn short_path_keeps_the_tail() {
        assert_eq!(short_path("C:\\a.png"), "C:\\a.png");
        let long = format!("C:\\{}\\file.png", "x".repeat(100));
        let s = short_path(&long);
        assert!(s.starts_with("...") && s.ends_with("file.png") && s.chars().count() < 62);
    }
}
