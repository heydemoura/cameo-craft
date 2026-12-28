//! Driving the laser over USB needs the desktop app. The job can still be
//! planned, checked and saved here.

use super::Studio;
use craft::egui::Ui;
use craft::ui::contract::{Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::sections::Section;

#[derive(Default)]
pub(super) struct Connection;

impl Connection {
    pub(super) fn busy(&self) -> bool {
        false
    }

    pub(super) fn connected(&self) -> bool {
        false
    }
}

pub(super) fn toolbar(_: &mut Ui, _: &mut Studio) {}

pub(super) fn panel(ui: &mut Ui, _: &mut Studio) {
    Section::fixed("USB").show(ui, |ui, _| {
        Text::new("Driving the Falcon A1 over USB needs the desktop app. Here you can save the G-code for a memory card.").show(ui);
    });
}
