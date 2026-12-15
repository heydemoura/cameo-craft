//! BLE transport (btleplug: macOS CoreBluetooth, Linux BlueZ, Windows WinRT).

use crate::job::{Job, Mat};
use crate::protocol::{self, hex, Esc, Status, ETX};
use anyhow::{anyhow, bail, Context, Result};
use btleplug::api::{Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Manager, Peripheral};
use futures::StreamExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout, Instant};
use uuid::Uuid;

fn uuid(s: &str) -> Uuid {
    Uuid::parse_str(s).expect("static uuid")
}

/// Set to true (from any thread) to abort a running `send`/`wait_ready`;
/// the cutter then gets ESC 09 twice.
pub type Cancel = Arc<AtomicBool>;

#[derive(Debug, Clone, Copy)]
pub enum Progress {
    Batch { done: usize, total: usize },
    Paused,
    Resumed,
}

pub struct Cutter {
    dev: Peripheral,
    pub cancel: Cancel,
    write_char: Characteristic,
    replies: mpsc::UnboundedReceiver<Vec<u8>>,
    pub status: watch::Receiver<Option<Status>>,
    pub verbose: bool,
}

impl Cutter {
    /// Scan for a CAMEO advertising the service (or whose name contains `name`).
    pub async fn connect(name: Option<&str>, scan_secs: u64, verbose: bool) -> Result<Cutter> {
        let manager = Manager::new().await?;
        let adapter = manager.adapters().await?.into_iter().next().ok_or_else(|| anyhow!("no Bluetooth adapter"))?;
        let service = uuid(protocol::SERVICE);
        adapter.start_scan(ScanFilter::default()).await?;
        let deadline = Instant::now() + Duration::from_secs(scan_secs);
        // A dual-mode cutter shows up twice on Linux: its BLE identity (which
        // advertises the service) and a classic BR/EDR one that BlueZ can't
        // open ("No more profiles to connect to"). Prefer the one with the
        // service; a name-only match waits a little for it, then every
        // candidate is tried in turn.
        let mut name_since: Option<Instant> = None;
        let candidates = loop {
            let (mut svc, mut named) = (Vec::new(), Vec::new());
            for p in adapter.peripherals().await? {
                let Some(props) = p.properties().await? else { continue };
                let pname = props.local_name.clone().unwrap_or_default();
                let by_name = match name {
                    Some(n) => pname.to_lowercase().contains(&n.to_lowercase()),
                    None => pname.to_uppercase().starts_with("CAMEO"),
                };
                let by_svc = props.services.contains(&service);
                if by_svc && (by_name || name.is_none()) {
                    eprintln!("found {pname} ({}) with service", p.id());
                    svc.push(p);
                } else if by_name {
                    named.push((pname, p));
                }
            }
            let found = !svc.is_empty() || !named.is_empty();
            if found {
                name_since.get_or_insert_with(Instant::now);
            }
            let waited = name_since.is_some_and(|t| t.elapsed() > Duration::from_secs(4));
            if (!svc.is_empty() && named.is_empty()) || (found && (waited || Instant::now() > deadline)) {
                for (n, p) in &named {
                    eprintln!("found {n} ({})", p.id());
                }
                svc.extend(named.into_iter().map(|(_, p)| p));
                break svc;
            }
            if Instant::now() > deadline {
                bail!("no CAMEO found after {scan_secs}s (is it on, and not connected to another app?)");
            }
            sleep(Duration::from_millis(300)).await;
        };
        adapter.stop_scan().await.ok();
        let mut last = None;
        let mut dev = None;
        for p in candidates {
            match p.connect().await {
                Ok(()) => {
                    dev = Some(p);
                    break;
                }
                Err(e) => {
                    eprintln!("connecting {} failed: {e}", p.id());
                    last = Some(e);
                }
            }
        }
        let Some(dev) = dev else {
            return Err(anyhow!(last.map(|e| e.to_string()).unwrap_or_default())).context("connecting");
        };
        dev.discover_services().await?;
        let chars = dev.characteristics();
        let find = |u: &str| chars.iter().find(|c| c.uuid == uuid(u)).cloned().ok_or_else(|| anyhow!("characteristic {u} missing"));
        let write_char = find(protocol::CHAR_WRITE)?;
        let reply_char = find(protocol::CHAR_REPLY)?;
        let status_char = find(protocol::CHAR_STATUS)?;
        for c in [&reply_char, &status_char] {
            if c.properties.intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE) {
                dev.subscribe(c).await?;
            }
        }
        let (rtx, replies) = mpsc::unbounded_channel();
        let (stx, status) = watch::channel(None);
        let mut notes = dev.notifications().await?;
        let (ru, su) = (reply_char.uuid, status_char.uuid);
        tokio::spawn(async move {
            while let Some(n) = notes.next().await {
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
        Ok(Cutter { dev, cancel: Cancel::default(), write_char, replies, status, verbose })
    }

    async fn write(&self, data: &[u8]) -> Result<()> {
        if self.verbose {
            eprintln!("-> {}", hex(data));
        }
        self.dev.write(&self.write_char, data, WriteType::WithResponse).await.context("BLE write")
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
            Progress::Batch { .. } => {}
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

    /// The full cut sequence: status → tool → status → header → U check →
    /// job body. On cancel (or any error after the header) the machine is
    /// sent stop.
    pub async fn run_job(&mut self, j: &Job, mat: Mat, on: &mut (dyn FnMut(Progress) + Send)) -> Result<()> {
        self.cancel.store(false, Ordering::SeqCst);
        self.wait_ready(Duration::from_secs(5)).await?;
        let tools = protocol::parse_numbers(&self.esc_query(Esc::Tool).await?);
        let t1 = tools.first().copied().unwrap_or(0);
        if t1 != 2 {
            bail!("expected the AutoBlade in holder 1, found {}", protocol::tool_name(t1));
        }
        self.wait_ready(Duration::from_secs(5)).await?;
        self.send(&j.header, on).await?;
        let u = protocol::parse_numbers(&self.query("U").await?);
        match mat.expected_u() {
            Some((a, b)) if u != [a, b] => bail!("unit check: got {u:?}, expected [{a}, {b}] — is the right mat loaded?"),
            Some(_) => {}
            None => eprintln!("unit check: {u:?} (not verified for this mat)"),
        }
        let r = self.send(&j.body, on).await;
        if r.is_err() {
            self.cancel.store(false, Ordering::SeqCst);
            let _ = self.stop().await;
        }
        r
    }

    pub async fn stop(&mut self) -> Result<()> {
        self.esc(Esc::Stop).await?;
        sleep(Duration::from_millis(300)).await;
        self.esc(Esc::Stop).await
    }

    pub async fn disconnect(self) -> Result<()> {
        self.dev.disconnect().await.map_err(Into::into)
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
