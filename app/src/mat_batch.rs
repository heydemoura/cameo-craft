//! Temporary plain-vinyl mat layouts and explicit, per-mat dispatch state.

use std::collections::HashMap;

use craft::behavior::kurbo::Rect;

use crate::arrange::nesting::first_fit;
use crate::doc::{Channel, Contour, Doc, Kind, Output, Pt, Rgb, bounds, inside};
use crate::materials::Preset;
use crate::{Job, Studio, cut_plan};

pub(super) struct Options {
    pub channel: Option<Channel>,
    pub copies: Option<f64>,
    pub inside_first: bool,
    pub split_material: bool,
    pub assignments: HashMap<Option<Rgb>, Preset>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            channel: Some(Channel::Fill), copies: Some(1.0), inside_first: true,
            split_material: false, assignments: HashMap::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Stock {
    One,
    Colour(Option<Rgb>),
    Mixed,
    Material(Option<usize>),
}

impl Stock {
    fn label(self, material: Option<&Preset>) -> String {
        match self {
            Self::One => "One material".into(),
            Self::Colour(Some([r, g, b])) => format!("#{r:02X}{g:02X}{b:02X}"),
            Self::Colour(None) => "Uncoloured".into(),
            Self::Mixed => "Linked colours".into(),
            Self::Material(_) => material.map_or("Current material", Preset::name).into(),
        }
    }
}

struct Piece {
    stock: Stock,
    source: Vec<u64>,
    paths: Vec<Contour>,
    footprint: Rect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Pending,
    Cutting,
    Done,
    Interrupted,
}

pub(super) struct Sheet {
    name: String,
    pub(super) pieces: Vec<Vec<u64>>,
    pub(super) paths: Vec<Contour>,
    pub(super) mirror: bool,
    pub(super) preset: Option<Preset>,
    pub(super) status: Status,
}

impl Sheet {
    pub(super) fn label(&self) -> String {
        self.name.clone()
    }

    pub(super) fn set_mirror(&mut self, mirror: bool) {
        if self.mirror != mirror {
            if let Some(axis) = cut_plan::mirror_axis(&self.paths) {
                cut_plan::mirror_paths(&mut self.paths, axis);
            }
            self.mirror = mirror;
        }
    }
}

struct Packing {
    sheet: Sheet,
    occupied: Vec<Rect>,
}

pub(super) struct Batch {
    pub(super) sheets: Vec<Sheet>,
    pub(super) selected: usize,
    pub(super) highlight: Option<f64>,
    pub(super) inside_first: bool,
    pub(super) stopped: bool,
    pub(super) version: u64,
    revision: u64,
    area: (f64, f64),
}

impl Batch {
    pub(super) fn current(&self, s: &Studio) -> bool {
        self.revision == s.doc.revision && self.area == s.mat_area() && !s.marks.enabled
    }

    pub(super) fn sheet(&self) -> &Sheet {
        &self.sheets[self.selected]
    }

    pub(super) fn remaining(&self) -> usize {
        self.sheets.iter().filter(|sheet| sheet.status != Status::Done).map(|sheet| sheet.pieces.len()).sum()
    }

    pub(super) fn ticket(&self, job: Job) -> Option<(u64, usize)> {
        match job {
            Job::Mat(i) if i == self.selected && !self.stopped && self.sheet().status == Status::Pending => {
                Some((self.version, i))
            }
            _ => None,
        }
    }

    fn finish(&mut self, i: usize, success: bool) {
        let Some(sheet) = self.sheets.get_mut(i).filter(|sheet| sheet.status == Status::Cutting) else { return };
        sheet.status = if success { Status::Done } else { Status::Interrupted };
        self.stopped |= !success;
        if !self.stopped
            && let Some(next) = self.sheets.iter().position(|s| s.status == Status::Pending)
        {
            self.selected = next;
            self.highlight = None;
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) options: Options,
    pub(super) draft: Option<Batch>,
    pub(super) running: Option<usize>,
    pub(super) error: Option<String>,
}

impl Studio {
    pub(super) fn plan_mats(&mut self) {
        if self.cutting || self.batch.draft.is_some() { return; }
        let setup = self.machine().setup;
        let options = &self.batch.options;
        if options.split_material && options.assignments.values().any(|p| !p.compatible(self.machine().profile())) {
            self.batch.error = Some("Choose materials compatible with the current cutter.".into());
            return;
        }
        self.batch.error = None;
        match build(&self.doc, self.mat_area(), self.marks.enabled, options, setup.mirror) {
            Ok(batch) => {
                self.confirm = None;
                self.checked_setup = false;
                self.highlighted_pass = None;
                self.view.refit();
                self.batch.draft = Some(batch);
            }
            Err(reason) => self.batch.error = Some(reason),
        }
    }

    pub(super) fn stop_batch(&mut self) {
        let Some(batch) = &mut self.batch.draft else { return };
        batch.stopped = true;
        self.confirm = None;
        self.checked_setup = false;
        self.note = if self.batch.running.is_some() {
            if let Some(link) = &self.machine().link { link.stop(true); }
            if self.machine().usb() {
                "Batch cancelled. Cancel on the touchscreen to stop the blade.".into()
            } else {
                "Batch cancelled. Stopping the current mat…".into()
            }
        } else {
            "Batch cancelled.".into()
        };
    }

    pub(super) fn finish_batch_mat(&mut self, success: bool) -> bool {
        if let Some(i) = self.batch.running.take() && let Some(batch) = &mut self.batch.draft {
            batch.finish(i, success);
            return true;
        }
        false
    }
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let a = root(parent, a);
    let b = root(parent, b);
    parent[b] = a;
}

fn pieces(doc: &Doc, options: &Options, presets: &mut Vec<Preset>) -> Result<Vec<Piece>, String> {
    if doc.shapes.iter().any(|shape| shape.output == Output::Sketch && !matches!(shape.kind, Kind::Picture(_))) {
        return Err("Batch cutting supports Cut paths. Set sketch objects to Cut or Skip.".into());
    }
    let source: Vec<_> = doc.shapes.iter().filter(|s| s.is_cut()).collect();
    let ids: HashMap<_, _> = source.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
    let mut parent: Vec<_> = (0..source.len()).collect();
    let mut groups = HashMap::new();
    for (i, s) in source.iter().enumerate() {
        if let Some(&g) = s.group.first() {
            join(&mut parent, *groups.entry(g).or_insert(i), i);
        }
        if let Kind::Text(spec) = &s.kind
            && let Some(guide) = spec.path.as_ref().and_then(|fit| fit.guide)
            && let Some(&j) = ids.get(&guide)
        {
            join(&mut parent, i, j);
        }
    }

    let mut items = Vec::<Piece>::new();
    let mut by_root = HashMap::new();
    for (i, s) in source.iter().enumerate() {
        let paths = s.cut_paths()?;
        let Some((lo, hi)) = bounds(&paths) else { continue };
        let rect = Rect::from_points(lo, hi);
        if !rect.is_finite() || paths.iter().flatten().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
            return Err(format!("Check the cut coordinates of {}.", doc.object_name(s)));
        }
        let stock = match (options.channel, options.split_material) {
            (Some(c), true) => {
                let material = options.assignments.get(&s.color(c)).map(|preset| {
                    if let Some(i) = presets.iter().position(|p| p == preset) { return i; }
                    let i = presets.len();
                    presets.push(preset.clone());
                    i
                });
                Stock::Material(material)
            }
            (Some(c), false) => Stock::Colour(s.color(c)),
            (None, _) => Stock::One,
        };
        let j = *by_root.entry(root(&mut parent, i)).or_insert_with(|| {
            let j = items.len();
            items.push(Piece { stock, source: Vec::new(), paths: Vec::new(), footprint: rect });
            j
        });
        let piece = &mut items[j];
        if piece.stock != stock {
            if options.split_material {
                return Err(format!("{} is linked to another cut path. Assign the same material to both colours.", doc.object_name(s)));
            }
            piece.stock = Stock::Mixed;
        }
        piece.source.push(s.id);
        piece.paths.extend(paths);
        piece.footprint = piece.footprint.union(rect);
    }
    Ok(items)
}

fn build(doc: &Doc, area: (f64, f64), registered: bool, options: &Options, mirror: bool) -> Result<Batch, String> {
    if registered {
        return Err("Registered sheets use their printed positions. Use Send to machine for each sheet.".into());
    }
    let copies = options.copies.filter(|n| (1.0..=100.0).contains(n) && n.fract() == 0.0)
        .ok_or("Enter a whole number from 1 to 100 for copies.")? as usize;
    let mut presets = Vec::new();
    let pieces = pieces(doc, options, &mut presets)?;
    if pieces.is_empty() { return Err("Add Cut paths before planning mats.".into()); }
    let points: usize = pieces.iter().flat_map(|p| &p.paths).map(Vec::len).sum();
    if points.saturating_mul(copies) > 1_000_000 {
        return Err("The batch has too many points. Plan fewer copies at a time.".into());
    }

    let mut stock_order = Vec::new();
    let mut stock_groups = HashMap::<Stock, Vec<&Piece>>::new();
    for piece in &pieces {
        stock_groups.entry(piece.stock).or_insert_with(|| {
            stock_order.push(piece.stock);
            Vec::new()
        }).push(piece);
    }
    let (w, h) = area;
    let page = Rect::new(0.0, 0.0, w, h).inflate(-3.0, -3.0);
    let mut sheets = Vec::new();
    let mut budget = 20_000_000;
    for stock in stock_order {
        let mut items = stock_groups.remove(&stock).expect("material has pieces");
        items.sort_by(|a, b| b.footprint.area().total_cmp(&a.footprint.area()));
        let mut stock_mats = Vec::<Packing>::new();
        let preset = match stock {
            Stock::Material(Some(i)) => Some(&presets[i]),
            _ => None,
        };
        let name = stock.label(preset);
        for piece in items {
            let (w, h) = (piece.footprint.width(), piece.footprint.height());
            let Some(first) = first_fit(page, &[], w, h, &mut budget)? else {
                return Err(format!("{} is too large as one piece. Choose a longer mat or resize it in Design.", doc.object_name(
                    doc.shapes.iter().find(|s| s.id == piece.source[0]).expect("source object exists"),
                )));
            };
            for _ in 0..copies {
                let mut target = None;
                for packing in &mut stock_mats {
                    if let Some(rect) = first_fit(page, &packing.occupied, w, h, &mut budget)? {
                        target = Some((packing, rect));
                        break;
                    }
                }
                let (packing, rect) = match target {
                    Some(at) => at,
                    None => {
                        if sheets.len() + stock_mats.len() >= 200 {
                            return Err("The batch needs more than 200 mats. Plan fewer copies at a time.".into());
                        }
                        stock_mats.push(Packing {
                            sheet: Sheet {
                                name: name.clone(), pieces: Vec::new(), paths: Vec::new(),
                                mirror: false, preset: preset.cloned(), status: Status::Pending,
                            },
                            occupied: Vec::new(),
                        });
                        (stock_mats.last_mut().unwrap(), first)
                    }
                };
                let obstacle = rect.inflate(3.0, 3.0);
                let at = packing.occupied.partition_point(|b| b.x0 < obstacle.x0);
                packing.occupied.insert(at, obstacle);
                packing.sheet.pieces.push(piece.source.clone());
                let (dx, dy) = (rect.x0 - piece.footprint.x0, rect.y0 - piece.footprint.y0);
                packing.sheet.paths.extend(piece.paths.iter().map(|path| path.iter().map(|&(x, y)| (x + dx, y + dy)).collect()));
            }
        }
        for mut packing in stock_mats {
            packing.sheet.set_mirror(mirror);
            if options.inside_first && !inside_first(&mut packing.sheet.paths) {
                return Err("This layout is too complex to check inside-first order. Plan fewer pieces or turn off inside-first order.".into());
            }
            sheets.push(packing.sheet);
        }
    }
    Ok(Batch {
        sheets, selected: 0, highlight: None, inside_first: options.inside_first,
        stopped: false, version: 0, revision: doc.revision, area,
    })
}

fn side(a: Pt, b: Pt, p: Pt) -> f64 {
    (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
}

fn touches(a: &[Pt], b: &[Pt]) -> bool {
    let spans = |a: f64, b: f64, c: f64, d: f64| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    let straddles = |a: f64, b: f64| a * b <= 1e-12;
    spans(a[0].0, a[1].0, b[0].0, b[1].0) && spans(a[0].1, a[1].1, b[0].1, b[1].1)
        && straddles(side(a[0], a[1], b[0]), side(a[0], a[1], b[1]))
        && straddles(side(b[0], b[1], a[0]), side(b[0], b[1], a[1]))
}

fn simple(path: &[Pt], budget: &mut usize) -> bool {
    if path.len() < 4 || path.first() != path.last() { return false; }
    let n = path.len() - 1;
    for (i, a) in path.windows(2).enumerate() {
        if a[0] == a[1] { return false; }
        for (j, b) in path.windows(2).enumerate().skip(i + 2) {
            if i == 0 && j + 1 == n { continue; }
            let Some(left) = budget.checked_sub(1) else { return false };
            *budget = left;
            if touches(a, b) { return false; }
        }
    }
    true
}

/// Only strict containment of simple closed loops sets cut priority.
fn inside_first(paths: &mut Vec<Contour>) -> bool {
    let mut budget = 4_000_000usize;
    let rings: Vec<_> = paths.iter().map(|path| simple(path, &mut budget).then(|| bounds(std::slice::from_ref(path))).flatten()).collect();
    if budget == 0 { return false; }
    let mut order: Vec<_> = (0..paths.len()).map(|i| (0usize, i)).collect();
    for (i, inner) in paths.iter().enumerate() {
        let Some((lo, hi)) = rings[i] else { continue };
        for (j, outer) in paths.iter().enumerate() {
            let Some(left) = budget.checked_sub(1) else { return false };
            budget = left;
            let Some((a, b)) = rings[j] else { continue };
            if !(a.0 < lo.0 && a.1 < lo.1 && hi.0 < b.0 && hi.1 < b.1) { continue; }
            let Some(left) = budget.checked_sub(inner.len().saturating_mul(outer.len())) else { return false };
            budget = left;
            if inside(inner[0], outer) && !inner.windows(2).any(|e| outer.windows(2).any(|f| touches(e, f))) {
                order[i].0 += 1;
            }
        }
    }
    order.sort_by_key(|&(depth, i)| (std::cmp::Reverse(depth), i));
    let mut original = std::mem::take(paths);
    paths.extend(order.into_iter().map(|(_, i)| std::mem::take(&mut original[i])));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JobMat;
    use crate::doc::Shape;
    use crate::machine::{Cmd, Event, test_link};
    use crate::Conn;

    const RED: Option<Rgb> = Some([173, 68, 61]);
    const BLUE: Option<Rgb> = Some([50, 103, 176]);

    fn ring(x: f64, y: f64, span: f64) -> Contour {
        vec![(x,y),(x+span,y),(x+span,y+span),(x,y+span),(x,y)]
    }

    fn design() -> Doc {
        let mut a = Shape::new(1, Kind::Path("Label".into()), vec![ring(30., 40., 170.), ring(60., 70., 16.)]).unwrap();
        a.fill = RED;
        let mut b = Shape::drawn(2, Kind::Rect, 65., 20., 170., 170.);
        b.fill = BLUE;
        let mut c = Shape::drawn(3, Kind::Line, 60., 74., 10., 0.);
        c.fill = RED;
        a.group = vec![7];
        c.group = vec![7];
        Doc::from_shapes(vec![a, b, c])
    }

    #[test]
    fn two_colours_overflow_four_mats_with_every_grouped_copy_and_hole() {
        let doc = design();
        let options = Options { copies: Some(2.0), ..Options::default() };
        let plan = build(&doc, JobMat::M12x12.area_mm(), false, &options, false).unwrap();
        assert_eq!(plan.sheets.len(), 4);
        assert_eq!(plan.remaining(), 4);
        assert_eq!(plan.sheets.iter().flat_map(|sheet| sheet.pieces.iter().cloned()).collect::<Vec<_>>(),
            vec![vec![1, 3], vec![1, 3], vec![2], vec![2]]);
        for sheet in &plan.sheets[..2] {
            assert_eq!(sheet.paths.len(), 3);
            assert_eq!(bounds(&sheet.paths[..1]), Some(((33., 33.), (49., 49.))));
            assert_eq!(bounds(&sheet.paths[1..2]), Some(((3., 3.), (173., 173.))));
            assert_ne!(sheet.paths[2].first(), sheet.paths[2].last());
        }
        assert!(build(&doc, JobMat::M12x12.area_mm(), true, &options, false).is_err());
        let saved_settings = crate::machines::Setup { force: 17.0, ..Default::default() };
        let saved = Preset::from_setup("Workshop vinyl".into(), crate::materials::Profile::AlphaAutoBlade, saved_settings);
        let options = Options {
            split_material: true, assignments: HashMap::from([(RED, saved.clone()), (BLUE, saved.clone())]),
            ..Options::default()
        };
        let plan = build(&doc, JobMat::M12x12.area_mm(), false, &options, false).unwrap();
        assert!(plan.sheets.iter().all(|sheet| sheet.preset.as_ref() == Some(&saved)));
        let mut incompatible_group = design();
        incompatible_group.shapes[2].fill = None;
        assert!(build(&incompatible_group, JobMat::M12x12.area_mm(), false, &options, false).is_err());
    }

    #[test]
    fn ambiguous_loops_keep_their_order() {
        let outer = ring(0., 0., 60.);
        let touching = ring(0., 5., 15.);
        let crossing = vec![(10., 10.), (50., 50.), (10., 50.), (50., 10.), (10., 10.)];
        let mut paths = vec![outer, touching, crossing];
        let original = paths.clone();
        assert!(inside_first(&mut paths));
        assert_eq!(paths, original);
    }

    #[test]
    fn each_mat_needs_fresh_confirmation_and_cancellation_never_replays() {
        let mut studio = Studio::new();
        studio.doc = design();
        let original = studio.doc.shapes.clone();
        let undo = studio.doc.undo_depth();
        studio.batch.options.copies = Some(2.0);
        studio.machine_mut().conn = Conn::On { model: "CAMEO 5 ALPHA".into(), holders: vec![2, 0] };
        studio.machine_mut().status = Some(crate::Status::Ready);
        let (link, mut commands, cancel) = test_link();
        studio.machine_mut().link = Some(link);
        studio.plan_mats();
        assert!(studio.prepare(Job::Design).is_err());
        assert!(commands.try_recv().is_err());
        let expected = studio.batch.draft.as_ref().unwrap().sheet().paths.clone();
        studio.confirm = Some(cut_plan::Confirmation::capture(&studio, Job::Mat(0)));
        studio.confirm_job();
        let Cmd::Cut { contours, registration: None, .. } = commands.try_recv().unwrap() else { panic!("expected mat 1") };
        assert_eq!(contours, expected);

        studio.machine_event(Event::JobDone(Ok(())));
        studio.machine_event(Event::Status(crate::Status::Ready));
        assert!(commands.try_recv().is_err());
        assert!(studio.prepare(Job::Mat(0)).is_err());
        assert_eq!(studio.batch.draft.as_ref().unwrap().remaining(), 3);

        let job = Job::Mat(1);
        studio.confirm = Some(cut_plan::Confirmation::capture(&studio, job));
        {
            let batch = studio.batch.draft.as_mut().unwrap();
            batch.sheets[1].set_mirror(true);
            batch.version += 1;
        }
        studio.confirm_job();
        assert!(commands.try_recv().is_err());
        let preset = Preset::from_setup(
            "Workshop vinyl".into(), crate::materials::Profile::AlphaAutoBlade,
            crate::machines::Setup { force: 19.0, passes: 2.0, ..Default::default() },
        );
        studio.batch.draft.as_mut().unwrap().sheets[1].preset = Some(preset);
        let expected = studio.batch.draft.as_ref().unwrap().sheet().paths.clone();
        studio.confirm = Some(cut_plan::Confirmation::capture(&studio, job));
        studio.confirm_job();
        let Cmd::Cut { contours, settings, .. } = commands.try_recv().unwrap() else { panic!("expected mat 2") };
        assert_eq!(contours, [expected.clone(), expected].concat());
        assert_eq!(settings.force, 19);

        studio.stop_batch();
        assert!(cancel.load(std::sync::atomic::Ordering::SeqCst));
        studio.machine_event(Event::JobDone(Err("Stopped".into())));
        studio.machine_event(Event::Status(crate::Status::Ready));
        assert!(studio.prepare(Job::Mat(1)).is_err());
        assert!(studio.prepare(Job::Mat(2)).is_err());
        assert!(commands.try_recv().is_err());
        let batch = studio.batch.draft.as_ref().unwrap();
        assert_eq!(batch.remaining(), 3);
        assert!(batch.stopped && batch.sheets[1].status == Status::Interrupted && batch.sheets[2].status == Status::Pending);
        assert_eq!(studio.doc.shapes, original);
        assert_eq!(studio.doc.undo_depth(), undo);
    }
}
