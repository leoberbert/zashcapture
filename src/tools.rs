//! Screen tools host: magnifier, colour picker, crosshair and ruler run as independent native
//! windows; this keeps their handles, persists their last state and toggles them on request.

use crate::crosshair::{self, CrosshairHandle};
use crate::magnifier::{self, MagnifierHandle};
use crate::picker::{self, PickerHandle};
use crate::ruler::{self, RulerHandle};
use crate::settings::{Action, Settings};

#[derive(Default)]
pub struct Tools {
    magnifier: Option<MagnifierHandle>,
    picker: Option<PickerHandle>,
    crosshair: Option<CrosshairHandle>,
    ruler: Option<RulerHandle>,
}

impl Tools {
    /// Start the tool for `action`, or stop it when it is already running.
    pub fn toggle(&mut self, action: Action, s: &mut Settings) -> Result<(), String> {
        self.poll(s);
        match action {
            Action::Magnifier => match self.magnifier.take() {
                Some(h) => h.stop(),
                None => self.magnifier = Some(magnifier::start(s.magnifier.clone())?),
            },
            Action::ColorPicker => match self.picker.take() {
                Some(h) => {
                    h.stop();
                    Self::remember_picker(&h, s);
                }
                None => {
                    let mut cfg = s.picker.clone();
                    cfg.dark = s.dark_theme;
                    self.picker = Some(picker::start(cfg)?)
                }
            },
            Action::Crosshair => match self.crosshair.take() {
                Some(h) => h.stop(),
                None => self.crosshair = Some(crosshair::start(s.crosshair.clone())?),
            },
            Action::Ruler => match self.ruler.take() {
                Some(h) => {
                    h.stop();
                    s.ruler = h.config();
                }
                None => self.ruler = Some(ruler::start(s.ruler.clone())?),
            },
            _ => {}
        }
        Ok(())
    }

    fn remember_picker(h: &PickerHandle, s: &mut Settings) {
        if let Some(c) = h.last_color() {
            s.picker.last = c;
        }
    }

    /// Drop handles of tools the user already closed, keeping their last state. Returns true when
    /// the colour picker has just finished (its host window may be shown again).
    pub fn poll(&mut self, s: &mut Settings) -> bool {
        if self.magnifier.as_ref().is_some_and(|h| !h.is_running()) {
            self.magnifier = None;
        }
        if self.crosshair.as_ref().is_some_and(|h| !h.is_running()) {
            self.crosshair = None;
        }
        if self.ruler.as_ref().is_some_and(|h| !h.is_running()) {
            if let Some(h) = self.ruler.take() {
                s.ruler = h.config();
            }
        }
        if self.picker.as_ref().is_some_and(|h| !h.is_running()) {
            if let Some(h) = self.picker.take() {
                Self::remember_picker(&h, s);
                return true;
            }
        }
        false
    }

    pub fn picker_running(&self) -> bool {
        self.picker.is_some()
    }

    pub fn stop_all(&mut self, s: &mut Settings) {
        if let Some(h) = self.magnifier.take() {
            h.stop();
        }
        if let Some(h) = self.crosshair.take() {
            h.stop();
        }
        if let Some(h) = self.ruler.take() {
            h.stop();
            s.ruler = h.config();
        }
        if let Some(h) = self.picker.take() {
            h.stop();
            Self::remember_picker(&h, s);
        }
    }
}
