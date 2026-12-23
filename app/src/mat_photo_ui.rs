use std::{path::PathBuf, sync::Arc};

use craft::egui::{Context, Ui};
use craft::theme::variant::{Tone, Variant};
use craft::ui::buttons::Button;
use craft::ui::choice::Switch;
use craft::ui::contract::{Bind, LabelScheme, Props as _, Show as _, ShowContainer as _};
use craft::ui::display::{Elide, Shade, Text};
use craft::ui::form::FieldGroup;
use craft::ui::layout_components::Row;
use craft::ui::notices::Notice;
use craft::ui::runtime::keys::{Intent, with_window_intents};
use craft::ui::sections::Section;

use crate::doc::Pt;
use crate::mat_photo::{Calibration, OUTPUT_LOCK, POINT_NAMES, Reference, Target};
use crate::trace::Picture;
use crate::{Ask, Panel, Studio, Tool, inspector};

pub(super) struct State {
    visible: bool,
    editing_target: bool,
    target: Target,
    picking: Option<Picking>,
    error: Option<String>,
}

struct Picking {
    picture: Picture,
    target: Target,
    points: Vec<Pt>,
    manual: [Option<f64>; 2],
}

impl Default for State {
    fn default() -> Self {
        Self { visible: true, editing_target: false, target: Target::default(), picking: None, error: None }
    }
}

pub(crate) struct ViewPhoto<'a> {
    pub reference: &'a Reference,
    pub raw_points: Option<&'a [Pt]>,
}

impl State {
    pub(super) fn view<'a>(&'a self, reference: &'a Reference) -> Option<ViewPhoto<'a>> {
        if let Some(picking) = &self.picking
            && Arc::ptr_eq(&picking.picture.0, &reference.picture.0)
        {
            return Some(ViewPhoto { reference, raw_points: Some(&picking.points) });
        }
        (self.visible && reference.calibration.is_some()).then_some(ViewPhoto { reference, raw_points: None })
    }

    pub(super) fn picking(&self) -> bool { self.picking.is_some() }

    pub(super) fn check_source(&mut self, reference: Option<&Reference>) {
        if let Some(picking) = &self.picking
            && reference.is_none_or(|reference| !Arc::ptr_eq(&picking.picture.0, &reference.picture.0))
        {
            self.cancel();
        }
    }

    pub(super) fn hit(&mut self, pixel: Pt) {
        if let Some(picking) = &mut self.picking && picking.points.len() < POINT_NAMES.len() {
            picking.points.push(pixel);
            picking.manual = [None, None];
            self.error = None;
        }
    }

    pub(super) fn cancel(&mut self) {
        self.picking = None;
        self.editing_target = false;
        self.error = None;
    }
}

impl Studio {
    pub(super) fn load_mat_photo(&mut self, path: PathBuf) {
        if self.cutting || self.preview { return; }
        match crate::picture::load_image(&path) {
            Ok(picture) => {
                self.doc.checkpoint();
                self.doc.mat_photo = Some(Reference {
                    name: picture.name, picture: Picture(Arc::new(picture.raster)), calibration: None,
                });
                self.mat_photo = State::default();
                self.reveal = Some(Panel::PageSetup);
                self.confirm = None;
                self.checked_setup = false;
                self.batch.draft = None;
                self.note = "Mat photo loaded. Calibrate it against measured marks.".into();
            }
            Err(reason) => self.mat_photo.error = Some(format!("Couldn’t open the mat photo. {reason}")),
        }
    }

    fn begin_photo_picking(&mut self) {
        let Some(reference) = &self.doc.mat_photo else { return };
        let target = self.mat_photo.target;
        let (w, h) = self.mat_area();
        if !target.valid() || target.origin.0 + target.span.0 > w || target.origin.1 + target.span.1 > h {
            self.mat_photo.error = Some("Enter the measured origin and a rectangle of at least 20 × 20 mm inside the mat.".into());
            return;
        }
        let picture = reference.picture.clone();
        self.cancel_edit_preview();
        self.choose_tool(Tool::Select);
        self.view.guide_pick = None;
        self.view.cancel_gesture();
        self.view.refit();
        self.mat_photo.picking = Some(Picking { picture, target, points: Vec::with_capacity(5), manual: [None, None] });
        self.mat_photo.error = None;
    }

    fn accept_photo_calibration(&mut self) {
        let Some(picking) = &self.mat_photo.picking else { return };
        let Some(reference) = &self.doc.mat_photo else { return };
        let Ok(points) = picking.points.as_slice().try_into() else { return };
        if !Arc::ptr_eq(&picking.picture.0, &reference.picture.0) {
            self.mat_photo.cancel();
            return;
        }
        let calibration = Calibration { target: picking.target, points };
        match calibration.fit(reference.size()) {
            Ok(_) => {
                self.doc.checkpoint();
                if let Some(photo) = &mut self.doc.mat_photo {
                    photo.calibration = Some(calibration);
                }
                self.mat_photo.cancel();
                self.mat_photo.visible = true;
                self.note = "Mat photo aligned. Cutting stays disabled.".into();
            }
            Err(reason) => self.mat_photo.error = Some(reason),
        }
    }

    pub(super) fn cancel_photo_on_escape(&mut self, ctx: &Context) {
        if self.mat_photo.picking() && !self.prompt_pending() && !self.file_busy()
            && with_window_intents(ctx, false, |keys| keys.take(Intent::Cancel))
        {
            self.mat_photo.cancel();
            ctx.request_repaint();
        }
    }
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    Section::new(crate::experimental::PHOTO.title()).initially_open(s.doc.mat_photo.is_some()).show(ui, |ui, _| {
        if let Some(picking) = &s.mat_photo.picking {
            let next = picking.points.len();
            if let Some(mark) = POINT_NAMES.get(next) {
                Text::new(format!("Pick the {} mark on the photo.", mark.to_lowercase())).show(ui);
            } else {
                Text::new("Five marks picked").show(ui);
            }
            Row::new().wrap(true).show(ui, |ui, _| {
                if Button::new("Undo mark").enabled(next > 0).show(ui).clicked()
                    && let Some(picking) = &mut s.mat_photo.picking
                {
                    picking.points.pop();
                    picking.manual = [None, None];
                    s.mat_photo.error = None;
                    ui.ctx().request_repaint();
                }
                if Button::new("Start over").enabled(next > 0).show(ui).clicked()
                    && let Some(picking) = &mut s.mat_photo.picking
                {
                    picking.points.clear();
                    picking.manual = [None, None];
                    s.mat_photo.error = None;
                    ui.ctx().request_repaint();
                }
                if Button::new("Cancel").show(ui).clicked() {
                    s.mat_photo.cancel();
                    ui.ctx().request_repaint();
                }
                if Button::new("Align photo").variant(Variant::PRIMARY).enabled(next == POINT_NAMES.len()).show(ui).clicked() {
                    s.accept_photo_calibration();
                    ui.ctx().request_repaint();
                }
            });
            if let Some(picking) = &mut s.mat_photo.picking && picking.points.len() < POINT_NAMES.len() {
                let (width, height) = (picking.picture.0.width.into(), picking.picture.0.height.into());
                let mut point = None;
                Section::new("Enter photo coordinates").initially_open(false).show(ui, |ui, _| {
                    FieldGroup::new("Photo coordinates").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                        inspector::setting(ui, "Pixel X", &mut picking.manual[0], "px", 0.0..=width, 1.0);
                        inspector::setting(ui, "Pixel Y", &mut picking.manual[1], "px", 0.0..=height, 1.0);
                    });
                    let pair = picking.manual[0].zip(picking.manual[1]);
                    if Button::new("Add mark").enabled(pair.is_some()).show(ui).clicked() {
                        point = pair;
                    }
                });
                if let Some(pixel) = point {
                    s.mat_photo.hit(pixel);
                    ui.ctx().request_repaint();
                }
            }
        } else {
            if let Some(reference) = &s.doc.mat_photo {
                Text::new(reference.name.clone()).elide(Elide::Middle).show(ui);
                if let Some(fit) = reference.fit() {
                    Switch::new(Bind::bound(&mut s.mat_photo.visible)).label("Show locked photo").show(ui);
                    Text::new(format!("Scale {:.3} mm/px · Max error {:.2} mm", fit.scale(), fit.worst())).show(ui);
                    Text::new(format!("Centre check {:.2} mm · Limit {:.2} mm", fit.residuals_mm[4], crate::mat_photo::FIT_TOLERANCE_MM))
                        .shade(Shade::Muted).show(ui);
                    if Button::new("Recalibrate").show(ui).clicked() && let Some(calibration) = reference.calibration {
                        s.mat_photo.target = calibration.target;
                        s.mat_photo.editing_target = true;
                        ui.ctx().request_repaint();
                    }
                }
                if reference.calibration.is_none() || s.mat_photo.editing_target {
                    Text::new("Enter the measured rectangle on the mat. The origin is its top-left mark.").show(ui);
                    FieldGroup::new("Measured rectangle").labels(LabelScheme::Inspector).show(ui, |ui, _| {
                        let t = &mut s.mat_photo.target;
                        for (label, field, range) in [
                            ("Origin X", &mut t.origin.0, 0.0..=610.0), ("Origin Y", &mut t.origin.1, 0.0..=610.0),
                            ("Width", &mut t.span.0, 20.0..=610.0), ("Height", &mut t.span.1, 20.0..=610.0),
                        ] {
                            let mut value = Some(*field);
                            inspector::setting(ui, label, &mut value, "mm", range, 0.1);
                            if let Some(value) = value { *field = value; }
                        }
                    });
                    if Button::new("Pick calibration marks").variant(Variant::PRIMARY).show(ui).clicked() {
                        s.begin_photo_picking();
                        ui.ctx().request_repaint();
                    }
                }
                Text::new(OUTPUT_LOCK).shade(Shade::Muted).show(ui);
            }
            if s.doc.mat_photo.is_none() {
                Text::new("Photo references are for alignment. Cutter output stays disabled pending physical verification.")
                    .shade(Shade::Muted).show(ui);
            }
            Row::new().wrap(true).show(ui, |ui, _| {
                let label = if s.doc.mat_photo.is_some() { "Replace mat photo…" } else { "Open mat photo…" };
                if Button::new(label).enabled(!s.cutting && !s.file_busy()).show(ui).clicked() {
                    s.ask = Some(Ask::MatPhoto);
                }
                if Button::new("Save calibration grid…").enabled(!s.file_busy()).show(ui).clicked() {
                    s.ask = Some(Ask::SavePhotoGrid);
                }
            });
        }
        if let Some(reason) = &s.mat_photo.error {
            Notice::new(Tone::Warn, reason.clone()).show(ui);
        }
    });
}
