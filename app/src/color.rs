//! The app's one colour picker.
//!
//! Every place that lets the person choose a colour goes through [`color_well`]: a swatch that opens Craft's
//! colour picker (area, hue strip, channel rows, hex) in a popover under it. Today that is the Style page's Fill
//! and Line; new colour settings must use it too, so every colour choice looks and behaves the same.

use craft::behavior::{EditEvent, Mixed};
use craft::color_ui::ui::{ColorPopover, PickedColor};
use craft::theme::{Rgba, Srgba};
use craft::ui::choice::Swatch;
use craft::ui::contract::{Bind, Props as _, Show as _};
use craft::egui::{Id, Ui};

/// An RGB colour with 8 bits per channel, as the document stores it.
pub type Rgb = [u8; 3];

pub fn to_srgba(c: Rgb) -> Srgba {
    Rgba([c[0], c[1], c[2], 255]).into()
}

pub fn to_rgb(c: Srgba) -> Rgb {
    let Rgba([r, g, b, _]) = c.into();
    [r, g, b]
}

/// One change made in the picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorEdit {
    pub color: Rgb,
    /// The first change of a gesture (or a one-off change such as typed hex):
    /// the caller starts an undo step. Later changes of a drag fold into it.
    pub new_step: bool,
}

/// What a press of the well and its popover did this pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColorWellOutput {
    pub edit: Option<ColorEdit>,
    pub open: bool,
}

/// A colour well named `label` showing `current` (`Mixed` for a selection
/// whose colours differ, `None` for no colour). A click opens the picker; it
/// starts from the current colour, or from `start` when there is none.
pub fn color_well(ui: &mut Ui, label: &str, current: Mixed<Option<Rgb>>, start: Rgb, enabled: bool) -> ColorWellOutput {
    let id = Id::unique(("cameo-color-well", label));
    let shown = match current {
        Mixed::Same(v) => Mixed::Same(v.map(to_srgba)),
        Mixed::Mixed => Mixed::Mixed,
    };
    let well = Swatch::optional(label.to_string(), shown).enabled(enabled).show(ui);
    let mut open: bool = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    if !enabled {
        open = false;
    } else if well.clicked {
        open = !open;
    }
    // The picker keeps its own copy between passes, so hue and saturation of
    // greys survive; it follows the document whenever the document differs.
    let wanted = match current {
        Mixed::Same(Some(c)) => c,
        _ => start,
    };
    let mut held: PickedColor = ui.data(|d| d.get_temp::<PickedColor>(id.with("held"))).unwrap_or_else(|| PickedColor::rgb(to_srgba(wanted)));
    if to_rgb(held.color) != wanted && (!open || matches!(current, Mixed::Same(Some(_)))) {
        held = PickedColor::rgb(to_srgba(wanted));
    }
    let before = to_rgb(held.color);
    let mut out = ColorWellOutput::default();
    if enabled {
        let popover = ColorPopover::new(label.to_string(), Bind::bound(&mut held)).anchor(&well.response, Bind::bound(&mut open)).show(ui);
        let new_step = popover.events.iter().any(|e| matches!(e, EditEvent::Begin { .. } | EditEvent::Set { .. }));
        let after = to_rgb(held.color);
        // A colour that equals the shown one is still an edit when the
        // selection had none or mixed colours: applying it unifies them.
        let changed = after != before || (new_step && current != Mixed::Same(Some(after)));
        if changed {
            out.edit = Some(ColorEdit { color: after, new_step });
        }
        open = popover.open;
    }
    out.open = open;
    ui.data_mut(|d| {
        d.insert_temp(id, open);
        d.insert_temp(id.with("held"), held);
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_round_trip() {
        for c in [[0, 0, 0], [255, 255, 255], [0x2F, 0x6B, 0xDF], [1, 128, 254]] {
            assert_eq!(to_rgb(to_srgba(c)), c);
        }
    }
}
