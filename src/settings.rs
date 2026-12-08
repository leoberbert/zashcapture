//! Persistent preferences, stored as JSON in %APPDATA%\ZashCapture\settings.json.

use crate::img::Format;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Dest {
    Editor,
    Clipboard,
    /// Automatic save into the output folder ("To File (Auto Save)").
    File,
    Printer,
    /// "Save As" dialog ("To File").
    FileDialog,
}

impl Dest {
    /// Menu order of the reference Output menu.
    pub const ALL: [Dest; 5] = [
        Dest::Editor,
        Dest::Clipboard,
        Dest::FileDialog,
        Dest::File,
        Dest::Printer,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Dest::Editor => "Para o editor",
            Dest::Clipboard => "Para a área de transferência",
            Dest::File => "Para arquivo (salvar automaticamente)",
            Dest::FileDialog => "Para arquivo",
            Dest::Printer => "Para a impressora",
        }
    }
}

/// Settings files from older builds may name a destination that no longer exists; use the editor.
fn dest_or_editor<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Dest, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or(Dest::Editor))
}

/// Everything a hotkey can trigger. The numeric id is what the hotkey thread reports.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash)]
pub enum Action {
    ActiveWindow,
    WindowObject,
    Rectangle,
    Freehand,
    FullScreen,
    Scrolling,
    Fixed,
    Recorder,
    RepeatLast,
    ImportClipboard,
    Magnifier,
    ColorPicker,
    Crosshair,
    Ruler,
    ActivateToolbar,
}

impl Action {
    pub const ALL: [Action; 15] = [
        Action::FullScreen,
        Action::ActiveWindow,
        Action::WindowObject,
        Action::Rectangle,
        Action::Freehand,
        Action::Scrolling,
        Action::Fixed,
        Action::Recorder,
        Action::RepeatLast,
        Action::ImportClipboard,
        Action::Magnifier,
        Action::ColorPicker,
        Action::Crosshair,
        Action::Ruler,
        Action::ActivateToolbar,
    ];
    pub fn id(self) -> i32 {
        Action::ALL.iter().position(|a| *a == self).unwrap() as i32 + 1
    }
    pub fn from_id(id: i32) -> Option<Action> {
        Action::ALL.get((id - 1) as usize).copied()
    }
    pub fn label(self) -> &'static str {
        match self {
            Action::ActiveWindow => "Janela ativa",
            Action::WindowObject => "Janela / objeto",
            Action::Rectangle => "Região retangular",
            Action::Freehand => "Região livre",
            Action::FullScreen => "Tela inteira",
            Action::Scrolling => "Janela rolável",
            Action::Fixed => "Região de tamanho fixo",
            Action::Recorder => "Gravador de tela",
            Action::RepeatLast => "Repetir última captura",
            Action::ImportClipboard => "Importar da área de transferência",
            Action::Magnifier => "Lupa de tela",
            Action::ColorPicker => "Conta-gotas de tela",
            Action::Crosshair => "Mira de tela",
            Action::Ruler => "Régua de tela",
            Action::ActivateToolbar => "Ativar a barra",
        }
    }
    /// Defaults as shown by the running reference (Settings > Hotkeys); the others start unassigned.
    pub fn default_hotkey(self) -> &'static str {
        match self {
            Action::FullScreen => "PrintScreen",
            Action::ActiveWindow => "Shift+PrintScreen",
            Action::WindowObject => "Alt+PrintScreen",
            Action::Rectangle => "Ctrl+PrintScreen",
            Action::Freehand => "Ctrl+Shift+PrintScreen",
            Action::Scrolling => "Ctrl+Alt+PrintScreen",
            Action::Fixed => "Ctrl+Shift+Alt+PrintScreen",
            _ => "",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dark_theme: bool,
    #[serde(deserialize_with = "dest_or_editor")]
    pub dest: Dest,
    pub also_clipboard: bool,
    pub save_dir: String,
    pub video_dir: String,
    pub format: Format,
    pub jpeg_quality: u8,
    pub file_prefix: String,
    pub file_template: String,
    pub delay_secs: u32,
    pub include_cursor: bool,
    pub fixed_w: u32,
    pub fixed_h: u32,
    /// Pause between auto-scroll steps in milliseconds (reference default 100).
    pub scroll_interval_ms: u32,
    pub hotkeys: Vec<(Action, String)>,
    pub hotkeys_enabled: bool,
    pub rec_fps: u32,
    pub rec_quality: u8,
    pub rec_cursor: bool,
    pub border_px: u32,
    pub last_action: Option<Action>,
    pub editor_color: [u8; 3],
    pub editor_width: f32,
    // ---- output options (Output menu)
    pub preview_in_editor: bool,
    pub auto_caption: bool,
    pub auto_edge: bool,
    /// 0 = drop shadow, 1 = frame, 2 = torn edge, 3 = fade edge.
    pub auto_edge_kind: u8,
    // ---- capture tab
    /// Full-screen capture: false = only the monitor under the cursor, true = every monitor.
    pub all_monitors: bool,
    pub convert_256_colors: bool,
    pub magnifier_while_selecting: bool,
    pub play_sound: bool,
    // ---- auto-save tab
    /// 24 (true colour), 256, 16 or 2 colours.
    pub autosave_colors: u16,
    pub autosave_gray: bool,
    pub show_saved_message: bool,
    pub open_output_folder: bool,
    pub open_external: bool,
    pub external_program: String,
    // ---- print tab
    pub print_direct: bool,
    // ---- toolbar tab
    pub run_at_startup: bool,
    /// Recently opened/saved files, newest first (at most 10).
    pub recent_files: Vec<String>,
    /// External image editors (name, executable path).
    pub external_editors: Vec<(String, String)>,
    /// Bit mask of optional toolbar buttons (see `extras::*`).
    pub toolbar_extras: u32,
    /// Clicking the toolbar close button minimises to the notification area instead of quitting.
    pub close_to_tray: bool,
    /// Last position of the floating toolbar (screen coordinates).
    pub toolbar_pos: Option<(i32, i32)>,
    /// Last region used by the screen recorder (x, y, w, h).
    pub rec_region: Option<(i32, i32, i32, i32)>,
    pub rec_mode: u8,
    pub rec_audio: bool,
    pub rec_highlight: bool,
    pub magnifier: crate::magnifier::MagnifierConfig,
    pub crosshair: crate::crosshair::CrosshairConfig,
    pub picker: crate::picker::PickerConfig,
    pub ruler: crate::ruler::RulerConfig,
}

/// Optional toolbar buttons selectable in Settings > Toolbar.
pub mod extras {
    pub const OPEN: u32 = 1;
    pub const RECORDER: u32 = 2;
    pub const REPEAT: u32 = 4;
    pub const MAGNIFIER: u32 = 8;
    pub const PICKER: u32 = 16;
    pub const CROSSHAIR: u32 = 32;
    pub const RULER: u32 = 64;
    pub const PDF: u32 = 128;
    pub const JOIN: u32 = 256;
    pub const ALL: u32 = 511;
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark_theme: true,
            dest: Dest::Editor,
            also_clipboard: false,
            save_dir: crate::win::user_folder("Pictures")
                .join("ZashCapture")
                .to_string_lossy()
                .into_owned(),
            video_dir: crate::win::user_folder("Videos")
                .join("ZashCapture")
                .to_string_lossy()
                .into_owned(),
            format: Format::Png,
            jpeg_quality: 90,
            file_prefix: "Captura".into(),
            file_template: "$Y-$M-$D_$H$N$S".into(),
            delay_secs: 0,
            include_cursor: false,
            fixed_w: 400,
            fixed_h: 300,
            scroll_interval_ms: 100,
            hotkeys: Action::ALL
                .iter()
                .map(|a| (*a, a.default_hotkey().to_string()))
                .collect(),
            hotkeys_enabled: true,
            rec_fps: 10,
            rec_quality: 75,
            rec_cursor: true,
            border_px: 0,
            last_action: None,
            editor_color: [230, 57, 70],
            editor_width: 4.0,
            preview_in_editor: false,
            auto_caption: false,
            auto_edge: false,
            auto_edge_kind: 0,
            all_monitors: false,
            convert_256_colors: false,
            magnifier_while_selecting: true,
            play_sound: true,
            autosave_colors: 24,
            autosave_gray: false,
            show_saved_message: false,
            open_output_folder: false,
            open_external: false,
            external_program: String::new(),
            print_direct: false,
            run_at_startup: false,
            recent_files: Vec::new(),
            external_editors: Vec::new(),
            toolbar_extras: extras::OPEN | extras::RECORDER,
            close_to_tray: false,
            toolbar_pos: None,
            rec_region: None,
            rec_mode: 1,
            rec_audio: false,
            rec_highlight: false,
            magnifier: Default::default(),
            crosshair: Default::default(),
            picker: Default::default(),
            ruler: Default::default(),
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        crate::win::app_data_dir().join("settings.json")
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str::<Settings>(&t).ok())
            .map(|mut s| {
                s.sanitize();
                s
            })
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let p = Self::path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(p, json).map_err(|e| e.to_string())
    }

    /// Clamp values so a hand-edited file can't break the app, and make sure every action has a hotkey slot.
    pub fn sanitize(&mut self) {
        self.jpeg_quality = self.jpeg_quality.clamp(10, 100);
        self.delay_secs = self.delay_secs.min(30);
        self.fixed_w = self.fixed_w.clamp(16, 16000);
        self.fixed_h = self.fixed_h.clamp(16, 16000);
        self.scroll_interval_ms = self.scroll_interval_ms.clamp(10, 2000);
        self.rec_fps = self.rec_fps.clamp(1, 30);
        self.rec_quality = self.rec_quality.clamp(10, 100);
        self.border_px = self.border_px.min(64);
        self.editor_width = self.editor_width.clamp(1.0, 40.0);
        self.auto_edge_kind = self.auto_edge_kind.min(3);
        self.toolbar_extras &= extras::ALL;
        self.rec_mode = self.rec_mode.min(5);
        self.magnifier.sanitize();
        self.crosshair.sanitize();
        self.picker.sanitize();
        self.ruler.sanitize();
        if !matches!(self.autosave_colors, 24 | 256 | 16 | 2) {
            self.autosave_colors = 24;
        }
        // Earlier builds followed the help file, which swaps these two relative to the real program.
        if self.hotkey(Action::ActiveWindow) == "Alt+PrintScreen"
            && self.hotkey(Action::WindowObject) == "Shift+PrintScreen"
        {
            self.set_hotkey(Action::ActiveWindow, "Shift+PrintScreen".into());
            self.set_hotkey(Action::WindowObject, "Alt+PrintScreen".into());
        }
        for a in Action::ALL {
            if !self.hotkeys.iter().any(|(x, _)| *x == a) {
                self.hotkeys.push((a, a.default_hotkey().to_string()));
            }
        }
    }

    pub fn hotkey(&self, a: Action) -> &str {
        self.hotkeys
            .iter()
            .find(|(x, _)| *x == a)
            .map(|(_, s)| s.as_str())
            .unwrap_or("")
    }
    pub fn set_hotkey(&mut self, a: Action, s: String) {
        if let Some(e) = self.hotkeys.iter_mut().find(|(x, _)| *x == a) {
            e.1 = s;
        }
    }
}

/// `Captura-2026-11-30_14-05-33.png` style names; avoids overwriting by adding a counter.
pub fn unique_path(dir: &str, prefix: &str, ext: &str, stamp: &str) -> PathBuf {
    let base = PathBuf::from(dir);
    let mut p = base.join(format!("{prefix}-{stamp}.{ext}"));
    let mut n = 2;
    while p.exists() {
        p = base.join(format!("{prefix}-{stamp}-{n}.{ext}"));
        n += 1;
    }
    p
}

/// Claim the filename atomically so two capture processes cannot overwrite each other.
pub fn write_unique(path: PathBuf, bytes: &[u8]) -> Result<PathBuf, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut candidate = path.clone();
    let mut n = 2u32;
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    drop(file);
                    let _ = std::fs::remove_file(&candidate);
                    return Err(e.to_string());
                }
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let stem = path
                    .file_stem()
                    .ok_or("Nome de arquivo inválido")?
                    .to_string_lossy();
                let ext = path
                    .extension()
                    .ok_or("Extensão de arquivo ausente")?
                    .to_string_lossy();
                candidate = path.with_file_name(format!("{stem}-{n}.{ext}"));
                n = n
                    .checked_add(1)
                    .ok_or("Limite de nomes de arquivo atingido")?;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// FastStone's documented $Y/$M/$D/$H/$N/$S and run-of-# filename tokens.
pub fn template_name(pattern: &str, time: [u16; 6], sequence: u32) -> Result<String, String> {
    if pattern.is_empty() || pattern.len() > 128 {
        return Err("Modelo de nome vazio ou muito longo".into());
    }
    let mut chars = pattern.chars().peekable();
    let mut name = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '$' => {
                let index = match chars.next() {
                    Some('Y') => 0,
                    Some('M') => 1,
                    Some('D') => 2,
                    Some('H') => 3,
                    Some('N') => 4,
                    Some('S') => 5,
                    _ => return Err("Token de data inválido no modelo".into()),
                };
                name.push_str(&format!(
                    "{:0width$}",
                    time[index],
                    width = if index == 0 { 4 } else { 2 }
                ));
            }
            '#' => {
                let mut width = 1;
                while chars.peek() == Some(&'#') {
                    chars.next();
                    width += 1;
                }
                name.push_str(&format!("{sequence:0width$}"));
            }
            c if c.is_control() || r#"\/:*?"<>|"#.contains(c) => {
                return Err("Caractere inválido no nome do arquivo".into());
            }
            c => name.push(c),
        }
    }
    let stem = name.trim_end_matches([' ', '.']);
    if stem.is_empty()
        || stem != name
        || matches!(
            stem.split('.')
                .next()
                .unwrap_or("")
                .trim_end()
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    {
        return Err("Nome de arquivo reservado ou vazio".into());
    }
    Ok(name)
}

pub fn write_template(
    dir: &str,
    pattern: &str,
    ext: &str,
    time: [u16; 6],
    bytes: &[u8],
) -> Result<PathBuf, String> {
    if !pattern.contains('#') {
        let name = template_name(pattern, time, 1)?;
        return write_unique(PathBuf::from(dir).join(format!("{name}.{ext}")), bytes);
    }
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for sequence in 1..=1_000_000 {
        let name = template_name(pattern, time, sequence)?;
        let path = dir.join(format!("{name}.{ext}"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(e.to_string());
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Limite de nomes sequenciais atingido".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_sanitize() {
        let mut s = Settings::default();
        s.jpeg_quality = 250;
        s.fixed_w = 3;
        s.hotkeys.truncate(2);
        s.sanitize();
        assert_eq!(s.jpeg_quality, 100);
        assert_eq!(s.fixed_w, 16);
        assert_eq!(s.hotkeys.len(), Action::ALL.len());
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.hotkey(Action::FullScreen), "PrintScreen");
    }

    #[test]
    fn partial_file_uses_defaults() {
        let s: Settings = serde_json::from_str(r#"{"delay_secs": 3}"#).unwrap();
        assert_eq!(s.delay_secs, 3);
        assert_eq!((s.fixed_w, s.fixed_h), (400, 300));
    }

    #[test]
    fn action_ids_roundtrip() {
        for a in Action::ALL {
            assert_eq!(Action::from_id(a.id()), Some(a));
        }
    }

    #[test]
    fn hotkey_defaults_match_documented_capture_modes() {
        // Observed in the running FastStone Capture 8.2 Settings > Hotkeys tab (the help file
        // text still lists the Active Window / Window-Object pair swapped).
        let observed = [
            (Action::ActiveWindow, "Shift+PrintScreen"),
            (Action::WindowObject, "Alt+PrintScreen"),
            (Action::Rectangle, "Ctrl+PrintScreen"),
            (Action::Freehand, "Ctrl+Shift+PrintScreen"),
            (Action::FullScreen, "PrintScreen"),
            (Action::Scrolling, "Ctrl+Alt+PrintScreen"),
            (Action::Fixed, "Ctrl+Shift+Alt+PrintScreen"),
        ];
        for (action, shortcut) in observed {
            assert_eq!(action.default_hotkey(), shortcut);
            assert!(crate::win::parse_hotkey(shortcut).is_some());
        }
        for a in [
            Action::Recorder,
            Action::RepeatLast,
            Action::ImportClipboard,
            Action::Magnifier,
            Action::ColorPicker,
            Action::Crosshair,
            Action::Ruler,
            Action::ActivateToolbar,
        ] {
            assert_eq!(a.default_hotkey(), "");
        }
    }

    #[test]
    fn cleared_shortcut_survives_serialization_and_sanitize() {
        let mut settings = Settings::default();
        settings.set_hotkey(Action::Rectangle, String::new());
        let mut restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        restored.sanitize();
        assert_eq!(restored.hotkey(Action::Rectangle), "");
        assert!(crate::win::parse_hotkey(restored.hotkey(Action::Rectangle)).is_none());
    }
    #[test]
    fn concurrent_captures_never_replace_an_existing_file() {
        let dir = std::env::temp_dir().join(format!(
            "zash-unique-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("capture.png");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, b"existing").unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let jobs: Vec<_> = [b"first".as_slice(), b"second".as_slice()]
            .into_iter()
            .map(|bytes| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    write_unique(path, bytes).unwrap()
                })
            })
            .collect();
        let first = jobs
            .into_iter()
            .map(|j| j.join().unwrap())
            .collect::<Vec<_>>();
        assert_ne!(first[0], first[1]);
        let mut contents = first
            .iter()
            .map(|p| std::fs::read(p).unwrap())
            .collect::<Vec<_>>();
        contents.sort();
        assert_eq!(contents, [b"first".to_vec(), b"second".to_vec()]);
        assert_eq!(std::fs::read(&path).unwrap(), b"existing");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reference_filename_tokens_and_safe_paths() {
        let time = [2006, 6, 18, 19, 3, 26];
        assert_eq!(
            template_name("$Y-$M-$D_$H$N$S", time, 1).unwrap(),
            "2006-06-18_190326"
        );
        assert_eq!(
            template_name("ScreenShot#####", time, 32).unwrap(),
            "ScreenShot00032"
        );
        for invalid in [
            "",
            "../escape",
            "sub\\file",
            "$Q",
            "CON",
            "CON.txt",
            "name.",
            "foo:bar",
        ] {
            assert!(template_name(invalid, time, 1).is_err(), "{invalid}");
        }
    }

    #[test]
    fn sequential_template_preserves_existing_capture() {
        let dir = std::env::temp_dir().join(format!(
            "zash-template-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let prior = dir.join("ScreenShot00001.png");
        std::fs::write(&prior, b"prior").unwrap();
        let pattern = "ScreenShot#####";
        let now = [2006, 6, 18, 19, 3, 26];
        let a = write_template(dir.to_str().unwrap(), pattern, "png", now, b"second").unwrap();
        let b = write_template(dir.to_str().unwrap(), pattern, "png", now, b"third").unwrap();
        assert_eq!(a.file_name().unwrap(), "ScreenShot00002.png");
        assert_eq!(b.file_name().unwrap(), "ScreenShot00003.png");
        assert_eq!(std::fs::read(&prior).unwrap(), b"prior");
        assert_eq!(std::fs::read(&a).unwrap(), b"second");
        assert_eq!(std::fs::read(&b).unwrap(), b"third");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
