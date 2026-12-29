//! One worker and one command channel per physical connection. The UI never
//! resolves a model name or a list position on the worker's behalf.

use anyhow::{Context as _, ensure};
use cameo5a::ble::{self, Cancel, Cancelled, Cutter, Progress};
use cameo5a::cricut;
use cameo5a::job::{self, Contour, Settings};
use cameo5a::protocol::{Esc, Status, parse_holders, tool_name};
use cameo5a::usb;
use craft::egui::Context;
use crate::sys::fs::{File, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use tokio::sync::mpsc as tmpsc;

#[derive(Clone, Debug)]
pub enum Target {
    Usb(usb::Device),
    Bluetooth(ble::Device),
    Cricut(cricut::Device),
}

impl Target {
    pub fn is_usb(&self) -> bool {
        matches!(self, Self::Usb(_))
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Usb(d) => &d.id,
            Self::Bluetooth(d) => &d.id,
            Self::Cricut(d) => &d.id,
        }
    }

    pub fn same_device(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other) && self.id() == other.id()
    }

    // Each window opens its own handle. Keep the empty file in place so a
    // concurrent opener never locks a different file while this one is held.
    fn reserve_in(&self, dir: &Path) -> anyhow::Result<File> {
        crate::sys::fs::create_dir_all(dir).context("Couldn't create the machine lock folder")?;
        // Transport IDs can contain path separators and other reserved characters.
        let transport = match self { Self::Usb(_) => "usb", Self::Bluetooth(_) => "bluetooth", Self::Cricut(_) => "cricut" };
        let mut key = DefaultHasher::new();
        self.id().hash(&mut key);
        let path = dir.join(format!("{transport}-{:016x}.lock", key.finish()));
        let file = File::options().read(true).write(true).create(true).truncate(false)
            .open(path).context("Couldn't open the machine lock")?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => anyhow::bail!(
                "This cutter is in use in another Cameo Craft window. Disconnect it there before connecting here."
            ),
            Err(TryLockError::Error(e)) => Err(e).context("Couldn't reserve this cutter"),
        }
    }
}

pub struct Scan {
    pub devices: Vec<Target>,
    pub warnings: Vec<String>,
}

/// The browser shows its own list, so a scan finds the one cutter picked there.
#[cfg(target_arch = "wasm32")]
pub fn discover(ctx: Context, all: bool) -> mpsc::Receiver<Scan> {
    let (tx, rx) = mpsc::channel();
    wasm_bindgen_futures::spawn_local(async move {
        let scan = match ble::discover(all).await {
            Ok(found) => Scan { devices: found.into_iter().map(Target::Bluetooth).collect(), warnings: vec![] },
            Err(e) => Scan { devices: vec![], warnings: vec![format!("{e:#}")] },
        };
        let _ = tx.send(scan);
        ctx.request_repaint();
    });
    rx
}

/// No connections or motion while looking. Either transport can be absent.
#[cfg(not(target_arch = "wasm32"))]
pub fn discover(ctx: Context, _all: bool) -> mpsc::Receiver<Scan> {
    let (tx, rx) = mpsc::channel();
    crate::sys::thread::spawn(move || {
        let mut devices = Vec::new();
        let mut warnings = Vec::new();
        match usb::discover() {
            Ok(found) => devices.extend(found.into_iter().map(Target::Usb)),
            Err(e) => warnings.push(format!("USB scan failed. {e}")),
        }
        match cricut::paired() {
            Ok(found) => devices.extend(found.into_iter().map(Target::Cricut)),
            // The search below reports a missing or switched-off radio.
            Err(e) if cfg!(target_os = "macos") => warnings.push(format!("Cricut search failed. {e:#}")),
            Err(_) => {}
        }
        // Lets the whole flow be tried without a machine.
        if std::env::var_os("CAMEO_PRETEND_CRICUT").is_some() {
            devices.push(Target::Cricut(cricut::sim::device()));
        }
        let hint = remembered_cutter().and_then(|p| crate::sys::fs::read_to_string(p).ok());
        match runtime().and_then(|rt| rt.block_on(ble::discover(5, hint.as_deref()))) {
            Ok(found) => devices.extend(found.into_iter().map(Target::Bluetooth)),
            Err(e) => {
                let hint = if cfg!(target_os = "linux") && e.to_string().contains("org.bluez") {
                    "Check that Bluetooth is on and BlueZ is running.".to_owned()
                } else { e.to_string() };
                warnings.push(format!("Bluetooth unavailable. {hint}"));
            }
        }
        let _ = tx.send(Scan { devices, warnings });
        ctx.request_repaint();
    });
    rx
}

pub enum Event {
    Connecting,
    Connected { model: String, holders: Vec<i64>, cancel: Cancel, tx: tmpsc::UnboundedSender<Cmd> },
    Disconnected(Option<String>),
    Status(Status),
    Progress { done: usize, total: usize },
    Paused(bool),
    ReadingMarks,
    MarksRead,
    ScanDone(Result<(), String>),
    JobDone(Result<(), String>),
    Note(String),
}

pub enum Cmd {
    Disconnect,
    Stop,
    ReadMarks(job::Registration),
    Cut { contours: Vec<Contour>, settings: Settings, registration: Option<job::Registration> },
    Cricut { contours: Vec<Contour>, options: cricut::Options },
}

pub struct Link {
    tx: Option<tmpsc::UnboundedSender<Cmd>>,
    rx: mpsc::Receiver<Event>,
    cancel: Option<Cancel>,
    // Independent of the per-job flag. A disconnect requested during a
    // failing status poll must survive the old command channel being dropped.
    closing: Arc<AtomicBool>,
}

#[cfg(not(target_arch = "wasm32"))]
fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread().enable_all().build()?)
}

impl Link {
    pub fn spawn(ctx: Context, target: Target) -> Link {
        let (tx, rx) = mpsc::channel();
        let closing = Arc::new(AtomicBool::new(false));
        let requested = closing.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let failed = (tx.clone(), ctx.clone());
        let run = async move {
            let send = |e: Event| {
                let _ = tx.send(e);
                ctx.request_repaint();
            };
            let result = worker(target, &send, &requested).await;
            send(Event::Disconnected(result.err().map(|e| format!("{e:#}"))));
        };
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(run);
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || match runtime() {
            Ok(rt) => rt.block_on(run),
            Err(e) => {
                let _ = failed.0.send(Event::Disconnected(Some(format!("{e:#}"))));
                failed.1.request_repaint();
            }
        });
        Link { tx: None, rx, cancel: None, closing }
    }

    pub fn send(&self, cmd: Cmd) -> bool {
        if self.closing.load(Ordering::SeqCst) { return false; }
        if matches!(cmd, Cmd::Disconnect) { self.closing.store(true, Ordering::SeqCst); }
        self.tx.as_ref().is_some_and(|tx| tx.send(cmd).is_ok())
    }

    pub fn stop(&self, cutting: bool) {
        match (&self.cancel, cutting) {
            (Some(c), true) => c.store(true, Ordering::SeqCst),
            _ => { self.send(Cmd::Stop); }
        }
    }

    pub fn drain(&mut self) -> Vec<Event> {
        let mut events: Vec<Event> = self.rx.try_iter().collect();
        if self.closing.load(Ordering::SeqCst) {
            events.retain(|e| matches!(e, Event::Disconnected(_)));
        }
        for e in &events {
            match e {
                Event::Connected { cancel, tx, .. } => {
                    self.cancel = Some(cancel.clone());
                    self.tx = Some(tx.clone());
                }
                Event::Connecting | Event::Disconnected(_) => {
                    self.cancel = None;
                    self.tx = None;
                }
                _ => {}
            }
        }
        events
    }
}

fn machine_error(e: anyhow::Error) -> String {
    // Says whether anything had already moved.
    if e.is::<cricut::Cancelled>() { return e.to_string(); }
    if e.is::<Cancelled>() { "Stopped".to_string() } else { format!("{e:#}") }
}

enum Session {
    Bluetooth(Cutter),
    Usb(usb::Cutter),
    Cricut(cricut::Cutter),
}

impl Session {
    async fn open(target: &Target) -> anyhow::Result<(Self, String, Vec<i64>)> {
        match target {
            Target::Bluetooth(d) => {
                let (c, model, holders) = connect(&d.id).await?;
                Ok((Self::Bluetooth(c), model, holders))
            }
            Target::Usb(d) => {
                let c = usb::Cutter::connect(&d.id)?;
                let model = c.model().to_owned();
                Ok((Self::Usb(c), model, vec![]))
            }
            Target::Cricut(d) => {
                let key = cricut_key().transpose()?;
                Ok((Self::Cricut(cricut::Cutter::connect(&d.id, key.as_ref())?), d.name.clone(), vec![]))
            }
        }
    }

    fn cancel(&self) -> &Cancel {
        match self {
            Self::Bluetooth(c) => &c.cancel,
            Self::Usb(c) => &c.cancel,
            Self::Cricut(c) => &c.cancel,
        }
    }

    async fn status(&mut self) -> anyhow::Result<Status> {
        match self {
            Self::Bluetooth(c) => c.status().await,
            Self::Usb(c) => c.status(),
            Self::Cricut(c) => c.status(),
        }
    }

    async fn close(self) {
        if let Self::Bluetooth(c) = self {
            let _ = c.disconnect().await;
        }
    }

    async fn cut(
        &mut self, contours: &[Contour], settings: &Settings,
        registration: Option<job::Registration>, send: &(impl Fn(Event) + Sync),
    ) -> anyhow::Result<()> {
        match self {
            Self::Usb(c) => {
                ensure!(registration.is_none(), "Four-mark jobs require a CAMEO 5 Alpha.");
                c.run_job(settings, contours, |done, total| send(Event::Progress { done, total }))
            }
            Self::Cricut(_) => anyhow::bail!("This job was prepared for another cutter."),
            Self::Bluetooth(c) => {
                let plan = match registration {
                    Some(reg) => job::build_registered(settings, contours, reg),
                    None => job::build(settings, contours),
                }?;
                c.run_job(&plan, settings.mat, &mut |p| send(match p {
                    Progress::Batch { done, total } => Event::Progress { done, total },
                    Progress::ReadingMarks => Event::ReadingMarks,
                    Progress::MarksRead => Event::MarksRead,
                    Progress::Paused => Event::Paused(true),
                    Progress::Resumed => Event::Paused(false),
                })).await
            }
        }
    }
}

async fn worker(target: Target, send: &(impl Fn(Event) + Sync), closing: &AtomicBool) -> anyhow::Result<()> {
    // Own the cutter from the first handshake through all reconnect attempts.
    // Leaving this worker (including on error) releases the OS lock.
    let data = crate::sys::data_dir().context("Couldn't find the local app data folder")?;
    let _reservation = target.reserve_in(&data.join("Cameo Craft").join("machines"))?;
    let mut opened = Session::open(&target).await.context("Couldn't connect")?;
    loop {
        let (mut cutter, model, holders) = opened;
        if closing.load(Ordering::SeqCst) {
            cutter.close().await;
            return Ok(());
        }
        // A cut queued during a failed poll must never run after reconnect.
        let (tx, mut rx) = tmpsc::unbounded_channel();
        send(Event::Connected { model, holders, tx, cancel: cutter.cancel().clone() });
        let mut tick = clock::interval(Duration::from_secs(2));
        let lost = loop {
            tokio::select! {
                cmd = rx.recv() => {
                    match cmd {
                        None | Some(Cmd::Disconnect) => {
                            cutter.close().await;
                            return Ok(());
                        }
                        Some(Cmd::Stop) => {
                            let stopped = match &mut cutter {
                                Session::Bluetooth(c) => c.stop().await,
                                Session::Cricut(c) => c.stop(),
                                Session::Usb(_) => continue,
                            };
                            match stopped {
                                Ok(()) => send(Event::Note("Stop sent".into())),
                                Err(e) => send(Event::Note(format!("Stop failed: {e:#}"))),
                            }
                        }
                        Some(Cmd::Cricut { contours, options }) => {
                            let result = match &mut cutter {
                                Session::Cricut(c) => c.run_job(&options, &contours, |step| send(match step {
                                    cricut::Step::WaitingForGo => Event::Note("Press Go on the machine to start.".into()),
                                    cricut::Step::Sent { done, total } => Event::Progress { done, total },
                                    cricut::Step::Finishing => Event::Progress { done: 1, total: 1 },
                                })),
                                _ => Err(anyhow::anyhow!("This job was prepared for another cutter.")),
                            };
                            cutter.cancel().store(false, Ordering::SeqCst);
                            send(Event::JobDone(result.map_err(machine_error)));
                            tick.reset_immediately();
                        }
                        Some(Cmd::ReadMarks(reg)) => {
                            let result = match &mut cutter {
                                Session::Bluetooth(c) => {
                                    send(Event::ReadingMarks);
                                    c.read_marks(reg).await.map_err(machine_error)
                                }
                                _ => Err("Four-mark jobs require a CAMEO 5 Alpha.".into()),
                            };
                            cutter.cancel().store(false, Ordering::SeqCst);
                            send(Event::ScanDone(result));
                            tick.reset_immediately();
                        }
                        Some(Cmd::Cut { contours, settings, registration }) => {
                            let result = cutter.cut(&contours, &settings, registration, send).await;
                            cutter.cancel().store(false, Ordering::SeqCst);
                            if target.is_usb() && result.is_err() {
                                // A partial transmission may be buffered. Don't poll or retry.
                                return result;
                            }
                            send(Event::JobDone(result.map_err(machine_error)));
                            tick.reset_immediately();
                        }
                    }
                }
                _ = tick.tick() => match cutter.status().await {
                    Ok(s) => send(Event::Status(s)),
                    Err(e) => break e,
                }
            }
        };
        drop(rx);
        cutter.close().await;
        if closing.load(Ordering::SeqCst) { return Ok(()); }
        if target.is_usb() {
            return Err(lost.context("USB disconnected. Check the cutter and reconnect."));
        }
        send(Event::Connecting);
        let mut again = None;
        for _ in 0..3 {
            clock::sleep(Duration::from_secs(2)).await;
            if closing.load(Ordering::SeqCst) { return Ok(()); }
            if let Ok(ok) = Session::open(&target).await {
                again = Some(ok);
                break;
            }
        }
        opened = again.ok_or_else(|| lost.context("Lost the Bluetooth connection"))?;
    }
}

fn cricut_key_file() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::sys::data_dir().context("Couldn't find the local app data folder")?.join("Cameo Craft/cricut-key"))
}

/// The machine key the person typed in, if any. The app ships without one.
pub fn cricut_key() -> Option<anyhow::Result<cricut::Key>> {
    let text = crate::sys::fs::read_to_string(cricut_key_file().ok()?).ok()?;
    Some(cricut::Key::parse(&text).context("The saved machine key is damaged. Enter it again"))
}

/// Saved for this account only, never in projects or logs.
pub fn save_cricut_key(key: &cricut::Key) -> anyhow::Result<()> {
    let path = cricut_key_file()?;
    crate::sys::fs::create_dir_all(path.parent().expect("inside the data folder"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        File::options().write(true).create(true).truncate(false).mode(0o600).open(&path)?;
    }
    crate::sys::fs::write(&path, key.to_hex()).context("Couldn't save the machine key")
}

pub fn forget_cricut_key() -> anyhow::Result<()> {
    crate::sys::fs::remove_file(cricut_key_file()?).context("Couldn't remove the machine key")
}

// Use the peripheral identifier assigned by this Mac. It is only a lookup
// hint. Every connection still has to identify the machine and its tools.
fn remembered_cutter() -> Option<std::path::PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    Some(std::path::PathBuf::from(std::env::var_os("HOME")?)
        .join("Library/Application Support/Cameo Craft/last-cutter"))
}

async fn connect(id: &str) -> anyhow::Result<(Cutter, String, Vec<i64>)> {
    #[cfg(target_os = "macos")]
    let path = remembered_cutter();
    #[cfg(target_os = "macos")]
    let hint = path.as_ref().and_then(|p| crate::sys::fs::read_to_string(p).ok());
    let verbose = std::env::var_os("CAMEO_VERBOSE").is_some();
    let mut c = Cutter::connect_id(id, 10, verbose).await?;
    match identify(&mut c).await {
        Ok((model, holders)) => {
            #[cfg(target_os = "macos")]
            if let Some(path) = path && let Some(dir) = path.parent() {
                let id = c.identifier();
                if hint.as_deref().map(str::trim) != Some(&id) && crate::sys::fs::create_dir_all(dir).is_ok() {
                    let _ = crate::sys::atomic::atomic_write(&path, id.as_bytes());
                }
            }
            Ok((c, model, holders))
        }
        Err(e) => {
            // Do not strand a connection when only part of the handshake worked.
            let _ = c.disconnect().await;
            Err(e)
        }
    }
}

async fn identify(c: &mut Cutter) -> anyhow::Result<(String, Vec<i64>)> {
    let reply = c.query("FG").await.context("CAMEO didn't answer. Quit Silhouette Studio and retry")?;
    let model = parse_model(&reply)?;
    let holders = parse_holders(&c.esc_query(Esc::Tool).await.context("reading the tool holders")?)?;
    Ok((model, holders))
}

fn parse_model(reply: &[u8]) -> anyhow::Result<String> {
    let name = std::str::from_utf8(reply)?.trim_end_matches('\x03').trim();
    ensure!(job::supports_registration(name), "Expected a CAMEO 5 Alpha over Bluetooth.");
    Ok(name.to_owned())
}

pub fn holder_name(holders: &[i64]) -> &'static str {
    tool_name(holders.first().copied().unwrap_or(0))
}

#[cfg(not(target_arch = "wasm32"))]
use tokio::time as clock;

/// The parts of `tokio::time` used above, on the page's clock.
#[cfg(target_arch = "wasm32")]
mod clock {
    use crate::sys::Instant;
    use std::time::Duration;

    pub use cameo5a::ble::sleep;

    pub struct Interval {
        every: Duration,
        next: Instant,
    }

    pub fn interval(every: Duration) -> Interval {
        Interval { every, next: Instant::now() }
    }

    impl Interval {
        pub async fn tick(&mut self) {
            sleep(self.next.saturating_duration_since(Instant::now())).await;
            self.next = Instant::now() + self.every;
        }

        pub fn reset_immediately(&mut self) {
            self.next = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_window_can_reserve_a_cutter_until_its_worker_exits() {
        let dir = tempfile::tempdir().unwrap();
        let first = Target::Bluetooth(ble::Device { id: "CB:01/02".into(), name: "CAMEO".into() });
        let rediscovered = Target::Bluetooth(ble::Device { id: first.id().into(), name: "Renamed".into() });
        let owner = first.reserve_in(dir.path()).unwrap();
        let conflict = rediscovered.reserve_in(dir.path()).unwrap_err();
        assert!(conflict.to_string().contains("another Cameo Craft window"));
        drop(owner);
        let _next = rediscovered.reserve_in(dir.path()).unwrap();
    }

    #[test]
    fn reservations_distinguish_transport_and_id_even_with_identical_names() {
        let dir = tempfile::tempdir().unwrap();
        let usb = |id: &str| Target::Usb(usb::Device { id: id.into(), label: "CAMEO".into() });
        let bluetooth = Target::Bluetooth(ble::Device { id: "a".into(), name: "CAMEO".into() });
        let _first = usb("a").reserve_in(dir.path()).unwrap();
        let _second = usb("b").reserve_in(dir.path()).unwrap();
        let _third = bluetooth.reserve_in(dir.path()).unwrap();
        assert!(usb("a").reserve_in(dir.path()).is_err());
        assert!(usb("b").reserve_in(dir.path()).is_err());
    }

    #[test]
    fn an_unusable_lock_folder_does_not_report_a_busy_cutter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("occupied");
        std::fs::write(&path, b"existing data").unwrap();
        let target = Target::Usb(usb::Device { id: "a".into(), label: "CAMEO".into() });
        let error = target.reserve_in(&path).unwrap_err();
        assert!(error.to_string().contains("machine lock folder"));
        assert_eq!(std::fs::read(path).unwrap(), b"existing data");
    }

    #[test]
    fn only_a_model_reply_identifies_a_cameo() {
        assert_eq!(parse_model(b"CAMEO 5 ALPHA V1.02    \x03").unwrap(), "CAMEO 5 ALPHA V1.02");
        for other in [b"2\x03".as_slice(), b" 2, 0\x03", b"\x03", b"another device\x03", b"CAMEO 2 V1.60\x03", b"CAMEO 5\x03"] {
            assert!(parse_model(other).is_err());
        }
    }

    #[test]
    fn disconnect_intent_survives_a_dropped_command_channel() {
        let (link, commands, _) = test_link();
        drop(commands);
        assert!(!link.send(Cmd::Disconnect));
        assert!(link.closing.load(Ordering::SeqCst));
        assert!(!link.send(Cmd::Stop));
    }

    #[test]
    fn a_reconnect_clears_the_previous_cutters_cancel_handle() {
        let (tx, _cmd_rx) = tmpsc::unbounded_channel();
        let (ev_tx, rx) = mpsc::channel();
        let mut link = Link { tx: Some(tx), rx, closing: Default::default(), cancel: Some(Cancel::default()) };
        ev_tx.send(Event::Connecting).unwrap();
        link.drain();
        assert!(link.cancel.is_none());
        assert!(!link.send(Cmd::Stop));
    }
}

#[cfg(test)]
pub(super) fn test_link() -> (Link, tmpsc::UnboundedReceiver<Cmd>, Cancel) {
    let (tx, rx) = tmpsc::unbounded_channel();
    let cancel = Cancel::default();
    (Link { tx: Some(tx), rx: mpsc::channel().1, closing: Default::default(), cancel: Some(cancel.clone()) }, rx, cancel)
}
