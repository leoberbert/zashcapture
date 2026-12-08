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
    "Salvamento",
    "Impressão",
];

const TAB_CONTEXT: [&str; 6] = [
    "Escolha como o aplicativo inicia e quais ferramentas aparecem na barra.",
    "Defina o comportamento e os detalhes das próximas capturas.",
    "Clique em um atalho e pressione a combinação. Esc, Backspace ou Delete limpa.",
    "Monte o nome dos arquivos com data, hora ou uma sequência numérica.",
    "Configure o arquivo de saída e o que acontece depois de salvar.",
    "Escolha se a impressão deve abrir a caixa de opções da impressora.",
];

fn dialog_rect(size: Vec2) -> Rect {
    let width = size.x.min(DLG_W as f32);
    let height = size.y.min(DLG_H as f32);
    Rect::new(
        ((size.x - width) / 2.0).floor(),
        ((size.y - height) / 2.0).floor(),
        width,
        height,
    )
}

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
            modal: None,
        }
    }

    fn label(ui: &Ui, text: &str, x: f32, y: f32) {
        ui.text(text, x, y + 13.0, 13.0, ui.theme.text);
    }

    fn dim(ui: &Ui, text: &str, x: f32, y: f32) {
        ui.text(text, x, y + 10.0, 12.0, ui.theme.dim);
    }

    fn preview(ui: &Ui, text: &str, x: f32, y: f32, width: f32) {
        if ui.text_width(text, 13.0) <= width {
            ui.text(text, x, y, 13.0, ui.theme.accent);
            return;
        }
        let mut end = text.len();
        let ellipsis = ui.text_width("…", 13.0);
        while end > 0 && ui.text_width(&text[..end], 13.0) + ellipsis > width {
            end = text[..end].char_indices().next_back().map_or(0, |(i, _)| i);
        }
        ui.text(&text[..end], x, y, 13.0, ui.theme.accent);
        ui.text(
            "…",
            x + ui.text_width(&text[..end], 13.0),
            y,
            13.0,
            ui.theme.accent,
        );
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
        let rect = dialog_rect(size);
        let top = ui.top();
        let mouse = ui.mouse;
        let picking = self.modal.is_some();
        let editing = self.capturing.is_some() || ui.focus.is_some();
        ui.consumed = picking;
        ui.rect(0.0, 0.0, size.x, size.y, t.bg);

        // Keep the form together in large/tiled windows. Drawing and hit testing
        // use the same local origin; restore both before opening a modal.
        let (w, h) = (screen_width(), screen_height());
        set_camera(&Camera2D {
            target: vec2(
                w / 2.0 - rect.x * ui.scale,
                h / 2.0 - (top + rect.y) * ui.scale,
            ),
            zoom: vec2(2.0 / w, 2.0 / h),
            ..Default::default()
        });
        ui.mouse -= vec2(rect.x, rect.y);

        ui.text("Configurações", 20.0, 20.0, 20.0, t.text);
        Self::dim(ui, "As alterações só são salvas ao aplicar.", 20.0, 34.0);

        let mut x = 20.0;
        for (i, name) in TABS.iter().enumerate() {
            let w = ui.text_width(name, 13.0) + 20.0;
            let hov = ui.hovered(x, 58.0, w, 28.0);
            let on = self.tab == i;
            ui.round_rect(
                x,
                58.0,
                w,
                28.0,
                5.0,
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
                72.0,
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
        ui.round_rect(10.0, 94.0, rect.w - 20.0, rect.h - 158.0, 8.0, t.panel);
        Self::dim(ui, TAB_CONTEXT[self.tab], 28.0, 96.0);

        match self.tab {
            0 => self.tab_toolbar(ui),
            1 => self.tab_capture(ui),
            2 => self.tab_hotkeys(ui),
            3 => self.tab_filename(ui),
            4 => self.tab_autosave(ui),
            _ => self.tab_print(ui),
        }

        ui.line(
            20.0,
            rect.h - 60.0,
            rect.w - 20.0,
            rect.h - 60.0,
            1.0,
            t.border,
        );
        let by = rect.h - 46.0;
        if ui.button(20.0, by, 168.0, 32.0, "Restaurar padrões", false) {
            let keep_dark = self.draft.dark_theme;
            self.draft = Settings::default();
            self.draft.dark_theme = keep_dark;
            self.capturing = None;
            ui.focus = None;
        }
        let mut result = DlgResult::None;
        if ui.button(rect.w - 264.0, by, 100.0, 32.0, "Cancelar", false)
            || (!picking
                && !editing
                && self.capturing.is_none()
                && ui.focus.is_none()
                && is_key_pressed(KeyCode::Escape))
        {
            result = DlgResult::Cancel;
        }
        if ui.button(rect.w - 152.0, by, 132.0, 32.0, "Aplicar e fechar", true) {
            self.draft.sanitize();
            result = DlgResult::Ok(Box::new(self.draft.clone()));
        }

        ui.set_top(top);
        ui.mouse = mouse;
        if let Some(mut m) = self.modal.take() {
            let focused = win::is_foreground(hwnd);
            match m.frame(ui, focused, true) {
                None => self.modal = Some(m),
                Some(answer) => self.answer_pick(m.tag, answer),
            }
        }
        result
    }

    // ------------------------------------------------------------------ tabs

    fn tab_toolbar(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        let (x, mut y) = (28.0, 124.0);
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
        y += 28.0;
        ui.checkbox(x, y, "Tema escuro", &mut d.dark_theme);
        y += 34.0;
        Self::label(ui, "Ao fechar a janela", x, y);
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
        y += 44.0;
        Self::label(ui, "Ferramentas adicionais na barra", x, y);
        y += 30.0;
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
            if ui.checkbox(x + col * 290.0, y + row * 28.0, name, &mut on) {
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
        let (x, mut y) = (28.0, 124.0);
        ui.checkbox(
            x,
            y,
            "Incluir o ponteiro do mouse na captura",
            &mut d.include_cursor,
        );
        y += 26.0;
        ui.checkbox(
            x,
            y,
            "Copiar a imagem capturada para a área de transferência",
            &mut d.also_clipboard,
        );
        y += 32.0;
        Self::label(ui, "Atraso da captura", x, y);
        let mut v = d.delay_secs as i32;
        if ui.stepper(210.0, y, 130.0, &mut v, 0, 30, 1, " s") {
            d.delay_secs = v as u32;
        }
        y += 32.0;
        Self::label(ui, "Intervalo da rolagem", x, y);
        let mut v = d.scroll_interval_ms as i32;
        if ui.stepper(210.0, y, 150.0, &mut v, 10, 2000, 10, " ms") {
            d.scroll_interval_ms = v as u32;
        }
        Self::dim(
            ui,
            "Aumente se faltarem ou repetirem linhas.",
            210.0,
            y + 27.0,
        );
        y += 50.0;
        Self::label(ui, "Vários monitores", x, y);
        let mut c = d.all_monitors as usize;
        if ui.choice(210.0, y, 380.0, &["Tela ativa", "Todas as telas"], &mut c) {
            d.all_monitors = c == 1;
        }
        y += 32.0;
        Self::label(ui, "Região fixa (largura × altura)", x, y);
        let (mut fw, mut fh) = (d.fixed_w as i32, d.fixed_h as i32);
        if ui.stepper(210.0, y, 130.0, &mut fw, 16, 16000, 10, "") {
            d.fixed_w = fw as u32;
        }
        ui.text("x", 350.0, y + 13.0, 13.0, ui.theme.text);
        if ui.stepper(364.0, y, 130.0, &mut fh, 16, 16000, 10, "") {
            d.fixed_h = fh as u32;
        }
        y += 32.0;
        Self::label(ui, "Borda da captura", x, y);
        let mut b = d.border_px as i32;
        if ui.stepper(210.0, y, 130.0, &mut b, 0, 64, 1, " px") {
            d.border_px = b as u32;
        }
        y += 32.0;
        ui.checkbox(
            x,
            y,
            "Reduzir para 256 cores ao copiar para a área de transferência",
            &mut d.convert_256_colors,
        );
        y += 26.0;
        ui.checkbox(
            x,
            y,
            "Exibir lupa na seleção retangular e à mão livre",
            &mut d.magnifier_while_selecting,
        );
        y += 26.0;
        ui.checkbox(x, y, "Tocar som de notificação", &mut d.play_sound);
    }

    fn tab_hotkeys(&mut self, ui: &mut Ui) {
        let t = ui.theme;
        let mut y = 122.0;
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
            ui.text_r(a.label(), 250.0, y + 10.0, 13.0, t.text);
            let (fx, fw) = (262.0, 340.0);
            let hov = ui.hovered(fx, y, fw, 20.0);
            ui.round_rect(fx, y, fw, 20.0, 4.0, if hov { t.hover } else { t.panel2 });
            if self.capturing == Some(i) {
                ui.frame(fx, y, fw, 20.0, 1.0, t.accent);
                ui.text_c(
                    "Pressione as teclas…  (Esc limpa)",
                    fx + fw / 2.0,
                    y + 10.0,
                    12.5,
                    t.accent,
                );
            } else {
                let s = self.draft.hotkey(*a);
                let shown = if s.is_empty() { "(Nenhum)" } else { s };
                ui.text_c(
                    shown,
                    fx + fw / 2.0,
                    y + 10.0,
                    13.0,
                    if s.is_empty() { t.dim } else { t.accent },
                );
            }
            if hov && ui.pressed && self.capturing != Some(i) {
                self.capturing = Some(i);
                self.armed = false;
            }
            y += 22.0;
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
        Self::label(ui, "Modelo do nome do arquivo", 28.0, 124.0);
        ui.text_input(91, 28.0, 150.0, 574.0, &mut self.draft.file_template, false);
        Self::label(ui, "Marcadores disponíveis", 28.0, 188.0);
        let lines = [
            "#    Um dígito da sequência",
            "$Y   Ano",
            "$M   Mês",
            "$D   Dia",
            "$H   Hora",
            "$N   Minuto",
            "$S   Segundo",
        ];
        for (i, line) in lines.iter().enumerate() {
            ui.text(line, 28.0, 222.0 + i as f32 * 20.0, 13.0, t.text);
        }
        ui.text("%COMPUTERNAME%", 330.0, 222.0, 13.0, t.text);
        Self::dim(ui, "Nome do computador", 330.0, 232.0);
        ui.text("%USERNAME%", 330.0, 274.0, 13.0, t.text);
        Self::dim(ui, "Nome do usuário", 330.0, 284.0);
        let next = if self.draft.file_template.is_empty() {
            "Modelo vazio: Captura + data e hora".to_string()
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
        ui.line(28.0, 360.0, 602.0, 360.0, 1.0, t.border);
        Self::label(ui, "Prévia do nome", 28.0, 366.0);
        Self::preview(ui, &next, 28.0, 392.0, 574.0);
        Self::dim(
            ui,
            "Ex.: $Y-$M-$D_$H$N$S usa a data e a hora da captura.",
            28.0,
            406.0,
        );
        Self::dim(
            ui,
            "Captura##### gera Captura00032 na 32ª captura.",
            28.0,
            424.0,
        );
    }

    fn tab_autosave(&mut self, ui: &mut Ui) {
        let t = ui.theme;
        let d = &mut self.draft;
        let (x, mut y) = (28.0, 124.0);
        Self::label(ui, "Formato", x, y);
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
        y += 32.0;
        Self::label(ui, "Cores", x, y);
        let mut c = colors_index(d.autosave_colors);
        if ui.choice(100.0, y, 280.0, &["24 bits", "256", "16", "2"], &mut c) {
            d.autosave_colors = colors_value(c);
        }
        ui.checkbox(400.0, y + 3.0, "Tons de cinza", &mut d.autosave_gray);
        y += 32.0;
        Self::label(ui, "Qualidade JPEG", x, y);
        let mut q = d.jpeg_quality as i32;
        if ui.stepper(150.0, y, 130.0, &mut q, 10, 100, 5, " %") {
            d.jpeg_quality = q as u8;
        }
        y += 32.0;
        Self::label(ui, "Pasta de saída", x, y);
        ui.text_input(92, 150.0, y, 360.0, &mut d.save_dir, false);
        if ui.button(518.0, y, 84.0, 26.0, "Escolher…", false) {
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
        y += 34.0;
        ui.checkbox(
            x,
            y,
            "Avisar quando o arquivo for salvo",
            &mut d.show_saved_message,
        );
        y += 26.0;
        ui.checkbox(
            x,
            y,
            "Copiar para a área de transferência",
            &mut d.also_clipboard,
        );
        y += 26.0;
        ui.checkbox(x, y, "Abrir a pasta de saída", &mut d.open_output_folder);
        y += 26.0;
        ui.checkbox(x, y, "Abrir em programa externo", &mut d.open_external);
        y += 28.0;
        if d.open_external {
            ui.text_input(93, 52.0, y, 450.0, &mut d.external_program, false);
            if ui.button(510.0, y, 92.0, 26.0, "Escolher…", false) {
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
        Self::dim(ui, "A pasta aceita estas variáveis de ambiente:", x, 392.0);
        let tips = [
            "%MYDOCUMENTS%: Documentos    %MYDESKTOP%: Área de trabalho",
            "%COMPUTERNAME%: computador    %USERNAME%: usuário",
        ];
        for (i, line) in tips.iter().enumerate() {
            ui.text(line, x, 414.0 + i as f32 * 18.0, 12.0, t.dim);
        }
    }

    fn tab_print(&mut self, ui: &mut Ui) {
        ui.checkbox(
            28.0,
            124.0,
            "Usar a impressora padrão sem abrir a caixa de impressão",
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
