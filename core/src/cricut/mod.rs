//! Cricut Maker over Bluetooth (classic serial, not Low Energy).
//!
//! Based on what berthy456/cricut-maker-driver (GPL-3.0-or-later) observed on
//! an original Maker. A Maker 3 is expected to answer the same way. Nobody
//! has published a session with one, so every part of this is experimental.
//!
//! The machine only accepts drawing commands under a session key, and
//! unwrapping that needs a key which isn't part of this project. Without it
//! a connection can ask for the status and nothing else.

mod bt;
mod job;
pub mod sim;
mod wire;

pub use bt::{bridge, paired};
pub use job::{area_mm, Options, Tool, FORCE};
pub use wire::Key;

use crate::job::Contour;
use crate::protocol::Status;
use anyhow::{bail, ensure, Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wire::{Frame, Op};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Bluetooth address, as AA:BB:CC:DD:EE:FF.
    pub id: String,
    pub name: String,
}

/// Makers only. Joy and Explore machines need different commands.
pub fn is_maker(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("cricut") && !["joy", "explore", "venture", "easypress", "mug", "autopress"].iter().any(|n| name.contains(n))
}

/// A serial link. Private, so nothing outside can send raw bytes.
trait Wire: Send {
    fn write(&mut self, bytes: &[u8]) -> Result<()>;
    /// Bytes as they arrive, or nothing once `timeout` has passed.
    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>>;
}

#[derive(Debug)]
pub struct Cancelled {
    moving: bool,
}

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.moving {
            "Stop sent. If the machine is still moving, press its power button."
        } else {
            "Cancelled before anything moved."
        })
    }
}
impl std::error::Error for Cancelled {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The machine waits for its Go button.
    WaitingForGo,
    Sent { done: usize, total: usize },
    /// Everything is sent. The machine is working through what it holds.
    Finishing,
}

/// Waiting times, shortened by the tests.
#[derive(Clone, Copy)]
struct Pace {
    reply: Duration,
    poll: Duration,
    go: Duration,
    idle: Duration,
}

const PACE: Pace = Pace {
    reply: Duration::from_secs(3),
    poll: Duration::from_millis(250),
    go: Duration::from_secs(180),
    idle: Duration::from_secs(300),
};
const GO: u8 = 0x02;

pub struct Cutter {
    link: Box<dyn Wire>,
    buffer: Vec<u8>,
    session: Option<Key>,
    pub cancel: Arc<AtomicBool>,
    pace: Pace,
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("This computer has no source of random numbers."))?;
    Ok(bytes)
}

impl Cutter {
    /// Say hello and, with a key, agree on a session. Nothing moves.
    pub fn connect(id: &str, key: Option<&Key>) -> Result<Self> {
        if id == sim::ID {
            return Self::start(Box::new(sim::Machine::default()), key, sim::PACE);
        }
        Self::start(bt::open(id)?, key, PACE)
    }

    fn start(link: Box<dyn Wire>, key: Option<&Key>, pace: Pace) -> Result<Self> {
        let mut cutter = Self { link, buffer: vec![], session: None, cancel: Arc::default(), pace };
        cutter.send(Op::Hello, &[0; 61])?;
        cutter.listen(pace.poll)?;
        cutter.send(Op::Seed, &random::<3>()?)?;
        cutter.listen(pace.poll)?;
        cutter.send(Op::ClearErrors, &[])?;
        cutter.listen(pace.poll)?;
        match key {
            Some(key) => cutter.agree(key)?,
            None => {
                cutter.status().context("The machine didn't answer. Close Design Space and try again.")?;
            }
        }
        Ok(cutter)
    }

    /// Only a connection with a key can draw or cut.
    pub fn can_cut(&self) -> bool {
        self.session.is_some()
    }

    fn agree(&mut self, key: &Key) -> Result<()> {
        // A Maker sometimes wraps the session key badly. Asking again helps.
        let mut answered = false;
        for _ in 0..4 {
            self.send(Op::Seed, &random::<3>()?)?;
            self.listen(self.pace.poll)?;
            self.send(Op::NewKey, &random::<48>()?)?;
            let until = Instant::now() + self.pace.reply;
            while let Some(frame) = self.frame(until)? {
                if frame.payload.len() < 48 { continue; }
                answered = true;
                self.session = key.unwrap_session(&frame.payload);
                break;
            }
            // Only a machine that shares the session can answer this.
            if self.session.is_some() && self.ask(Op::Status, &[0; 3])?.is_some() { return Ok(()); }
            self.session = None;
        }
        ensure!(answered, "The machine didn't answer. Close Design Space and try again.");
        bail!("The machine didn't accept this key. Check it and connect again.")
    }

    fn send(&mut self, op: Op, args: &[u8]) -> Result<()> {
        let mut body = vec![op as u8];
        body.extend(args);
        let frame = match &self.session {
            Some(key) => wire::seal(key, &body, false),
            None => wire::plain(&body),
        };
        self.link.write(&frame)
    }

    fn frame(&mut self, until: Instant) -> Result<Option<Frame>> {
        loop {
            if let Some(frame) = wire::take(&mut self.buffer)? { return Ok(Some(frame)); }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return Ok(None); }
            if let Some(bytes) = self.link.read(left)? { self.buffer.extend(bytes); }
        }
    }

    fn listen(&mut self, time: Duration) -> Result<()> {
        let until = Instant::now() + time;
        while self.frame(until)?.is_some() {}
        Ok(())
    }

    /// Send one command and wait for its own reply. Position reports and
    /// other news arrive in between.
    fn ask(&mut self, op: Op, args: &[u8]) -> Result<Option<Vec<u8>>> {
        self.send(op, args)?;
        let until = Instant::now() + self.pace.reply;
        while let Some(frame) = self.frame(until)? {
            let body = match (&self.session, frame.encrypted) {
                (Some(key), true) => wire::open(key, &frame.payload, true),
                (None, false) => Some(frame.payload),
                _ => None,
            };
            let Some(body) = body else { continue };
            // Queries answer with their own number, commands with a verdict first.
            let own = match op {
                Op::Status | Op::Buttons => body[0] == op as u8,
                _ => body[0] == op as u8 || (body[0] <= 1 && body.get(1) == Some(&(op as u8))),
            };
            if own { return Ok(Some(body)); }
        }
        Ok(None)
    }

    pub fn status(&mut self) -> Result<Status> {
        let reply = self.ask(Op::Status, &[0; 3])?.context("The machine stopped answering.")?;
        Ok(match reply.get(1..3) {
            Some([0x68, 0x00]) => Status::NoMat,
            Some([0x68, 0x11]) => Status::Ready,
            Some([state, 0x11]) if state & 0x0f == 0x0a => Status::Busy,
            Some([state, _]) => Status::Unknown(*state),
            _ => bail!("The machine sent a status this app doesn't understand."),
        })
    }

    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Make the machine drop what it holds. Not confirmed on a Maker 3.
    pub fn stop(&mut self) -> Result<()> {
        self.send(Op::Abort, &[])
    }

    fn wait_for_go(&mut self) -> Result<()> {
        // Forget an earlier press, so only a new one can start the blade.
        self.ask(Op::ClearButtons, &[0x0f])?.context("The machine stopped answering.")?;
        let until = Instant::now() + self.pace.go;
        while Instant::now() < until {
            if self.stopped() { return Err(Cancelled { moving: false }.into()); }
            let reply = self.ask(Op::Buttons, &[])?.context("The machine stopped answering.")?;
            if reply.get(3).is_some_and(|b| b & GO != 0) {
                self.ask(Op::ClearButtons, &[0x0f])?;
                return Ok(());
            }
            std::thread::sleep(self.pace.poll);
        }
        bail!("Nobody pressed Go on the machine. Nothing was cut.")
    }

    /// Blocks until the machine is done. Set `cancel` from another thread.
    pub fn run_job(&mut self, o: &Options, contours: &[Contour], mut step: impl FnMut(Step)) -> Result<()> {
        ensure!(self.can_cut(), "Add the machine key before cutting.");
        let job = job::build(o, contours)?;
        match self.status()? {
            Status::Ready => {}
            Status::NoMat => bail!("Load the mat on the machine."),
            _ => bail!("The machine isn't ready. Wait for it to finish and try again."),
        }
        step(Step::WaitingForGo);
        self.wait_for_go()?;
        let result = self.draw(&job, &mut step);
        if result.is_err() {
            // Best effort: the link may be the thing that failed.
            let _ = self.stop();
        }
        result
    }

    fn draw(&mut self, job: &[job::Command], step: &mut impl FnMut(Step)) -> Result<()> {
        for (done, (op, args)) in job.iter().enumerate() {
            step(Step::Sent { done, total: job.len() });
            let until = Instant::now() + self.pace.idle;
            loop {
                if self.stopped() { return Err(Cancelled { moving: true }.into()); }
                let reply = self.ask(*op, args)?
                    .context("The machine stopped answering. Press its power button if it is still moving.")?;
                if reply[0] != 1 { break; }
                // A full queue drops the frame. Only path data may be repeated.
                ensure!(matches!(op, Op::Vectors | Op::EndDraw), "The machine refused the cut settings. Nothing was cut.");
                ensure!(Instant::now() < until, "The machine stopped taking the cut.");
                std::thread::sleep(self.pace.poll);
            }
        }
        step(Step::Finishing);
        let until = Instant::now() + self.pace.idle;
        let mut idle = 0;
        while Instant::now() < until {
            if self.stopped() { return Err(Cancelled { moving: true }.into()); }
            // An unloaded mat also means the work is over. Ask twice: a short
            // job may not have started moving yet.
            idle = if matches!(self.status()?, Status::Ready | Status::NoMat) { idle + 1 } else { 0 };
            if idle == 2 { return Ok(()); }
            std::thread::sleep(self.pace.poll);
        }
        bail!("The machine is still busy. Check it before sending anything else.")
    }
}

#[cfg(test)]
mod tests;
