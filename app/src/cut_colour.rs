//! Choose a single colour for the next design cut, independently of selection.
use super::{CutFilter, Doc, Studio, TraceSource, color, doc::Channel};
use craft::ui::buttons::Button;
use craft::egui::Ui;
use craft::theme::variant::Tone;
use craft::ui::choice::{Segmented, Swatch};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::Text;
use craft::ui::layout_components::Row;
use craft::ui::notices::Notice;
use craft::ui::runtime::focus::FocusRequest;
use std::collections::HashSet;

impl CutFilter {
    fn channel(self) -> Option<Channel> {
        match self {
            Self::All => None,
            Self::Choose(c) | Self::One(c, _) => Some(c),
        }
    }

    fn label(self) -> String {
        let channel = match self.channel() {
            None => return "all colours".into(),
            Some(Channel::Fill) => "fill",
            Some(Channel::Line) => "line",
        };
        match self {
            Self::One(_, Some([r, g, b])) => format!("{channel} #{r:02X}{g:02X}{b:02X}"),
            Self::One(_, None) => format!("no {channel}"),
            _ => format!("choose a {channel}"),
        }
    }

    pub(super) fn summary(self, doc: &Doc) -> String {
        let n = self.shapes(doc).count();
        let noun = if n == 1 { "shape" } else { "shapes" };
        format!("{n} {noun} ({})", self.label())
    }
}

pub(super) fn controls(ui: &mut Ui, s: &mut Studio) {
    let enabled = !s.cutting && s.confirm.is_none();
    let entries = [
        Entry::new(None, "All"),
        Entry::new(Some(Channel::Fill), "Fill"),
        Entry::new(Some(Channel::Line), "Line"),
    ];
    let mut channel = s.cut_filter.channel();
    Segmented::new("Cut by colour", Bind::bound(&mut channel), &entries)
        .sizing(Sizing::FillWidth)
        .enabled(enabled)
        .show(ui);
    if channel != s.cut_filter.channel() {
        s.cut_filter = channel.map_or(CutFilter::All, CutFilter::Choose);
    }
    if let Some(c) = channel {
        Row::new().wrap(true).show(ui, |ui, _| {
            let mut seen = HashSet::new();
            for colour in CutFilter::All.shapes(&s.doc).map(|s| s.color(c)) {
                if !seen.insert(colour) {
                    continue;
                }
                let filter = CutFilter::One(c, colour);
                let label = format!("Cut shapes with {}", filter.label());
                if Swatch::optional(label, colour.map(color::to_srgba))
                    .enabled(enabled)
                    .selected(filter == s.cut_filter)
                    .show(ui)
                    .clicked
                {
                    s.cut_filter = filter;
                }
            }
        });
    }
    let paths = s.cut_filter.paths(&s.doc);
    if !matches!(s.cut_filter, CutFilter::Choose(_)) {
        let n = paths.len();
        let noun = if n == 1 { "path" } else { "paths" };
        Text::new(format!("{} · {n} {noun} in red", s.cut_filter.summary(&s.doc))).show(ui);
    }
    let trace_targets = s.preview_trace_targets();
    if !trace_targets.is_empty() {
        Notice::new(Tone::Info, "This artwork prints without cutting. Add an outline to cut it.").show(ui);
        let refocus = s.trace_refocus.take();
        for (id, name) in trace_targets {
            ui.push_id(id, |ui| {
                Text::new(name).elide(craft::ui::display::Elide::Middle).show(ui);
                let mut button = Button::new("Trace for cutting").enabled(!s.prompt_pending());
                if refocus == Some(id) {
                    button = button.request_focus(FocusRequest::Take);
                }
                if button.show(ui).clicked() {
                    s.trace_request = Some(TraceSource::FromPreview(id));
                }
            });
        }
    } else if let Some(reason) = s.path_problem(&paths) {
        if matches!(s.cut_filter, CutFilter::Choose(_)) {
            Text::new(reason).show(ui);
        } else {
            Notice::new(if paths.is_empty() { Tone::Info } else { Tone::Warn }, reason).show(ui);
        }
    }
}
