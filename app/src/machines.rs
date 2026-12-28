//! The machine list lives for this document window. An offline settings slot
//! keeps Cut Preview usable before the first device has been selected.
use super::*;
use craft::behavior::{DisplayOrder, ItemSource, Selection};
use craft::ui::contract::{SelectMode, ShowCollection as _};
use craft::ui::display::{Elide, Shade};
use craft::ui::list::{List, ListRow};
use machine::{Scan, Target};
use crate::materials::{Preset, Profile};
use cameo5a::cricut::{self, Tool as CricutTool};
use craft::ui::form::{Field, FieldGroup};
use craft::ui::text::TextField;
use std::borrow::Cow;
use std::sync::mpsc;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Setup {
    pub mat: JobMat,
    pub material: usize,
    pub depth: f64,
    pub force: f64,
    pub speed: f64,
    pub accel: f64,
    pub passes: f64,
    pub overlap: bool,
    pub heat_transfer: bool,
    pub mirror: bool,
    /// Draw with a pen. Cricut only.
    pub pen: bool,
}

impl Default for Setup {
    fn default() -> Self {
        let m = MATERIALS[0];
        Self {
            mat: JobMat::M12x12, material: 0, depth: m.depth.into(), force: m.force.into(),
            speed: m.speed.into(), accel: 3.0, passes: m.passes.into(), overlap: true,
            heat_transfer: false, mirror: false, pen: false,
        }
    }
}

pub(super) struct Machine {
    target: Option<Target>,
    found: bool,
    pub setup: Setup,
    pub preset: Option<Preset>,
    pub offline_profile: Profile,
    /// This connection opened with a machine key, so it can carry a job. Cricut only.
    pub keyed: bool,
    pub link: Option<Link>,
    pub conn: Conn,
    pub status: Option<Status>,
    problem: Option<String>,
}

impl Machine {
    fn new(target: Option<Target>, mut setup: Setup) -> Self {
        if target.as_ref().is_some_and(Target::is_usb) {
            setup.speed = setup.speed.min(10.);
            setup.force = setup.force.min(33.);
        }
        if matches!(target, Some(Target::Cricut(_))) {
            setup.force = crate::materials::cricut_force(setup.material);
        }
        Self { target, found: true, setup, link: None, conn: Conn::Off, status: None, problem: None,
            preset: None, offline_profile: Profile::AlphaAutoBlade, keyed: false }
    }

    pub fn profile(&self) -> Option<Profile> {
        match (&self.target, &self.conn) {
            (Some(Target::Usb(_)), _) => Some(Profile::Cameo2Manual),
            (Some(Target::Cricut(_)), _) => Some(if self.setup.pen { Profile::CricutPen } else { Profile::CricutBlade }),
            (Some(Target::Bluetooth(_)), Conn::On { model, .. }) =>
                supports_registration(model).then_some(Profile::AlphaAutoBlade),
            (Some(Target::Bluetooth(d)), _) =>
                supports_registration(&d.name).then_some(Profile::AlphaAutoBlade),
            (None, Conn::On { model, .. }) => supports_registration(model).then_some(Profile::AlphaAutoBlade),
            (None, _) => Some(self.offline_profile),
        }
    }

    pub fn set_offline_profile(&mut self, profile: Profile) {
        self.offline_profile = profile;
        self.setup = Setup { mat: self.setup.mat, ..Setup::default() };
        if self.cricut() {
            self.setup.pen = profile == Profile::CricutPen;
            self.setup.force = crate::materials::cricut_force(self.setup.material);
        }
        self.preset = None;
    }

    pub fn usb(&self) -> bool {
        self.target.as_ref().is_some_and(Target::is_usb)
    }

    pub fn cricut(&self) -> bool {
        matches!(self.profile(), Some(Profile::CricutBlade | Profile::CricutPen))
    }

    /// Nothing on these machines tells the app which tool is fitted.
    pub fn manual(&self) -> bool {
        self.usb() || self.cricut()
    }

    pub fn mat_area(&self) -> (f64, f64) {
        if self.cricut() { cricut::area_mm(self.setup.mat) } else { self.setup.mat.area_mm() }
    }

    pub fn cricut_options(&self, setup: Setup) -> cricut::Options {
        cricut::Options {
            mat: setup.mat,
            tool: if setup.pen { CricutTool::Pen } else { CricutTool::Blade },
            force: setup.force.round() as u8,
            overlap: if setup.overlap && !setup.pen { 1.0 } else { 0.0 },
        }
    }

    pub fn target_key(&self) -> Option<(bool, &str)> {
        self.target.as_ref().map(|target| (target.is_usb(), target.id()))
    }

    pub fn name(&self) -> String {
        match &self.target {
            Some(Target::Usb(d)) => format!("CAMEO 2 · {}", d.label.split(" · ").next().unwrap_or("USB")),
            Some(Target::Bluetooth(d)) => {
                // A browser's id is random. The name is what the user just picked.
                if cfg!(target_arch = "wasm32") { return d.name.clone(); }
                let tag = &d.id[d.id.char_indices().rev().nth(4).map_or(0, |(i, _)| i)..];
                let label = if matches!(self.conn, Conn::On { .. }) || d.name.eq_ignore_ascii_case("CAMEO 5 ALPHA") {
                    "CAMEO 5 Alpha"
                } else { "CAMEO" };
                format!("{label} · BLE {tag}")
            }
            Some(Target::Cricut(d)) => d.name.clone(),
            None => "No machine selected".into(),
        }
    }

    pub fn detail(&self) -> String {
        match &self.target {
            Some(Target::Usb(d)) => d.label.clone(),
            Some(Target::Bluetooth(_)) if cfg!(target_arch = "wasm32") => "Bluetooth".into(),
            Some(Target::Bluetooth(d)) => format!("Bluetooth · {}", d.id),
            Some(Target::Cricut(d)) => format!("Bluetooth · {}", d.id),
            None => String::new(),
        }
    }

    // Only the owning slot receives changes to connection, cancellation
    // and status. No background event can clear the active confirmation.
    pub fn update(&mut self, e: &Event) {
        match e {
            Event::Connecting => {
                self.conn = Conn::Connecting;
                self.status = None;
            }
            Event::Connected { model, holders, .. } => {
                self.conn = Conn::On { model: model.clone(), holders: holders.clone() };
                self.problem = None;
                self.status = None;
            }
            Event::Disconnected(why) => {
                self.link = None;
                self.conn = Conn::Off;
                self.status = None;
                self.problem = why.clone();
            }
            Event::Status(status) => self.status = Some(*status),
            Event::ScanDone(_) | Event::JobDone(_) => self.status = None,
            _ => {}
        }
    }
}

pub(super) struct Machines {
    items: Vec<Machine>,
    selected: usize,
    scan: Option<mpsc::Receiver<Scan>>,
    searched: bool,
    warnings: Vec<String>,
    auto: bool,
    key_draft: Option<String>,
    key_problem: Option<String>,
    /// Read from disk once, then after every change.
    key_saved: Option<bool>,
}

impl Default for Machines {
    fn default() -> Self {
        Self {
            items: vec![Machine::new(None, Setup::default())], selected: 0,
            scan: None, searched: false, warnings: vec![], auto: false,
            key_draft: None, key_problem: None, key_saved: None,
        }
    }
}

impl Machines {
    pub fn active(&self) -> &Machine { &self.items[self.selected] }
    pub fn active_mut(&mut self) -> &mut Machine { &mut self.items[self.selected] }

    fn has_key(&mut self) -> bool {
        let ready = self.key_ready();
        *self.key_saved.insert(ready)
    }

    /// A damaged key counts as none, so the panel asks for it again.
    pub fn key_ready(&self) -> bool {
        self.key_saved.unwrap_or_else(|| machine::cricut_key().is_some_and(|key| key.is_ok()))
    }

    pub fn clear_mirror(&mut self) {
        for machine in &mut self.items {
            machine.setup.mirror = false;
        }
    }

    pub fn working(&self) -> bool {
        self.scan.is_some() || self.items.iter().any(|item| item.conn == Conn::Connecting)
    }

    fn can_connect(&self) -> bool {
        let m = self.active();
        self.scan.is_none() && m.found && m.target.is_some() && m.conn == Conn::Off
            && (m.usb() || !self.items.iter().any(|other| !other.usb() && other.conn == Conn::Connecting))
    }

    fn merge(&mut self, scan: Scan) {
        self.warnings = scan.warnings;
        self.searched = true;
        for item in &mut self.items[1..] {
            // Connected cutters may stop advertising.
            // A browser keeps its permission for every cutter picked before.
            item.found = item.conn != Conn::Off || cfg!(target_arch = "wasm32");
        }
        for device in scan.devices {
            if let Some(slot) = self.items.iter_mut().find(|m| m.target.as_ref().is_some_and(|d| d.same_device(&device))) {
                slot.found = true;
                slot.target = Some(device);
            } else {
                let offline = &self.items[0];
                let mut machine = Machine::new(Some(device), Setup { mat: offline.setup.mat, ..Setup::default() });
                if machine.profile() == Some(offline.offline_profile) {
                    machine.setup = Setup { mirror: false, ..offline.setup };
                    machine.preset = offline.preset.clone();
                }
                self.items.push(machine);
            }
        }
        // Preserve the selected slot even if unplugged. The list never
        // silently retargets an operation when the scan order changes.
        let mut index = 0;
        let selected = self.selected;
        self.items.retain(|m| {
            let keep = m.found || index == selected;
            if index < selected && !keep { self.selected -= 1; }
            index += 1;
            keep
        });
    }
}

impl Studio {
    pub(super) fn machine(&self) -> &Machine { self.machines.active() }
    pub(super) fn machine_mut(&mut self) -> &mut Machine { self.machines.active_mut() }

    pub(super) fn find_machines(&mut self, ctx: &egui::Context, auto: bool) {
        self.search(ctx, auto, false);
    }

    fn search(&mut self, ctx: &egui::Context, auto: bool, all: bool) {
        if self.cutting || self.machines.working() { return; }
        // In a browser the search is a choice already.
        self.machines.auto = auto || cfg!(target_arch = "wasm32");
        self.machines.warnings.clear();
        self.machines.scan = Some(machine::discover(ctx.clone(), all));
    }

    fn select_machine(&mut self, index: usize) {
        if index == self.machines.selected || self.cutting || index >= self.machines.items.len() { return; }
        let mat = self.machine().setup.mat;
        self.machines.selected = index;
        self.confirm = None;
        self.checked_setup = false;
        self.mark_read = None;
        self.progress = None;
        self.paused = false;
        self.materials.reset_panel();
        self.note.clear();
        if mat != self.machine().setup.mat { self.view.refit(); }
    }

    fn connect_machine(&mut self, ctx: &egui::Context) {
        if self.cutting || !self.machines.can_connect() { return; }
        let keyed = self.machines.key_ready();
        let m = self.machine_mut();
        let Some(target) = m.target.clone() else { return };
        m.problem = None;
        m.keyed = keyed;
        m.conn = Conn::Connecting;
        m.link = Some(Link::spawn(ctx.clone(), target));
        self.note = format!("Connecting to {}…", self.machine().name());
    }

    pub(super) fn events(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.machines.scan {
            let scan = match rx.try_recv() {
                Ok(scan) => Some(scan),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Scan {
                    devices: vec![], warnings: vec!["Search stopped. Try again.".into()],
                }),
            };
            if let Some(scan) = scan {
                self.machines.scan = None;
                let picked = scan.devices.first().filter(|_| cfg!(target_arch = "wasm32")).cloned();
                self.machines.merge(scan);
                let auto = std::mem::take(&mut self.machines.auto);
                if let Some(picked) = picked {
                    let at = self.machines.items.iter().position(|m| m.target.as_ref().is_some_and(|d| d.same_device(&picked)));
                    if let Some(at) = at { self.select_machine(at); }
                    self.connect_machine(ctx);
                } else if cfg!(target_arch = "wasm32") {
                    // Closing the browser's list changes nothing.
                } else if self.machines.selected == 0 && self.machines.items.len() == 2 {
                    self.select_machine(1);
                    if auto { self.connect_machine(ctx); }
                } else if auto {
                    self.note = "Select a machine in Cut Preview.".into();
                }
            }
        }
        for i in 1..self.machines.items.len() {
            let Some(link) = &mut self.machines.items[i].link else { continue };
            for e in link.drain() {
                self.route_event(i, e);
            }
        }
    }

    fn route_event(&mut self, i: usize, e: Event) {
        if i == self.machines.selected {
            self.machine_event(e);
        } else {
            self.machines.items[i].update(&e);
        }
    }
}

impl DisplayOrder<usize> for Machines {
    fn len(&self) -> usize { self.items.len() - 1 }
    fn key(&self, at: usize) -> usize { at + 1 }
    fn index_of(&self, key: &usize) -> Option<usize> { (1..self.items.len()).contains(key).then(|| key - 1) }
    fn text(&self, at: usize) -> Option<Cow<'_, str>> { Some(Cow::Owned(self.items[at + 1].name())) }
}

impl ItemSource<usize> for Machines {}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    let searching = s.machines.scan.is_some();
    let empty = s.machines.len() == 0;
    if empty {
        let help = if cfg!(target_arch = "wasm32") {
            "Turn on Bluetooth on a CAMEO 5 Alpha and disconnect it from other apps. Then find it here and pick it in the browser’s list. This works in Chrome and Edge. A CAMEO 2 or a Cricut needs the desktop app."
        } else if searching {
            "Looking for USB and Bluetooth cutters…"
        } else if s.machines.searched {
            "No cutters found. Check power, USB or Bluetooth and search again. Pair a Cricut in your computer's Bluetooth settings first."
        } else {
            "Plug in a CAMEO 2 by USB or turn on Bluetooth on a CAMEO 5 Alpha. Pair a Cricut Maker 3 in your computer's Bluetooth settings first."
        };
        Text::new(help).show(ui);
    } else {
        let current = (s.machines.selected != 0).then_some(s.machines.selected);
        let mut sel = Selection::new(current.into_iter().collect(), current, current);
        List::new("Destination machine")
            .natural_height(true)
            .select(SelectMode::Single)
            .selection(Bind::bound(&mut sel))
            .enabled(!s.cutting && !searching)
            .show_items(ui, &s.machines, &mut |key, _| {
                let m = &s.machines.items[*key];
                let state = match m.conn {
                    Conn::On { .. } if *key == s.machines.selected => status_words(s).0,
                    Conn::On { .. } => idle_status(m.status).0,
                    Conn::Connecting => "Connecting…".into(),
                    Conn::Off if !m.found => "Missing".into(),
                    Conn::Off if m.problem.is_some() => "Offline".into(),
                    Conn::Off => "Found".into(),
                };
                let glyph = if m.usb() { "cameo_usb" } else { "cameo_bluetooth" };
                ListRow::new(m.name()).icon(icon(glyph).into()).trailing(state)
            });
        if let Some(&index) = sel.items.first() { s.select_machine(index); }
    }
    if let Some(problem) = &s.machine().problem {
        Notice::new(Tone::Bad, problem.clone()).announce(Politeness::Assertive).show(ui);
    }
    if let Some(target) = &s.machine().target {
        let m = s.machine();
        let details = match &m.conn {
            _ if m.cricut() => m.profile().map_or("", Profile::label).to_owned(),
            Conn::On { model, holders } if !m.usb() => format!("{model} · {}", machine::holder_name(holders)),
            Conn::On { model, .. } => format!("{model} · Manual blade"),
            _ => match target {
                Target::Bluetooth(d) => d.name.clone(),
                Target::Cricut(d) => d.name.clone(),
                Target::Usb(_) => "CAMEO 2 · Manual blade".into(),
            },
        };
        Text::new(details).elide(Elide::End).show(ui);
        Text::new(m.detail()).shade(Shade::Muted).elide(Elide::End).show(ui);
        if m.usb() {
            Notice::new(Tone::Warn, "Physical cutting with Cameo Craft still needs verification.")
                .title(crate::experimental::USB.title()).show(ui);
        }
        if m.cricut() { cricut_panel(ui, s); }
    } else if !empty {
        Text::new("Select the cutter you want to use.").show(ui);
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        let m = s.machine();
        if matches!(m.conn, Conn::On { .. }) {
            if Button::new("Disconnect").enabled(!s.cutting).show(ui).clicked()
                && let Some(link) = &m.link
            {
                link.send(Cmd::Disconnect);
                s.confirm = None;
                s.machine_mut().status = None;
            }
        } else if !empty {
            let label = if m.conn == Conn::Connecting { "Connecting…" } else { "Connect" };
            if Button::new(label).variant(Variant::PRIMARY)
                .enabled(s.machines.can_connect())
                .show(ui).clicked()
            {
                s.connect_machine(ui.ctx());
            }
        }
        let label = if searching { "Searching…" } else if empty { if cfg!(target_arch = "wasm32") { "Find a cutter…" } else { "Find machines" } } else if cfg!(target_arch = "wasm32") { "Find another…" } else { "Refresh" };
        if Button::new(label).variant(if empty { Variant::PRIMARY } else { Variant::SECONDARY })
            .enabled(!s.machines.working() && !s.cutting)
            .show(ui).clicked()
        {
            s.find_machines(ui.ctx(), false);
        }
        // For a renamed cutter, which the browser's short list leaves out.
        if cfg!(target_arch = "wasm32") && s.machines.searched
            && Button::new("Show all devices…").enabled(!s.machines.working() && !s.cutting).show(ui).clicked()
        {
            s.search(ui.ctx(), false, true);
        }
    });
    for warning in &s.machines.warnings {
        Text::new(warning.clone()).shade(Shade::Muted).show(ui);
    }
}

/// Nothing in the app contains the machine key, so say what works without it.
fn cricut_panel(ui: &mut Ui, s: &mut Studio) {
    Notice::new(Tone::Warn, "Built from tests on an original Maker. No Maker 3 has confirmed it yet.")
        .title(crate::experimental::CRICUT.title()).show(ui);
    let saved = s.machines.has_key();
    if !saved {
        Text::new("Cricut machines only draw and cut for an app that has their machine key. Without it you can connect and read the status.").show(ui);
    }
    if s.machines.key_draft.is_none() {
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new(if saved { "Replace machine key" } else { "Add machine key" }).enabled(!s.cutting).show(ui).clicked() {
                s.machines.key_draft = Some(String::new());
            }
            if saved && Button::new("Remove key").enabled(!s.cutting).show(ui).clicked() {
                s.machines.key_problem = machine::forget_cricut_key().err().map(|e| format!("{e:#}"));
                s.machines.key_saved = None;
            }
        });
    } else {
        let draft = s.machines.key_draft.as_mut().expect("checked above");
        FieldGroup::new("Machine key").show(ui, |ui, _| {
            Field::new("Machine key").show(ui, |ui, _| { TextField::new("Machine key", Bind::bound(draft)).show(ui); });
        });
        let draft = draft.clone();
        Row::new().wrap(true).show(ui, |ui, _| {
            if Button::new("Save key").variant(Variant::PRIMARY).enabled(!draft.trim().is_empty()).show(ui).clicked() {
                match cricut::Key::parse(&draft).and_then(|key| machine::save_cricut_key(&key)) {
                    Ok(()) => {
                        s.machines.key_draft = None;
                        s.machines.key_problem = None;
                        s.machines.key_saved = None;
                        // The key is only used while connecting.
                        if matches!(s.machine().conn, Conn::On { .. }) {
                            s.note = "Key saved. Disconnect and connect again to use it.".into();
                        }
                    }
                    Err(e) => s.machines.key_problem = Some(format!("{e:#}")),
                }
            }
            if Button::new("Cancel").show(ui).clicked() {
                s.machines.key_draft = None;
                s.machines.key_problem = None;
            }
        });
    }
    if let Some(problem) = &s.machines.key_problem {
        Notice::new(Tone::Bad, problem.clone()).announce(Politeness::Assertive).show(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cameo5a::{ble, usb};
    use std::sync::atomic::Ordering;

    fn wired(id: &str) -> Target {
        Target::Usb(usb::Device { id: id.into(), label: format!("USB 1:{id}") })
    }

    fn alpha(id: &str) -> Target {
        Target::Bluetooth(ble::Device { id: id.into(), name: "CAMEO 5 Alpha".into() })
    }

    fn maker(id: &str) -> Target {
        Target::Cricut(cricut::Device { id: id.into(), name: "Cricut Maker 3".into() })
    }

    fn maker_ready() -> Studio {
        let mut s = Studio::new();
        s.machines.merge(scan(vec![maker("AA:BB:CC:DD:EE:FF"), alpha("2")]));
        s.select_machine(1);
        s.machine_mut().conn = Conn::On { model: "Cricut Maker 3".into(), holders: vec![] };
        s.machine_mut().status = Some(Status::Ready);
        s.machines.key_saved = Some(true);
        s.machine_mut().keyed = true;
        s
    }

    #[test]
    fn a_maker_gets_its_own_area_pressure_and_job() {
        let mut s = maker_ready();
        assert_eq!(s.mat_area(), (292.1, 292.1));
        assert_eq!(s.machine().setup.force, 16.);
        assert_eq!(s.machine().profile(), Some(Profile::CricutBlade));
        let Ok(Cmd::Cricut { options, contours }) = s.prepare(Job::Test) else { panic!("expected a Maker job") };
        assert!(!contours.is_empty());
        assert_eq!((options.tool, options.force, options.overlap), (CricutTool::Blade, 16, 1.0));
        s.machine_mut().setup.pen = true;
        assert_eq!(s.machine().profile(), Some(Profile::CricutPen));
        let Ok(Cmd::Cricut { options, .. }) = s.prepare(Job::Test) else { panic!() };
        assert_eq!((options.tool, options.overlap), (CricutTool::Pen, 0.0));
        s.select_machine(2);
        assert_eq!(s.mat_area(), JobMat::M12x12.area_mm());
        assert_ne!(s.machine().setup.force, 16.);
    }

    #[test]
    fn a_maker_refuses_marks_a_missing_key_and_a_missing_mat() {
        let mut s = maker_ready();
        s.machines.key_saved = Some(false);
        assert!(s.prepare(Job::Test).err().unwrap().contains("machine key"));
        s.machines.key_saved = Some(true);
        s.machine_mut().keyed = false;
        assert!(s.prepare(Job::Test).err().unwrap().contains("connect again"));
        s.machine_mut().keyed = true;
        s.marks.enabled = true;
        assert!(s.prepare(Job::Design).is_err() && s.prepare(Job::ReadMarks).is_err());
        s.marks.enabled = false;
        for status in [Some(Status::NoMat), Some(Status::Busy), Some(Status::Unknown(1)), None] {
            s.machine_mut().status = status;
            assert!(s.prepare(Job::Test).is_err());
        }
    }

    #[test]
    fn a_maker_job_needs_the_tool_check_and_changing_tools_cancels_it() {
        let mut s = maker_ready();
        let (link, mut commands, _) = machine::test_link();
        s.machine_mut().link = Some(link);
        s.start(Job::Test);
        assert!(!s.cutting && commands.try_recv().is_err());
        s.review_job(Job::Test);
        s.checked_setup = true;
        s.machine_mut().setup.pen = true;
        s.invalidate_confirmation();
        assert!(s.confirm.is_none(), "a different tool needs a new review");
        s.checked_setup = true;
        s.start(Job::Test);
        assert!(s.cutting && matches!(commands.try_recv(), Ok(Cmd::Cricut { .. })));
    }

    #[test]
    fn the_same_address_on_another_kind_of_machine_is_another_machine() {
        let mut s = Studio::new();
        s.machines.merge(scan(vec![maker("2"), alpha("2"), wired("2")]));
        assert_eq!(s.machines.len(), 3);
    }

    fn scan(devices: Vec<Target>) -> Scan {
        Scan { devices, warnings: vec![] }
    }

    fn connected(s: &mut Studio, i: usize) {
        let m = &mut s.machines.items[i];
        m.conn = if m.usb() {
            Conn::On { model: "CAMEO 2 V1.60".into(), holders: vec![] }
        } else {
            Conn::On { model: "CAMEO 5 ALPHA V1.02".into(), holders: vec![2] }
        };
        m.status = Some(Status::Ready);
    }

    #[test]
    fn refresh_never_substitutes_a_neighbour_for_a_missing_cutter() {
        let mut s = Studio::new();
        s.machines.merge(scan(vec![wired("1"), wired("2"), wired("1"), alpha("2")]));
        assert_eq!(s.machines.len(), 3);
        assert_eq!(s.machines.selected, 0);
        s.select_machine(2);
        s.machines.merge(scan(vec![wired("3"), alpha("2")]));
        assert!(!s.machine().found);
        assert_eq!(s.machine().name(), "CAMEO 2 · USB 1:2");
        s.machines.merge(scan(vec![alpha("2"), wired("2")]));
        assert!(s.machine().found);
        assert_eq!(s.machine().name(), "CAMEO 2 · USB 1:2");
    }

    #[test]
    fn switch_preserves_setup_but_invalidates_pending_checks() {
        let mut s = Studio::new();
        s.machines.merge(scan(vec![wired("1"), alpha("2")]));
        connected(&mut s, 1);
        connected(&mut s, 2);
        s.select_machine(2);
        s.machine_mut().setup.speed = 22.;
        s.machine_mut().setup.mat = JobMat::M12x24;
        s.confirm = Some(crate::cut_plan::Confirmation::capture(&s, Job::Test));
        s.mark_read = Some(MarkRead::Checked);
        s.select_machine(1);
        assert!(s.confirm.is_none() && s.mark_read.is_none());
        assert_eq!(s.settings().speed, 5);
        assert_eq!(s.settings().mat, JobMat::M12x12);
        s.checked_setup = true;
        s.select_machine(2);
        assert!(!s.checked_setup);
        assert_eq!(s.settings().speed, 22);
        assert_eq!(s.settings().mat, JobMat::M12x24);
        s.machines.merge(scan(vec![]));
        assert_eq!(s.machines.len(), 2, "connected devices may stop advertising");
    }

    #[test]
    fn discovery_only_inherits_offline_settings_for_a_matching_profile() {
        let mut s = Studio::new();
        s.machine_mut().setup.speed = 21.;
        s.machine_mut().setup.force = 37.;
        s.machine_mut().setup.mirror = true;
        s.machines.merge(scan(vec![wired("1"), alpha("2")]));
        assert_eq!(s.machines.items[1].profile(), Some(Profile::Cameo2Manual));
        assert_eq!(s.machines.items[1].setup.speed, 5.);
        assert_eq!(s.machines.items[1].setup.force, 10.);
        assert_eq!(s.machines.items[2].setup.speed, 21.);
        assert_eq!(s.machines.items[2].setup.force, 37.);
        assert!(!s.machines.items[2].setup.mirror);
    }

    #[test]
    fn usb_preflight_rejects_alpha_features_and_unready_devices() {
        let mut s = Studio::new();
        s.machines.merge(scan(vec![wired("7")]));
        s.select_machine(1);
        connected(&mut s, 1);
        assert!(s.prepare(Job::Test).is_ok());
        s.marks.enabled = true;
        for job in [Job::Design, Job::Test, Job::ReadMarks] {
            assert!(s.prepare(job).is_err());
        }
        s.marks.enabled = false;
        s.machine_mut().setup.force = 34.;
        assert!(s.prepare(Job::Test).is_err());
        s.machine_mut().setup.force = 33.;
        s.machine_mut().setup.speed = 11.;
        assert!(s.prepare(Job::Test).is_err());
        s.machine_mut().setup.speed = 10.;
        for status in [Some(Status::NoMat), Some(Status::Busy), Some(Status::Paused), None] {
            s.machine_mut().status = status;
            assert!(s.prepare(Job::Test).is_err());
        }
    }

    #[test]
    fn usb_completion_asks_for_a_visual_check() {
        let mut s = Studio::new();
        s.machines.merge(scan(vec![wired("7")]));
        s.select_machine(1);
        connected(&mut s, 1);
        s.cutting = true;
        s.machine_event(Event::JobDone(Ok(())));
        assert!(!s.cutting);
        assert_eq!(s.note, "USB transfer finished. Check the cut on the machine.");
    }

    #[test]
    fn a_cut_and_its_stop_reach_only_the_checked_machine() {
        let mut s = Studio::new();
        s.machines.merge(scan(vec![wired("1"), wired("2")]));
        connected(&mut s, 1);
        connected(&mut s, 2);
        let (first, mut a, stop_a) = machine::test_link();
        let (second, mut b, stop_b) = machine::test_link();
        s.machines.items[1].link = Some(first);
        s.machines.items[2].link = Some(second);
        s.select_machine(2);
        s.start(Job::Test);
        assert!(!s.cutting && b.try_recv().is_err(), "requires the manual setup check");
        s.checked_setup = true;
        s.start(Job::Test);
        assert!(s.cutting && !s.checked_setup);
        assert!(matches!(b.try_recv(), Ok(Cmd::Cut { registration: None, .. })));
        assert!(a.try_recv().is_err());
        s.select_machine(1);
        assert_eq!(s.machines.selected, 2);
        s.machine().link.as_ref().unwrap().stop(true);
        assert!(stop_b.load(Ordering::SeqCst));
        assert!(!stop_a.load(Ordering::SeqCst));
        s.route_event(1, Event::Disconnected(Some("unplugged".into())));
        assert!(s.cutting);
        assert_eq!(s.machine().status, Some(Status::Ready));
        s.route_event(2, Event::Disconnected(Some("check touchscreen".into())));
        assert!(!s.cutting && s.machine().status.is_none());
        assert!(s.machine().link.is_none());
        assert_eq!(s.note, "check touchscreen");
    }
}
