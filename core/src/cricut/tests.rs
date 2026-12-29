use super::*;
use crate::job::Mat;
use std::sync::Mutex;

const FAST: Pace = Pace {
    reply: Duration::from_millis(60),
    poll: Duration::from_millis(1),
    go: Duration::from_millis(80),
    idle: Duration::from_millis(400),
};

fn machine(change: impl FnOnce(&mut sim::State)) -> (sim::Machine, Arc<Mutex<sim::State>>) {
    let machine = sim::Machine::default();
    let state = machine.state.clone();
    let mut s = state.lock().unwrap();
    s.go_after = 2;
    s.busy = Duration::from_millis(15);
    change(&mut s);
    drop(s);
    (machine, state)
}

fn connect(change: impl FnOnce(&mut sim::State)) -> (Cutter, Arc<Mutex<sim::State>>) {
    let (machine, state) = machine(change);
    let cutter = Cutter::start(Box::new(machine), Some(&sim::KEY), FAST).unwrap();
    state.lock().unwrap().commands.clear();
    (cutter, state)
}

fn pen() -> Options {
    Options { mat: Mat::M12x12, tool: Tool::Pen, force: 12, overlap: 0.0 }
}

fn line(points: usize) -> Vec<Contour> {
    vec![(0..points).map(|i| (i as f64 * 0.5, 10.0)).collect()]
}

fn ops(state: &Mutex<sim::State>) -> Vec<u8> {
    state.lock().unwrap().commands.iter().map(|c| c[0]).filter(|op| !matches!(op, 0x60 | 0x73)).collect()
}

#[test]
fn a_whole_job_runs_after_go_and_waits_for_the_machine() {
    let (mut cutter, state) = connect(|_| {});
    assert!(cutter.can_cut());
    let mut steps = vec![];
    cutter.run_job(&pen(), &line(30), |s| steps.push(s)).unwrap();
    assert_eq!(ops(&state), [0x71, 0x71, 0x30, 0x31, 0x21, 0x43, 0x43, 0x43, 0x22]);
    assert_eq!(steps.first(), Some(&Step::WaitingForGo));
    assert_eq!(steps.last(), Some(&Step::Finishing));
    assert_eq!(cutter.status().unwrap(), Status::Ready);
}

#[test]
fn without_a_key_it_reads_the_status_and_cannot_draw() {
    let (machine, state) = machine(|s| s.mat = false);
    let mut cutter = Cutter::start(Box::new(machine), None, FAST).unwrap();
    assert_eq!(cutter.status().unwrap(), Status::NoMat);
    assert!(!cutter.can_cut());
    assert!(cutter.run_job(&pen(), &line(3), |_| {}).is_err());
    assert_eq!(ops(&state), [0xe5, 0xcf, 0x0a]);
}

#[test]
fn connecting_sends_nothing_that_moves() {
    let (machine, state) = machine(|s| s.bad_keys = 2);
    Cutter::start(Box::new(machine), Some(&sim::KEY), FAST).unwrap();
    assert_eq!(ops(&state), [0xe5, 0xcf, 0x0a, 0xcf, 0xc7, 0xcf, 0xc7, 0xcf, 0xc7], "asks again after a bad session key");
}

#[test]
fn a_wrong_key_and_a_silent_machine_say_different_things() {
    let wrong = Key::new([1; 32]);
    let error = Cutter::start(Box::new(machine(|_| {}).0), Some(&wrong), FAST).err().unwrap().to_string();
    assert!(error.contains("didn't accept this key"), "{error}");
    for key in [None, Some(&sim::KEY)] {
        let error = Cutter::start(Box::new(machine(|s| s.mute = true).0), key, FAST).err().unwrap();
        assert!(error.to_string().contains("Close Design Space"), "{error}");
    }
}

#[test]
fn a_full_queue_is_retried_without_losing_or_repeating_a_path() {
    let (mut cutter, state) = connect(|s| s.full = 3);
    cutter.run_job(&pen(), &line(20), |_| {}).unwrap();
    let mut frames: Vec<_> = state.lock().unwrap().commands.iter().filter(|c| c[0] == 0x43).cloned().collect();
    assert_eq!(frames.len(), 5);
    frames.dedup();
    assert_eq!(frames.len(), 2);
}

#[test]
fn refused_settings_never_reach_the_drawing_commands() {
    for op in [0x30, 0x31, 0x21] {
        let (mut cutter, state) = connect(|s| s.refuse = Some(op));
        let error = cutter.run_job(&pen(), &line(3), |_| {}).unwrap_err();
        assert!(error.to_string().contains("Nothing was cut"));
        assert!(!ops(&state).contains(&0x43));
        assert_eq!(ops(&state).last(), Some(&0x68));
    }
}

#[test]
fn nothing_moves_without_go_a_mat_or_after_cancelling() {
    let (mut cutter, state) = connect(|s| s.go_after = 10_000);
    assert!(cutter.run_job(&pen(), &line(3), |_| {}).unwrap_err().to_string().contains("Nobody pressed Go"));
    assert_eq!(ops(&state), [0x71]);

    cutter.cancel.store(true, Ordering::SeqCst);
    assert!(cutter.run_job(&pen(), &line(3), |_| {}).unwrap_err().is::<Cancelled>());
    assert!(!ops(&state).contains(&0x30));

    let (mut cutter, state) = connect(|s| s.mat = false);
    assert!(cutter.run_job(&pen(), &line(3), |_| {}).unwrap_err().to_string().contains("Load the mat"));
    assert!(ops(&state).is_empty());
}

#[test]
fn stopping_mid_cut_sends_abort_and_no_more_paths() {
    let (mut cutter, state) = connect(|_| {});
    let cancel = cutter.cancel.clone();
    let error = cutter.run_job(&pen(), &line(200), |s| {
        if matches!(s, Step::Sent { done: 5, .. }) { cancel.store(true, Ordering::SeqCst); }
    }).unwrap_err();
    assert!(error.is::<Cancelled>() && error.to_string().contains("power button"));
    assert_eq!(ops(&state)[2..], [0x30, 0x31, 0x21, 0x43, 0x43, 0x68]);
}

#[test]
fn only_makers_are_offered() {
    for yes in ["Cricut Maker 3", "CRICUT MAKER", "Cricut-1A2B"] { assert!(is_maker(yes), "{yes}"); }
    for no in ["", "Cricut Joy", "Cricut Explore 3", "Cricut EasyPress 3", "CAMEO 5 Alpha", "Maker"] { assert!(!is_maker(no), "{no}"); }
}
