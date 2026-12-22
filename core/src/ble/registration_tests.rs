//! Exercise the real job runner at the BLE write/notification boundary.
//! No Bluetooth adapter, motion or tool is involved.

use super::*;
use job::Settings;

#[derive(Clone, Copy)]
enum Reply {
    Read,
    Missing,
    Idle,
    Cancel,
    WrongModel,
    AlreadyPaused,
    MalformedHolder,
    BadMat,
    MalformedMat,
    SimulatedLongMat,
    UnloadedAfterScan,
}

fn layout() -> Registration {
    Registration::new(Mat::M12x12, (15.875, 15.875), (194.125, 281.125), 20., 0.5).unwrap()
}

fn fixture(mode: Reply) -> (Cutter, tokio::task::JoinHandle<Vec<String>>) {
    let (tx, mut writes) = mpsc::unbounded_channel::<Vec<u8>>();
    let (reply, replies) = mpsc::unbounded_channel();
    let (motion, status) = watch::channel(None);
    let cancel = Cancel::default();
    let cutter = Cutter { transport: Transport::Simulated(tx), cancel: cancel.clone(), replies, status, verbose: false };
    let recorder = tokio::spawn(async move {
        let mut log = Vec::new();
        let mut scanned = false;
        while let Some(bytes) = writes.recv().await {
            if bytes == Esc::Status.bytes() {
                log.push("status".into());
                let unloaded = scanned && matches!(mode, Reply::UnloadedAfterScan);
                reply.send(vec![if unloaded { b'2' } else if matches!(mode, Reply::AlreadyPaused) { b'3' } else { b'0' }, ETX]).unwrap();
            } else if bytes == Esc::Tool.bytes() {
                log.push("tool".into());
                let tools = if matches!(mode, Reply::MalformedHolder) { b" ?, 2\x03" } else { b" 2, 0\x03" };
                reply.send(tools.to_vec()).unwrap();
            } else if bytes == Esc::Stop.bytes() {
                log.push("stop".into());
            } else {
                assert_eq!(bytes.last(), Some(&ETX));
                let commands = std::str::from_utf8(&bytes).unwrap();
                for cmd in commands.split_terminator(ETX as char) {
                    protocol::check_command(cmd).unwrap();
                    log.push(cmd.to_owned());
                    match cmd {
                        "FG" => {
                            let model = if matches!(mode, Reply::WrongModel) { "CAMEO 4" } else { "CAMEO 5 ALPHA V1.02" };
                            reply.send(format!("{model}    \x03").into_bytes()).unwrap();
                        }
                        "U" => {
                            let units = match mode {
                                Reply::BadMat => "10,10",
                                Reply::MalformedMat => "6100,?,6100",
                                Reply::SimulatedLongMat => "12200,6100",
                                _ => "6100,6100",
                            };
                            reply.send(format!("{units}\x03").into_bytes()).unwrap();
                        }
                        _ if cmd.starts_with("TB124,") => {
                            assert!(!scanned, "only one search per job");
                            scanned = true;
                            motion.send(Some(Status::Busy)).unwrap();
                            motion.send(Some(Status::Ready)).unwrap();
                            match mode {
                                Reply::Missing => reply.send(b"    1\x03".to_vec()).unwrap(),
                                Reply::Idle => reply.send(b"0\x03".to_vec()).unwrap(),
                                Reply::Cancel => cancel.store(true, Ordering::SeqCst),
                                _ => {
                                    reply.send(b"   ".to_vec()).unwrap();
                                    tokio::task::yield_now().await;
                                    reply.send(b" 0\x03".to_vec()).unwrap();
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        log
    });
    (cutter, recorder)
}

async fn run(mode: Reply, marked: bool) -> (Result<()>, Vec<String>, Vec<Progress>) {
    let (mut cutter, recorder) = fixture(mode);
    let settings = Settings { mat: Mat::M12x12, speed: 5, force: 5, depth: 1, accel: 3, offset: 18, overlap: 0. };
    let paths = vec![vec![(55.875, 65.875), (85.875, 65.875)]; 2];
    let j = if marked {
        job::build_registered(&settings, &paths, layout())
    } else {
        job::build(&settings, &paths)
    }.unwrap();
    let mut events = Vec::new();
    let r = timeout(Duration::from_secs(3), cutter.run_job(&j, settings.mat, &mut |p| events.push(p))).await.unwrap();
    drop(cutter);
    (r, recorder.await.unwrap(), events)
}

#[tokio::test]
async fn successful_search_gates_both_passes_and_keeps_registered_origin() {
    let (result, log, events) = run(Reply::Read, true).await;
    result.unwrap();
    let scan = log.iter().position(|s| s == "TB124,5305,3565,118,118").unwrap();
    assert!(log[..scan].contains(&"TF1,1".into()));
    assert!(!log[..scan].iter().any(|c| c.starts_with(['M','D'])));
    assert_eq!(log[scan + 1..scan + 6], ["status", "M1000,800", "D1000,1400", "M1000,800", "D1000,1400"]);
    assert!(matches!(events.as_slice(), [Progress::ReadingMarks, Progress::MarksRead, Progress::Batch { .. }]));
}

#[tokio::test]
async fn failed_scan_stop_or_lost_mat_never_starts_a_path() {
    for reason in [Reply::Missing, Reply::Idle, Reply::Cancel, Reply::UnloadedAfterScan, Reply::BadMat, Reply::MalformedMat, Reply::WrongModel] {
        let (result, log, events) = run(reason, true).await;
        assert!(result.is_err());
        assert!(!events.iter().any(|e| matches!(e, Progress::MarksRead | Progress::Batch { .. })));
        assert!(!log.iter().any(|c| c.starts_with(['M','D'])));
        if matches!(reason, Reply::BadMat | Reply::MalformedMat | Reply::WrongModel) {
            assert!(!log.iter().any(|c| c.starts_with("TB124")));
        } else {
            assert_eq!(log.iter().filter(|c| *c == "stop").count(), 2);
        }
    }
}

#[tokio::test]
async fn mat_report_returns_the_raw_replies_without_motion_or_tool_setup() {
    let (mut cutter, recorder) = fixture(Reply::SimulatedLongMat);
    let report = cutter.report_mat(Mat::M12x24).await.unwrap();
    assert_eq!(report.model, "CAMEO 5 ALPHA V1.02");
    assert_eq!(report.holders, b" 2, 0\x03");
    assert_eq!(report.units, b"12200,6100\x03");
    assert_eq!(Mat::M12x24.expected_u(), None);
    drop(cutter);
    assert_eq!(recorder.await.unwrap(), ["status", "FG", "tool", "status", "TG2", "FN0", "TB50,0", "status", "U"]);
}

#[tokio::test]
async fn mat_report_leaves_busy_and_other_models_unconfigured() {
    for (mode, expected) in [(Reply::AlreadyPaused, &["status"][..]), (Reply::WrongModel, &["status", "FG"][..])] {
        let (mut cutter, recorder) = fixture(mode);
        assert!(cutter.report_mat(Mat::M12x24).await.is_err());
        drop(cutter);
        assert_eq!(recorder.await.unwrap(), expected);
    }
}

#[tokio::test]
async fn scan_only_sends_neither_tool_setup_nor_paths() {
    let (mut cutter, recorder) = fixture(Reply::Read);
    cutter.read_marks(layout()).await.unwrap();
    drop(cutter);
    let log = recorder.await.unwrap();
    assert!(log.iter().any(|c| c.starts_with("TB124,")));
    assert!(!log.iter().any(|c| c.starts_with(['M','D','J','!']) || c.starts_with("TF") || c.starts_with("FX")));
}

#[tokio::test]
async fn unmarked_jobs_do_not_scan() {
    let (result, log, _) = run(Reply::Missing, false).await;
    result.unwrap();
    assert!(!log.iter().any(|c| c.starts_with("TB124,")));
    assert!(log.contains(&"M1318,1118".into()));
}

#[tokio::test]
async fn no_acknowledgment_or_invalid_frame_cannot_count_as_success() {
    let cancel = AtomicBool::new(false);
    for packet in [b"  ".as_slice(), b" 0\x03", b"    0\x030\x03", b"    10\x03"] {
        let (tx, mut rx) = mpsc::unbounded_channel();
        tx.send(packet.to_vec()).unwrap();
        assert!(registration_reply(&mut rx, &cancel, Duration::from_millis(15)).await.is_err());
    }
    let (_, mut disconnected) = mpsc::unbounded_channel();
    assert!(registration_reply(&mut disconnected, &cancel, Duration::from_secs(1)).await.is_err());
}

#[tokio::test]
async fn two_cutters_keep_their_replies_cancellation_and_motion_separate() {
    let ((cancelled, first, _), (completed, second, _)) =
        tokio::join!(run(Reply::Cancel, true), run(Reply::Read, true));
    assert!(cancelled.unwrap_err().is::<Cancelled>());
    assert_eq!(first.iter().filter(|s| *s == "stop").count(), 2);
    assert!(!first.iter().any(|s| s.starts_with(['M', 'D'])));
    completed.unwrap();
    assert!(!second.iter().any(|s| s == "stop"));
    assert_eq!(second.iter().filter(|s| *s == "D1000,1400").count(), 2);
}

#[tokio::test]
async fn a_new_cut_will_not_wait_on_an_earlier_pause_or_skip_a_damaged_holder_field() {
    for mode in [Reply::AlreadyPaused, Reply::MalformedHolder] {
        let (result, log, _) = timeout(Duration::from_secs(2), run(mode, false)).await.unwrap();
        assert!(result.is_err());
        assert!(log.iter().all(|command| command == "status" || command == "tool"));
    }
}
