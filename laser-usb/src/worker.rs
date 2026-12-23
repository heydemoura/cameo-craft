use crate::{
    Command, Phase, Result, Shared,
    profile::{Point, Profile, Report},
    program,
};
use std::{
    io::{ErrorKind, Read, Write},
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const STATUS_INTERVAL: Duration = Duration::from_millis(250);

enum Poll {
    Status,
    VerifyResume,
}

/// One owner per port. Only one solicited line response can be outstanding.
/// A partial write invalidates the session, including a partial final line.
struct Link<'a, T> {
    io: T,
    shared: &'a Shared,
    rx: Receiver<Command>,
    partial: Vec<u8>,
}

impl<T: Read + Write> Link<'_, T> {
    fn check_stop(&self) -> Result<()> {
        if self.shared.stopped() {
            Err("Stop requested.".into())
        } else {
            Ok(())
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.check_stop()?;
        let n = self
            .io
            .write(bytes)
            .map_err(|e| format!("USB write failed. {e}"))?;
        if n != bytes.len() {
            return Err("Incomplete USB write. No retry.".into());
        }
        Ok(())
    }

    fn read(&mut self) -> Result<Vec<String>> {
        self.check_stop()?;
        let mut buf = [0; 512];
        let n = match self.io.read(&mut buf) {
            Ok(0) => return Err("Serial device disconnected.".into()),
            Ok(n) => n,
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
                return Ok(vec![]);
            }
            Err(e) => return Err(format!("USB read failed. {e}")),
        };
        let mut replies = vec![];
        for &b in &buf[..n] {
            if matches!(b, b'\n' | b'\r') {
                if !self.partial.is_empty() {
                    let line = String::from_utf8(std::mem::take(&mut self.partial))
                        .map_err(|_| "Invalid response.")?;
                    replies.push(line);
                }
            } else if (b' '..=b'~').contains(&b) && self.partial.len() < 512 {
                self.partial.push(b);
            } else {
                return Err("Invalid or oversized serial response.".into());
            }
        }
        Ok(replies)
    }

    fn record(&self, line: &str) {
        self.shared.update(|s| {
            if s.details.len() < 256 && !line.starts_with("ID:") {
                s.details.push(line.to_owned());
            }
        });
    }

    fn position(&self, report: &Report<'_>) {
        self.shared.update(|s| s.position = Some(report.position));
    }

    fn idle(&mut self, log: bool, deadline: Instant) -> Result<(Point, bool)> {
        self.write(b"?")?;
        while Instant::now() < deadline {
            let mut pos = None;
            for line in self.read()? {
                if log {
                    self.record(&line);
                }
                if line == "?" {
                    continue;
                }
                let report = Report::parse(&line)?;
                self.position(&report);
                if report.state != "Idle" || pos.is_some() {
                    return Err("Expected one fresh idle report.".into());
                }
                pos = Some((report.position, report.neutral_overrides));
            }
            if let Some(p) = pos {
                if !self.partial.is_empty() {
                    return Err("Unexpected trailing status data.".into());
                }
                return Ok(p);
            }
        }
        Err("No response to GRBL status query.".into())
    }

    fn probe(&mut self, log: bool) -> Result<(Vec<String>, Point)> {
        let (pos, _) = self.idle(log, Instant::now() + PROBE_TIMEOUT)?;
        let mut records = Vec::new();
        for query in ["$I\n", "$$\n", "$G\n", "$#\n"] {
            self.write(query.as_bytes())?;
            let deadline = Instant::now() + PROBE_TIMEOUT;
            let mut ack = false;
            while !ack {
                if Instant::now() >= deadline {
                    return Err(format!("No reply to {}.", query.trim()));
                }
                for line in self.read()? {
                    if line == query.trim() {
                        continue;
                    }
                    if log {
                        self.record(&line);
                    }
                    if line.starts_with('<') {
                        let r = Report::parse(&line)?;
                        if r.state != "Idle" || r.position != pos {
                            return Err("Position changed during diagnostics.".into());
                        }
                    } else if line == "ok" && !ack {
                        ack = true;
                    } else if !ack
                        && records.len() < 256
                        && (line.starts_with('$')
                            || line.starts_with("ID:")
                            || (line.starts_with('[') && !line.starts_with("[MSG:")))
                    {
                        records.push(line);
                    } else {
                        return Err(format!("Unexpected controller reply. {line}"));
                    }
                }
            }
            if !self.partial.is_empty() {
                return Err("Unexpected data after diagnostic acknowledgement.".into());
            }
        }
        // GRBL can omit Ov for several reports. Require explicit confirmation
        // after the profile queries on *each* qualification, job and jog.
        let deadline = Instant::now() + PROBE_TIMEOUT;
        loop {
            let (current, neutral) = self.idle(log, deadline)?;
            if pos != current {
                return Err("Position changed during diagnostics.".into());
            }
            if neutral {
                return Ok((records, pos));
            }
            if Instant::now() + STATUS_INTERVAL >= deadline {
                return Err("No fresh Ov:100,100,100 override confirmation.".into());
            }
            std::thread::sleep(STATUS_INTERVAL);
        }
    }

    fn next_command(&mut self, pos: Point) -> Result<Command> {
        // Keep listening for alarm, reset, movement and cable loss between jobs.
        let mut last_complete = Instant::now();
        loop {
            for line in self.read()? {
                let r = Report::parse(&line)?;
                if r.state != "Idle" || r.position != pos {
                    return Err("Machine position changed. Reconnect and review.".into());
                }
            }
            if self.partial.is_empty() {
                last_complete = Instant::now();
                if let Ok(command) = self.rx.try_recv() {
                    return Ok(command);
                }
            } else if last_complete.elapsed() > PROBE_TIMEOUT {
                return Err("Incomplete idle response. Reconnect to continue.".into());
            }
        }
    }

    fn stream(&mut self, job: &[u8], target: Point) -> Result<Point> {
        let mut lines = job.split_inclusive(|v| *v == b'\n');
        let total = lines.clone().count();
        self.shared.update(|s| {
            s.sent = 0;
            s.acknowledged = 0;
            s.total = total;
            s.transition(Phase::Streaming, "Sending program…");
        });
        let mut pending = None;
        let mut phase = Phase::Streaming;
        let mut last_poll = Instant::now();
        let mut last_report = last_poll;
        let mut last_progress = last_poll;
        let mut poll_outstanding = None;
        let mut resume_requested = None;
        loop {
            self.check_stop()?;
            if let Ok(command) = self.rx.try_recv() {
                match (phase, command) {
                    (Phase::Streaming, Command::Pause) => {
                        self.write(b"!")?;
                        phase = Phase::Pausing;
                        last_progress = Instant::now();
                        last_poll -= STATUS_INTERVAL;
                    }
                    (Phase::Paused, Command::Resume) => {
                        // Leave any earlier poll marked as ordinary status.
                        resume_requested = Some(Instant::now());
                        last_poll -= STATUS_INTERVAL;
                    }
                    _ => return Err("Stale controller command.".into()),
                }
            }

            if phase == Phase::Streaming && pending.is_none() && self.partial.is_empty() {
                if let Some(line) = lines.next() {
                    self.write(line)?;
                    pending = Some(line);
                    self.shared.update(|s| s.sent += 1);
                } else if poll_outstanding.is_none() {
                    // Require a new poll issued *after* the final ack. An
                    // earlier idle report may have described a gap in motion.
                    phase = Phase::Draining;
                    self.shared
                        .update(|s| s.transition(phase, "Waiting for confirmed idle…"));
                    last_poll -= STATUS_INTERVAL;
                }
            }

            if poll_outstanding.is_none()
                && last_poll.elapsed() >= STATUS_INTERVAL
                && self.partial.is_empty()
            {
                self.write(b"?")?;
                last_poll = Instant::now();
                poll_outstanding = Some(if resume_requested.is_some() {
                    Poll::VerifyResume
                } else {
                    Poll::Status
                });
            }
            if last_report.elapsed() > PROBE_TIMEOUT {
                return Err("Lost controller status.".into());
            }
            if phase == Phase::Pausing && last_progress.elapsed() > PROBE_TIMEOUT {
                return Err("Hold not confirmed.".into());
            }
            if resume_requested.is_some_and(|t| t.elapsed() > PROBE_TIMEOUT) {
                return Err("No fresh hold and override confirmation for resume.".into());
            }
            if phase != Phase::Paused && last_progress.elapsed() > Duration::from_secs(120) {
                return Err("Timed out waiting for job progress.".into());
            }
            let mut finished = None;
            for line in self.read()? {
                if finished.is_some() {
                    return Err("Unexpected data after final idle.".into());
                }
                if line.starts_with('<') {
                    let report = Report::parse(&line)?;
                    self.position(&report);
                    last_report = Instant::now();
                    let poll = poll_outstanding.take();
                    match (phase, report.state) {
                        (Phase::Pausing, "Hold:0") => {
                            phase = Phase::Paused;
                            self.shared.update(|s| {
                                s.transition(
                                    phase,
                                    "Hold confirmed. Check the machine before resuming.",
                                )
                            });
                        }
                        (Phase::Paused, "Hold:0")
                            if matches!(poll, Some(Poll::VerifyResume))
                                && report.neutral_overrides =>
                        {
                            self.write(b"~")?;
                            phase = Phase::Streaming;
                            last_progress = Instant::now();
                            resume_requested = None;
                            self.shared.update(|s| s.transition(phase, "Resuming…"));
                        }
                        (Phase::Pausing, _) | (Phase::Paused, "Hold:0") => {}
                        (Phase::Paused, _) | (_, "Hold:0" | "Hold:1") => {
                            return Err("Unexpected controller hold state.".into());
                        }
                        (Phase::Draining, "Idle") if poll.is_some() => {
                            let (x, y) = report.position;
                            if (x - target.0).hypot(y - target.1) > 0.1 {
                                return Err("Final position differs from the program.".into());
                            }
                            finished = Some(report.position);
                        }
                        _ => {}
                    }
                } else if line == "ok" && pending.take().is_some() {
                    self.shared.update(|s| s.acknowledged += 1);
                    last_progress = Instant::now();
                } else if pending.is_some_and(|p| p.strip_suffix(b"\n") == Some(line.as_bytes()))
                    || line == "?"
                    || (line == "[MSG:Pgm End]" && pending == Some(&b"M2\n"[..]))
                {
                    // Exact echo or expected program-end message, not an acknowledgement.
                } else {
                    return Err(format!("Unexpected job reply. {line}"));
                }
            }
            if let Some(position) = finished {
                if !self.partial.is_empty() {
                    return Err("Trailing data after idle.".into());
                }
                return Ok(position);
            }
        }
    }
}

pub fn run<T: Read + Write>(
    io: T,
    shared: &Shared,
    rx: Receiver<Command>,
    simulated: bool,
) -> Result<()> {
    let mut link = Link {
        io,
        shared,
        rx,
        partial: vec![],
    };
    if !simulated {
        // USB serial open can reset a board. Record any startup messages
        // before sending a single status byte. A later reset is a fault.
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(1200) {
            for line in link.read()? {
                link.record(&line);
                if line.starts_with("ALARM")
                    || line.starts_with("ERROR")
                    || line.starts_with("error:")
                {
                    return Err(line);
                }
            }
        }
        if !link.partial.is_empty() {
            return Err("Incomplete controller greeting.".into());
        }
    }
    let (records, mut pos) = link.probe(true)?;
    let profile = match Profile::parse(&records) {
        Ok(p) => p,
        Err(error) => {
            shared.update(|s| s.transition(Phase::Diagnostics, format!("Read only. {error}")));
            return Ok(());
        }
    };
    let mut qualified = simulated;
    shared.update(|s| {
        if simulated {
            s.transition(Phase::Ready, "Simulator ready. No hardware connected.");
        } else {
            s.transition(
                Phase::Diagnostics,
                if cfg!(feature = "motion") {
                    "Read only. Operator qualification required."
                } else {
                    "Read only. Hardware motion is disabled in this build."
                },
            );
            s.can_qualify = cfg!(feature = "motion");
        }
    });

    loop {
        let command = link.next_command(pos)?;
        // Neither a matching banner nor diagnostic data alone grants motion.
        if !simulated && !cfg!(feature = "motion") {
            return Err("Hardware motion disabled.".into());
        }
        let bytes = match command {
            Command::Qualify if !qualified => None,
            Command::Start(bytes) if qualified => Some(bytes),
            Command::Jog(dx, dy) if qualified => Some(program::jog(pos, dx, dy)?),
            _ => return Err("No active qualification for this operation.".into()),
        };
        let target = bytes
            .as_ref()
            .map(|b| program::check(b, profile.max_rate()))
            .transpose()?;
        let (latest, current) = link.probe(false)?;
        if Profile::parse(&latest)? != profile || current != pos {
            return Err(
                "Controller settings, identity or position changed. Reconnect and review.".into(),
            );
        }
        if let (Some(bytes), Some(target)) = (bytes, target) {
            pos = link.stream(&bytes, target).map_err(|error| {
                // Best effort only, never retried. This abort path is reached
                // exclusively inside a qualified job or in the simulator.
                let _ = link.io.write(b"\x18");
                format!("{error} Motion unknown. Check the machine immediately.")
            })?;
            shared.update(|s| {
                s.transition(
                    Phase::Complete,
                    if simulated {
                        "Simulation complete."
                    } else {
                        "Program complete. Idle verified."
                    },
                )
            });
        } else {
            qualified = true;
            shared.update(|s| {
                s.transition(
                    Phase::Ready,
                    "Operator qualified this connection. Confirm each job.",
                )
            });
        }
    }
}
