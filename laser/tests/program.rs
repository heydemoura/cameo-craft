//! Independent offline checks on the actual ASCII commands. Never imported
//! by the app. The decoder accepts only the subset in the two reference jobs.
use cameo_laser::{Geometry, ImageMode, Mode, Operation, Path, Point, Profile, plan};

fn op(id: u64, mode: Mode, paths: Vec<Path>) -> Operation<'static> {
    Operation {
        id,
        mode,
        speed: 1234.5,
        power: 31.5,
        passes: 1,
        air: mode == Mode::Cut,
        interval: 0.1,
        image: ImageMode::Threshold,
        threshold: 127,
        geometry: vec![Geometry::Paths(paths)],
    }
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> Path {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]
}

#[derive(Clone, Copy, Default)]
struct Motion {
    pos: Point,
    feed: f64,
    s: f64,
    rapid: bool,
    air: bool,
    armed: bool,
    relative: bool,
}

fn decode(text: &str) -> Vec<Motion> {
    let mut state = Motion::default();
    let mut events = vec![];
    for line in text.lines() {
        let mut rest = line.split(';').next().unwrap().trim();
        let mut moved = false;
        while !rest.is_empty() {
            let key = rest.as_bytes()[0];
            rest = &rest[1..];
            let end = rest
                .find(|c: char| c.is_ascii_alphabetic() || c.is_whitespace())
                .unwrap_or(rest.len());
            let number = rest[..end].parse::<f64>().unwrap();
            rest = rest[end..].trim_start();
            match (key, number) {
                (b'G', 0.) => state.rapid = true,
                (b'G', 1.) => state.rapid = false,
                (b'G', 90.) => state.relative = false,
                (b'G', 91.) => state.relative = true,
                (b'G', 17. | 21. | 40. | 54. | 94.) | (b'M', 2.) => {}
                (b'M', 4.) => state.armed = true,
                (b'M', 5.) => state.armed = false,
                (b'M', 8.) => state.air = true,
                (b'M', 9.) => state.air = false,
                (b'S', v) => state.s = v,
                (b'F', v) => state.feed = v,
                (b'X' | b'Y', v) => {
                    moved = true;
                    let coord = if key == b'X' {
                        &mut state.pos.0
                    } else {
                        &mut state.pos.1
                    };
                    *coord = if state.relative { *coord + v } else { v };
                }
                _ => panic!("Unexpected word on {line}"),
            }
        }
        if moved {
            events.push(state);
        }
    }
    assert!(!state.armed && !state.relative && !state.air && state.s == 0.);
    events
}

#[test]
fn key_tag_scores_then_finishes_each_inner_cut_before_releasing_stock() {
    let mut border = op(1, Mode::Cut, vec![rect(20., 25., 40., 24.)]);
    border.passes = 2;
    let mut hole = op(2, Mode::Cut, vec![rect(23., 35., 4., 4.)]);
    hole.passes = 2;
    let label = op(
        3,
        Mode::Score,
        vec![vec![(32., 31.), (32., 42.), (48., 42.)]],
    );
    let ops = [border, hole, label];
    let job = plan(&Profile::FalconA1, &ops).unwrap();
    assert_eq!(
        job.moves
            .iter()
            .filter(|m| m.rapid)
            .map(|m| (m.op, m.pass))
            .collect::<Vec<_>>(),
        [(3, 1), (2, 1), (2, 2), (1, 1), (1, 2)]
    );
    assert_eq!(job.burn_bounds, ((20., 25.), (60., 49.)));
    let text = job.gcode();
    assert_eq!(text, plan(&Profile::FalconA1, &ops).unwrap().gcode());
    assert!(text.starts_with("M5\nG21\nG90\nG94\nG54\nM4 S0\nM9\nG0 X32.000 Y274.000 S0\n"));
    assert!(text.ends_with("M5 S0\nM9\nG90\nM2\n"));
    assert!(text.is_ascii() && !text.contains(['$', '\r']) && text.lines().all(|l| l.len() < 64));
    let actual = decode(&text);
    assert_eq!(actual.len(), job.moves.len());
    for (cmd, m) in actual.iter().zip(&job.moves) {
        assert!(cmd.armed);
        assert_eq!(cmd.pos, (m.to.0, 305. - m.to.1));
        assert_eq!(
            (cmd.air, cmd.rapid, cmd.s),
            (m.air, m.rapid, if m.rapid { 0. } else { 315. })
        );
        if !cmd.rapid {
            assert_eq!(cmd.feed, m.speed);
        }
    }
    let frame = job.frame_gcode();
    let states = decode(&frame);
    assert!(
        states
            .iter()
            .all(|s| !s.armed && !s.air && s.s == 0. && s.rapid)
    );
    assert_eq!(
        states.iter().map(|s| s.pos).collect::<Vec<_>>(),
        [
            (20., 280.),
            (60., 280.),
            (60., 256.),
            (20., 256.),
            (20., 280.)
        ]
    );
}

#[test]
fn disallows_invalid_settings_unreachable_moves_and_empty_jobs() {
    let p = Profile::default();
    assert!(plan(&p, &[]).is_err());
    let line = op(1, Mode::Score, vec![vec![(0., 0.), (381., 305.)]]);
    assert!(plan(&p, std::slice::from_ref(&line)).is_ok());
    for v in [0., f64::NAN, f64::INFINITY, -1., 12_001.] {
        assert!(
            plan(
                &p,
                &[Operation {
                    speed: v,
                    ..line.clone()
                }]
            )
            .is_err()
        );
        assert!(
            plan(
                &p,
                &[Operation {
                    power: v,
                    ..line.clone()
                }]
            )
            .is_err()
        );
    }
    for (x, y) in [
        (0., 305.0001),
        (-0.0001, 0.),
        (381.01, 1.),
        (0., f64::NAN),
        (f64::INFINITY, 1.),
        (0.0001, 0.),
    ] {
        assert!(plan(&p, &[op(1, Mode::Score, vec![vec![(0., 0.), (x, y)]])]).is_err());
    }
    assert!(
        plan(
            &p,
            &[Operation {
                passes: 0,
                ..line.clone()
            }]
        )
        .is_err()
    );
    assert!(
        plan(
            &p,
            &[Operation {
                passes: 21,
                ..line.clone()
            }]
        )
        .is_err()
    );
    assert!(
        plan(
            &p,
            &[Operation {
                mode: Mode::Cut,
                ..line.clone()
            }]
        )
        .is_err()
    );
    assert!(plan(&p, &[line.clone(), line]).is_err());
}

#[test]
fn rejects_reversed_duplicate_edges_and_ambiguous_cuts() {
    let p = Profile::default();
    let a = op(1, Mode::Score, vec![vec![(9., 1.), (1., 1.)]]);
    let b = op(2, Mode::Score, vec![vec![(1., 1.), (9.0001, 1.)]]);
    assert!(plan(&p, &[a, b]).unwrap_err().contains("Duplicate"));
    for paths in [
        vec![vec![(0., 0.), (4., 4.), (0., 4.), (4., 0.), (0., 0.)]],
        vec![rect(1., 1., 5., 5.), rect(5., 2., 5., 5.)],
        vec![rect(1., 1., 5., 5.), rect(6., 6., 2., 2.)],
        vec![vec![(0., 0.), (5., 0.), (2., 0.), (2., 5.), (0., 0.)]],
    ] {
        assert!(plan(&p, &[op(1, Mode::Cut, paths)]).is_err());
    }
}

#[test]
fn decoder_tracks_relative_rows_modal_values_and_air_transition() {
    let decoded = decode(
        "G90\nM4\nG0X10Y20\nG91\nG1X3F1000S400\nG1Y0.1S0\nG1X-3S400\nG90\nM8\nG0X12Y14\nG1X20S700F200\nM9\nG1S0\nM5\nM2\n",
    );
    assert_eq!(decoded[3].pos, (10., 20.1));
    assert_eq!(decoded[3].feed, 1000.);
    assert!(decoded[4].rapid && decoded[4].air);
    assert_eq!(decoded[5].pos, (20., 14.));
}

// Optional reproducibility check with Creality's published Falcon A1 files.
// Set A1_SAMPLES to the folder containing the two originals. No machine IO.
#[test]
fn check_vendor_files_when_supplied() {
    let Some(dir) = std::env::var_os("A1_SAMPLES") else {
        return;
    };
    let read = |file: &str| {
        decode(&std::fs::read_to_string(std::path::Path::new(&dir).join(file)).unwrap())
    };
    let eagle = read("eagle_cut_for_10w.gcode");
    assert_eq!(eagle.iter().filter(|m| !m.rapid).count(), 8654);
    let cura = read("cura_engrave_&_cut_for_10w.gcode");
    assert_eq!(
        cura.iter().filter(|m| m.relative && m.s == 400.).count(),
        14097
    );
    assert_eq!(
        cura.iter().filter(|m| m.relative && m.s == 0.).count(),
        14097
    );
    assert_eq!(
        cura.iter()
            .filter(|m| !m.rapid && !m.relative && m.air)
            .count(),
        511
    );
}
