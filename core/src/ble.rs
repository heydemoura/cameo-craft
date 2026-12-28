//! BLE transport (btleplug: macOS CoreBluetooth, Linux BlueZ, Windows WinRT;
//! Web Bluetooth in the browser).

use crate::job::{self, Job, Mat, Registration};
use crate::protocol::{self, hex, Esc, Status, ETX};
#[cfg(not(target_arch = "wasm32"))]
use anyhow::Context;
use anyhow::{anyhow, bail, Result};
#[cfg(not(target_arch = "wasm32"))]
use btleplug::api::{Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
#[cfg(target_os = "macos")]
use btleplug::api::{CentralState, RetrievePeripheralsOptions};
#[cfg(not(target_arch = "wasm32"))]
use btleplug::platform::{Adapter, Manager, Peripheral};
#[cfg(not(target_arch = "wasm32"))]
use futures::StreamExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
#[cfg(not(target_arch = "wasm32"))]
use tokio::time::{sleep, sleep_until, timeout, Instant};
#[cfg(not(target_arch = "wasm32"))]
use uuid::Uuid;

#[cfg(not(target_arch = "wasm32"))]
mod discovery;
#[cfg(not(target_arch = "wasm32"))]
pub use discovery::discover;
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
pub use web::{discover, sleep};
#[cfg(target_arch = "wasm32")]
use web::{sleep_until, timeout, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Pass this host-local identifier unchanged to [`Cutter::connect_id`].
    pub id: String,
    pub name: String,
}

/// Device replies for a mat configuration check, without a cutting job.
#[derive(Debug)]
pub struct MatReport {
    pub model: String,
    pub holders: Vec<u8>,
    pub units: Vec<u8>,
}

#[cfg(not(target_arch = "wasm32"))]
fn uuid(s: &str) -> Uuid {
    Uuid::parse_str(s).expect("static uuid")
}

#[cfg(not(target_arch = "wasm32"))]
fn matches_name(filter: Option<&str>, local: Option<&str>, advertised: Option<&str>) -> bool {
    [local, advertised].into_iter().flatten().any(|name| match filter {
        Some(needle) => name.to_lowercase().contains(&needle.to_lowercase()),
        None => name.to_uppercase().starts_with("CAMEO"),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn matches_id(selected: Option<&str>, id: &str) -> bool {
    selected.is_none_or(|target| id == target)
}

#[cfg(not(target_arch = "wasm32"))]
async fn open_adapter() -> Result<Adapter> {
    let manager = bounded(Duration::from_secs(10), "opening Bluetooth", Manager::new()).await??;
    let adapter = bounded(Duration::from_secs(10), "listing adapters", manager.adapters())
        .await
        .map_err(|e| {
            // CoreBluetooth answers the first adapter request only once the
            // Bluetooth permission is decided; a rebuilt (re-signed) app
            // can lose its grant and can't show the prompt from a terminal.
            if cfg!(target_os = "macos") {
                e.context(
                    "macOS hasn't given this build Bluetooth access: open the app once from Finder to get \
                     the prompt, or allow it in System Settings → Privacy & Security → Bluetooth",
                )
            } else {
                e
            }
        })?
        .map_err(|e| match e {
            btleplug::Error::PermissionDenied if cfg!(target_os = "macos") => {
                anyhow!("allow Bluetooth access in System Settings → Privacy & Security → Bluetooth")
            }
            other => other.into(),
        })?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no Bluetooth adapter"))?;
    #[cfg(target_os = "macos")]
    if matches!(timeout(Duration::from_secs(2), adapter.adapter_state()).await, Ok(Ok(CentralState::PoweredOff))) {
        bail!("turn on Bluetooth in System Settings and try again");
    }
    Ok(adapter)
}

#[cfg(target_os = "macos")]
async fn known_cutters(adapter: &Adapter, preferred: Option<&str>) -> Result<Vec<Peripheral>> {
    let preferred = preferred.and_then(|s| Uuid::parse_str(s.trim()).ok());
    let options = RetrievePeripheralsOptions {
        services: Some(vec![uuid(protocol::SERVICE)]),
        identifiers: preferred.map(|id| vec![id.into()]),
    };
    let mut devices = bounded(Duration::from_secs(3), "checking known devices", adapter.retrieve_peripherals(options)).await??;
    if let Some(id) = preferred {
        devices.sort_by_key(|dev| dev.id() != id.into());
    }
    Ok(devices)
}

/// Set to true (from any thread) to abort a running `send`/`wait_ready`;
/// the cutter then gets ESC 09 twice.
pub type Cancel = Arc<AtomicBool>;

#[derive(Debug, Clone, Copy)]
pub enum Progress {
    ReadingMarks,
    MarksRead,
    Batch { done: usize, total: usize },
    Paused,
    Resumed,
}

enum Transport {
    #[cfg(not(target_arch = "wasm32"))]
    Bluetooth { dev: Peripheral, write_char: Characteristic },
    #[cfg(target_arch = "wasm32")]
    Web(web::Link),
    #[cfg(test)]
    Simulated(mpsc::UnboundedSender<Vec<u8>>),
}

pub struct Cutter {
    transport: Transport,
    pub cancel: Cancel,
    replies: mpsc::UnboundedReceiver<Vec<u8>>,
    pub status: watch::Receiver<Option<Status>>,
    pub verbose: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Cutter {
    /// Find a CAMEO by its service or name, including existing links on macOS.
    pub async fn connect(name: Option<&str>, scan_secs: u64, verbose: bool) -> Result<Cutter> {
        Self::connect_with_hint(name, scan_secs, verbose, None).await
    }

    /// An opaque, host-local identifier suitable for the next connection.
    pub fn identifier(&self) -> String {
        match &self.transport {
            Transport::Bluetooth { dev, .. } => dev.id().to_string(),
            #[cfg(test)]
            Transport::Simulated(_) => String::new(),
        }
    }

    /// On macOS, try the last known peripheral as well as connected cutters.
    /// A stale hint must still allow discovery, and never overrides a name filter.
    pub async fn connect_with_hint(
        name: Option<&str>, scan_secs: u64, verbose: bool, preferred: Option<&str>,
    ) -> Result<Cutter> {
        Self::connect_matching(name, scan_secs, verbose, preferred, None).await
    }

    /// Open only the selected peripheral, even if another cutter has the
    /// same name or service. Use this for reconnects as well as first opens.
    pub async fn connect_id(id: &str, scan_secs: u64, verbose: bool) -> Result<Cutter> {
        if id.trim().is_empty() {
            bail!("a Bluetooth peripheral identifier is required");
        }
        Self::connect_matching(None, scan_secs, verbose, None, Some(id)).await
    }

    async fn connect_matching(
        name: Option<&str>, scan_secs: u64, verbose: bool, preferred: Option<&str>, selected: Option<&str>,
    ) -> Result<Cutter> {
        #[cfg(not(target_os = "macos"))]
        let _ = preferred;
        // Apply the same hard filter before either path can call open().
        let is_target = |p: &Peripheral| matches_id(selected, &p.id().to_string());
        // CoreBluetooth never times out a connect or a property read on its
        // own, so every step here is bounded: a stuck step fails with a
        // message instead of hanging the caller.
        let step = |what: &str| {
            if verbose {
                eprintln!("ble: {what}");
            }
        };
        step("opening the adapter");
        let adapter = open_adapter().await?;
        let service = uuid(protocol::SERVICE);
        #[cfg(target_os = "macos")]
        let mut attempted = Vec::new();
        #[cfg(target_os = "macos")]
        {
            // A connected cutter can stop advertising. CoreBluetooth can
            // still identify it by its service, even without a local name.
            // Open our own connection to receive callbacks for this app.
            step("checking for a known CAMEO on macOS");
            match known_cutters(&adapter, selected.or(preferred)).await {
                Ok(devices) => {
                    for dev in devices.into_iter().filter(is_target) {
                        if name.is_some() {
                            let Ok(Ok(Some(props))) = timeout(Duration::from_secs(2), dev.properties()).await else { continue };
                            if !matches_name(name, props.local_name.as_deref(), props.advertisement_name.as_deref()) {
                                continue;
                            }
                        }
                        attempted.push(dev.id());
                        step(&format!("trying known peripheral ({})", dev.id()));
                        match Self::open(dev, verbose, 5).await {
                            Ok(cutter) => return Ok(cutter),
                            Err(e) => step(&format!("existing link unavailable: {e:#}")),
                        }
                    }
                }
                Err(e) => step(&format!("existing link lookup failed: {e}")),
            }
        }
        step("scanning");
        bounded(Duration::from_secs(10), "starting the scan", adapter.start_scan(ScanFilter::default())).await??;
        let deadline = Instant::now() + Duration::from_secs(scan_secs);
        // A dual-mode cutter shows up twice on Linux: its BLE identity (which
        // advertises the service) and a classic BR/EDR one that BlueZ can't
        // open ("No more profiles to connect to"). A service match is taken
        // at once; a name-only match waits up to 4 s for one, then every
        // candidate is tried in turn.
        let mut name_since: Option<Instant> = None;
        let candidates = loop {
            let (mut svc, mut named) = (Vec::new(), Vec::new());
            let peripherals = bounded(Duration::from_secs(5), "listing devices", adapter.peripherals()).await??;
            for p in peripherals.into_iter().filter(is_target) {
                let Ok(Ok(Some(props))) = timeout(Duration::from_secs(2), p.properties()).await else { continue };
                // Retrieval can populate the scan list with an offline
                // cutter. Retry it only after a new advertisement arrives.
                #[cfg(target_os = "macos")]
                if attempted.contains(&p.id()) && props.rssi.is_none()
                    && props.advertisement_name.is_none() && props.services.is_empty()
                {
                    continue;
                }
                let by_name = matches_name(name, props.local_name.as_deref(), props.advertisement_name.as_deref());
                let pname = props.local_name.or(props.advertisement_name).unwrap_or_default();
                let by_svc = props.services.contains(&service);
                if by_svc && (by_name || name.is_none()) {
                    eprintln!("found {pname} ({}) with service", p.id());
                    svc.push(p);
                } else if by_name {
                    named.push((pname, p));
                }
            }
            if !svc.is_empty() || !named.is_empty() {
                name_since.get_or_insert_with(Instant::now);
            }
            let waited = selected.is_some() || cfg!(target_os = "macos")
                || name_since.is_some_and(|t| t.elapsed() > Duration::from_secs(4));
            if !svc.is_empty() || (!named.is_empty() && (waited || Instant::now() > deadline)) {
                for (n, p) in &named {
                    eprintln!("found {n} ({})", p.id());
                }
                svc.extend(named.into_iter().map(|(_, p)| p));
                break svc;
            }
            if Instant::now() > deadline {
                timeout(Duration::from_secs(3), adapter.stop_scan()).await.ok();
                if selected.is_some() {
                    bail!("selected CAMEO not found. Check its Bluetooth light and scan again.");
                }
                bail!("no CAMEO found in {scan_secs}s. Check its Bluetooth light and quit other cutter apps.");
            }
            sleep(Duration::from_millis(300)).await;
        };
        timeout(Duration::from_secs(3), adapter.stop_scan()).await.ok();
        let mut last = None;
        for dev in candidates {
            match Self::open(dev, verbose, 15).await {
                Ok(cutter) => return Ok(cutter),
                Err(e) => {
                    step(&format!("connection failed: {e:#}"));
                    last = Some(e);
                }
            }
        }
        Err(last.unwrap_or_else(|| anyhow!("no matching CAMEO")))
    }

    /// Release our CoreBluetooth session even if GATT setup only partly succeeded.
    async fn open(dev: Peripheral, verbose: bool, connect_secs: u64) -> Result<Cutter> {
        let result = Self::open_inner(&dev, verbose, connect_secs).await;
        if result.is_err() {
            timeout(Duration::from_secs(3), dev.disconnect()).await.ok();
        }
        result
    }

    async fn open_inner(dev: &Peripheral, verbose: bool, connect_secs: u64) -> Result<Cutter> {
        let step = |what: &str| {
            if verbose {
                eprintln!("ble: {what}");
            }
        };
        step(&format!("connecting {}", dev.id()));
        bounded(Duration::from_secs(connect_secs), "connecting", dev.connect()).await?.context("connecting")?;
        step("discovering services");
        bounded(Duration::from_secs(15), "discovering services", dev.discover_services()).await??;
        let chars = dev.characteristics();
        let service = uuid(protocol::SERVICE);
        let find = |u: &str| {
            chars.iter().find(|c| c.service_uuid == service && c.uuid == uuid(u))
                .cloned().ok_or_else(|| anyhow!("characteristic {u} missing"))
        };
        let write_char = find(protocol::CHAR_WRITE)?;
        let reply_char = find(protocol::CHAR_REPLY)?;
        let status_char = find(protocol::CHAR_STATUS)?;
        if !reply_char.properties.intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE) {
            bail!("the CAMEO reply channel cannot send notifications");
        }
        for c in [&reply_char, &status_char] {
            if c.properties.intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE) {
                step("subscribing");
                bounded(Duration::from_secs(10), "subscribing to replies", dev.subscribe(c)).await??;
            }
        }
        let (rtx, replies) = mpsc::unbounded_channel();
        let (stx, status) = watch::channel(None);
        let mut notes = bounded(Duration::from_secs(10), "opening notifications", dev.notifications()).await??;
        step("connected");
        let (ru, su) = (reply_char.uuid, status_char.uuid);
        tokio::spawn(async move {
            // The stream itself retains a CoreBluetooth manager. Stop
            // polling when the Cutter is dropped, even on a silent link.
            loop {
                let n = tokio::select! {
                    _ = rtx.closed() => break,
                    note = notes.next() => match note { Some(n) => n, None => break },
                };
                if verbose {
                    eprintln!("<- {} {}", if n.uuid == su { "status" } else { "reply " }, hex(&n.value));
                }
                if n.uuid == ru {
                    let _ = rtx.send(n.value);
                } else if n.uuid == su {
                    let _ = stx.send(Some(Status::parse(&n.value)));
                }
            }
        });
        sleep(Duration::from_millis(500)).await;
        let transport = Transport::Bluetooth { dev: dev.clone(), write_char };
        Ok(Cutter { transport, cancel: Cancel::default(), replies, status, verbose })
    }
}

impl Cutter {
    async fn write(&self, data: &[u8]) -> Result<()> {
        if self.verbose {
            eprintln!("-> {}", hex(data));
        }
        match &self.transport {
            #[cfg(target_arch = "wasm32")]
            Transport::Web(link) => bounded(Duration::from_secs(10), "writing", link.write(data)).await?,
            #[cfg(not(target_arch = "wasm32"))]
            Transport::Bluetooth { dev, write_char } => {
                bounded(Duration::from_secs(10), "writing", dev.write(write_char, data, WriteType::WithResponse))
                    .await?
                    .context("BLE write")
            }
            #[cfg(test)]
            Transport::Simulated(tx) => tx.send(data.to_vec()).map_err(|_| anyhow!("test device disconnected")),
        }
    }

    fn drain(&mut self) {
        while self.replies.try_recv().is_ok() {}
    }

    async fn read_reply(&mut self) -> Result<Vec<u8>> {
        let mut buf = vec![];
        let fut = async {
            while let Some(chunk) = self.replies.recv().await {
                buf.extend_from_slice(&chunk);
                if buf.contains(&ETX) {
                    return Ok(());
                }
            }
            Err(anyhow!("notification stream closed"))
        };
        timeout(Duration::from_secs(3), fut).await.map_err(|_| anyhow!("no reply within 3s"))??;
        Ok(buf)
    }

    pub async fn esc(&mut self, e: Esc) -> Result<()> {
        self.write(&e.bytes()).await
    }

    pub async fn esc_query(&mut self, e: Esc) -> Result<Vec<u8>> {
        self.drain();
        self.esc(e).await?;
        self.read_reply().await
    }

    /// Send one allowlisted command and read its ETX-terminated reply.
    pub async fn query(&mut self, cmd: &str) -> Result<Vec<u8>> {
        protocol::check_command(cmd)?;
        self.drain();
        let mut data = cmd.as_bytes().to_vec();
        data.push(ETX);
        self.write(&data).await?;
        self.read_reply().await
    }

    pub async fn status(&mut self) -> Result<Status> {
        Ok(Status::parse(&self.esc_query(Esc::Status).await?))
    }

    /// Poll ESC 05 every 0.4 s until ready. Busy waits up to `max`; Paused
    /// waits indefinitely (time paused doesn't count) — only ESC 05 goes out
    /// while paused. Anything else fails.
    pub async fn wait_ready(&mut self, max: Duration) -> Result<()> {
        self.wait_ready_with(max, &mut |p| match p {
            Progress::Paused => eprintln!("machine paused — resume on the machine, or Ctrl-C to stop"),
            Progress::Resumed => eprintln!("resumed"),
            Progress::Batch { .. } | Progress::ReadingMarks | Progress::MarksRead => {}
        })
        .await
    }

    fn check_cancel(&self) -> Result<()> {
        if self.cancel.load(Ordering::SeqCst) {
            bail!(Cancelled);
        }
        Ok(())
    }

    async fn wait_ready_with(&mut self, max: Duration, on: &mut (dyn FnMut(Progress) + Send)) -> Result<()> {
        let mut deadline = Instant::now() + max;
        let mut paused = false;
        loop {
            self.check_cancel()?;
            let s = self.status().await?;
            if paused && s != Status::Paused {
                on(Progress::Resumed);
            }
            match s {
                Status::Ready => return Ok(()),
                Status::Busy => {}
                Status::Paused => {
                    if !paused {
                        on(Progress::Paused);
                    }
                    deadline += Duration::from_millis(400);
                }
                s => bail!("machine not ready: {s:?}"),
            }
            paused = s == Status::Paused;
            if Instant::now() > deadline {
                bail!("timed out waiting for ready");
            }
            sleep(Duration::from_millis(400)).await;
        }
    }

    /// Send pre-packed commands (whole commands per write), waiting for
    /// ready after each batch.
    pub async fn send(&mut self, cmds: &[String], on: &mut (dyn FnMut(Progress) + Send)) -> Result<()> {
        let batches = protocol::pack(cmds)?;
        let total = batches.len();
        for (i, batch) in batches.into_iter().enumerate() {
            for w in batch {
                self.check_cancel()?;
                self.write(&w).await?;
            }
            self.wait_ready_with(Duration::from_secs(600), on).await?;
            on(Progress::Batch { done: i + 1, total });
        }
        Ok(())
    }

    async fn alpha_model(&mut self) -> Result<String> {
        let id = self.query("FG").await?;
        let model = std::str::from_utf8(&id)?.trim_end_matches(ETX as char).trim();
        if !job::supports_registration(model) {
            bail!("this operation requires a CAMEO 5 ALPHA");
        }
        Ok(model.to_owned())
    }

    async fn read_mat_units(&mut self, header: &[String]) -> Result<Vec<u8>> {
        self.send(header, &mut |_| {}).await?;
        self.check_cancel()?;
        self.query("U").await
    }

    /// Select the requested mat profile and capture its reply. Sends the same
    /// setup header used by cutting, with no tool setup, scan or path commands.
    pub async fn report_mat(&mut self, mat: Mat) -> Result<MatReport> {
        self.check_start().await?;
        let model = self.alpha_model().await?;
        let holders = self.esc_query(Esc::Tool).await?;
        self.check_start().await?;
        let units = self.read_mat_units(&job::header(mat)).await?;
        Ok(MatReport { model, holders, units })
    }

    async fn prepare_mat(&mut self, mat: Mat, header: &[String]) -> Result<()> {
        let reply = self.read_mat_units(header).await?;
        match mat.expected_u() {
            Some((a, b)) => {
                let (feed, carriage) = protocol::parse_mat_units(&reply)?;
                if (feed, carriage) != (a, b) {
                    bail!("unit check: got [{feed}, {carriage}], expected [{a}, {b}] — is the right mat loaded?");
                }
            }
            None => eprintln!("unit check: {} (no verified reply for this mat)", hex(&reply)),
        }
        Ok(())
    }

    /// TB124 answers on the command channel. The separate motion/status
    /// characteristic can report idle even when optical registration failed.
    /// Never poll ESC 05 before collecting the dedicated registration reply.
    async fn scan(&mut self, reg: Registration) -> Result<()> {
        self.check_cancel()?;
        let commands = reg.scan_commands();
        let frames = protocol::pack(&commands)?;
        self.drain();
        for packet in frames.iter().flatten() {
            self.check_cancel()?;
            self.write(packet).await?;
        }
        registration_reply(&mut self.replies, &self.cancel, Duration::from_secs(40)).await?;
        self.check_cancel()?;
        self.wait_ready(Duration::from_secs(5)).await?;
        self.check_cancel()
    }

    // A job confirmed against an earlier idle poll must not queue itself
    // behind a paused or busy cutter and start later without confirmation.
    async fn check_start(&mut self) -> Result<()> {
        self.check_cancel()?;
        let status = self.status().await?;
        if status != Status::Ready {
            bail!("machine not ready: {status:?}");
        }
        self.check_cancel()
    }

    /// A stand-alone optical check never configures a tool or emits a path.
    /// Each actual cut must acquire a new registration for the loaded sheet.
    pub async fn read_marks(&mut self, reg: Registration) -> Result<()> {
        self.check_start().await?;
        self.alpha_model().await?;
        let mat = reg.mat();
        let result = async {
            self.prepare_mat(mat, &job::header(mat)).await?;
            let (feed, carriage) = mat.area_su();
            self.send(&["\\30,30".into(), format!("Z{feed},{carriage}")], &mut |_| {}).await?;
            self.scan(reg).await?;
            self.send(&["FN0".into(), "TB50,0".into()], &mut |_| {}).await
        }.await;
        self.finish_operation(result).await
    }

    /// Read the sheet once, after setup and before the first path of any pass.
    pub async fn run_job(&mut self, j: &Job, mat: Mat, on: &mut (dyn FnMut(Progress) + Send)) -> Result<()> {
        self.check_start().await?;
        if let Some((reg, _)) = &j.registration {
            if reg.mat() != mat {
                bail!("the mat changed after preparing registration");
            }
            self.alpha_model().await?;
        }
        let tools = protocol::parse_holders(&self.esc_query(Esc::Tool).await?)?;
        let t1 = tools.first().copied().unwrap_or(0);
        if t1 != 2 {
            bail!("expected the AutoBlade in holder 1, found {}", protocol::tool_name(t1));
        }
        self.wait_ready(Duration::from_secs(5)).await?;
        let result = async {
            self.prepare_mat(mat, &j.header).await?;
            if let Some((reg, setup)) = &j.registration {
                self.send(setup, &mut |_| {}).await?;
                on(Progress::ReadingMarks);
                self.scan(*reg).await?;
                on(Progress::MarksRead);
            }
            self.send(&j.body, on).await
        }.await;
        self.finish_operation(result).await
    }

    async fn finish_operation(&mut self, result: Result<()>) -> Result<()> {
        if result.is_err() {
            self.cancel.store(false, Ordering::SeqCst);
            let _ = self.stop().await;
        }
        result
    }

    pub async fn stop(&mut self) -> Result<()> {
        self.esc(Esc::Stop).await?;
        sleep(Duration::from_millis(300)).await;
        self.esc(Esc::Stop).await
    }

    pub async fn disconnect(self) -> Result<()> {
        match self.transport {
            #[cfg(target_arch = "wasm32")]
            Transport::Web(link) => {
                link.close();
                Ok(())
            }
            #[cfg(not(target_arch = "wasm32"))]
            Transport::Bluetooth { dev, .. } => {
                bounded(Duration::from_secs(3), "disconnecting", dev.disconnect()).await?.map_err(Into::into)
            }
            #[cfg(test)]
            Transport::Simulated(_) => Ok(()),
        }
    }
}

// Four-point search and mark-relative coordinates follow the public
// inkscape-silhouette driver, Graphtec.py (075ee76), plot().
// A bare status digit, stale packet, truncated result or error is never a pass.
async fn registration_reply(
    replies: &mut mpsc::UnboundedReceiver<Vec<u8>>, cancel: &AtomicBool, limit: Duration,
) -> Result<()> {
    const SUCCESS: &[u8] = b"    0\x03";
    let mut received = 0;
    let deadline = Instant::now() + limit;
    loop {
        if cancel.load(Ordering::SeqCst) {
            bail!(Cancelled);
        }
        tokio::select! {
            biased;
            _ = sleep_until(deadline) => bail!("Registration timed out. Check all four marks and reload the mat."),
            chunk = replies.recv() => {
                let chunk = chunk.ok_or_else(|| anyhow!("Lost the connection while reading registration marks."))?;
                if !SUCCESS[received..].starts_with(&chunk) {
                    bail!("Registration failed. Check that all four marks are clear and the sheet matches Page Setup.");
                }
                received += chunk.len();
                if received == SUCCESS.len() {
                    return Ok(());
                }
            }
            _ = sleep(Duration::from_millis(75)) => {}
        }
    }
}

/// Error returned when a job is cancelled through [`Cutter::cancel`].
#[derive(Debug)]
pub struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}

impl std::error::Error for Cancelled {}

/// `fut`, or an error naming `what` once `limit` passes.
async fn bounded<T>(limit: Duration, what: &str, fut: impl std::future::Future<Output = T>) -> Result<T> {
    timeout(limit, fut).await.map_err(|_| anyhow!("Bluetooth didn't answer while {what} ({}s)", limit.as_secs()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_checks_both_names_and_honors_explicit_filters() {
        assert!(matches_name(None, None, Some("CAMEO 5 ALPHA-test")));
        assert!(matches_name(None, Some("cameo 5"), None));
        assert!(matches_name(Some("aLpHa"), Some("renamed"), Some("CAMEO 5 ALPHA")));
        assert!(!matches_name(Some("other"), Some("CAMEO 5 ALPHA"), None));
        assert!(!matches_name(None, Some("headphones"), Some("unrelated")));
        assert!(!matches_name(None, None, None));
    }

    #[tokio::test]
    async fn a_stalled_bluetooth_step_does_not_block_the_next_attempt() {
        let stalled = std::future::pending::<()>();
        let err = bounded(Duration::from_millis(5), "disconnecting", stalled).await.unwrap_err();
        assert!(err.to_string().contains("disconnecting"));
        assert_eq!(bounded(Duration::from_secs(1), "retry", async { 42 }).await.unwrap(), 42);
    }
}

#[cfg(test)]
mod registration_tests;
