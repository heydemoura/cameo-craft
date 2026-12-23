//! Laser workspace. Only explicit laser assignments can reach the planner.
//! Never convert Silhouette blade settings or infer laser output from ink.
pub(super) mod export;
mod grid;
mod kerf;
mod media;
mod usb;
use super::{Doc, Kind, Mat, Studio};
use crate::laser_setup::Op;
use cameo_laser::{Geometry, ImageMode, Mode, Operation, Plan, Profile};
use craft::egui::Ui;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::choice::{Segmented, Switch};
use craft::ui::contract::Entry;
use craft::ui::contract::{Bind, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Text};
use craft::ui::form::FieldGroup;
use craft::ui::layout_components::Row;
use craft::ui::notices::Notice;
use craft::ui::sections::Section;
use craft::ui::style::TypeRole;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct State {
    pub active: bool,
    usb: usb::Connection,
    page: u8,
    kerf: f64,
    checked: bool,
    card: bool,
    pending: Option<(u64, bool)>,
    message: Option<Result<String, String>>,
    current: Option<u64>,
    travel: bool,
    revision: Option<u64>,
    result: Option<Result<Plan, String>>,
    cuts: HashSet<u64>,
    through: Option<usize>,
}

impl State {
    pub fn busy(&self) -> bool {
        self.usb.busy()
    }
    pub fn disconnect(&mut self) {
        self.usb = usb::Connection::default();
        self.checked = false;
    }
    pub fn invalidate(&mut self) {
        self.revision = None;
        self.checked = false;
        self.message = None;
        self.pending = None;
        self.result = None;
        self.through = None;
    }

    pub fn refresh(&mut self, doc: &Doc) {
        if self.revision == Some(doc.revision) {
            return;
        }
        self.invalidate();
        self.revision = Some(doc.revision);
        self.cuts = doc.laser.ops.iter().filter(|o| o.mode == Mode::Cut).map(|o| o.id).collect();
        if !doc.laser.ops.iter().any(|op| Some(op.id) == self.current) {
            self.current = doc.laser.ops.first().map(|op| op.id);
        }
        self.result = Some(compile(doc, self.kerf));
    }

    fn plan(&self) -> Option<&Plan> {
        self.result.as_ref()?.as_ref().ok()
    }
}

fn geometry(shape: &crate::Shape) -> Result<Geometry<'_>, String> {
    if let Kind::Picture(pic) = &shape.kind {
        let [origin, x, y] = crate::bleed::image_corners(shape);
        let r = &pic.picture.0;
        return Ok(Geometry::Image {
            rgba: &r.rgba,
            width: r.width,
            height: r.height,
            origin,
            x_axis: (x.0 - origin.0, x.1 - origin.1),
            y_axis: (y.0 - origin.0, y.1 - origin.1),
        });
    }
    Ok(Geometry::Paths(shape.world()))
}

fn compile(doc: &Doc, kerf_mm: f64) -> Result<Plan, String> {
    if doc.mat_photo.is_some() {
        return Err(crate::mat_photo::OUTPUT_LOCK.into());
    }
    doc.laser.validate(&doc.shapes)?;
    let by_id: HashMap<_, _> = doc.shapes.iter().map(|s| (s.id, s)).collect();
    let mut ops = Vec::new();
    let mut points = 0usize;
    for op in doc.laser.ops.iter().filter(|o| o.enabled) {
        let mut paths = Vec::new();
        for id in &op.shapes {
            let shape = by_id[id];
            points = points.saturating_add(shape.base.iter().map(Vec::len).sum::<usize>());
            if points > 500_000 {
                return Err("Too many points. Split this laser job.".into());
            }
            paths.push(geometry(shape)?);
        }
        ops.push(Operation {
            id: op.id,
            mode: op.mode,
            speed: op.speed,
            power: op.power,
            passes: op.passes,
            air: op.air,
            interval: op.interval,
            image: op.image,
            threshold: op.threshold,
            geometry: paths,
        });
    }
    if kerf_mm != 0. {
        // Nest all enabled cuts together, including holes in a different row.
        let cuts = ops.iter_mut().filter(|o| o.mode == Mode::Cut).flat_map(|o| o.geometry.iter_mut());
        let mut refs = Vec::new();
        for cut in cuts {
            let Geometry::Paths(paths) = cut else { return Err("Expected cut paths.".into()) };
            refs.extend(paths.iter_mut());
        }
        if !refs.is_empty() {
            let paths = refs.iter_mut().map(|path| std::mem::take(*path)).collect();
            let corrected = kerf::compensate(paths, kerf_mm)?;
            for (path, new) in refs.into_iter().zip(corrected) {
                *path = new;
            }
        }
    }
    cameo_laser::plan(&Profile::FalconA1, &ops)
}

pub(crate) struct Overlay<'a> {
    pub moves: &'a [cameo_laser::Move],
    pub cuts: &'a HashSet<u64>,
    pub travel: bool,
}

// Count powered strokes separately from travel. Alternating rapid and mark
// pairs would otherwise lose every mark at an even sampling stride.
impl Overlay<'_> {
    pub fn visible(&self) -> impl Iterator<Item = &cameo_laser::Move> {
        let stride = self.moves.len().div_ceil(35_000).max(1);
        let mut counts = [0usize; 2];
        let mut group = None;
        self.moves.iter().filter(move |m| {
            if m.from == m.to || (m.power == 0 && !self.travel) {
                return false;
            }
            if group != Some((m.op, m.pass)) {
                counts = [0; 2];
                group = Some((m.op, m.pass));
            }
            let count = &mut counts[usize::from(m.power > 0)];
            let draw = (*count).is_multiple_of(stride);
            *count += 1;
            draw
        })
    }
}

pub(super) fn surface(s: &State) -> Mat<'_> {
    let bed = Profile::FalconA1.bed();
    let moves = s.plan().map_or(&[][..], |p| p.moves.as_slice());
    let end = s.through.unwrap_or(moves.len()).min(moves.len());
    Mat {
        page: bed,
        cut_area: Some(bed),
        inches: false,
        show_artwork: true,
        cut_filter: crate::CutFilter::All,
        mirror_cut: false,
        blade_overlap: 0.,
        batch: None,
        photo: None,
        highlight: None,
        guides: None,
        edit_preview: false,
        laser: Some(Overlay { moves: &moves[..end], cuts: &s.cuts, travel: s.travel }),
    }
}

fn label(mode: Mode) -> &'static str {
    match mode {
        Mode::Cut => "Cut",
        Mode::Score => "Score",
        Mode::Fill => "Fill",
        Mode::Image => "Image",
    }
}

fn assign(doc: &mut Doc, mode: Mode) -> Result<u64, String> {
    let id = doc.laser.next_id();
    let op = Op {
        id,
        shapes: doc.selected.clone(),
        enabled: true,
        mode,
        speed: 3000.,
        power: 1.,
        passes: 1,
        air: mode == Mode::Cut,
        interval: 0.1,
        image: ImageMode::Threshold,
        threshold: 128,
    };
    let mut next = doc.laser.clone();
    next.ops.push(op);
    next.validate(&doc.shapes)?;
    doc.checkpoint();
    doc.laser = next;
    Ok(id)
}

pub(super) fn toolbar(ui: &mut Ui, s: &mut Studio) {
    if s.laser.busy() {
        return usb::toolbar(ui, s);
    }
    Text::new("Falcon A1  ·  10 W  ·  Experimental").role(TypeRole::BodyStrong).show(ui);
    craft::ui::display::Divider::vertical().show(ui);
    Button::command(super::chrome::Action::Save).show(ui);
    if Button::new("Undo").enabled(s.doc.can_undo()).show(ui).clicked() {
        s.doc.undo();
    }
    if Button::new("Redo").enabled(s.doc.can_redo()).show(ui).clicked() {
        s.doc.redo();
    }
}

pub(super) fn legend(ui: &mut Ui, s: &mut Studio) {
    Switch::new(Bind::bound(&mut s.laser.travel)).label("Travel").show(ui);
    Text::new("Red cuts   ·   Blue marks   ·   Dashed travel   ·   Teal selection").elide(Elide::End).show(ui);
}

fn choose(ui: &mut Ui, s: &mut Studio) {
    let n = s.doc.selected.len();
    let pictures = s.doc.selection().filter(|v| matches!(v.kind, Kind::Picture(_))).count();
    Text::new(if n == 0 {
        "Select shapes on the bed or in Design.".into()
    } else {
        format!("{n} selected  ·  {pictures} images")
    })
    .show(ui);
    Row::new().wrap(true).show(ui, |ui, _| {
        if Button::new("All vectors").show(ui).clicked() {
            s.doc.selected =
                s.doc.shapes.iter().filter(|v| !matches!(v.kind, Kind::Picture(_))).map(|v| v.id).collect();
        }
        if Button::new("Clear").enabled(n > 0).show(ui).clicked() {
            s.doc.selected.clear();
        }
        let line = s.doc.selection().next().map(|v| v.line);
        if Button::new("Same line colour").enabled(n == 1).show(ui).clicked()
            && let Some(ink) = line
        {
            let ids = s
                .doc
                .shapes
                .iter()
                .filter(|v| !matches!(v.kind, Kind::Picture(_)) && v.line == ink)
                .map(|v| v.id)
                .collect();
            s.doc.selected = ids;
        }
    });
    Row::new().wrap(true).show(ui, |ui, _| {
        let modes: &[Mode] = if pictures > 0 { &[Mode::Image] } else { &[Mode::Score, Mode::Fill, Mode::Cut] };
        for &mode in modes {
            let ok = n > 0 && (pictures == 0 || pictures == n);
            if Button::new(format!("Add {}", label(mode))).enabled(ok).show(ui).clicked() {
                match assign(&mut s.doc, mode) {
                    Ok(id) => {
                        s.laser.current = Some(id);
                        s.note.clear();
                    }
                    Err(reason) => s.note = reason,
                }
            }
        }
    });
}

fn number(ui: &mut Ui, label: &str, v: &mut f64, unit: &'static str, min: f64, max: f64, step: f64) {
    let mut value = Some(*v);
    crate::inspector::setting(ui, label, &mut value, unit, min..=max, step);
    if let Some(x) = value.filter(|x| x.is_finite()) {
        *v = x.clamp(min, max);
    }
}

fn edit(ui: &mut Ui, s: &mut Studio) {
    for (i, o) in s.doc.laser.ops.iter().enumerate() {
        let title = format!(
            "{}   {}  ·  {}  ·  {}×{}",
            i + 1,
            label(o.mode),
            if o.shapes.len() == 1 { "1 shape".into() } else { format!("{} shapes", o.shapes.len()) },
            o.passes,
            if o.enabled { "" } else { "  Off" }
        );
        let chosen = s.laser.current == Some(o.id);
        let mut selected = chosen;
        if craft::ui::buttons::ToggleButton::new(title, Bind::bound(&mut selected))
            .sizing(Sizing::FillWidth)
            .show(ui)
            .response
            .clicked()
        {
            s.laser.current = Some(o.id);
            s.doc.selected = o.shapes.clone();
        }
    }
    let Some(i) = s.doc.laser.ops.iter().position(|o| Some(o.id) == s.laser.current) else { return };
    let mut op = s.doc.laser.ops[i].clone();
    let mut swap = None;
    let mut remove = false;
    ui.push_id(op.id, |ui| {
        Row::new().wrap(true).show(ui, |ui, _| {
            Switch::new(Bind::bound(&mut op.enabled)).label("Output").show(ui);
            if Button::new("Up").enabled(i > 0).show(ui).clicked() {
                swap = Some(i - 1);
            }
            if Button::new("Down").enabled(i + 1 < s.doc.laser.ops.len()).show(ui).clicked() {
                swap = Some(i + 1);
            }
            remove = Button::new("Remove").show(ui).clicked();
        });
        if op.mode == Mode::Image {
            let modes = [Entry::new(0u8, "Threshold"), Entry::new(1, "Dither"), Entry::new(2, "Grayscale")];
            let mut method = match op.image {
                ImageMode::Threshold => 0,
                ImageMode::Dither => 1,
                ImageMode::Grayscale => 2,
            };
            Segmented::new("Image method", Bind::bound(&mut method), &modes).sizing(Sizing::FillWidth).show(ui);
            op.image = match method {
                1 => ImageMode::Dither,
                2 => ImageMode::Grayscale,
                _ => ImageMode::Threshold,
            };
        } else {
            let modes = [Entry::new(0u8, "Score"), Entry::new(1, "Fill"), Entry::new(2, "Cut")];
            let mut method = match op.mode {
                Mode::Fill => 1,
                Mode::Cut => 2,
                _ => 0,
            };
            Segmented::new("Vector mode", Bind::bound(&mut method), &modes).sizing(Sizing::FillWidth).show(ui);
            op.mode = match method {
                1 => Mode::Fill,
                2 => Mode::Cut,
                _ => Mode::Score,
            };
        }
        FieldGroup::new("Operation settings").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            number(ui, "Speed", &mut op.speed, "mm/min", 1., 12000., 100.);
            number(ui, "Power", &mut op.power, "%", 0.1, 100., 1.);
            let mut passes = f64::from(op.passes);
            number(ui, "Passes", &mut passes, "", 1., 20., 1.);
            op.passes = passes.round() as u8;
            if matches!(op.mode, Mode::Fill | Mode::Image) {
                number(ui, "Interval", &mut op.interval, "mm", 0.05, 2., 0.01);
                if op.mode == Mode::Image && op.image == ImageMode::Threshold {
                    let mut threshold = f64::from(op.threshold);
                    number(ui, "Threshold", &mut threshold, "", 0., 255., 1.);
                    op.threshold = threshold.round() as u8;
                }
                Text::new(format!("{:.0} DPI  ·  One-way scan", 25.4 / op.interval)).show(ui);
            }
            Switch::new(Bind::bound(&mut op.air)).label("Air assist  ·  M8").show(ui);
        });
    });
    if op != s.doc.laser.ops[i] || remove || swap.is_some() {
        s.doc.checkpoint();
        let ops = &mut s.doc.laser.ops;
        if remove {
            ops.remove(i);
            s.laser.current = ops.first().map(|op| op.id);
        } else {
            ops[i] = op;
            if let Some(j) = swap {
                ops.swap(i, j);
            }
        }
    }
}

fn review(ui: &mut Ui, s: &mut Studio) {
    let assigned: HashSet<_> =
        s.doc.laser.ops.iter().filter(|o| o.enabled).flat_map(|o| o.shapes.iter().copied()).collect();
    let excluded = s.doc.shapes.len().saturating_sub(assigned.len());
    let hidden = s.doc.shapes.iter().filter(|v| s.doc.hidden(v) && assigned.contains(&v.id)).count();
    Text::new(format!("{} included  ·  {excluded} excluded", assigned.len())).show(ui);
    if hidden > 0 {
        Notice::new(Tone::Warn, format!("{hidden} hidden shapes are in this job.")).show(ui);
    }
    if let Some(p) = s.laser.plan() {
        let mut last = None;
        let mut steps = Vec::new();
        for (i, m) in p.moves.iter().enumerate() {
            let key = (m.op, m.pass);
            if Some(key) != last {
                steps.push((key, i));
                last = Some(key);
            }
        }
        let len = p.moves.len();
        Text::new("Run order").role(TypeRole::BodyStrong).show(ui);
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Full job").show(ui).clicked() {
                s.laser.through = None;
            }
            for (i, &((id, pass), _)) in steps.iter().enumerate().take(64) {
                let Some((index, o)) = s.doc.laser.ops.iter().enumerate().find(|(_, o)| o.id == id) else { continue };
                let end = steps.get(i + 1).map_or(len, |x| x.1);
                ui.push_id(i, |ui| {
                    if Button::new(format!("{} {}·{pass}", index + 1, label(o.mode))).show(ui).clicked() {
                        s.laser.through = Some(end);
                    }
                });
            }
        });
        if steps.len() > 64 {
            Text::new("First 64 steps shown. Full job includes all steps.").show(ui);
        }
        if len > 35_000 {
            Text::new("Dense preview sampled. All moves checked.").show(ui);
        }
    }
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    let tabs = [Entry::new(0, "Setup"), Entry::new(1, "G-code"), Entry::new(2, "USB")];
    let old = s.laser.page;
    let can_switch = !s.laser.busy() && !s.file_busy();
    Segmented::new("Laser workflow", Bind::bound(&mut s.laser.page), &tabs)
        .enabled(can_switch)
        .sizing(Sizing::FillWidth)
        .show(ui);
    if s.laser.page != old {
        s.laser.disconnect();
        s.laser.invalidate();
        s.laser.refresh(&s.doc);
    }
    if s.laser.page == 2 {
        return usb::panel(ui, s);
    }
    if s.laser.page == 1 {
        return export::panel(ui, s);
    }
    Section::fixed("Assign artwork").show(ui, |ui, _| choose(ui, s));
    if !s.doc.laser.ops.is_empty() {
        Section::fixed("Operations").show(ui, |ui, _| edit(ui, s));
    }
    if s.doc.shapes.is_empty() {
        Section::fixed("Material test").show(ui, |ui, _| grid::panel(ui, s));
    }
    if s.doc.laser.ops.iter().any(|o| o.mode == Mode::Cut) {
        let prev = s.laser.kerf;
        FieldGroup::new("Cut compensation").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            number(ui, "Kerf", &mut s.laser.kerf, "mm", 0., 0.5, 0.01);
        });
        if prev != s.laser.kerf {
            s.laser.invalidate();
        }
        if s.laser.kerf != 0. {
            Text::new("Measured width for all cuts. Resets on reopen.").show(ui);
        }
    }
    s.laser.refresh(&s.doc);
    Section::fixed(crate::experimental::LASER.title()).show(ui, |ui, _| review(ui, s));
}

pub(super) fn footer(ui: &mut Ui, s: &mut Studio) {
    if let Some(Ok(p)) = &s.laser.result {
        let ((x, y), (r, b)) = p.bounds;
        Text::new(format!("{:.2} × {:.2} mm  ·  {} moves", r - x, b - y, p.moves.len()))
            .role(TypeRole::BodyStrong)
            .show(ui);
        Text::new(if s.laser.through.is_some() {
            "Partial preview"
        } else if s.laser.usb.connected() {
            "USB session"
        } else {
            "Offline preview"
        })
        .show(ui);
    } else if let Some(Err(reason)) = &s.laser.result {
        Notice::new(Tone::Warn, reason.clone()).show(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Shape, doc::Output};

    #[test]
    fn a_laser_assignment_never_uses_or_modifies_blade_output() {
        let mut s = Studio::new();
        s.doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 5., 10., 40., 24.)]);
        s.doc.shapes[0].output = Output::Skip;
        s.run(crate::chrome::Action::Laser);
        assert!(s.preview && s.laser.active && compile(&s.doc, 0.).is_err());
        s.doc.selected = vec![1];
        assign(&mut s.doc, Mode::Cut).unwrap();
        s.laser.refresh(&s.doc);
        assert_eq!(s.laser.plan().unwrap().moves.len(), 5);
        s.doc.undo();
        s.laser.refresh(&s.doc);
        assert!(s.laser.plan().is_none());
        assert_eq!(s.doc.shapes[0].output, Output::Skip);
        s.doc.redo();
        s.run(crate::chrome::Action::Preview);
        assert!(s.preview && !s.laser.active && s.laser.plan().is_none());
        assert!(s.pass_plan().unwrap().once.is_empty());
    }

    #[test]
    fn dense_preview_includes_powered_strokes_and_travel() {
        let line = cameo_laser::Move {
            from: (0., 0.),
            to: (1., 1.),
            power: 0,
            speed: 0.,
            op: 1,
            pass: 1,
            rapid: true,
            air: false,
        };
        let moves = [line, cameo_laser::Move { power: 50, rapid: false, speed: 3000., ..line }].repeat(18_000);
        let overlay = Overlay { moves: &moves, cuts: &HashSet::new(), travel: true };
        assert_eq!(overlay.visible().filter(|m| m.power != 0).count(), 9_000);
        assert_eq!(overlay.visible().filter(|m| m.power == 0).count(), 9_000);
    }

    #[test]
    fn laser_selection_cannot_unlock_artwork_for_design() {
        let mut s = Studio::new();
        s.doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 10., 20., 15., 5.)]);
        s.doc.layers.entry(1).or_default().locked = true;
        s.run(crate::chrome::Action::Laser);
        s.doc.selected = vec![1];
        s.run(crate::chrome::Action::Design);
        s.doc.delete_selected();
        assert_eq!(s.doc.shapes.len(), 1);
    }

    #[test]
    fn picture_transform_and_alpha_reach_the_planner() {
        let raster = craft::trace::Raster::from_fn(2, 1, |x, _| if x == 0 { [0, 0, 0, 255] } else { [0, 0, 0, 0] });
        let image = crate::picture::PictureSpec::new("Halves".into(), raster);
        let mut shape = Shape::new(1, Kind::Picture(image.clone()), image.outline()).unwrap();
        shape.x = 50.;
        shape.y = 60.;
        shape.w = 20.;
        shape.h = 10.;
        let mut doc = Doc::from_shapes(vec![shape]);
        doc.selected = vec![1];
        assign(&mut doc, Mode::Image).unwrap();
        let before = compile(&doc, 0.).unwrap();
        assert_eq!(before.burn_bounds.1.0, 60.);
        doc.shapes[0].flip_x = true;
        assert_eq!(compile(&doc, 0.).unwrap().burn_bounds.0.0, 60.);
        doc.shapes[0].rot = 90.;
        let after = compile(&doc, 0.).unwrap();
        assert!(after.burn_bounds.0.1 >= 65.);
        assert_ne!(before.gcode(), after.gcode());
    }

    #[test]
    fn kerf_increases_cut_size_and_does_not_scale_scores() {
        let mut doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 10., 20., 15., 5.)]);
        doc.selected = vec![1];
        assign(&mut doc, Mode::Score).unwrap();
        assert_eq!(compile(&doc, 0.), compile(&doc, 0.2));
        doc.laser.ops[0].mode = Mode::Cut;
        let p = compile(&doc, 0.2).unwrap();
        assert_eq!(p.bounds, ((9.9, 19.9), (25.1, 25.1)));
    }

    #[test]
    fn no_open_cut_or_silent_partial_job() {
        let mut doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Line, 10., 20., 15., 5.)]);
        doc.selected = vec![1];
        assign(&mut doc, Mode::Score).unwrap();
        assert!(compile(&doc, 0.).is_ok());
        assign(&mut doc, Mode::Cut).unwrap();
        assert!(compile(&doc, 0.).is_err());
        doc.laser.ops[1].enabled = false;
        assert!(compile(&doc, 0.).is_ok());
        doc.laser.ops[1].shapes = vec![56];
        assert!(compile(&doc, 0.).is_err());
    }
}
