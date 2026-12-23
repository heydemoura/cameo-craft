use super::*;
use crate::job::Mat;
use std::collections::VecDeque;
use std::sync::Mutex;

fn settings() -> Settings {
    Settings {
        mat: Mat::M12x12,
        speed: 5,
        force: 10,
        accel: 3,
        offset: 18,
        depth: 1,
        overlap: 0.,
    }
}

fn line() -> [Contour; 1] {
    [vec![(1., 2.), (3., 4.)]]
}

#[test]
fn golden_square_matches_flatcraft_gpgl_section_9() {
    // Explicit tail so the reference shape has its one-sided overcut.
    let square = vec![
        (10., 10.),
        (20., 10.),
        (20., 20.),
        (10., 20.),
        (10., 10.),
        (10.5, 10.),
    ];
    let packets = build(&settings(), &[square]).unwrap();
    let expected = b"\x1b\x04!5\x03FX10\x03FC18\x03FY1\x03FN0\x03TB50,0\x03\\0,0\x03Z6096,6096\x03L0\x03FE0,0\x03FF0,0,0\x03M200,200\x03D200,400,400,400,400,200,200,200,200,210\x03H\x03";
    assert_eq!(packets, [expected.as_slice()]);
}

#[test]
fn manual_settings_overlap_and_long_mat() {
    let mut s = Settings {
        mat: Mat::M12x24,
        speed: 10,
        force: 33,
        offset: 0,
        overlap: 1.,
        ..settings()
    };
    let paths = [vec![
        (10., 500.),
        (20., 500.),
        (20., 510.),
        (10., 510.),
        (10., 500.),
    ]];
    let packets = build(&s, &paths).unwrap();
    let job = String::from_utf8(packets.concat()).unwrap();
    assert!(job.starts_with("\x1b\x04!10\x03FX33\x03FC0\x03"));
    assert!(job.contains("Z12192,6096\x03"));
    assert!(job.contains("M10020,200\x03"));
    assert!(job.ends_with("10000,220\x03H\x03"));
    s.depth = 9;
    s.accel = 8;
    assert_eq!(build(&s, &paths).unwrap(), packets);
    s.mat = Mat::M12x12;
    assert!(build(&s, &paths).is_err());
}

#[test]
fn refuses_invalid_settings_and_outside_or_degenerate_paths() {
    for s in [
        Settings {
            speed: 0,
            ..settings()
        },
        Settings {
            speed: 11,
            ..settings()
        },
        Settings {
            force: 0,
            ..settings()
        },
        Settings {
            force: 34,
            ..settings()
        },
        Settings {
            offset: 100,
            ..settings()
        },
        Settings {
            overlap: f64::NAN,
            ..settings()
        },
        Settings {
            overlap: -0.1,
            ..settings()
        },
    ] {
        assert!(build(&s, &line()).is_err());
    }
    for point in [
        (0., f64::NAN),
        (f64::INFINITY, 0.),
        (-0.001, 0.),
        (0., 303.301),
        (0., 0.01),
    ] {
        assert!(build(&settings(), &[vec![(0., 0.), point]]).is_err());
    }
    assert!(build(&settings(), &[]).is_err());
}

type Writes = Arc<Mutex<Vec<Vec<u8>>>>;

#[derive(Default)]
struct Script {
    reads: VecDeque<Option<&'static [u8]>>,
    writes: Writes,
    short_write: Option<usize>,
    cancel_on_last_read: Option<Arc<AtomicBool>>,
}

impl Wire for Script {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        let mut writes = self.writes.lock().unwrap();
        writes.push(bytes.to_vec());
        if self.short_write == Some(writes.len()) {
            Ok(bytes.len() - 1)
        } else {
            Ok(bytes.len())
        }
    }
    fn read(&mut self, _: Duration) -> Result<Option<Vec<u8>>> {
        let reply = self.reads.pop_front().expect("unexpected USB read").map(<[u8]>::to_vec);
        if self.reads.is_empty() {
            if let Some(cancel) = &self.cancel_on_last_read {
                cancel.store(true, Ordering::SeqCst);
            }
        }
        Ok(reply)
    }
}

fn connected(statuses: &[&'static [u8]], short_write: Option<usize>) -> (Cutter, Writes) {
    let mut script = Script {
        short_write,
        ..Script::default()
    };
    // A stale ready, then a split model reply.
    script.reads.extend([
        Some(&b"0\x03"[..]),
        None,
        Some(b"CAMEO 2 V"),
        Some(b"1.60    \x03"),
    ]);
    for &status in statuses {
        script.reads.extend([None, Some(status)]);
    }
    let writes = script.writes.clone();
    let c = Cutter::identify(Box::new(script)).unwrap();
    assert_eq!(c.model(), "CAMEO 2 V1.60");
    (c, writes)
}

#[test]
fn rejects_unrelated_identification_and_non_status_replies() {
    for reply in [
        b"CAMEO".as_slice(),
        b"CAMEO 20",
        b"CAMEO 2 PLUS",
        b"CAMEO 2 V1.",
        b"CAMEO 5 ALPHA",
    ] {
        assert!(gpgl::model(reply).is_err());
    }
    for reply in [
        b"1\x03".as_slice(),
        b"2\x03",
        b"3\x03",
        b"4\x03",
        b"5\x03",
        b"    0\x03",
        b"00\x03",
        b"0\x030\x03",
    ] {
        let (mut c, writes) = connected(&[reply], None);
        assert!(c.run_job(&settings(), &line(), |_, _| panic!()).is_err());
        assert_eq!(*writes.lock().unwrap(), [b"FG\x03".as_slice(), b"\x1b\x05"]);
    }
}

fn large_job() -> [Contour; 1] {
    [(0..1000).map(|i| (100. + i as f64 * 0.1, 600.)).collect()]
}

#[test]
fn bounded_whole_commands_no_mid_stream_polls_and_wait_for_ready() {
    let s = Settings {
        mat: Mat::M12x24,
        ..settings()
    };
    let (mut cutter, writes) = connected(&[b"0\x03", b"1\x03", b"0\x03"], None);
    let packets = build(&s, &large_job()).unwrap();
    assert!(packets.len() > 10);
    for (i, p) in packets.iter().enumerate() {
        assert!(p.len() <= 256);
        assert_eq!(p.last(), Some(&ETX));
        if i != 0 {
            assert!(matches!(p[0], b'M' | b'D' | b'H'));
        }
    }
    let mut done = 0;
    cutter
        .run_job(&s, &large_job(), |n, total| {
            assert_eq!(total, packets.len());
            done += 1;
            assert_eq!(n, done);
        })
        .unwrap();
    assert_eq!(done, packets.len());
    let sent = writes.lock().unwrap();
    assert_eq!(&sent[2..2 + done], packets);
    assert_eq!(&sent[2 + done..], [gpgl::STATUS, gpgl::STATUS]);
}

#[test]
fn partial_writes_never_retry_home_or_poll() {
    for index in [2, 3, 4] {
        let (mut cutter, writes) = connected(&[b"0\x03"], Some(index));
        let s = Settings {
            mat: Mat::M12x24,
            ..settings()
        };
        let err = cutter.run_job(&s, &large_job(), |_, _| {}).unwrap_err();
        assert!(err.to_string().contains("power cycle"));
        assert!(cutter.status().is_err());
        assert!(cutter.run_job(&s, &large_job(), |_, _| panic!()).is_err());
        let log = writes.lock().unwrap();
        assert_eq!(log.len(), index);
        assert!(!log.last().unwrap().ends_with(b"H\x03"));
    }
}

#[test]
fn touchscreen_pause_or_cancellation_cannot_confirm_success() {
    for event in [b"3\x03", b"4\x03"] {
        let (mut cutter, writes) = connected(&[b"0\x03", event, b"0\x03"], None);
        assert!(cutter.run_job(&settings(), &line(), |_, _| {}).is_err());
        assert!(cutter.status().is_err());
        assert_eq!(writes.lock().unwrap().len(), 4);
    }
}

#[test]
fn cancelling_one_usb_cutter_does_not_touch_its_neighbour() {
    let (mut first, first_writes) = connected(&[b"0\x03"], None);
    let (mut other, others) = connected(&[b"0\x03", b"0\x03"], None);
    let cancel = first.cancel.clone();
    let s = Settings {
        mat: Mat::M12x24,
        ..settings()
    };
    let err = first
        .run_job(&s, &large_job(), |_, _| {
            cancel.store(true, Ordering::SeqCst)
        })
        .unwrap_err();
    assert!(err.is::<Cancelled>() && err.to_string().contains("power cycle"));
    assert!(first.status().is_err());
    assert_eq!(first_writes.lock().unwrap().len(), 3);
    assert_eq!(others.lock().unwrap().len(), 1);
    other.run_job(&settings(), &line(), |_, _| {}).unwrap();
    assert!(others.lock().unwrap()[2].ends_with(b"H\x03"));
}


#[test]
fn stop_during_final_status_read_keeps_the_connection_closed_to_further_jobs() {
    let cancel = Arc::new(AtomicBool::new(false));
    let script = Script {
        reads: [None, Some(&b"CAMEO 2 V1.60\x03"[..]), None, Some(b"0\x03"), None, Some(b"0\x03")].into(),
        cancel_on_last_read: Some(cancel.clone()),
        ..Script::default()
    };
    let writes = script.writes.clone();
    let mut cutter = Cutter::identify(Box::new(script)).unwrap();
    cutter.cancel = cancel;
    let error = cutter.run_job(&settings(), &line(), |_, _| {}).unwrap_err();
    assert!(error.is::<Cancelled>());
    assert!(cutter.status().is_err());
    assert!(cutter.run_job(&settings(), &line(), |_, _| panic!()).is_err());
    assert_eq!(writes.lock().unwrap().len(), 4);
}
