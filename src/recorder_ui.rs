//! Screen Recorder window: choose what to record, audio, options, then record / pause / stop.

use crate::recorder::{self, AudioDevice, Recorder, RecordingSummary};
use crate::settings::Settings;
use crate::ui::{Icon, Ui};
use crate::win;
use macroquad::prelude::*;

pub const IDLE_W: i32 = 320;
pub const IDLE_H: i32 = 352;
pub const OPTIONS_H: i32 = 420;
pub const REC_W: i32 = 300;
pub const REC_H: i32 = 96;

pub const MODES: [&str; 6] = [
    "Janela / objeto",
    "Região retangular",
    "Região de tamanho fixo",
    "Tela inteira sem a barra de tarefas",
    "Tela inteira",
    "Repetir última região",
];

pub const MODE_WINDOW: u8 = 0;
pub const MODE_RECT: u8 = 1;
pub const MODE_FIXED: u8 = 2;
pub const MODE_NO_TASKBAR: u8 = 3;
pub const MODE_FULL: u8 = 4;
pub const MODE_REPEAT: u8 = 5;

pub enum RecEvent {
    None,
    Close,
    /// User pressed Record with this mode; the host resolves the rectangle and calls `start`.
    Begin(u8),
    /// A recording ended (summary or error text).
    Finished(Result<RecordingSummary, String>),
    /// The window must be resized to this client size.
    Resize(i32, i32),
}

pub struct RecorderUi {
    devices: Vec<AudioDevice>,
    device: usize,
    options_open: bool,
    active: Option<Recorder>,
}

impl RecorderUi {
    pub fn new(_s: &Settings) -> Self {
        let mut devices = vec![AudioDevice::default_input()];
        devices.extend(recorder::list_audio_inputs());
        devices.dedup_by(|a, b| a.id == b.id);
        Self {
            devices,
            device: 0,
            options_open: false,
            active: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    /// Begin recording `rect` into the configured video folder.
    pub fn start(&mut self, rect: win::Rect4, s: &Settings) -> Result<(), String> {
        #[cfg(not(windows))]
        win::continuous_capture()?;
        let dir = crate::output::expand_vars(&s.video_dir);
        let path = recorder::default_video_name(&dir, win::local_time_fields());
        let opts = recorder::Options {
            fps: s.rec_fps,
            jpeg_quality: s.rec_quality,
            include_cursor: s.rec_cursor,
            audio: if s.rec_audio {
                self.devices.get(self.device).cloned()
            } else {
                None
            },
            highlight_cursor: s.rec_highlight,
        };
        self.active = Some(Recorder::start(path, rect, opts)?);
        Ok(())
    }

    /// Stop the running recording (no-op when idle).
    pub fn stop(&mut self) -> Option<Result<RecordingSummary, String>> {
        self.active.take().map(|r| r.stop())
    }

    pub fn frame(&mut self, ui: &mut Ui, s: &mut Settings) -> RecEvent {
        if self.active.is_some() {
            return self.frame_recording(ui);
        }
        self.frame_idle(ui, s)
    }

    fn frame_recording(&mut self, ui: &mut Ui) -> RecEvent {
        let t = ui.theme;
        let size = ui.size();
        ui.rect(0.0, 0.0, size.x, size.y, t.bg);
        let (elapsed, paused, running) = match &self.active {
            Some(r) => (r.elapsed(), r.is_paused(), r.is_running()),
            None => return RecEvent::None,
        };
        let secs = elapsed.as_secs();
        let blink = paused || (ui.time * 2.0) as u64 % 2 == 0;
        if blink {
            ui.circle(24.0, 26.0, 7.0, if paused { t.dim } else { t.danger });
        }
        ui.text(
            &format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60),
            44.0,
            26.0,
            22.0,
            t.text,
        );
        ui.text(
            if paused { "Pausado" } else { "Gravando" },
            200.0,
            26.0,
            13.0,
            t.dim,
        );
        let pause_label = if paused { "Continuar" } else { "Pausar" };
        if ui.button(16.0, 52.0, 128.0, 32.0, pause_label, false) {
            if let Some(r) = &self.active {
                if paused {
                    r.resume()
                } else {
                    r.pause()
                }
            }
        }
        let stop = ui.button(156.0, 52.0, 128.0, 32.0, "Parar", true) || !running;
        if stop {
            if let Some(res) = self.stop() {
                return RecEvent::Finished(res);
            }
        }
        RecEvent::None
    }

    fn radio(ui: &mut Ui, x: f32, y: f32, label: &str, on: bool, enabled: bool) -> bool {
        let t = ui.theme;
        let w = 28.0 + ui.text_width(label, 13.0);
        let hov = enabled && ui.hovered(x, y, w, 22.0);
        ui.circle_line(
            x + 8.0,
            y + 11.0,
            7.0,
            1.4,
            if enabled { t.text } else { t.dim },
        );
        if on {
            ui.circle(
                x + 8.0,
                y + 11.0,
                3.5,
                if enabled { t.accent } else { t.dim },
            );
        }
        ui.text(
            label,
            x + 24.0,
            y + 11.0,
            13.0,
            if enabled { t.text } else { t.dim },
        );
        hov && ui.pressed
    }

    fn frame_idle(&mut self, ui: &mut Ui, s: &mut Settings) -> RecEvent {
        let t = ui.theme;
        let size = ui.size();
        ui.rect(0.0, 0.0, size.x, size.y, t.bg);
        let mut ev = RecEvent::None;
        let mut changed = false;
        if ui.hovered(size.x - 30.0, 0.0, 30.0, 24.0) {
            ui.rect(size.x - 30.0, 0.0, 30.0, 24.0, t.hover);
            if ui.pressed {
                return RecEvent::Close;
            }
        }
        ui.text("×", size.x - 20.0, 12.0, 15.0, t.text);

        ui.round_rect(10.0, 10.0, size.x - 20.0, 190.0, 8.0, t.panel);
        ui.text("Gravar tela", 22.0, 24.0, 13.0, t.accent);
        for (i, label) in MODES.iter().enumerate() {
            let enabled = i != MODE_REPEAT as usize || s.rec_region.is_some();
            if Self::radio(
                ui,
                40.0,
                38.0 + i as f32 * 25.0,
                label,
                s.rec_mode == i as u8,
                enabled,
            ) {
                s.rec_mode = i as u8;
                changed = true;
            }
        }

        ui.round_rect(10.0, 208.0, size.x - 20.0, 68.0, 8.0, t.panel);
        if ui.checkbox(22.0, 216.0, "Gravar áudio", &mut s.rec_audio) {
            changed = true;
        }
        if s.rec_audio {
            let name = self
                .devices
                .get(self.device)
                .map(|d| d.name.as_str())
                .unwrap_or("Dispositivo padrão");
            let mut shown = name.to_string();
            while ui.text_width(&shown, 12.5) > size.x - 80.0 && shown.chars().count() > 4 {
                shown.pop();
            }
            if ui.button(22.0, 240.0, size.x - 62.0, 26.0, &shown, false)
                && !self.devices.is_empty()
            {
                self.device = (self.device + 1) % self.devices.len();
            }
            ui.icon(Icon::Record, size.x - 28.0, 253.0, 14.0, t.danger, false);
        } else {
            ui.text("Microfone desligado", 24.0, 253.0, 12.5, t.dim);
        }

        let by = 286.0;
        let bw = (size.x - 20.0 - 16.0) / 3.0;
        if ui.button(10.0, by, bw, 34.0, "● Gravar", true) {
            ev = RecEvent::Begin(s.rec_mode);
        }
        if ui.button(18.0 + bw, by, bw, 34.0, "Pasta", false) {
            let dir = crate::output::expand_vars(&s.video_dir);
            let _ = std::fs::create_dir_all(&dir);
            win::open_with_shell("open", &dir);
        }
        if ui.button(26.0 + bw * 2.0, by, bw, 34.0, "Opções", self.options_open) {
            self.options_open = !self.options_open;
            ev = RecEvent::Resize(IDLE_W, if self.options_open { OPTIONS_H } else { IDLE_H });
        }
        if self.options_open {
            let y = 332.0;
            ui.round_rect(10.0, y, size.x - 20.0, 80.0, 8.0, t.panel);
            ui.text("Quadros/s", 22.0, y + 17.0, 12.5, t.text);
            let mut f = s.rec_fps as i32;
            if ui.stepper(104.0, y + 4.0, 86.0, &mut f, 1, 30, 1, "") {
                s.rec_fps = f as u32;
                changed = true;
            }
            ui.text("Qualidade", 200.0, y + 17.0, 12.5, t.text);
            let mut q = s.rec_quality as i32;
            if ui.stepper(200.0, y + 24.0, 100.0, &mut q, 10, 100, 5, " %") {
                s.rec_quality = q as u8;
                changed = true;
            }
            changed |= ui.checkbox(22.0, y + 34.0, "Cursor", &mut s.rec_cursor);
            changed |= ui.checkbox(22.0, y + 56.0, "Destacar cursor", &mut s.rec_highlight);
        }
        if changed {
            let _ = s.save();
        }
        ev
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_match_reference_list() {
        assert_eq!(MODES.len(), 6);
        assert_eq!(MODES[MODE_REPEAT as usize], "Repetir última região");
        assert_eq!(MODES[MODE_FULL as usize], "Tela inteira");
    }
}
