//! BLE transport (btleplug: macOS CoreBluetooth, Linux BlueZ, Windows WinRT).

use crate::protocol::{self, hex, Esc, Status, ETX};
use anyhow::{anyhow, bail, Context, Result};
use btleplug::api::{Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType};
use btleplug::platform::{Manager, Peripheral};
use futures::StreamExt;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout, Instant};
use uuid::Uuid;

fn uuid(s: &str) -> Uuid {
    Uuid::parse_str(s).expect("static uuid")
}

pub struct Cutter {
    dev: Peripheral,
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
        let dev = loop {
            let mut found = None;
            for p in adapter.peripherals().await? {
                let Some(props) = p.properties().await? else { continue };
                let pname = props.local_name.unwrap_or_default();
                let hit = match name {
                    Some(n) => pname.to_lowercase().contains(&n.to_lowercase()),
                    None => props.services.contains(&service) || pname.to_uppercase().starts_with("CAMEO"),
                };
                if hit {
                    eprintln!("found {pname} ({})", p.id());
                    found = Some(p);
                    break;
                }
            }
            if let Some(p) = found {
                break p;
            }
            if Instant::now() > deadline {
                bail!("no CAMEO found after {scan_secs}s (is it on, and not connected to another app?)");
            }
            sleep(Duration::from_millis(300)).await;
        };
        adapter.stop_scan().await.ok();
        dev.connect().await.context("connecting")?;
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
        Ok(Cutter { dev, write_char, replies, status, verbose })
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
        let mut deadline = Instant::now() + max;
        let mut paused = false;
        loop {
            let s = self.status().await?;
            if paused && s != Status::Paused {
                eprintln!("resumed");
            }
            match s {
                Status::Ready => return Ok(()),
                Status::Busy => {}
                Status::Paused => {
                    if !paused {
                        eprintln!("machine paused — resume on the machine, or Ctrl-C to stop");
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
    pub async fn send(&mut self, cmds: &[String], progress: bool) -> Result<()> {
        let batches = protocol::pack(cmds)?;
        let n = batches.len();
        for (i, batch) in batches.into_iter().enumerate() {
            for w in batch {
                self.write(&w).await?;
            }
            self.wait_ready(Duration::from_secs(600)).await?;
            if progress {
                eprintln!("batch {}/{n} done", i + 1);
            }
        }
        Ok(())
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
