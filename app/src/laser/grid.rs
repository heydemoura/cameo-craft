//! Generate editable score samples only. No port, export, or material presets.
use super::{Doc, ImageMode, Kind, Mode, Op, Studio};
use crate::doc::{Output, Shape};
use crate::inspector::setting;
use crate::layers::Layer;
use craft::egui::{Id, Ui};
use craft::ui::buttons::Button;
use craft::ui::contract::{LabelScheme, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::Text;
use craft::ui::form::FieldGroup;

/// Empty fields are deliberate. No settings apply to every material.
#[derive(Clone, Copy, Default)]
struct Range {
    low: Option<f64>,
    high: Option<f64>,
    slow: Option<f64>,
    fast: Option<f64>,
}

fn levels(low: f64, high: f64, scale: f64) -> [f64; 3] {
    [low, low.midpoint(high), high].map(|v| (v * scale).round() / scale)
}

impl Range {
    fn values(self) -> Result<([f64; 3], [f64; 3]), &'static str> {
        let (Some(lo), Some(hi), Some(slow), Some(fast)) = (self.low, self.high, self.slow, self.fast) else {
            return Err("Choose both ranges for your scrap material.");
        };
        // Compare the actual command precision so two columns cannot coincide.
        let power = levels(lo, hi, 10.);
        let speed = levels(slow, fast, 1.);
        if !(0.1..=10.).contains(&lo) || !(0.1..=10.).contains(&hi) || !power.windows(2).all(|p| p[0] < p[1]) {
            return Err("Choose three distinct power levels within 0.1–10%.");
        }
        if !(1.0..=12000.).contains(&slow) || !(1.0..=12000.).contains(&fast) || !speed.windows(2).all(|p| p[0] < p[1])
        {
            return Err("Choose three distinct speeds within 1–12000 mm/min.");
        }
        Ok((power, speed))
    }
}

fn empty(doc: &Doc) -> bool {
    doc.shapes.is_empty() && doc.laser.ops.is_empty() && doc.mat_photo.is_none()
}

fn add(doc: &mut Doc, range: Range) -> Result<(), &'static str> {
    if !empty(doc) {
        return Err("Open a blank document for a material test.");
    }
    let (powers, speeds) = range.values()?;
    doc.checkpoint();
    for (row, speed) in speeds.into_iter().rev().enumerate() {
        for (col, power) in powers.into_iter().enumerate() {
            let id = doc.next_id();
            let mut square = Shape::drawn(id, Kind::Rect, 20. + 12. * col as f64, 20. + 12. * row as f64, 8., 8.);
            square.output = Output::Skip;
            let name = format!("{}{} · {power:.1}% · {speed:.0} mm/min", ['A', 'B', 'C'][row], col + 1);
            doc.layers.insert(id, Layer { name: Some(name), ..Layer::default() });
            doc.shapes.push(square);
            let op_id = doc.laser.next_id();
            doc.laser.ops.push(Op {
                id: op_id,
                shapes: vec![id],
                enabled: true,
                mode: Mode::Score,
                speed,
                power,
                passes: 1,
                air: true,
                interval: 0.1,
                image: ImageMode::Threshold,
                threshold: 128,
            });
        }
    }
    doc.selected = doc.laser.ops[0].shapes.clone();
    Ok(())
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    if !empty(&s.doc) {
        Text::new("Start a blank document to add a test grid.").show(ui);
        return;
    }
    let id = Id::unique("cameo-laser-test-grid");
    let mut range = ui.data(|d| d.get_temp::<Range>(id)).unwrap_or_default();
    Text::new("Nine 8 mm score squares in a 32 mm grid. One pass with air assist. Use verified settings for laser-safe scrap.").show(ui);
    FieldGroup::new("Material test ranges").labels(LabelScheme::Inspector).show(ui, |ui, _| {
        setting(ui, "Low power", &mut range.low, "%", 0.1..=10., 0.1);
        setting(ui, "High power", &mut range.high, "%", 0.1..=10., 0.1);
        setting(ui, "Slow", &mut range.slow, "mm/min", 1.0..=12000., 100.);
        setting(ui, "Fast", &mut range.fast, "mm/min", 1.0..=12000., 100.);
    });
    let values = range.values();
    match values {
        Ok(([a, b, c], [x, y, z])) => {
            Text::new(format!("Left to right  ·  {a:.1}, {b:.1}, {c:.1}%")).show(ui);
            Text::new(format!("Top down  ·  {z:.0}, {y:.0}, {x:.0} mm/min")).show(ui);
        }
        Err(reason) => {
            Text::new(reason).show(ui);
        }
    }
    if Button::new("Add test grid").enabled(values.is_ok()).show(ui).clicked() {
        match add(&mut s.doc, range) {
            Ok(()) => {
                s.laser.current = Some(s.doc.laser.ops[0].id);
                s.laser.invalidate();
                s.note = "Test grid added. Review all nine settings before output.".into();
                range = Range::default();
            }
            Err(reason) => s.note = reason.into(),
        }
    }
    ui.data_mut(|d| d.insert_temp(id, range));
}

#[cfg(test)]
mod tests {
    use super::*;

    const RANGE: Range = Range { low: Some(1.), high: Some(3.), slow: Some(2000.), fast: Some(4000.) };

    #[test]
    fn named_samples_are_laser_only_and_share_one_undo_step() {
        let mut doc = Doc::default();
        add(&mut doc, RANGE).unwrap();
        assert_eq!(doc.shapes.len(), 9);
        assert_eq!(doc.laser.ops.len(), 9);
        assert_eq!(doc.undo_depth(), 1);
        for (i, op) in doc.laser.ops.iter().enumerate() {
            let shape = &doc.shapes[i];
            assert_eq!(shape.output, Output::Skip);
            assert_eq!(op.shapes, [shape.id]);
            assert_eq!(op.mode, Mode::Score);
            assert!(op.enabled && op.air && op.passes == 1);
            assert_eq!(op.power, [1., 2., 3.][i % 3]);
            assert_eq!(op.speed, [4000., 3000., 2000.][i / 3]);
            assert!(doc.layer_name(shape.id).is_some());
        }
        let plan = super::super::compile(&doc, 0.).unwrap();
        assert_eq!(plan.moves.len(), 45);
        assert_eq!(plan.bounds, ((20., 20.), (52., 52.)));
        assert!(add(&mut doc, RANGE).is_err());
        doc.undo();
        assert!(empty(&doc) && doc.layers.is_empty() && doc.selected.is_empty());
        doc.redo();
        assert_eq!(super::super::compile(&doc, 0.).unwrap(), plan);
    }

    #[test]
    fn require_explicit_increasing_ranges_and_a_blank_document() {
        let mut doc = Doc::default();
        for range in [
            Range::default(),
            Range { low: Some(0.), ..RANGE },
            Range { low: Some(f64::NAN), ..RANGE },
            Range { high: Some(12.), ..RANGE },
            Range { high: Some(1.1), ..RANGE },
            Range { fast: Some(1500.), ..RANGE },
            Range { fast: Some(2001.), ..RANGE },
            Range { slow: None, ..RANGE },
        ] {
            assert!(add(&mut doc, range).is_err());
        }
        assert!(empty(&doc) && !doc.can_undo());
        let mut doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 1., 2., 3., 4.)]);
        assert!(add(&mut doc, RANGE).is_err());
        assert_eq!(doc.shapes.len(), 1);
        assert!(!doc.can_undo());
    }
}
