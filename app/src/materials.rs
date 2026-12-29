//! Local material presets. Applying one updates a machine's working settings.

use crate::sys::fs::{self, File};
use std::path::{Path, PathBuf};

use craft::egui::Ui;
use craft::theme::variant::Tone;
use craft::ui::buttons::Button;
use craft::ui::choice::Switch;
use craft::ui::contract::{Bind, Entry, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Shade, Text};
use craft::ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft::ui::layout_components::Row;
use craft::ui::notices::Notice;
use craft::ui::pickers::Select;
use craft::ui::sections::Section;
use craft::ui::text::TextField;
use serde::{Deserialize, Serialize};

use crate::{MATERIALS, Studio, machines::Setup};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum Profile {
    AlphaAutoBlade,
    Cameo2Manual,
    CricutBlade,
    CricutPen,
}

impl Profile {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::AlphaAutoBlade => "CAMEO 5 Alpha · AutoBlade",
            Self::Cameo2Manual => "CAMEO 2 · Manual blade",
            Self::CricutBlade => "Cricut Maker 3 · Fine-point blade",
            Self::CricutPen => "Cricut Maker 3 · Pen",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Values {
    depth: u8,
    force: u8,
    speed: u8,
    passes: u8,
    acceleration: Option<u8>,
    overlap: bool,
    heat_transfer: bool,
}

impl Values {
    pub(super) fn capture(profile: Profile, s: Setup) -> Self {
        Self {
            depth: s.depth.round() as u8,
            force: s.force.round() as u8,
            speed: s.speed.round() as u8,
            passes: s.passes.round() as u8,
            acceleration: (profile == Profile::AlphaAutoBlade).then_some(s.accel.round() as u8),
            overlap: s.overlap,
            heat_transfer: s.heat_transfer,
        }
    }

    fn valid(self, profile: Profile) -> bool {
        self.depth <= 10 && (1..=5).contains(&self.passes) && match profile {
            Profile::AlphaAutoBlade => (1..=40).contains(&self.force) && (1..=30).contains(&self.speed)
                && self.acceleration.is_some_and(|n| (1..=10).contains(&n)),
            Profile::Cameo2Manual => (1..=33).contains(&self.force) && (1..=10).contains(&self.speed)
                && self.acceleration.is_none(),
            // The Maker's speed isn't understood, so it is stored but never sent.
            Profile::CricutBlade | Profile::CricutPen => cameo5a::cricut::FORCE.contains(&self.force) && self.acceleration.is_none(),
        }
    }

    fn apply(self, s: &mut Setup) {
        (s.depth, s.force, s.speed, s.passes) = (self.depth.into(), self.force.into(), self.speed.into(), self.passes.into());
        if let Some(n) = self.acceleration {
            s.accel = n.into();
        }
        s.overlap = self.overlap;
        s.heat_transfer = self.heat_transfer;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Preset {
    name: String,
    profile: Profile,
    values: Values,
}

impl Preset {
    pub(super) fn name(&self) -> &str { &self.name }

    pub(super) fn from_setup(name: String, profile: Profile, setup: Setup) -> Self {
        Self { name, profile, values: Values::capture(profile, setup) }
    }

    pub(super) fn compatible(&self, profile: Option<Profile>) -> bool {
        profile == Some(self.profile) && self.values.valid(self.profile)
    }

    pub(super) fn apply(&self, profile: Option<Profile>, setup: &mut Setup) -> Result<(), String> {
        if !self.compatible(profile) {
            return Err(format!("This preset requires {}.", self.profile.label()));
        }
        self.values.apply(setup);
        setup.material = CUSTOM;
        Ok(())
    }
}

fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control)
}

#[derive(Serialize, Deserialize)]
struct Library {
    version: u8,
    presets: Vec<Preset>,
}

impl Library {
    fn read(path: &Path) -> Result<Self, String> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self { version: 1, presets: vec![] }),
            Err(error) => return Err(error.to_string()),
        };
        let data: Self = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        let mut seen = std::collections::HashSet::new();
        if data.version != 1 || !data.presets.iter().all(|preset| {
            preset.values.valid(preset.profile) && valid_name(&preset.name)
                && seen.insert((preset.profile, name_key(&preset.name)))
        }) {
            return Err("The saved material library contains unsupported or repeated presets.".into());
        }
        Ok(data)
    }

    fn save(path: &Path, preset: Preset, replace: Option<&Preset>) -> Result<Self, String> {
        if !valid_name(&preset.name) || !preset.values.valid(preset.profile) {
            return Err("Enter a name of up to 80 characters and check the cut settings.".into());
        }
        let dir = path.parent().ok_or("The material library has no folder.")?;
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let lock = File::options().read(true).write(true).create(true).truncate(false)
            .open(path.with_extension("lock")).map_err(|error| error.to_string())?;
        lock.lock().map_err(|error| error.to_string())?;
        let mut library = Self::read(path)?;
        match library.presets.iter_mut().find(|item| item.profile == preset.profile && name_key(&item.name) == name_key(&preset.name)) {
            Some(item) if replace.is_some_and(|old| old == item) => *item = preset,
            Some(_) if replace.is_none() => return Err("A preset for this cutter already uses that name.".into()),
            None if replace.is_none() => library.presets.push(preset),
            _ => return Err("This preset changed in another window. Save a copy with a new name.".into()),
        }
        let bytes = serde_json::to_vec_pretty(&library).map_err(|error| error.to_string())?;
        crate::sys::atomic::atomic_write(path, &bytes).map_err(|error| error.to_string())?;
        Ok(library)
    }
}

#[derive(Default)]
pub(super) struct Store {
    library: Option<Result<Library, String>>,
    draft: Option<String>,
    message: Option<String>,
    pub(super) tested: Option<(Profile, Values)>,
    pub(super) testing: Option<(Profile, Values)>,
}

impl Store {
    pub(super) fn reset_panel(&mut self) {
        self.draft = None;
        self.message = None;
        self.testing = None;
        self.tested = None;
    }

    pub(super) fn compatible_presets(&self, profile: Option<Profile>) -> Vec<Preset> {
        self.library.as_ref().and_then(|entry| entry.as_ref().ok()).map_or_else(Vec::new, |library| {
            library.presets.iter().filter(|preset| preset.compatible(profile)).cloned().collect()
        })
    }

    pub(super) fn refresh(&mut self) {
        self.library = None;
    }
}

fn path() -> Result<PathBuf, String> {
    crate::sys::data_dir().map(|path| path.join("Cameo Craft/materials.json")).ok_or("Local app data is unavailable.".into())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Choice {
    BuiltIn(usize),
    Saved(String),
}

/// Pressures an Explore Air 2 uses for the same materials, in tens. Whether
/// a Maker 3 presses equally hard is not known: start with a test cut.
pub(super) fn cricut_force(material: usize) -> f64 {
    [16., 25., 23., 18., 20., 18.].get(material).copied().unwrap_or(12.)
}

const CUSTOM: usize = MATERIALS.len() - 1;
const HEAT_TRANSFER: usize = 4;

impl Studio {
    fn apply_material(&mut self, preset: &Preset) -> Result<(), String> {
        if self.cutting {
            return Err("Wait for the current job to finish.".into());
        }
        let machine = self.machine_mut();
        preset.apply(machine.profile(), &mut machine.setup)?;
        machine.preset = Some(preset.clone());
        self.confirm = None;
        self.checked_setup = false;
        self.mark_read = None;
        self.note = format!("Loaded material preset {}", preset.name);
        Ok(())
    }

    fn save_material(&mut self, name: String, replace: Option<Preset>) -> Result<(), String> {
        if self.cutting {
            return Err("Wait for the current job to finish.".into());
        }
        let machine = self.machine();
        let profile = machine.profile().ok_or("Select a supported cutter first.")?;
        let preset = Preset::from_setup(name.trim().into(), profile, machine.setup);
        let library = Library::save(&path()?, preset.clone(), replace.as_ref())?;
        self.materials.library = Some(Ok(library));
        self.materials.draft = None;
        self.apply_material(&preset)?;
        self.note = format!("Saved material preset {}", preset.name);
        Ok(())
    }
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    let enabled = !s.cutting;
    ui.add_enabled_ui(enabled, |ui| {
        if s.machine().target_key().is_none() {
            let mut profile = s.machine().offline_profile;
            let entries = [
                Entry::new(Profile::AlphaAutoBlade, Profile::AlphaAutoBlade.label()),
                Entry::new(Profile::Cameo2Manual, Profile::Cameo2Manual.label()),
                Entry::new(Profile::CricutBlade, Profile::CricutBlade.label()),
                Entry::new(Profile::CricutPen, Profile::CricutPen.label()),
            ];
            Select::new("Offline cutter", Bind::bound(&mut profile), &entries).sizing(Sizing::FillWidth).show(ui);
            if profile != s.machine().offline_profile {
                s.machine_mut().set_offline_profile(profile);
                s.materials.reset_panel();
                s.view.refit();
            }
        } else if s.machine().cricut() {
            let mut pen = s.machine().setup.pen;
            let entries = [Entry::new(false, "Fine-point blade in clamp B"), Entry::new(true, "Pen in clamp A")];
            Select::new("Tool", Bind::bound(&mut pen), &entries).sizing(Sizing::FillWidth).show(ui);
            if pen != s.machine().setup.pen {
                let machine = s.machine_mut();
                machine.setup.pen = pen;
                machine.setup.force = if pen { 12. } else { cricut_force(machine.setup.material) };
                machine.preset = None;
                s.materials.reset_panel();
            }
        }
        let cricut = s.machine().cricut();
        let profile = s.machine().profile();
        let manual = s.machine().usb() || profile == Some(Profile::Cameo2Manual);
        let library = s.materials.library.get_or_insert_with(|| path().and_then(|path| Library::read(&path)));
        let available: Vec<Preset> = library.as_ref().map(|lib| lib.presets.iter().filter(|preset| Some(preset.profile) == profile)
            .cloned().collect()).unwrap_or_default();
        let mut entries: Vec<_> = MATERIALS.iter().enumerate().map(|(i, m)| Entry::new(Choice::BuiltIn(i), m.name)).collect();
        entries.extend(available.iter().map(|preset| Entry::new(Choice::Saved(preset.name.clone()), format!("{} · Saved", preset.name))));
        let before = s.machine().preset.as_ref().map_or(Choice::BuiltIn(s.machine().setup.material), |preset| Choice::Saved(preset.name.clone()));
        let mut choice = before.clone();
        Select::new("Material preset", Bind::bound(&mut choice), &entries).sizing(Sizing::FillWidth).show(ui);
        if choice != before {
            s.materials.draft = None;
            s.materials.message = None;
            match choice {
                Choice::BuiltIn(index) => {
                    let machine = s.machine_mut();
                    machine.setup.material = index;
                    machine.preset = None;
                    if index != CUSTOM {
                        let m = MATERIALS[index];
                        (machine.setup.depth, machine.setup.force, machine.setup.speed, machine.setup.passes) =
                            (m.depth.into(), m.force.into(), m.speed.into(), m.passes.into());
                        if cricut && !machine.setup.pen { machine.setup.force = cricut_force(index); }
                        if machine.setup.pen { machine.setup.force = 12.; }
                        machine.setup.heat_transfer = index == HEAT_TRANSFER;
                    }
                }
                Choice::Saved(name) => {
                    if let Some(preset) = available.iter().find(|preset| preset.name == name)
                        && let Err(error) = s.apply_material(preset)
                    {
                        s.materials.message = Some(error);
                    }
                }
            }
        }

        let before = s.machine().setup;
        let marks = s.marks.enabled;
        let setup = &mut s.machine_mut().setup;
        FieldGroup::new("Cut settings").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            let force = if cricut { f64::from(*cameo5a::cricut::FORCE.end()) } else if manual { 33.0 } else { 40.0 };
            for (label, value, range) in [
                (if manual { "Set blade to" } else { "Blade depth" }, &mut setup.depth, 0.0..=10.0),
                (if cricut { "Pressure" } else { "Force" }, &mut setup.force, 1.0..=force),
                ("Speed", &mut setup.speed, 1.0..=if manual { 10.0 } else { 30.0 }),
                ("Passes", &mut setup.passes, 1.0..=5.0),
            ] {
                // A Maker's blade has no depth to set and its speed is fixed.
                if cricut && matches!(label, "Blade depth" | "Speed") { continue; }
                Field::new(label).show(ui, |ui, _| {
                    SliderField::new(label, Bind::bound(value), range.clone()).layout(SliderFieldLayout::Inline)
                        .field_sizing(Sizing::Content).step(1.0).show(ui);
                });
            }
        });
        if manual {
            Text::new("Set the blade depth by hand.").shade(Shade::Muted).show(ui);
        }
        Section::new("More").initially_open(false).show(ui, |ui, _| {
            if !manual && !cricut {
                SliderField::new("Acceleration", Bind::bound(&mut setup.accel), 1.0..=10.0).step(1.0).show(ui);
            }
            if !setup.pen { Switch::new(Bind::bound(&mut setup.overlap)).label("Overlap closed shapes by 1 mm").show(ui); }
            Switch::new(Bind::bound(&mut setup.heat_transfer)).label("Heat-transfer material").show(ui);
        });
        if setup.heat_transfer {
            Text::new("Check whether your heat-transfer material needs mirroring.").show(ui);
        }
        let mirror_available = !marks || setup.mirror;
        Switch::new(Bind::bound(&mut setup.mirror)).label("Mirror cut left to right")
            .enabled(mirror_available).show(ui);
        if setup.mirror {
            let message = if marks { "Turn off mirroring to cut a registered sheet." } else { "Red paths show the mirrored cut. Design and print positions stay in place." };
            Notice::new(if marks { Tone::Warn } else { Tone::Info }, message).show(ui);
        }
        if s.machine().preset.is_none() && profile.is_some_and(|profile| {
            Values::capture(profile, s.machine().setup) != Values::capture(profile, before)
        }) {
            s.machine_mut().setup.material = CUSTOM;
        }
        if let Some(profile) = profile {
            library_controls(ui, s, profile);
        }
    });
}

fn library_controls(ui: &mut Ui, s: &mut Studio, profile: Profile) {
    let values = Values::capture(profile, s.machine().setup);
    let tested = s.materials.tested == Some((profile, values));
    let selected = s.machine().preset.clone();
    let edited = selected.as_ref().is_some_and(|preset| preset.values != values);
    if edited {
        Text::new("Preset settings edited").shade(Shade::Muted).show(ui);
    }
    if tested {
        Text::new("Test cut completed. Save these settings if the cut looks right.").show(ui);
    }
    if let Some(Err(error)) = &s.materials.library {
        Notice::new(Tone::Warn, format!("Couldn’t load saved materials. {error}")).show(ui);
        return;
    }
    if let Some(draft) = s.materials.draft.as_mut() {
        FieldGroup::new("Name a material preset").labels(LabelScheme::Inspector).show(ui, |ui, _| {
            Field::new("Preset name").show(ui, |ui, _| {
                TextField::new("Preset name", Bind::bound(draft)).show(ui);
            });
        });
        let name = draft.clone();
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Save preset").enabled(valid_name(&name) && values.valid(profile)).show(ui).clicked() {
                s.materials.message = s.save_material(name.clone(), None).err();
            }
            if Button::new("Cancel").show(ui).clicked() {
                s.materials.draft = None;
                s.materials.message = None;
            }
        });
    } else {
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new(if selected.is_some() { "Save a copy" } else { "Save as preset" })
                .enabled(values.valid(profile)).show(ui).clicked()
            {
                s.materials.draft = Some(selected.as_ref().map_or(String::new(), |preset| format!("{} copy", preset.name)));
                s.materials.message = None;
            }
            if let Some(preset) = &selected {
                if Button::new("Save changes").enabled(edited && values.valid(profile)).show(ui).clicked() {
                    s.materials.message = s.save_material(preset.name.clone(), Some(preset.clone())).err();
                }
                if Button::new("Revert").enabled(edited).show(ui).clicked() {
                    s.materials.message = s.apply_material(preset).err();
                }
            }
        });
    }
    if let Some(message) = &s.materials.message {
        Text::new(message.clone()).show(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Conn, Event, Job};
    use cameo5a::protocol::Status;

    fn ready() -> Studio {
        let mut s = Studio::new();
        s.machine_mut().conn = Conn::On { model: "CAMEO 5 Alpha V1.10".into(), holders: vec![2] };
        s.machine_mut().status = Some(Status::Ready);
        s
    }

    #[test]
    fn persists_duplicates_and_reverts_settings_without_sending() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("materials.json");
        let mut s = ready();
        let (link, mut cmds, _) = crate::machine::test_link();
        s.machine_mut().link = Some(link);
        let setup = Setup { depth: 4., force: 28., speed: 20., passes: 2., accel: 4., overlap: false, heat_transfer: true, ..Setup::default() };
        let profile = Profile::AlphaAutoBlade;
        let preset = Preset { name: "Foil flex".into(), profile, values: Values::capture(profile, setup) };
        Library::save(&path, preset.clone(), None).unwrap();
        let reopened = Library::read(&path).unwrap();
        assert_eq!(reopened.presets, [preset.clone()]);
        s.confirm = Some(crate::cut_plan::Confirmation::capture(&s, Job::Test));
        s.apply_material(&reopened.presets[0]).unwrap();
        assert_eq!(Values::capture(profile, s.machine().setup), preset.values);
        assert!(s.confirm.is_none() && !s.cutting && cmds.try_recv().is_err());
        s.machine_mut().setup.force = 18.;
        let mut copy = preset.clone();
        copy.name = "Foil flex copy".into();
        copy.values = Values::capture(profile, s.machine().setup);
        assert_eq!(Library::save(&path, copy.clone(), None).unwrap().presets, [preset.clone(), copy.clone()]);
        s.apply_material(&preset).unwrap();
        assert_eq!(s.settings().force, 28);
        assert!(cmds.try_recv().is_err());
        let mut manual = Setup::default();
        assert!(preset.apply(Some(Profile::Cameo2Manual), &mut manual).is_err());
        assert_eq!(manual.speed, 5.);

        let mut edited = preset.clone();
        edited.values.force = 30;
        Library::save(&path, edited.clone(), Some(&preset)).unwrap();
        assert!(Library::save(&path, preset.clone(), Some(&preset)).is_err());
        assert_eq!(Library::read(&path).unwrap().presets, [edited, copy]);
    }

    #[test]
    fn offers_tested_settings_only_after_successful_unmarked_test() {
        let mut s = ready();
        let (link, mut cmds, _) = crate::machine::test_link();
        s.machine_mut().link = Some(link);
        s.machine_mut().setup.passes = 3.;
        s.start(Job::Test);
        let crate::Cmd::Cut { contours, registration: None, .. } = cmds.try_recv().unwrap() else { panic!() };
        let unit = crate::test_cut();
        assert_eq!(contours, [unit.clone(), unit.clone(), unit].concat());
        assert!(s.materials.tested.is_none());
        s.machine_event(Event::JobDone(Err("Stopped".into())));
        assert!(s.materials.tested.is_none());
        s.machine_mut().status = Some(Status::Ready);
        s.start(Job::Test);
        assert!(cmds.try_recv().is_ok());
        s.machine_event(Event::JobDone(Ok(())));
        assert_eq!(s.materials.tested, Some((Profile::AlphaAutoBlade, Values::capture(Profile::AlphaAutoBlade, s.machine().setup))));
        s.marks.enabled = true;
        s.machine_mut().status = Some(Status::Ready);
        assert!(s.blocked(Job::Test).unwrap().contains("Read marks"));
        assert!(matches!(s.prepare(Job::ReadMarks), Ok(crate::Cmd::ReadMarks(_))));
    }
}
