//! CAMEO 2 over USB. Use one blocking worker per connected cutter.
//! This single-carriage firmware has no verified host-side emergency stop.

#[cfg(not(target_arch = "wasm32"))]
mod bulk;
#[cfg(target_arch = "wasm32")]
#[path = "usb/bulk_web.rs"]
mod bulk;
mod gpgl;
#[cfg(test)]
mod tests;

pub use bulk::{discover, Device};
pub use gpgl::build;

use crate::job::{Contour, Settings};
use crate::protocol::{Status, ETX};
use anyhow::{bail, ensure, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Stop transmitting. Even a complete job may already be in the cutter.
#[derive(Debug)]
pub struct Cancelled {
    interrupted: bool,
}

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.interrupted {
            write!(f, "USB sending stopped. {RESET}")
        } else {
            f.write_str("USB sending cancelled before the cut started.")
        }
    }
}
impl std::error::Error for Cancelled {}

/// Private so a caller cannot bypass the typed job builder to send raw bytes.
trait Wire: Send {
    fn write(&mut self, bytes: &[u8]) -> Result<usize>;
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;
}

const RESET: &str = "The cut may still be running. Cancel on the touchscreen, then power cycle the CAMEO 2 before reconnecting.";

pub struct Cutter {
    link: Box<dyn Wire>,
    model: String,
    pub cancel: Arc<AtomicBool>,
    needs_reset: bool,
}

impl Cutter {
    /// Open only the selected device. FG identifies it without initializing
    /// the cutter, selecting a holder or sending any motion commands.
    pub fn connect(id: &str) -> Result<Self> {
        Self::identify(Box::new(bulk::Port::open(id)?))
    }

    fn identify(link: Box<dyn Wire>) -> Result<Self> {
        let mut cutter = Self {
            link,
            model: String::new(),
            cancel: Arc::default(),
            needs_reset: false,
        };
        cutter.model = gpgl::model(&cutter.query(gpgl::MODEL)?)?;
        Ok(cutter)
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        // A timeout may leave half a command in the parser. No retries,
        // no trailing home, not even an idle poll on this connection.
        ensure!(!self.needs_reset, RESET);
        self.needs_reset = true;
        ensure!(
            self.link.write(bytes).context(RESET)? == bytes.len(),
            "Short USB write. {RESET}"
        );
        self.needs_reset = false;
        Ok(())
    }

    fn drain(&mut self) -> Result<()> {
        for _ in 0..64 {
            if self.link.read(Duration::from_millis(20))?.is_none() {
                return Ok(());
            }
        }
        bail!("Unexpected stream of CAMEO 2 replies")
    }

    fn query(&mut self, command: &[u8]) -> Result<Vec<u8>> {
        ensure!(!self.needs_reset, RESET);
        self.drain()?;
        self.write(command)?;
        let mut reply = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let chunk = self
                .link
                .read(remaining)?
                .context("CAMEO 2 reply timed out")?;
            ensure!(
                !chunk.is_empty() && reply.len() + chunk.len() <= 128,
                "Invalid CAMEO 2 reply"
            );
            reply.extend(chunk);
            if let Some(end) = reply.iter().position(|&b| b == ETX) {
                ensure!(end + 1 == reply.len(), "Extra data after CAMEO 2 reply");
                reply.pop();
                return Ok(reply);
            }
        }
        bail!("Incomplete CAMEO 2 reply")
    }

    /// Even a ready CAMEO 2 may have no mat loaded. Require the operator
    /// to check the mat and parked head before starting each job.
    pub fn status(&mut self) -> Result<Status> {
        gpgl::status(&self.query(gpgl::STATUS)?)
    }

    fn check_cancel(&self, interrupted: bool) -> Result<()> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(Cancelled { interrupted }.into());
        }
        Ok(())
    }

    /// Progress counts USB writes accepted, not physical moves completed.
    /// Set `cancel` from another thread to end transmission between writes.
    pub fn run_job(
        &mut self,
        settings: &Settings,
        contours: &[Contour],
        mut progress: impl FnMut(usize, usize),
    ) -> Result<()> {
        let packets = build(settings, contours)?;
        self.check_cancel(false)?;
        match self.status()? {
            Status::Ready => {}
            Status::NoMat => bail!("Load the cutting mat"),
            _ => bail!("CAMEO 2 isn't ready. Check the touchscreen and home the head"),
        }
        // Classic pacing (FlatCraft driving.md §§5–8). Blocking bulk writes
        // supply backpressure. Poll only after the final H, never mid-stream.
        let result = self.transmit(&packets, &mut progress);
        if result.is_err() {
            self.needs_reset = true;
        }
        result
    }

    fn transmit(
        &mut self,
        packets: &[Vec<u8>],
        progress: &mut impl FnMut(usize, usize),
    ) -> Result<()> {
        for (i, packet) in packets.iter().enumerate() {
            self.check_cancel(i > 0)?;
            self.write(packet)?;
            progress(i + 1, packets.len());
        }
        let deadline = Instant::now() + Duration::from_secs(4 * 3600);
        loop {
            self.check_cancel(true)?;
            let status = self.status().context(RESET)?;
            self.check_cancel(true)?;
            match status {
                Status::Ready => return Ok(()),
                Status::Busy if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(200))
                }
                // A touchscreen cancel can go from 3 directly to 0. A later
                // ready reply cannot establish whether the job completed.
                _ => bail!("Could not confirm the cut finished. {RESET}"),
            }
        }
    }
}
