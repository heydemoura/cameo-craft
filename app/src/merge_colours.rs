//! Replace one exact colour within the current group without changing selection.
use crate::doc::{Channel, Doc, Rgb};
use crate::{Studio, color, experimental};
use craft::egui::Ui;
use craft::ui::buttons::Button;
use craft::ui::choice::Swatch;
use craft::ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Shade, Text};
use craft::ui::layout_components::Row;
use craft::ui::sections::Section;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct Choice {
    channel: Channel,
    revision: u64,
    from: Option<Rgb>,
    into: Option<Rgb>,
}

fn palette(doc: &Doc, channel: Channel) -> BTreeMap<Rgb, usize> {
    let mut counts = BTreeMap::new();
    for rgb in doc.editable_artwork().filter_map(|shape| shape.color(channel)) {
        *counts.entry(rgb).or_default() += 1;
    }
    counts
}

fn merge(doc: &mut Doc, channel: Channel, from: Rgb, into: Rgb) -> usize {
    if from == into {
        return 0;
    }
    let mut targets = HashSet::new();
    let mut destination_exists = false;
    for shape in doc.editable_artwork() {
        if shape.color(channel) == Some(from) {
            targets.insert(shape.id);
        } else if shape.color(channel) == Some(into) {
            destination_exists = true;
        }
    }
    if targets.is_empty() || !destination_exists {
        return 0;
    }
    doc.checkpoint();
    for shape in &mut doc.shapes {
        if targets.contains(&shape.id) {
            shape.set_color(channel, Some(into));
        }
    }
    targets.len()
}

fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn choose(ui: &mut Ui, label: &str, values: &BTreeMap<Rgb, usize>, selected: &mut Option<Rgb>, exclude: Option<Rgb>) {
    Text::new(format!(
        "{label}   {}",
        selected.map(hex).unwrap_or_else(|| "Choose a swatch".into())
    ))
    .show(ui);
    Row::new().wrap(true).show(ui, |ui, _| {
        for (&rgb, &count) in values {
            let name = format!("{label} {} ({count})", hex(rgb));
            if Swatch::optional(name, Some(color::to_srgba(rgb)))
                .selected(*selected == Some(rgb))
                .enabled(Some(rgb) != exclude)
                .show(ui)
                .clicked
            {
                *selected = Some(rgb);
            }
        }
    });
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    Section::new(experimental::COLOURS.title()).initially_open(false).show(ui, |ui, _| {
        let channel = s.channel;
        let values = palette(&s.doc, channel);
        let field = match channel {
            Channel::Fill => "fill",
            Channel::Line => "line",
        };
        if values.len() < 2 {
            Text::new(format!(
                "You need two editable {field} colours. Hidden and locked objects stay unchanged."
            ))
            .show(ui);
            return;
        }
        let state = &mut s.colour_merge;
        if state.channel != channel || state.revision != s.doc.revision {
            *state = Choice {
                channel,
                revision: s.doc.revision,
                ..Choice::default()
            };
        }
        choose(ui, "Replace", &values, &mut state.from, None);
        if state.from == state.into {
            state.into = None;
        }
        choose(ui, "With", &values, &mut state.into, state.from);
        let scope = if s.doc.scope.is_empty() { "the design" } else { "this group" };
        Text::new(format!(
            "Changes printed {field} colours across {scope}. Hidden and locked objects stay unchanged."
        ))
        .shade(Shade::Muted)
        .show(ui);
        let count = state.from.and_then(|rgb| values.get(&rgb)).copied().unwrap_or_default();
        let label = match count {
            0 => "Merge colours".into(),
            1 => "Change 1 object".into(),
            n => format!("Change {n} objects"),
        };
        let pair = state.from.zip(state.into);
        if Button::new(label)
            .enabled(!s.cutting && count > 0 && pair.is_some())
            .show(ui)
            .clicked()
            && let Some((from, into)) = pair
        {
            let changed = merge(&mut s.doc, channel, from, into);
            if changed > 0 {
                s.note = format!(
                    "Changed {field} from {} to {}. Undo restores the original colour.",
                    hex(from),
                    hex(into)
                );
                s.confirm = None;
                ui.ctx().request_repaint();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{CutFilter, Kind, Output, Shape};
    use crate::layers::Layer;
    const A: Rgb = [216, 32, 48];
    const B: Rgb = [216, 32, 49];
    const C: Rgb = [216, 32, 50];

    fn artwork() -> Doc {
        Doc::from_shapes(
            [A, B, C, A, A, A]
                .into_iter()
                .enumerate()
                .map(|(i, fill)| {
                    let mut shape = Shape::drawn(i as u64 + 1, Kind::Rect, 20. * (i + 1) as f64, 10., 8., 8.);
                    shape.fill = Some(fill);
                    shape.line = Some(if i == 0 { A } else { B });
                    if i < 5 {
                        shape.group.push(7);
                    }
                    if i == 2 {
                        shape.output = Output::Skip;
                    }
                    shape
                })
                .collect(),
        )
    }

    #[test]
    fn matches_only_unlocked_visible_leaves_in_scope_and_undo_restores_the_design() {
        let mut doc = artwork();
        doc.set_layer(
            4,
            Layer {
                locked: true,
                ..Layer::default()
            },
        );
        doc.set_layer(
            5,
            Layer {
                hidden: true,
                ..Layer::default()
            },
        );
        // A locked descendant protects an unopened group.
        assert_eq!(merge(&mut doc, Channel::Fill, A, B), 0);
        assert!(doc.open_group(7));
        doc.selected = vec![3];
        let original = doc.shapes.clone();
        let before = doc.undo_depth();
        assert_eq!(palette(&doc, Channel::Fill), BTreeMap::from([(A, 1), (B, 1), (C, 1)]));
        assert_eq!(merge(&mut doc, Channel::Fill, A, B), 1);
        let mut expected = original.clone();
        expected[0].fill = Some(B);
        assert_eq!(doc.shapes, expected);
        assert_eq!(palette(&doc, Channel::Fill).len(), 2);
        assert_eq!(CutFilter::One(Channel::Fill, Some(B)).paths(&doc).len(), 2);
        assert_eq!(doc.selected, [3]);
        assert_eq!(doc.undo_depth(), before + 1);
        doc.undo();
        assert_eq!(doc.shapes, original);
        doc.redo();
        assert_eq!(doc.shapes, expected);
    }

    #[test]
    fn line_merge_preserves_fills_and_missing_or_identical_colours_are_no_ops() {
        let mut doc = artwork();
        assert_eq!(merge(&mut doc, Channel::Line, A, A), 0);
        assert_eq!(merge(&mut doc, Channel::Line, C, B), 0);
        assert_eq!(merge(&mut doc, Channel::Line, A, C), 0);
        assert!(!doc.can_undo());
        let paths = doc.cut_contours();
        assert_eq!(merge(&mut doc, Channel::Line, B, A), 5);
        assert_eq!(doc.shapes[1].fill, Some(B));
        assert_eq!(doc.shapes[2].output, Output::Skip);
        assert_eq!(doc.cut_contours(), paths);
    }
}
