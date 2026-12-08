//! Tabbed Settings dialog (reference: Settings window with Toolbar / Capture / Hotkeys / File Name /
//! Auto Save / Print tabs). Edits a draft; OK applies, Cancel discards.

use crate::img::Format;
use crate::modal::{Answer, FileReq, Modal, Pick};
use crate::settings::{self, extras, Action, Settings};
use crate::ui::Ui;
use crate::win;
use macroquad::prelude::*;
use std::path::PathBuf;

pub const DLG_W: i32 = 640;
pub const DLG_H: i32 = 540;

const TABS: [&str; 6] = [
    "Barra",
    "Captura",
    "Atalhos",
    "Nome do arquivo",
    "Salvar auto",
    "Imprimir",
];

/// Hotkey rows in the order shown by the reference Hotkeys tab.
pub const HOTKEY_ROWS: [Action; 14] = [
    Action::ActiveWindow,
    Action::WindowObject,
    Action::Rectangle,
    Action::Freehand,
    Action::FullScreen,
    Action::Scrolling,
    Action::Fixed,
    Action::RepeatLast,
    Action::ImportClipboard,
    Action::Magnifier,
    Action::ColorPicker,
    Action::Crosshair,
    Action::Ruler,
    Action::ActivateToolbar,
];

pub enum DlgResult {
    None,
    Ok(Box<Settings>),
    Cancel,
}

/// Which setting a file picker opened from the Settings dialog fills in.
enum PickTag {
    SaveDir,
    Program,
}

pub struct SettingsDlg {
    pub draft: Settings,
    tab: usize,
    /// Hotkey row waiting for a key combination.
    capturing: Option<usize>,
    /// Keys were all released since the row started capturing (avoids grabbing the click).
    armed: bool,
    fixed_note: String,
    modal: Option<Modal<PickTag>>,
}

const FORMATS: [Format; 6] = [
    Format::Png,
    Format::Jpeg,
    Format::Bmp,
    Format::Gif,
    Format::Tiff,
    Format::Pdf,
];

fn format_index(f: Format) -> usize {
    FORMATS.iter().position(|x| *x == f).unwrap_or(0)
}

fn colors_index(c: u16) -> usize {
    [24, 256, 16, 2].iter().position(|x| *x == c).unwrap_or(0)
}

fn colors_value(i: usize) -> u16 {
    [24, 256, 16, 2][i.min(3)]
}

impl SettingsDlg {
    pub fn new(s: &Settings) -> Self {
        Self {
            draft: s.clone(),
            tab: 0,
            capturing: None,
            armed: false,
            fixed_note: String::new(),
            modal: None,
        }
    }

    fn label(ui: &Ui, text: &str, x: f32, y: f32) {
        ui.text(text, x, y + 13.0, 13.0, ui.theme.text);
    }

    fn dim(ui: &Ui, text: &str, x: f32, y: f32) {
        ui.text(text, x, y + 10.0, 12.0, ui.theme.dim);
    }

    fn answer_pick(&mut self, tag: PickTag, answer: Answer) {
        let Answer::Paths(mut paths) = answer else {
            return;
        };
        let Some(p) = paths.pop() else {
            return;
        };
        let s = p.to_string_lossy().into_owned();
        match tag {
            PickTag::SaveDir => self.draft.save_dir = s,
            PickTag::Program => self.draft.external_program = s,
        }
    }

    pub fn frame(&mut self, ui: &mut Ui, hwnd: isize) -> DlgResult {
        let t = ui.theme;
        let size = ui.size();
        // While a picker is open the page underneath ignores input.
        let picking = self.modal.is_some();
        ui.consumed = picking;
        ui.rect(0.0, 0.0, size.x, size.y, t.bg);

        // ---- tab strip
        let mut x = 10.0;
        for (i, name) in TABS.iter().enumerate() {
            let w = ui.text_width(name, 13.0) + 22.0;
            let hov = ui.hovered(x, 8.0, w, 28.0);
            let on = self.tab == i;
            ui.round_rect(
                x,
                8.0,
                w,
                30.0,
                6.0,
                if on {
                    t.accent
                } else if hov {
                    t.hover
                } else {
                    t.panel2
                },
            );
            ui.text_c(
                name,
                x + w / 2.0,
                23.0,
                13.0,
                if on { t.accent_text } else { t.text },
            );
            if hov && ui.pressed && self.tab != i {
                self.tab = i;
                self.capturing = None;
                ui.focus = None;
            }
            x += w + 4.0;
        }
        ui.round_rect(10.0, 44.0, size.x - 20.0, size.y - 104.0, 8.0, t.panel);

        match self.tab {
            0 => self.tab_toolbar(ui),
            1 => self.tab_capture(ui),
            2 => self.tab_hotkeys(ui),
            3 => self.tab_filename(ui),
            4 => self.tab_autosave(ui),
            _ => self.tab_print(ui),
        }

        // ---- buttons
        let by = size.y - 48.0;
        if ui.button(20.0, by, 90.0, 30.0, "Padrão", false) {
            let keep_dark = self.draft.dark_theme;
            self.draft = Settings::default();
            self.draft.dark_theme = keep_dark;
        }
        if ui.button(size.x - 220.0, by, 96.0, 30.0, "OK", true) {
            self.draft.sanitize();
            return DlgResult::Ok(Box::new(self.draft.clone()));
        }
        if ui.button(size.x - 116.0, by, 96.0, 30.0, "Cancelar", false)
            || (!picking
                && self.capturing.is_none()
                && ui.focus.is_none()
                && is_key_pressed(KeyCode::Escape))
        {
            return DlgResult::Cancel;
        }
        if let Some(mut m) = self.modal.take() {
            let focused = win::is_foreground(hwnd);
            match m.frame(ui, focused, true) {
                None => self.modal = Some(m),
                Some(answer) => self.answer_pick(m.tag, answer),
            }
        }
        DlgResult::None
    }

    // ------------------------------------------------------------------ tabs

    fn tab_toolbar(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        let (x, mut y) = (28.0, 60.0);
        ui.checkbox(
            x,
            y,
            if cfg!(windows) {
                "Iniciar com o Windows (minimizado na bandeja)"
            } else {
                "Iniciar com a sessão (minimizado)"
            },
            &mut d.run_at_startup,
        );
        y += 32.0;
        ui.checkbox(x, y, "Tema escuro", &mut d.dark_theme);
        y += 40.0;
        Self::label(ui, "Ao clicar em [X] :", x, y);
        let mut c = d.close_to_tray as usize;
        if ui.choice(
            190.0,
            y,
            330.0,
            &[
                "Encerrar o programa",
                if cfg!(windows) {
                    "Minimizar para a bandeja"
                } else {
                    "Minimizar a janela"
                },
            ],
            &mut c,
        ) {
            d.close_to_tray = c == 1;
        }
        y += 40.0;
        y += 8.0;
        Self::label(ui, "Mostrar mais botões na barra :", x, y);
        y += 34.0;
        let items: [(u32, &str); 9] = [
            (extras::OPEN, "Abrir arquivo no editor"),
            (extras::RECORDER, "Gravador de tela"),
            (extras::REPEAT, "Repetir última captura"),
            (extras::MAGNIFIER, "Lupa de tela"),
            (extras::PICKER, "Conta-gotas de tela"),
            (extras::CROSSHAIR, "Mira de tela"),
            (extras::RULER, "Régua de tela"),
            (extras::PDF, "Converter imagens em PDF"),
            (extras::JOIN, "Unir imagens lado a lado"),
        ];
        for (i, (bit, name)) in items.iter().enumerate() {
            let col = (i % 2) as f32;
            let row = (i / 2) as f32;
            let mut on = d.toolbar_extras & bit != 0;
            if ui.checkbox(x + 24.0 + col * 290.0, y + row * 30.0, name, &mut on) {
                if on {
                    d.toolbar_extras |= bit;
                } else {
                    d.toolbar_extras &= !bit;
                }
            }
        }
    }

    fn tab_capture(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        let (x, mut y) = (28.0, 58.0);
        ui.checkbox(
            x,
            y,
            "Incluir o ponteiro do mouse na captura",
            &mut d.include_cursor,
        );
        y += 28.0;
        ui.checkbox(
            x,
            y,
            "Copiar a imagem capturada para a área de transferência",
            &mut d.also_clipboard,
        );
        y += 36.0;
        Self::label(ui, "Atraso antes de capturar :", x, y);
        let mut v = d.delay_secs as i32;
        if ui.stepper(210.0, y, 130.0, &mut v, 0, 30, 1, " s") {
            d.delay_secs = v as u32;
        }
        y += 36.0;
        Self::label(ui, "Intervalo da rolagem automática :", x, y);
        let mut v = d.scroll_interval_ms as i32;
        if ui.stepper(250.0, y, 150.0, &mut v, 10, 2000, 10, " ms") {
            d.scroll_interval_ms = v as u32;
        }
        Self::dim(ui, "(aumente se faltarem ou repetirem linhas)", 412.0, y);
        y += 36.0;
        Self::label(ui, "Tela inteira com vários monitores :", x, y);
        let mut c = d.all_monitors as usize;
        if ui.choice(290.0, y, 300.0, &["Tela ativa", "Todas as telas"], &mut c) {
            d.all_monitors = c == 1;
        }
        y += 36.0;
        Self::label(ui, "Tamanho da região fixa :", x, y);
        let (mut fw, mut fh) = (d.fixed_w as i32, d.fixed_h as i32);
        if ui.stepper(210.0, y, 130.0, &mut fw, 16, 16000, 10, "") {
            d.fixed_w = fw as u32;
        }
        ui.text("x", 350.0, y + 13.0, 13.0, ui.theme.text);
        if ui.stepper(364.0, y, 130.0, &mut fh, 16, 16000, 10, "") {
            d.fixed_h = fh as u32;
        }
        y += 36.0;
        Self::label(ui, "Borda ao redor da captura :", x, y);
        let mut b = d.border_px as i32;
        if ui.stepper(210.0, y, 130.0, &mut b, 0, 64, 1, " px") {
            d.border_px = b as u32;
        }
        y += 38.0;
        ui.checkbox(
            x,
            y,
            "Converter para 256 cores ao enviar para área de transferência",
            &mut d.convert_256_colors,
        );
        y += 28.0;
        ui.checkbox(
            x,
            y,
            "Exibir lupa ao capturar região retangular e à mão livre",
            &mut d.magnifier_while_selecting,
        );
        y += 28.0;
        ui.checkbox(x, y, "Tocar som de notificação", &mut d.play_sound);
        if !self.fixed_note.is_empty() {
            Self::dim(ui, &self.fixed_note, x, y + 28.0);
        }
    }

    fn tab_hotkeys(&mut self, ui: &mut Ui) {
        let t = ui.theme;
        let mut y = 52.0;
        let mut finished = None;
        if let Some(row) = self.capturing {
            if !self.armed {
                // wait for the click that started capturing to be released and keys to be idle
                self.armed = !ui.down && win::poll_hotkey().is_none();
            } else if win::key_down(0x1B) || win::key_down(0x08) || win::key_down(0x2E) {
                finished = Some((row, String::new()));
            } else if let Some((mods, vk)) = win::poll_hotkey() {
                finished = Some((row, win::format_hotkey(mods, vk)));
            }
        }
        for (i, a) in HOTKEY_ROWS.iter().enumerate() {
            ui.text_r(a.label(), 250.0, y + 12.0, 13.0, t.text);
            let (fx, fw) = (262.0, 340.0);
            let hov = ui.hovered(fx, y, fw, 24.0);
            ui.round_rect(fx, y, fw, 24.0, 5.0, t.panel2);
            if self.capturing == Some(i) {
                ui.frame(fx, y, fw, 24.0, 1.0, t.accent);
                ui.text_c(
                    "Pressione as teclas…  (Esc limpa)",
                    fx + fw / 2.0,
                    y + 12.0,
                    12.5,
                    t.accent,
                );
            } else {
                let s = self.draft.hotkey(*a);
                let shown = if s.is_empty() { "(Nenhum)" } else { s };
                ui.text_c(
                    shown,
                    fx + fw / 2.0,
                    y + 12.0,
                    13.0,
                    if s.is_empty() { t.dim } else { t.accent },
                );
            }
            if hov && ui.pressed && self.capturing != Some(i) {
                self.capturing = Some(i);
                self.armed = false;
            }
            y += 28.0;
        }
        if let Some((row, combo)) = finished {
            let a = HOTKEY_ROWS[row];
            let parsed = win::parse_hotkey(&combo);
            let dup = parsed.is_some_and(|p| {
                HOTKEY_ROWS
                    .iter()
                    .any(|o| *o != a && win::parse_hotkey(self.draft.hotkey(*o)) == Some(p))
            });
            if dup {
                ui.toast("Atalho já atribuído a outra ação", true);
            } else {
                self.draft.set_hotkey(a, combo);
            }
            self.capturing = None;
        }
    }

    fn tab_filename(&mut self, ui: &mut Ui) {
        let t = ui.theme;
        let (x, y) = (28.0, 60.0);
        Self::label(ui, "Modelo do nome do arquivo :", x, y);
        ui.text_input(91, 230.0, y, 370.0, &mut self.draft.file_template, false);
        let lines = [
            "#   - um dígito do número sequencial",
            "$Y  - ano",
            "$M  - mês",
            "$D  - dia",
            "$H  - hora",
            "$N  - minuto",
            "$S  - segundo",
            "%COMPUTERNAME%  - nome do computador",
            "%USERNAME%  - nome do usuário",
        ];
        Self::label(ui, "Dicas :", x, y + 50.0);
        for (i, l) in lines.iter().enumerate() {
            ui.text(l, 120.0, y + 62.0 + i as f32 * 20.0, 13.0, t.text);
        }
        let next = if self.draft.file_template.is_empty() {
            "(vazio: prefixo Captura + data e hora)".to_string()
        } else {
            match settings::template_name(
                &crate::output::expand_vars(&self.draft.file_template),
                win::local_time_fields(),
                32,
            ) {
                Ok(n) => format!("{n}.{}", self.draft.format.ext()),
                Err(e) => e,
            }
        };
        Self::label(ui, "Exemplo :", x, y + 262.0);
        ui.text(&format!("{next}"), 120.0, y + 275.0, 13.0, t.accent);
        Self::dim(
            ui,
            "Exemplo 1: $Y-$M-$D_$H$N$S gera 2006-06-18_190326.jpg",
            120.0,
            y + 304.0,
        );
        Self::dim(
            ui,
            "Exemplo 2: ScreenShot##### gera ScreenShot00032.jpg na 32ª captura",
            120.0,
            y + 328.0,
        );
    }

    fn tab_autosave(&mut self, ui: &mut Ui) {
        let t = ui.theme;
        let d = &mut self.draft;
        let (x, mut y) = (28.0, 58.0);
        Self::label(ui, "Formato :", x, y);
        let mut f = format_index(d.format);
        if ui.choice(
            100.0,
            y,
            330.0,
            &["PNG", "JPEG", "BMP", "GIF", "TIFF", "PDF"],
            &mut f,
        ) {
            d.format = FORMATS[f];
        }
        y += 36.0;
        Self::label(ui, "Cores :", x, y);
        let mut c = colors_index(d.autosave_colors);
        if ui.choice(100.0, y, 280.0, &["24 bits", "256", "16", "2"], &mut c) {
            d.autosave_colors = colors_value(c);
        }
        ui.checkbox(400.0, y + 3.0, "Tons de cinza", &mut d.autosave_gray);
        y += 36.0;
        Self::label(ui, "Qualidade JPEG :", x, y);
        let mut q = d.jpeg_quality as i32;
        if ui.stepper(150.0, y, 130.0, &mut q, 10, 100, 5, " %") {
            d.jpeg_quality = q as u8;
        }
        y += 36.0;
        Self::label(ui, "Pasta de saída :", x, y);
        ui.text_input(92, 150.0, y, 400.0, &mut d.save_dir, false);
        if ui.button(558.0, y, 44.0, 26.0, "…", false) {
            self.modal = Some(Modal::files(
                PickTag::SaveDir,
                FileReq {
                    title: "Escolher pasta de saída".into(),
                    pick: Pick::Folder,
                    dir: PathBuf::from(&d.save_dir),
                    name: String::new(),
                    exts: &[],
                },
            ));
        }
        y += 40.0;
        ui.checkbox(
            150.0,
            y,
            "Exibir mensagem \"salvo com sucesso\"",
            &mut d.show_saved_message,
        );
        y += 28.0;
        ui.checkbox(
            150.0,
            y,
            "Copiar para a área de transferência",
            &mut d.also_clipboard,
        );
        y += 28.0;
        ui.checkbox(
            150.0,
            y,
            "Abrir a pasta de saída",
            &mut d.open_output_folder,
        );
        y += 28.0;
        ui.checkbox(150.0, y, "Abrir em programa externo", &mut d.open_external);
        y += 30.0;
        if d.open_external {
            ui.text_input(93, 170.0, y, 380.0, &mut d.external_program, false);
            if ui.button(480.0, y, 44.0, 26.0, "…", false) {
                self.modal = Some(Modal::files(
                    PickTag::Program,
                    FileReq {
                        title: "Escolher programa".into(),
                        pick: Pick::File,
                        dir: PathBuf::from(
                            std::env::var_os("ProgramFiles").unwrap_or_else(|| "C:\\".into()),
                        ),
                        name: String::new(),
                        exts: &["exe"],
                    },
                ));
            }
        }
        y += 40.0;
        Self::label(ui, "Dicas :", x, y);
        let tips = [
            "A pasta aceita variáveis de ambiente:",
            "%MYDOCUMENTS% - pasta Documentos    %MYDESKTOP% - Área de trabalho",
            "%COMPUTERNAME% - nome do computador    %USERNAME% - nome do usuário",
        ];
        for (i, l) in tips.iter().enumerate() {
            ui.text(l, 100.0, y + 12.0 + i as f32 * 20.0, 12.5, t.dim);
        }
    }

    fn tab_print(&mut self, ui: &mut Ui) {
        ui.checkbox(
            28.0,
            60.0,
            "Imprimir direto na impressora padrão, sem exibir a caixa Imprimir",
            &mut self.draft.print_direct,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_rows_cover_reference_list_without_duplicates() {
        for (i, a) in HOTKEY_ROWS.iter().enumerate() {
            assert!(!HOTKEY_ROWS[i + 1..].contains(a));
        }
        assert_eq!(HOTKEY_ROWS.len(), 14);
        assert!(!HOTKEY_ROWS.contains(&Action::Recorder));
    }

    #[test]
    fn color_choice_maps_round_trip() {
        for c in [24, 256, 16, 2] {
            assert_eq!(colors_value(colors_index(c)), c);
        }
    }
}
