//! One source for experimental labels, the Help list and the offline checklist.
//! Adding an item here puts it in every list. An entry never grants device access.
use craft::egui::{Ui, vec2};
#[cfg(not(target_arch = "wasm32"))]
use craft::platform::clipboard::{Clipboard, SystemClipboard, Written};
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, Gap, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft::ui::dialog::Dialog;
use craft::ui::display::Text;
use craft::ui::layout_components::Stack;
use craft::ui::sections::{DialogRole, FooterButton};
use craft::ui::style::TypeRole;
use std::fmt::Write;

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
enum Area {
    #[default]
    Cutters,
    Output,
    Design,
    Desktop,
}

use Area::*;
const AREAS: [(Area, &str); 4] = [(Cutters, "Cutters"), (Output, "Output"), (Design, "Design"), (Desktop, "Desktop")];

#[derive(Clone, Copy)]
pub(crate) struct Item {
    id: &'static str,
    area: Area,
    name: &'static str,
    check: &'static str,
}

impl Item {
    pub(crate) fn label(self, control: &str) -> String {
        format!("{control} · Experimental")
    }

    pub(crate) fn title(self) -> String {
        self.label(self.name)
    }
}

macro_rules! experiments {
    ($($key:ident: $area:ident, $id:literal, $name:literal, $check:literal;)+) => {
        $(pub(crate) const $key: Item = Item { id: $id, area: $area, name: $name, check: $check };)+
        const ITEMS: &[Item] = &[$($key),+];
    };
}

experiments! {
    LASER: Output, "laser", "Falcon A1 preview",
        "Assign an off-centre outline and a score. Check orientation, enabled operations, duplicate detection, undo, save and reopen before considering machine output.";
    LASER_EXPORT: Output, "laser-export", "Falcon A1 G-code",
        "Compare the file with a known job. Check FAT32 media, a second job, interrupted saves and the physical orientation with supervision. Panel framing can emit light.";
    LASER_USB: Output, "laser-usb", "Falcon A1 USB",
        "Use the simulator first. Verify the firmware profile, stop behaviour, origin, interlocks, framing and controller throughput on a supervised test rig.";
    LASER_SCAN: Output, "laser-scan", "Falcon A1 engraving",
        "Check fill holes, transparency, scan interval and overscan. Measure banding and kerf on approved scrap. Use the simulator for dense USB jobs.";
    USB: Cutters, "usb", "CAMEO 2 USB",
        "Measure a supervised 10 mm test square. Check interruption and reconnect. Stop sending can leave buffered motion. Use the touchscreen to stop the blade.";
    CRICUT: Cutters, "cricut", "Cricut Maker 3",
        "Connect and read the status with no mat loaded. Then draw a 10 mm square with a pen on scrap and measure its size and position. Cut only after the pen lands where the preview shows it. Check Stop with a pen fitted.";
    LONG_MAT: Cutters, "long-mat", "Alpha 12 × 24 in mat",
        "The cutter’s size reply is unverified. Compare 12 × 12 and 12 × 24 mat reports with the same tools. Check that a mismatched reply is rejected before enabling automatic detection.";
    PEN: Cutters, "pen", "Sketch · Tool 2",
        "Sending stays blocked. Compare empty and fitted holder 2 reports. Verify pen identification, wrong-tool rejection and pen-only paths separately before considering mixed jobs.";
    PHOTO: Cutters, "12", "Mat photo reference",
        "Cutting stays disabled. Compare the calibrated photo with a measured grid at all four corners and the centre. Record all five errors. The maximum allowed is 1.0 mm.";

    SHEET: Output, "02", "Sheet checks",
        "Place ink and a padded cut over separate marks. Locate both objects, move them clear and check Print and Send again. A failed four-mark scan must prevent cutting.";
    PASSES: Output, "03", "Passes",
        "Review six paths with two passes. Check the order of all twelve traversals and the visibility of Stop. Changing cutter, material or colour must cancel confirmation.";
    PRESETS: Output, "06", "Material presets and mirroring",
        "Test on scrap and restart. Match the saved settings to the correct cutter and blade. Check a mirrored transfer against the preview. Registered sheets must stay unmirrored.";
    BLEED: Output, "07", "Print bleed and scale",
        "Print the scale check at 100% and measure both axes. Compare a sticker with and without bleed. Only the ink should expand. Check the four reserved corners.";
    SCALE: Output, "scale", "Check print scale",
        "Print the scale PDF at 100% and again at 95%. Enter both measured lengths. Check each reported percentage against the print settings. No automatic correction is applied.";
    BATCH: Output, "11", "Batch mats",
        "Try two colours on three plain mats. Check quantities, inner cuts first and confirmation per mat. Interrupt a batch and verify pending mats stay unsent.";

    TRACING: Design, "01", "Linked picture traces",
        "Have five new makers trace the sticker sheet offline. At least four should find all six outer paths in three minutes without help. Check alignment after rotation and reopening.";
    GROUPS: Design, "04", "Group editing",
        "Rename, lock and reorder nested objects with the keyboard. Reopen and check stacking and locks. Hidden artwork must still appear in the output summary.";
    EDITS: Design, "09", "Combine and Stipple previews",
        "Try artwork with holes and mixed outputs. Inspect crossing dots and conversion warnings. Cancel must leave the design intact. One Undo must reverse Apply.";
    TYPE: Design, "10", "Fit to path",
        "Fit a label to a custom guide, reverse it and reopen on a computer missing its font. Check the warning and placement. Remove the guide and keep the words editable.";
    COLOURS: Design, "merge", "Merge colours",
        "Merge two close vinyl colours in an imported group. Check the remaining swatches and cut counts. Locked objects and the other colour channel must stay unchanged. Undo once.";
    DUPLICATES: Design, "duplicates", "Duplicate cut paths",
        "Check a real SVG with stacked contours. Locate a repeat, then isolate one colour. Confirm that deliberate extra passes add no warnings and no paths are removed.";

    SVG: Desktop, "05", "Editable SVG exchange",
        "Round-trip a grouped two-colour design through another editor. Check solid fills and lines, a 60 mm span within 0.1 mm and one path per colour.";
    DXF: Desktop, "dxf", "DXF import",
        "Import a drawing with layers and blocks from another CAD program. Measure a known span within 0.1 mm. Check that shapes drawn as separate lines arrive closed and that no fill repeats its outline.";
    DRAFTS: Desktop, "08", "Draft recovery",
        "Interrupt two edited test windows. Recover separate offline copies with sharing off. Verify the originals are unchanged and a discarded draft stays discarded.";
    ACCESS: Desktop, "desktop", "Keyboard and display checks",
        "Check Nord and Breeze on Linux, macOS and Windows at 960 × 640 and 1360 × 860. Try long names, keyboard focus after Cancel, screen reader labels and Stop.";
}

fn entries(area: Area) -> impl Iterator<Item = &'static Item> {
    ITEMS.iter().filter(move |item| item.area == area)
}

pub(super) fn checklist() -> String {
    let mut out = String::from("# Cameo Craft experimental features\n\n");
    writeln!(
        out,
        "{} checks still need manual testing. Open **Help → Experimental features** in Design or Cut Preview.\n",
        ITEMS.len()
    )
    .unwrap();
    out.push_str("Record the build, operating system, equipment, steps, expected and observed results, and measurements. Use copies of projects and scrap material. A local check does not change release status or unlock output.\n");
    for (area, label) in AREAS {
        writeln!(out, "\n## {label}\n").unwrap();
        for item in entries(area) {
            writeln!(out, "- [ ] **{}** (`{}`) — {}", item.name, item.id, item.check).unwrap();
        }
    }
    out
}

#[derive(Default)]
pub(super) struct Browser {
    pub(super) open: bool,
    area: Area,
    #[cfg(not(target_arch = "wasm32"))]
    clipboard: Option<Clipboard>,
    copied: Option<bool>,
}

impl Browser {
    pub(super) fn show(&mut self, ui: &mut Ui) {
        if !self.open {
            return;
        }
        let buttons = [
            FooterButton::new(
                if self.copied == Some(true) {
                    "Checklist copied"
                } else {
                    "Copy checklist"
                },
                DialogRole::Other,
            )
            .stays_open(true),
            FooterButton::new("Close", DialogRole::Cancel),
        ];
        let picked = Dialog::new("Experimental features")
            .opened(Bind::bound(&mut self.open))
            .modeless()
            .resizable(true)
            .overlay(|layer| layer.size(vec2(590., 516.)).min_size(vec2(440., 300.)))
            .buttons(buttons)
            .show(ui, |ui, _| {
                Text::new(format!(
                    "{} features need manual testing. Use copies of projects and scrap material.",
                    ITEMS.len()
                ))
                .show(ui);
                if self.copied == Some(false) {
                    Text::new("Clipboard unavailable. Export the list with cameo-craft --experimental.").show(ui);
                }
                let tabs = AREAS.map(|(area, name)| Entry::new(area, format!("{name} ({})", entries(area).count())));
                Segmented::new("Test area", Bind::bound(&mut self.area), &tabs)
                    .sizing(Sizing::FillWidth)
                    .show(ui);
                Stack::new()
                    .id_salt(("experiments", self.area))
                    .gap(Gap::Section)
                    .fill()
                    .scroll(Scroll::vertical())
                    .show(ui, |ui, _| {
                        for item in entries(self.area) {
                            Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                                Text::new(item.name).role(TypeRole::BodyStrong).show(ui);
                                Text::new(item.check).show(ui);
                            });
                        }
                    });
            })
            .picked;
        if picked == Some(0) {
            // Keep ownership of the desktop clipboard even after closing the list.
            #[cfg(not(target_arch = "wasm32"))]
            {
                let clipboard = self.clipboard.get_or_insert_with(|| Clipboard::new(SystemClipboard::new()));
                self.copied = Some(matches!(clipboard.write_text(&checklist()), Ok(Written::Written)));
            }
            #[cfg(target_arch = "wasm32")]
            {
                ui.ctx().copy_text(checklist());
                self.copied = Some(true);
            }
            ui.ctx().request_repaint();
        }
        if !self.open {
            self.copied = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_experiment_is_discoverable_and_the_published_checklist_is_current() {
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for item in ITEMS {
            assert!(ids.insert(item.id) && names.insert(item.name));
            assert!(!item.check.trim().is_empty() && item.title().ends_with(" · Experimental"));
            assert_eq!(AREAS.iter().filter(|(area, _)| *area == item.area).count(), 1);
        }
        for index in 1..=12 {
            assert!(ids.contains(format!("{index:02}").as_str()));
        }
        assert_eq!(checklist().matches("- [ ]").count(), ITEMS.len());
        assert_eq!(
            checklist(),
            include_str!("../../EXPERIMENTAL.md"),
            "Regenerate with cameo-craft --experimental"
        );
    }
}
