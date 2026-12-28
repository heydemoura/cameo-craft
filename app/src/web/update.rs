//! A page is always the newest version once it is loaded again, so there is
//! nothing to download. The page's service worker says when one is waiting.

use craft::egui::Ui;

use crate::Studio;

#[derive(Default)]
pub(super) struct Updates;

impl Updates {
    pub fn alert(&self) -> Option<&'static str> {
        None
    }
}

impl Studio {
    /// Loading the page again is the update.
    pub(super) fn check_for_updates(&mut self) {
        if self.any_unsaved() {
            self.note = "Save your work first, then choose this again to load the newest version.".into();
        } else {
            crate::sys::reload();
        }
    }

    pub(super) fn show_update(&mut self) {}

    pub(super) fn update_ui(&mut self, _: &mut Ui) {}

    pub(super) fn arrange_restart(&mut self) {}
}
