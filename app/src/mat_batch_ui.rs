use craft::egui::Ui;
use craft::theme::variant::Tone;
use craft::ui::buttons::{Button, ToggleButton};
use craft::ui::choice::{Segmented, Switch};
use craft::ui::contract::{Bind, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::layout_components::Row;
use craft::ui::notices::Notice;
use craft::ui::pickers::Select;
use craft::ui::sections::Section;

use crate::Studio;
use crate::doc::{Channel, Rgb};
use crate::mat_batch::Status;

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    Section::fixed(crate::experimental::BATCH.title()).show(ui, |ui, _| {
        if s.batch.draft.is_none() {
            if s.marks.enabled {
                Text::new("Registered sheets use their printed positions. Send each sheet from Cut Preview.").shade(Shade::Muted).show(ui);
                return;
            }
            let enabled = !s.cutting && s.doc.shapes.iter().any(|shape| shape.is_cut());
            ui.add_enabled_ui(enabled, |ui| {
                let choices = [
                    Entry::new(None, "One material"),
                    Entry::new(Some(Channel::Fill), "Fill colour"),
                    Entry::new(Some(Channel::Line), "Line colour"),
                ];
                Segmented::new("Split mats by", Bind::bound(&mut s.batch.options.channel), &choices).show(ui);
                FieldGroup::new("Batch settings").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                    super::inspector::setting(ui, "Copies", &mut s.batch.options.copies, "", 1.0..=100.0, 1.0);
                    Switch::new(Bind::bound(&mut s.batch.options.inside_first)).label("Cut inside loops first").show(ui);
                });
                let presets = s.materials.compatible_presets(s.machine().profile());
                if let Some(channel) = s.batch.options.channel
                    && (!presets.is_empty() || s.batch.options.split_material)
                {
                    Switch::new(Bind::bound(&mut s.batch.options.split_material)).label("Pack by assigned material").show(ui);
                    if s.batch.options.split_material {
                        let mut seen = std::collections::HashSet::new();
                        let colours: Vec<_> = s.doc.shapes.iter().filter(|shape| shape.is_cut())
                            .map(|shape| shape.color(channel)).filter(|colour| seen.insert(*colour)).collect();
                        s.batch.options.assignments.retain(|colour, _| seen.contains(colour));
                        for colour in colours {
                            let label = colour_label(colour);
                            let assigned = s.batch.options.assignments.get(&colour);
                            if let Some(choice) = preset_select(ui, &label, &presets, assigned, true) {
                                if let Some(i) = choice {
                                    s.batch.options.assignments.insert(colour, presets[i].clone());
                                } else {
                                    s.batch.options.assignments.remove(&colour);
                                }
                            }
                        }
                    }
                } else if s.batch.options.channel.is_none() {
                    s.batch.options.split_material = false;
                }
                if Button::new("Plan mats").show(ui).clicked() {
                    s.plan_mats();
                    ui.ctx().request_repaint();
                }
            });
            if let Some(reason) = &s.batch.error {
                Notice::new(Tone::Warn, reason.clone()).show(ui);
            }
            return;
        }

        let current = s.batch.draft.as_ref().is_some_and(|batch| batch.current(s));
        let presets = s.materials.compatible_presets(s.machine().profile());
        let batch = s.batch.draft.as_mut().unwrap();
        let enabled = !s.cutting && !batch.stopped && current;
        let mut stop = false;
        let mut close = false;
        let mut invalidated = false;
        let remaining = batch.remaining();
        let total = batch.sheets.iter().map(|sheet| sheet.pieces.len()).sum::<usize>();
        let pieces = if total == 1 { "piece" } else { "pieces" };
        let mats = if batch.sheets.len() == 1 { "mat" } else { "mats" };
        Text::new(format!("{} {mats} · {remaining} of {total} {pieces} remaining", batch.sheets.len())).show(ui);
        if !current {
            Notice::new(Tone::Warn, "The design or mat changed. Close this plan and plan again.").show(ui);
        } else if batch.stopped {
            Text::new("Batch stopped. Pending mats stay unsent.").show(ui);
        } else if remaining == 0 {
            Notice::new(Tone::Good, "All mats finished.").show(ui);
        }
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Cancel batch").enabled(!batch.stopped && remaining > 0).show(ui).clicked() {
                stop = true;
            }
            if Button::new("Close plan").enabled(!s.cutting).show(ui).clicked() {
                close = true;
            }
        });

        let mut selected = batch.selected;
        for (i, sheet) in batch.sheets.iter().enumerate() {
            let status = match sheet.status {
                Status::Pending if batch.stopped => "Unsent",
                Status::Pending => "Pending",
                Status::Cutting => "Cutting",
                Status::Done => "Done",
                Status::Interrupted => "Interrupted",
            };
            let count = sheet.pieces.len();
            let piece = if count == 1 { "piece" } else { "pieces" };
            let label = format!("Mat {} · {} · {count} {piece} · {status}", i + 1, sheet.label());
            let mut chosen = selected == i;
            ui.push_id(("batch-mat", i), |ui| {
                ToggleButton::new(label, Bind::bound(&mut chosen)).enabled(!s.cutting).show(ui);
            });
            if chosen { selected = i; }
        }
        if selected != batch.selected {
            batch.selected = selected;
            batch.highlight = None;
            invalidated = true;
        }

        let sheet = &mut batch.sheets[selected];
        let pending = enabled && sheet.status == Status::Pending;
        let mut mirror = sheet.mirror;
        Switch::new(Bind::bound(&mut mirror)).label("Mirror this mat").enabled(pending).show(ui);
        if mirror != sheet.mirror {
            sheet.set_mirror(mirror);
            invalidated = true;
        }

        if (!presets.is_empty() || sheet.preset.is_some())
            && let Some(choice) = preset_select(ui, "Material for this mat", &presets, sheet.preset.as_ref(), pending)
        {
            sheet.preset = choice.map(|i| presets[i].clone());
            invalidated = true;
        }
        let count = sheet.paths.len();
        if batch.inside_first { Text::new("Inside loops first").shade(Shade::Muted).show(ui); }
        Row::new().wrap(true).show(ui, |ui, _| {
            let label = if batch.highlight.is_some() { "Show all paths" } else { "Preview cut order" };
            if Button::new(label).enabled(current && count > 0).show(ui).clicked() {
                batch.highlight = if batch.highlight.is_some() { None } else { Some(1.0) };
            }
        });
        if batch.highlight.is_some() {
            super::inspector::setting(ui, "Highlight path", &mut batch.highlight, "", 1.0..=count.max(1) as f64, 1.0);
        }
        if invalidated {
            batch.version = batch.version.wrapping_add(1);
            s.confirm = None;
            s.checked_setup = false;
        }
        if stop { s.stop_batch(); }
        if close {
            s.batch.draft = None;
            s.confirm = None;
            s.checked_setup = false;
            s.view.refit();
        }
        if invalidated || stop || close { ui.ctx().request_repaint(); }
    });
}

fn colour_label(colour: Option<Rgb>) -> String {
    colour.map_or_else(|| "Uncoloured".into(), |[r, g, b]| format!("#{r:02X}{g:02X}{b:02X}"))
}

fn preset_select(
    ui: &mut Ui, label: &str, presets: &[crate::materials::Preset], assigned: Option<&crate::materials::Preset>, enabled: bool,
) -> Option<Option<usize>> {
    let mut entries = vec![Entry::new(None, "Current cutter settings")];
    entries.extend(presets.iter().enumerate().map(|(i, preset)| Entry::new(Some(i), preset.name().to_owned())));
    let original = assigned.map(|preset| presets.iter().position(|p| p == preset).unwrap_or(presets.len()));
    if original == Some(presets.len()) && let Some(assigned) = assigned {
        entries.push(Entry::new(original, assigned.name().to_owned()));
    }
    let mut picked = original;
    Field::new(label.to_owned()).show(ui, |ui, _| {
        Select::new(label.to_owned(), Bind::bound(&mut picked), &entries)
            .sizing(Sizing::FillWidth).enabled(enabled).show(ui);
    });
    (picked != original).then_some(picked)
}
