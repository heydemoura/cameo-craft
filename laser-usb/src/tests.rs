use super::*;
use crate::profile::{Profile, Report};
use crate::simulator::Simulator;
use std::io::{self, Read, Write};
use std::thread::sleep;
use std::time::Instant;

const JOB: &str = "M5\nG21\nG90\nG94\nG54\nM4 S0\nM8\nG0 X3.000 Y5.000 S0\nG1 X7.000 Y5.000 F400.000 S100\nM5 S0\nM9\nG90\nM2\n";

fn wait(s: &Session, desired: Phase) -> Status {
    let until = Instant::now() + Duration::from_secs(6);
    loop {
        let status = s.status();
        if status.phase == desired {
            return status;
        }
        assert!(
            Instant::now() < until && status.phase != Phase::Fault,
            "waiting for {desired:?}, got {status:?}"
        );
        sleep(Duration::from_millis(5));
    }
}

#[test]
fn job_must_match_the_reviewed_dialect_before_any_write() {
    assert_eq!(program::check(JOB.as_bytes(), 400.), Ok((7., 5.)));
    assert!(program::check(JOB.as_bytes(), 399.).is_err());
    for (old, new) in [
        ("X7.000", "X3.000"),
        ("S100", "S1001"),
        ("S100", "S100!"),
        ("X7.000", "X381.001"),
        ("M8", "M3"),
        ("M8", "$X"),
        ("M8", "M8\nG91"),
        ("M4 S0", "M4 S10"),
        ("M5 S0", "M5 S1"),
        ("F400.000", "FNaN"),
        ("M2\n", ""),
        ("X3.000", "X-2.000"),
        ("Y5.000 S0", "Y5.000 S1"),
    ] {
        assert!(
            program::check(JOB.replace(old, new).as_bytes(), 12000.).is_err(),
            "{new}"
        );
    }
    assert!(program::jog((0., 0.), -1., 0.).is_err());
}

#[test]
fn reject_ambiguous_profile_and_invalid_vendor_values() {
    let mut sim = Simulator::default();
    let mut lines = vec![];
    for query in [b"$I\n", b"$$\n", b"$G\n", b"$#\n"] {
        sim.write_all(query).unwrap();
        let mut buf = [0; 512];
        let mut res = vec![];
        while let Ok(n) = sim.read(&mut buf) {
            res.extend_from_slice(&buf[..n]);
        }
        lines.extend(
            String::from_utf8(res)
                .unwrap()
                .lines()
                .filter(|s| *s != "ok")
                .map(str::to_owned),
        );
    }
    assert_eq!(Profile::parse(&lines).unwrap().max_rate(), 12000.);
    let report = lines.join("\n");
    for (key, invalid) in [
        ("$13=0", "$13=1"),
        ("S0", "S0 S100"),
        ("CV40", "OTHER"),
        ("1.1f", "1.0f"),
        ("G54:0", "G54:-nan"),
        ("G92:0", "G92:10"),
        ("$165=1", "$165=0"),
        ("$32=1", "$32=0"),
        ("$31=0", "$31=1"),
        ("$30=1000", "$30=255"),
        ("$130=381", "$130=400"),
        ("G90", "G91"),
        ("M5", "M3"),
        ("S0", "S99"),
        ("$165=1", "$165=1\n$165=1"),
        ("$121=500", "$121=499"),
    ] {
        assert!(
            Profile::parse(
                &report
                    .replace(key, invalid)
                    .lines()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            )
            .is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn require_safe_status_and_reject_unsafe_hold() {
    for reply in [
        "<Door:0|MPos:0,0,0|FS:0,0>",
        "<Idle|MPos:0,0,0|FS:0,1>",
        "<Idle|MPos:NaN,0,0|FS:0,0>",
        "<Idle|MPos:0,0,0|FS:0,0|WCO:0,1,0>",
        "<Hold:0|MPos:0,0,0|FS:1,0>",
        "<Idle|MPos:0,0,0|FS:0,0|Ov:100,100,150>",
        "<Idle|MPos:0,0,0|FS:0,0|Ov:100,100,100|Ov:100,100,100>",
        "<Idle|MPos:0,0,0|FS:0,0|Pn:D>",
        "<Idle|MPos:0,0,0>",
        "<Idle|FS:0,0>",
        "ALARM:2",
    ] {
        assert!(Report::parse(reply).is_err(), "{reply}");
    }
}

#[test]
fn simulate_pause_resume_drain_and_jog() {
    let s = Session::simulator();
    assert!(wait(&s, Phase::Ready).simulated);
    assert!(s.pause().is_err());
    assert!(s.jog(11., 0.).is_err());
    s.start(JOB.as_bytes().to_vec()).unwrap();
    assert!(s.start(JOB.as_bytes().to_vec()).is_err());
    wait(&s, Phase::Streaming);
    s.pause().unwrap();
    let n = wait(&s, Phase::Paused).sent;
    sleep(Duration::from_millis(300));
    assert_eq!(s.status().sent, n);
    s.resume().unwrap();
    let done = wait(&s, Phase::Complete);
    assert_eq!(
        (done.sent, done.acknowledged),
        (JOB.lines().count(), JOB.lines().count())
    );
    assert_eq!(done.position, Some((7., 5.)));
    s.jog(0., 1.).unwrap();
    assert_eq!(wait(&s, Phase::Complete).position, Some((7., 6.)));
}

type Log = Arc<Mutex<Vec<Vec<u8>>>>;
#[derive(Default)]
struct Monitor {
    sim: Simulator,
    log: Log,
    failure: &'static str,
    inject: Option<&'static [u8]>,
    end: bool,
    probes: usize,
    hold_polls: Option<usize>,
    delay_hold: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

impl Write for Monitor {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.log.lock().unwrap().push(b.to_vec());
        if b == b"$#\n" {
            self.probes += 1;
            if self.probes > 1 && self.failure == "offset" {
                self.inject = Some(b"[G54:1,0,0]\n[G92:0,0,0]\n[TLO:0]\nok\n");
                return Ok(b.len());
            }
        }
        if b == b"?" && self.probes == 2 {
            match self.failure {
                "late-ov" | "missing-ov" => {
                    if self.failure == "late-ov" {
                        self.failure = "";
                    }
                    self.inject = Some(b"<Idle|MPos:0,0,0|FS:0,0>\n");
                    return Ok(b.len());
                }
                "unsafe-ov" => {
                    self.inject = Some(b"<Idle|MPos:0,0,0|FS:0,0|Ov:110,100,100>\n");
                    return Ok(b.len());
                }
                _ => {}
            }
        }
        if b == b"!" && self.delay_hold.is_some() {
            self.hold_polls = Some(0);
        }
        if b == b"?"
            && let Some(count) = self.hold_polls.as_mut()
        {
            *count += 1;
            if *count == 3 {
                self.inject = Some(b"<Door:0|MPos:0,0,0|FS:0,0>\n");
                return Ok(b.len());
            }
        }
        if b == b"M5\n" {
            match self.failure {
                "short" => return Ok(1),
                "alarm" => self.inject = Some(b"ALARM:1\r\n"),
                "reset" => self.inject = Some(b"Grbl 1.1f\r\n"),
                "duplicate" => self.inject = Some(b"ok\nok\n"),
                "unplug" => self.inject = Some(b""),
                "status" => self.inject = Some(b"<Run|MPos:0,0,0|FS:0,0>\nerror:2\n"),
                _ => {}
            }
        }
        if b == b"M2\n" {
            self.end = true;
        }
        if self.end && b == b"?" && self.failure == "drain" {
            self.inject = Some(b"<Idle|MPos:0,0,0|FS:0,0>\n");
        }
        self.sim.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Read for Monitor {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if self.hold_polls == Some(2)
            && let Some((waiting, release)) = self.delay_hold.take()
        {
            waiting.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(2)).unwrap();
            // Let the worker process Resume before receiving the old Hold:0.
            return Err(io::ErrorKind::TimedOut.into());
        }
        if let Some(fake) = self.inject.take() {
            b[..fake.len()].copy_from_slice(fake);
            return Ok(fake.len());
        }
        self.sim.read(b)
    }
}
fn monitored(sim: bool, failure: &'static str) -> (Session, Log) {
    let port = Monitor {
        failure,
        ..Default::default()
    };
    let log = port.log.clone();
    (Session::spawn(sim, move || Ok(port)).unwrap(), log)
}

#[test]
fn dispatch_waits_for_explicit_neutral_overrides() {
    let (s, log) = monitored(true, "late-ov");
    wait(&s, Phase::Ready);
    s.start(JOB.as_bytes().to_vec()).unwrap();
    wait(&s, Phase::Complete);
    let sent = log.lock().unwrap();
    let first = sent.iter().position(|v| v == b"M5\n").unwrap();
    assert_eq!(&sent[first - 3..first], [b"$#\n".as_slice(), b"?", b"?"]);
}

#[test]
fn missing_overrides_expire_without_reusing_an_earlier_neutral_report() {
    let (s, log) = monitored(true, "missing-ov");
    wait(&s, Phase::Ready);
    s.start(JOB.as_bytes().to_vec()).unwrap();
    let fault = wait(&s, Phase::Fault);
    assert!(fault.message.contains("Ov:100,100,100"));
    let sent = log.lock().unwrap();
    assert!(sent.iter().all(|v| matches!(v[0], b'?' | b'$')));
    assert!((2..=16).contains(&sent.iter().rev().take_while(|v| *v == b"?").count()));
}

#[cfg(feature = "motion")]
#[test]
fn qualification_rechecks_overrides() {
    let (s, log) = monitored(false, "unsafe-ov");
    assert!(wait(&s, Phase::Diagnostics).can_qualify);
    s.qualify().unwrap();
    assert!(wait(&s, Phase::Fault).message.contains("Ov:110,100,100"));
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .all(|v| matches!(v[0], b'?' | b'$'))
    );
}

#[test]
fn resume_ignores_hold_from_a_poll_sent_before_the_request() {
    let (waiting, pending) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let port = Monitor {
        delay_hold: Some((waiting, gate)),
        ..Default::default()
    };
    let log = port.log.clone();
    let s = Session::spawn(true, move || Ok(port)).unwrap();
    wait(&s, Phase::Ready);
    s.start(JOB.as_bytes().to_vec()).unwrap();
    wait(&s, Phase::Streaming);
    s.pause().unwrap();
    wait(&s, Phase::Paused);
    pending.recv_timeout(Duration::from_secs(3)).unwrap();
    s.resume().unwrap();
    release.send(()).unwrap();
    assert!(wait(&s, Phase::Fault).message.contains("Door"));
    let sent = log.lock().unwrap();
    assert!(!sent.iter().any(|v| v == b"~"));
    assert_eq!(sent.last().unwrap(), b"\x18");
}

#[test]
fn real_path_needs_build_feature_and_positive_qualification() {
    let (s, log) = monitored(false, "");
    let diagnostics = wait(&s, Phase::Diagnostics);
    assert!(!diagnostics.simulated);
    assert!(!diagnostics.details.join("").contains("sim-device"));
    assert_eq!(diagnostics.can_qualify, cfg!(feature = "motion"));
    assert!(s.start(JOB.as_bytes().to_vec()).is_err());
    assert!(s.jog(1., 0.).is_err());
    assert_eq!(
        *log.lock().unwrap(),
        ["?", "$I\n", "$$\n", "$G\n", "$#\n", "?"].map(str::as_bytes)
    );
    if cfg!(feature = "motion") {
        s.qualify().unwrap();
        wait(&s, Phase::Ready);
        s.start(JOB.as_bytes().to_vec()).unwrap();
        wait(&s, Phase::Complete);
        let sent = log.lock().unwrap();
        assert_eq!(sent.last().unwrap(), b"?");
        let bytes = sent
            .iter()
            .filter(|b| !matches!(b[0], b'$' | b'?'))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(bytes, JOB.as_bytes());
    } else {
        assert!(s.qualify().is_err());
    }
}

#[test]
fn failures_abort_without_retry_or_resume() {
    for fail in [
        "short",
        "alarm",
        "reset",
        "duplicate",
        "unplug",
        "status",
        "drain",
    ] {
        let (s, log) = monitored(true, fail);
        wait(&s, Phase::Ready);
        s.start(JOB.as_bytes().to_vec()).unwrap();
        let fault = wait(&s, Phase::Fault);
        assert_eq!(
            fault.sent,
            match fail {
                "short" => 0,
                "drain" => JOB.lines().count(),
                _ => 1,
            }
        );
        assert!(s.resume().is_err() && s.start(JOB.as_bytes().to_vec()).is_err());
        let sent = log.lock().unwrap();
        assert_eq!(sent.iter().filter(|v| *v == b"M5\n").count(), 1);
        assert_eq!(sent.last().unwrap(), b"\x18");
    }
}

#[test]
fn explicit_stop_interrupts_only_the_owning_session() {
    let (s, log) = monitored(true, "");
    let other = Session::simulator();
    wait(&s, Phase::Ready);
    s.start(JOB.as_bytes().to_vec()).unwrap();
    wait(&s, Phase::Streaming);
    s.stop().unwrap();
    assert_eq!(s.status().phase, Phase::Stopped);
    assert!(s.resume().is_err());
    wait(&other, Phase::Ready);
    let limit = Instant::now() + Duration::from_secs(1);
    while !log.lock().unwrap().iter().any(|v| v == b"\x18") {
        assert!(Instant::now() < limit);
        sleep(Duration::from_millis(5));
    }
}

#[test]
fn preflight_rejects_changed_offsets_before_sending_any_motion() {
    let (s, log) = monitored(true, "offset");
    wait(&s, Phase::Ready);
    s.start(JOB.as_bytes().to_vec()).unwrap();
    let fault = wait(&s, Phase::Fault);
    assert!(fault.message.contains("G54"));
    assert!(
        !log.lock()
            .unwrap()
            .iter()
            .any(|v| v == b"M5\n" || v == b"\x18")
    );
}

#[test]
fn exclusive_open_failure_is_terminal() {
    let s = Session::spawn::<Simulator, _>(false, || Err("Port is in use.".into())).unwrap();
    let fault = wait(&s, Phase::Fault);
    assert_eq!(fault.message, "Port is in use.");
    assert!(!fault.can_qualify);
    assert!(s.qualify().is_err() && s.start(JOB.as_bytes().to_vec()).is_err());
}
