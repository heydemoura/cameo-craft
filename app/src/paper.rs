//! Paper sizes for the design and the printed sheet. Keep all lengths in
//! document millimetres, including when a field is displaying inches.

use crate::doc::Pt;
use craft::egui::Ui;
use craft::ui::choice::Segmented;
use craft::ui::contract::{Bind, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::pickers::Select;
use craft::ui::runtime::env::{LengthUnits, UnitKind};
use craft::ui::text::{NumberField, StepArrows};

/// Name, short edge, long edge. Orientation changes never touch the artwork.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Size(&'static str, f64, f64);

const A4: Size = Size("A4", 210.0, 297.0);
const LETTER: Size = Size("US Letter", 215.9, 279.4);
const SIZES: &[(&str, &[Size])] = &[
    ("ISO A", &[
        Size("A0", 841.0, 1189.0),
        Size("A1", 594.0, 841.0),
        Size("A2", 420.0, 594.0),
        Size("A3", 297.0, 420.0),
        A4,
        Size("A5", 148.0, 210.0),
        Size("A6", 105.0, 148.0),
        Size("A7", 74.0, 105.0),
        Size("A8", 52.0, 74.0),
    ]),
    ("North America", &[
        LETTER,
        Size("US Legal", 215.9, 355.6),
        Size("Tabloid", 279.4, 431.8),
        Size("Half Letter", 139.7, 215.9),
        Size("Executive", 184.15, 266.7),
        Size("Super B", 330.2, 482.6),
    ]),
    ("ISO B", &[
        Size("B0", 1000.0, 1414.0),
        Size("B1", 707.0, 1000.0),
        Size("B2", 500.0, 707.0),
        Size("B3", 353.0, 500.0),
        Size("B4", 250.0, 353.0),
        Size("B5", 176.0, 250.0),
        Size("B6", 125.0, 176.0),
    ]),
    ("Photo", &[
        Size("4 × 6 in", 101.6, 152.4),
        Size("5 × 7 in", 127.0, 177.8),
        Size("8 × 10 in", 203.2, 254.0),
    ]),
    ("Square", &[
        Size("6 × 6 in", 152.4, 152.4),
        Size("8 × 8 in", 203.2, 203.2),
        Size("12 × 12 in", 304.8, 304.8),
    ]),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    size: Size,
    landscape: bool,
    inches: bool,
}

impl Default for Paper {
    fn default() -> Self {
        Self { size: A4, landscape: false, inches: false }
    }
}

impl Paper {
    pub fn area(self) -> Pt {
        let Size(_, short, long) = self.size;
        if self.landscape { (long, short) } else { (short, long) }
    }

    pub fn label(self) -> String {
        self.size.0.to_owned()
    }

    pub fn inches(self) -> bool {
        self.inches
    }

    pub fn summary(self) -> String {
        let (w, h) = self.area();
        let (scale, unit) = if self.inches() { (25.4, "in") } else { (1.0, "mm") };
        let fmt = |mm: f64| format!("{:.4}", mm / scale).trim_end_matches('0').trim_end_matches('.').to_owned();
        format!("{} × {} {unit}", fmt(w), fmt(h))
    }

    /// Preserve the exact saved dimensions even if a preset changes or disappears.
    pub fn restore(label: &str, (w, h): Pt, inches: bool) -> Option<Self> {
        if ![w, h].iter().all(|mm| (1.0..=5080.0).contains(mm)) {
            return None;
        }
        let (short, long) = (w.min(h), w.max(h));
        let size = SIZES.iter().flat_map(|(_, sizes)| *sizes)
            .find(|s| s.0 == label && s.1 == short && s.2 == long)
            .copied().unwrap_or(Size("Custom", short, long));
        Some(Self { size, landscape: w > h, inches })
    }

    fn resize(&mut self, (w, h): Pt) {
        if (w, h) != self.area() {
            self.size = Size("Custom", w.min(h), w.max(h));
            self.landscape = w > h;
        }
    }
}

/// A typed dimension takes effect on commit, so typing 210 doesn't briefly
/// refit the canvas to 2 and then 21. The field also accepts explicit units.
fn dimension(ui: &mut Ui, name: &'static str, value: f64, units: LengthUnits) -> f64 {
    let mut mm = Some(value);
    Field::new(name).show(ui, |ui, _| {
        NumberField::length(name, Bind::bound(&mut mm), units)
            .range(1.0..=5080.0)
            .max_decimals(4)
            .commit_typed(true)
            .step(if units.shown == UnitKind::Inches { 0.1 } else { 1.0 })
            .step_keeps_decimals()
            .step_arrows(StepArrows::Trailing)
            .sizing(Sizing::FillWidth)
            .show(ui);
    });
    mm.filter(|n| n.is_finite() && *n > 0.0).unwrap_or(value)
}

pub fn controls(ui: &mut Ui, paper: &mut Paper) {
    FieldGroup::new("Page dimensions").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        Field::new("Paper size").show(ui, |ui, _| {
            let custom = Size("Custom", paper.size.1, paper.size.2);
            let mut entries = vec![Entry::new(custom, "Custom")];
            for &(group, sizes) in SIZES {
                entries.push(Entry::heading(group));
                for &size in sizes {
                    let dimensions = Paper { size, ..*paper }.summary();
                    entries.push(Entry::new(size, size.0).description(dimensions));
                }
            }
            Select::new("Paper size", Bind::bound(&mut paper.size), &entries).searchable().sizing(Sizing::FillWidth).show(ui);
        });
        Field::new("Orientation").show(ui, |ui, _| {
            let choices = [Entry::new(false, "Portrait"), Entry::new(true, "Landscape")];
            Segmented::new("Orientation", Bind::bound(&mut paper.landscape), &choices)
                .enabled(paper.size.1 != paper.size.2)
                .show(ui);
        });
        Field::new("Units").show(ui, |ui, _| {
            let choices = [Entry::new(false, "mm"), Entry::new(true, "in")];
            Segmented::new("Page units", Bind::bound(&mut paper.inches), &choices).show(ui);
        });
        let shown = if paper.inches() { UnitKind::Inches } else { UnitKind::Millimetres };
        let units = LengthUnits::new(UnitKind::Millimetres, shown, 96.0);
        let (w, h) = paper.area();
        let width = dimension(ui, "Width", w, units);
        let height = dimension(ui, "Height", h, units);
        paper.resize((width, height));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_sheet_is_portrait_a4() {
        let p = Paper::default();
        assert_eq!(p.label(), "A4");
        assert_eq!(p.summary(), "210 × 297 mm");
        assert_eq!(p.area(), (210.0, 297.0));
    }

    #[test]
    fn sheet_orientation_and_units_do_not_round_the_document() {
        let mut p = Paper { size: LETTER, ..Default::default() };
        assert_eq!(p.summary(), "215.9 × 279.4 mm");
        p.inches = true;
        assert_eq!(p.summary(), "8.5 × 11 in");
        p.landscape = true;
        assert_eq!(p.area(), (279.4, 215.9));
        p.resize(p.area());
        assert_eq!(p.label(), "US Letter");
        p.resize((310.0125, 215.9));
        assert_eq!(p.label(), "Custom");
        assert_eq!(p.area(), (310.0125, 215.9));
        p.landscape = false;
        assert_eq!(p.area(), (215.9, 310.0125));
    }

    #[test]
    fn all_paper_presets_swap_edges_in_landscape() {
        for &(_, sizes) in SIZES {
            for &size in sizes {
                let mut p = Paper { size, ..Default::default() };
                let (w, h) = p.area();
                assert!(w > 0.0 && w <= h);
                p.landscape = true;
                assert_eq!(p.area(), (h, w));
            }
        }
    }
}
