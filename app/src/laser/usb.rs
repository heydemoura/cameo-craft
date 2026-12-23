//! Explicit, window-local USB sessions. A simulator is never upgraded into
//! a physical destination. Neither a session nor its approvals are persisted.
use super::{Mode, Studio, export};
use cameo_laser_usb::{Phase, Port, QUALIFICATION, Session, Status, ports};
use craft::egui::Ui;
use craft::theme::{Variant, variant::Tone};
use craft::ui::buttons::Button;
use craft::ui::choice::{Checkbox, Switch};
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::display::{Elide, Progress, Shade, Text};
use craft::ui::layout_components::Row;
use craft::ui::notices::Notice;
use craft::ui::pickers::Select;
use craft::ui::sections::Section;
use craft::ui::style::TypeRole;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Connection {
    session: Option<Session>,
    target: String,
    phase: Option<Phase>,
    scan: Option<mpsc::Receiver<Result<Vec<Port>, String>>>,
    choices: Vec<Port>,
    selected: Option<usize>,
    searched: bool,
    details: bool,
    qualified: bool,
    jog: bool,
    error: Option<String>,
}

fn active(phase: Phase) -> bool {
    matches!(phase, Phase::Connecting | Phase::Streaming | Phase::Pausing | Phase::Paused | Phase::Draining)
}

impl Connection {
    pub(super) fn busy(&self) -> bool {
        self.session.as_ref().is_some_and(|session| active(session.phase()))
    }

    pub(super) fn connected(&self) -> bool {
        self.session.is_some()
    }

    fn search(&mut self) {
        let (tx, rx) = mpsc::channel();
        *self = Self { scan: Some(rx), ..Self::default() };
        std::thread::spawn(move || {
            let _ = tx.send(ports());
        });
    }

    fn poll_scan(&mut self, ui: &Ui) {
        let Some(rx) = &self.scan else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                ui.ctx().request_repaint_after(Duration::from_millis(75));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => Err("USB scan interrupted. Try again.".into()),
        };
        self.scan = None;
        self.searched = true;
        match result {
            Ok(ports) => self.choices = ports,
            Err(e) => self.error = Some(e),
        }
    }
}

fn connect(ui: &mut Ui, s: &mut Studio) {
    let usb = &mut s.laser.usb;
    usb.poll_scan(ui);
    let searching = usb.scan.is_some();
    let mut opened = None;
    Row::new().wrap(true).show(ui, |ui, _| {
        let find = if searching {
            "Searching…"
        } else if usb.searched {
            "Refresh ports"
        } else {
            "Find USB ports"
        };
        if Button::new(find).enabled(!searching).show(ui).clicked() {
            s.laser.checked = false;
            usb.search();
            ui.ctx().request_repaint();
        }
        if Button::new("Use simulator").show(ui).clicked() {
            opened = Some(("Simulator".to_string(), Session::simulator()));
        }
    });
    if !usb.choices.is_empty() {
        let mut entries = vec![Entry::new(None, "Select the Falcon A1 port")];
        entries.extend(usb.choices.iter().enumerate().map(|(i, p)| Entry::new(Some(i), p.label.clone())));
        let old = usb.selected;
        Select::new("USB serial port", Bind::bound(&mut usb.selected), &entries).sizing(Sizing::FillWidth).show(ui);
        if usb.selected != old {
            s.laser.checked = false;
            usb.error = None;
        }
        Text::new("Choose only an idle A1. Opening a serial port can reset the controller.").show(ui);
        if Button::new("Read diagnostics").enabled(usb.selected.is_some()).show(ui).clicked()
            && let Some(port) = usb.selected.and_then(|i| usb.choices.get(i))
        {
            match Session::connect(port.clone()) {
                Ok(session) => opened = Some((port.name.clone(), session)),
                Err(e) => usb.error = Some(e),
            }
        }
    } else if usb.searched && usb.error.is_none() {
        Text::new("No USB serial ports found. Check the data cable and driver.").show(ui);
    } else if !searching {
        Text::new("Read A1 diagnostics or try the controller offline.").shade(Shade::Muted).show(ui);
    }
    if let Some((target, session)) = opened {
        *usb = Connection { session: Some(session), target, ..Connection::default() };
        s.laser.checked = false;
        ui.ctx().request_repaint();
    }
}

fn send(s: &mut Studio, op: impl FnOnce(&Session) -> Result<(), String>) {
    s.laser.checked = false;
    let usb = &mut s.laser.usb;
    usb.qualified = false;
    usb.jog = false;
    if let Some(session) = &usb.session {
        usb.error = op(session).err();
    }
}

fn snapshot(ui: &Ui, s: &mut Studio) -> Option<Status> {
    let usb = &mut s.laser.usb;
    let status = usb.session.as_ref()?.status();
    if usb.phase != Some(status.phase) {
        s.laser.checked = false;
        usb.qualified = false;
        usb.jog = false;
        usb.phase = Some(status.phase);
    }
    if !matches!(status.phase, Phase::Fault | Phase::Stopped) {
        ui.ctx().request_repaint_after(Duration::from_millis(if active(status.phase) { 50 } else { 350 }));
    }
    Some(status)
}

/// Kept outside the scrolling inspector while any command is in flight.
pub(super) fn toolbar(ui: &mut Ui, s: &mut Studio) {
    let Some(status) = snapshot(ui, s).filter(|v| active(v.phase)) else {
        return;
    };
    if Button::new("Stop").variant(Variant::DANGER).show(ui).clicked() {
        send(s, Session::stop);
        return;
    }
    if status.phase == Phase::Streaming && Button::new("Pause").show(ui).clicked() {
        send(s, Session::pause);
    } else if status.phase == Phase::Paused && Button::new("Resume").show(ui).clicked() {
        send(s, Session::resume);
    }
    let state = match status.phase {
        Phase::Connecting => "Checking".to_string(),
        Phase::Pausing => "Checking hold".into(),
        Phase::Paused => "Paused".into(),
        Phase::Draining => "Waiting for idle".into(),
        _ => format!("{}% acknowledged", status.acknowledged * 100 / status.total.max(1)),
    };
    let target = if status.simulated { "Simulation" } else { "Laser" };
    Text::new(format!("{target} · {state}")).elide(Elide::End).show(ui);
}

fn raster_enabled(s: &Studio) -> bool {
    s.doc.laser.ops.iter().any(|o| o.enabled && matches!(o.mode, Mode::Fill | Mode::Image))
}

fn run(s: &mut Studio, frame: bool) -> Result<(), String> {
    let result = dispatch(s, frame);
    s.laser.checked = false;
    s.laser.usb.jog = false;
    result
}

fn dispatch(s: &Studio, frame: bool) -> Result<(), String> {
    if s.laser.page != 2 || s.file_busy() || s.file_prompt_pending() {
        return Err("Open USB and review the job again.".into());
    }
    let session = s.laser.usb.session.as_ref().ok_or("Connect the A1 again.")?;
    if !frame && !session.status().simulated && raster_enabled(s) {
        return Err("Save G-code for fill or image engraving. USB throughput is unverified.".into());
    }
    let reviewed = export::reviewed(s)?;
    let program = if frame { s.laser.plan().ok_or("Review the full job again.")?.frame_gcode() } else { reviewed };
    session.start(program.into_bytes())
}

fn ready(ui: &mut Ui, s: &mut Studio, simulated: bool) {
    if s.doc.mat_photo.is_some() {
        Notice::new(Tone::Warn, crate::mat_photo::OUTPUT_LOCK).show(ui);
        return;
    }
    if !simulated {
        Notice::new(
            Tone::Warn,
            "Stay at the machine. Software Stop cannot guarantee a halt. Keep the emergency stop accessible.",
        )
        .show(ui);
    }
    let before = s.laser.usb.jog;
    Switch::new(Bind::bound(&mut s.laser.usb.jog)).label("Jog 1 mm with beam off").show(ui);
    if before != s.laser.usb.jog {
        s.laser.checked = false;
    }
    if s.laser.usb.jog {
        Row::new().wrap(true).show(ui, |ui, _| {
            for (label, dx, dy) in [("X −", -1., 0.), ("X +", 1., 0.), ("Y −", 0., -1.), ("Y +", 0., 1.)] {
                if Button::new(label).show(ui).clicked() {
                    send(s, |session| session.jog(dx, dy));
                }
            }
        });
    }
    if s.laser.usb.busy() {
        return;
    }
    let mut approved = false;
    ui.push_id("usb-confirm", |ui| {
        approved = export::confirm(ui, s);
    });
    let blocked = !simulated && raster_enabled(s);
    if blocked {
        Text::new("For fill or image engraving, save G-code. USB throughput is unverified.").show(ui);
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        for (frame, title) in [
            (true, if simulated { "Simulate frame" } else { "Frame · laser off" }),
            (false, if simulated { "Simulate job" } else { "Start over USB" }),
        ] {
            let style = if frame { Variant::SECONDARY } else { Variant::PRIMARY };
            if Button::new(title).variant(style).enabled(approved && (frame || !blocked)).show(ui).clicked() {
                s.laser.usb.error = run(s, frame).err();
                ui.ctx().request_repaint();
            }
        }
    });
}

fn session_panel(ui: &mut Ui, s: &mut Studio, status: Status) {
    Text::new(s.laser.usb.target.clone()).role(TypeRole::BodyStrong).elide(Elide::Middle).show(ui);
    if let Some((x, y)) = status.position {
        Text::new(format!("X {x:.2} mm  ·  Y {y:.2} mm")).shade(Shade::Muted).show(ui);
    }
    if matches!(status.phase, Phase::Fault | Phase::Stopped) {
        Notice::new(Tone::Warn, status.message).show(ui);
    } else {
        Text::new(status.message).show(ui);
    }
    if status.total > 0 && status.phase != Phase::Connecting {
        Progress::new(status.acknowledged as f32 / status.total as f32).label("Lines acknowledged").show(ui);
        Text::new(format!("{} sent  ·  {} of {} acknowledged", status.sent, status.acknowledged, status.total))
            .show(ui);
    }
    if active(status.phase) {
        if !status.simulated {
            Notice::new(Tone::Warn, "Check the machine directly. Use the physical emergency stop if needed.").show(ui);
        }
        return;
    }
    Row::new().wrap(true).show(ui, |ui, _| {
        if Button::new("Disconnect").show(ui).clicked() {
            s.laser.usb = Connection::default();
            s.laser.checked = false;
        }
        Switch::new(Bind::bound(&mut s.laser.usb.details)).label("Diagnostics").show(ui);
    });
    if !s.laser.usb.connected() {
        return;
    }
    if s.laser.usb.details {
        for line in status.details {
            Text::new(line).elide(Elide::End).show(ui);
        }
    }
    if status.can_qualify {
        Notice::new(Tone::Warn, QUALIFICATION).show(ui);
        Checkbox::new(Bind::bound(&mut s.laser.usb.qualified)).label("I verified this machine").show(ui);
        if Button::new("Enable motion for this session").enabled(s.laser.usb.qualified).show(ui).clicked() {
            send(s, Session::qualify);
        }
    }
    if matches!(status.phase, Phase::Ready | Phase::Complete) {
        ready(ui, s, status.simulated);
    }
}

pub(super) fn panel(ui: &mut Ui, s: &mut Studio) {
    Section::fixed("USB control · Experimental").show(ui, |ui, _| {
        if let Some(status) = snapshot(ui, s) {
            session_panel(ui, s, status);
        } else {
            connect(ui, s);
        }
        if let Some(error) = &s.laser.usb.error {
            Notice::new(Tone::Bad, error.clone()).show(ui);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Doc, Kind, Shape, chrome::Action};

    fn wait_for(s: &Studio, phase: Phase) -> Status {
        let session = s.laser.usb.session.as_ref().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let status = session.status();
            if status.phase == phase {
                return status;
            }
            assert!(status.phase != Phase::Fault && std::time::Instant::now() < deadline, "{status:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn example_programs_survive_card_readback_and_the_usb_validator() {
        for name in ["Alpine", "Orbit"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../examples/{name}.cameo"));
            let mut s = Studio::new();
            s.doc = crate::project::read(&path).unwrap().0;
            s.run(Action::Laser);
            s.laser.refresh(&s.doc);
            assert_eq!(raster_enabled(&s), name == "Orbit");
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("A1.gcode");
            s.laser.page = 1;
            s.laser.card = true;
            s.laser.checked = true;
            s.laser.pending = Some((s.doc.revision, true));
            export::answer(&mut s, craft::dialogs::Answer::Paths(vec![file.clone()]));
            let card = std::fs::read_to_string(file).unwrap();

            s.laser.page = 2;
            s.laser.usb.session = Some(Session::simulator());
            wait_for(&s, Phase::Ready);
            s.laser.checked = true;
            assert_eq!(export::reviewed(&s).unwrap(), card);
            run(&mut s, false).unwrap();
            let status = wait_for(&s, Phase::Complete);
            assert_eq!(status.acknowledged, card.lines().count());
            assert!(!s.laser.checked);
        }
    }

    #[test]
    fn simulator_requires_fresh_review_for_frame_and_job() {
        let mut s = Studio::new();
        s.doc = Doc::from_shapes(vec![Shape::drawn(1, Kind::Rect, 10., 20., 15., 5.)]);
        s.doc.selected = vec![1];
        super::super::assign(&mut s.doc, Mode::Cut).unwrap();
        s.run(Action::Laser);
        s.laser.refresh(&s.doc);
        s.laser.usb.session = Some(Session::simulator());
        wait_for(&s, Phase::Ready);
        s.laser.page = 1;
        s.laser.checked = true;
        assert!(run(&mut s, false).is_err());
        s.laser.page = 2;
        s.laser.checked = true;
        s.laser.through = Some(1);
        assert!(run(&mut s, true).is_err());
        s.laser.through = None;
        assert!(!s.laser.checked);
        assert!(run(&mut s, false).is_err());
        s.laser.checked = true;
        run(&mut s, true).unwrap();
        let frame = wait_for(&s, Phase::Complete);
        assert!(frame.simulated);
        assert_eq!(frame.total, s.laser.plan().unwrap().frame_gcode().lines().count());
        assert!(run(&mut s, false).is_err());
        s.laser.checked = true;
        run(&mut s, false).unwrap();
        let job = wait_for(&s, Phase::Complete);
        assert_eq!(job.acknowledged, s.laser.plan().unwrap().gcode().lines().count());
        assert!(!s.laser.checked);
        s.laser.checked = true;
        s.doc.laser.ops[0].power = 12.;
        assert!(run(&mut s, false).is_err());
    }
}
