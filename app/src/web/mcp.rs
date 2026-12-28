//! Agents reach the desktop app through a local program, which a page can't offer.

use crate::{Studio, egui, egui::Ui};
use craft::ui::contract::{Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::sections::Section;

#[derive(Default)]
pub(crate) struct Agents;

impl Agents {
    pub(crate) fn enabled(&self) -> bool {
        false
    }

    pub(crate) fn status(&self) -> &'static str {
        ""
    }
}

impl Studio {
    pub(crate) fn agent_events(&mut self, _: &egui::Context) {}

    pub(crate) fn agent_panel(&mut self, ui: &mut Ui) {
        Section::fixed("Agents").show(ui, |ui, _| {
            Text::new("Agents can only work on a design in the desktop app.").show(ui);
        });
    }
}
