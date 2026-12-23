use cameo_laser::{Geometry, ImageMode, Mode, Operation, Path, Plan, Profile, plan};

fn operation(geometry: Geometry<'_>) -> Operation<'_> {
    let mode = if matches!(geometry, Geometry::Image { .. }) {
        Mode::Image
    } else {
        Mode::Fill
    };
    Operation {
        id: 1,
        mode,
        geometry: vec![geometry],
        passes: 1,
        power: 80.,
        speed: 600.,
        air: false,
        interval: 1.,
        threshold: 128,
        image: ImageMode::Threshold,
    }
}

fn paths(x: f64, y: f64, w: f64, h: f64) -> Path {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]
}

fn marks(job: &Plan) -> Vec<(f64, f64, f64, u16)> {
    job.moves
        .iter()
        .filter(|m| m.power != 0)
        .map(|m| {
            assert_eq!(m.from.1, m.to.1);
            assert!(m.to.0 > m.from.0 && !m.rapid);
            (m.from.1, m.from.0, m.to.0, m.power)
        })
        .collect()
}

#[test]
fn fill_holes_preserve_blank_motion_and_overlaps_expose_once() {
    let mut fill = operation(Geometry::Paths(vec![
        paths(20., 10., 10., 4.),
        paths(22., 11., 6., 2.),
    ]));
    fill.geometry
        .push(Geometry::Paths(vec![paths(25., 10., 7., 3.)]));
    let job = plan(&Profile::FalconA1, &[fill]).unwrap();
    assert_eq!(
        marks(&job),
        [
            (10.5, 20., 32., 800),
            (11.5, 20., 22., 800),
            (11.5, 25., 32., 800),
            (12.5, 20., 22., 800),
            (12.5, 25., 32., 800),
            (13.5, 20., 30., 800),
        ]
    );
    assert_eq!(job.burn_bounds, ((20., 10.5), (32., 13.5)));
    assert_eq!(job.bounds, ((18.9, 10.5), (33.1, 13.5)));
    assert!(job.gcode().contains("G1 X25.000 Y293.500 F600.000 S0\n"));
    assert!(job.frame_gcode().contains("G0 X33.100 Y294.500 S0"));
    assert!(job.moves.iter().filter(|m| m.rapid).all(|m| m.power == 0));
}

#[test]
fn open_fill_and_overscan_overflow_are_blocked_even_when_art_fits() {
    let p = Profile::default();
    for shape in [
        paths(1., 10., 5., 3.),
        paths(375., 10., 5., 3.),
        paths(10., 304., 3., 1.1),
        vec![(30., 40.), (30., 50.), (45., 50.), (45., 40.)],
    ] {
        assert!(plan(&p, &[operation(Geometry::Paths(vec![shape]))]).is_err());
    }
    let mut small = operation(Geometry::Paths(vec![paths(2., 2., 5., 3.)]));
    assert!(plan(&p, std::slice::from_ref(&small)).is_ok());
    small.speed = 6000.;
    assert!(plan(&p, &[small]).unwrap_err().contains("overscan"));
}

#[test]
fn image_runs_are_coalesced_and_alpha_is_composited_over_white() {
    let px = [
        0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 128, 255, 255, 255, 255,
    ];
    let mut op = operation(Geometry::Image {
        rgba: &px,
        width: 5,
        height: 1,
        origin: (20., 10.),
        x_axis: (5., 0.),
        y_axis: (0., 1.),
    });
    op.threshold = 100;
    let p = Profile::default();
    assert_eq!(
        marks(&plan(&p, std::slice::from_ref(&op)).unwrap()),
        [(10.5, 20., 22., 800)]
    );
    op.image = ImageMode::Grayscale;
    assert_eq!(
        marks(&plan(&p, &[op]).unwrap()),
        [(10.5, 20., 22., 800), (10.5, 23., 24., 402)]
    );
}

#[test]
fn rotation_and_mirroring_are_resolved_in_bed_space() {
    let pix = [0, 0, 0, 255, 255, 255, 255, 255];
    for (x_axis, y_axis, expected) in [
        ((0., 2.), (-1., 0.), (10.5, 19., 20., 800)),
        ((-2., 0.), (0., 1.), (10.5, 19., 20., 800)),
        ((0., -2.), (1., 0.), (9.5, 20., 21., 800)),
    ] {
        let op = operation(Geometry::Image {
            rgba: &pix,
            width: 2,
            height: 1,
            origin: (20., 10.),
            x_axis,
            y_axis,
        });
        assert_eq!(
            marks(&plan(&Profile::default(), &[op]).unwrap()),
            [expected]
        );
    }
}

#[test]
fn deterministic_dither_resets_between_passes_and_precedes_cut() {
    let pixels = [128, 128, 128, 255];
    let mut op = operation(Geometry::Image {
        rgba: &pixels,
        width: 1,
        height: 1,
        origin: (22., 22.),
        x_axis: (8., 0.),
        y_axis: (0., 5.),
    });
    op.image = ImageMode::Dither;
    op.passes = 2;
    let mut cut = operation(Geometry::Paths(vec![paths(20., 20., 12., 10.)]));
    cut.mode = Mode::Cut;
    cut.id = 2;
    let job = plan(&Profile::default(), &[cut, op]).unwrap();
    assert!(job.moves.iter().rev().take(5).all(|m| m.op == 2));
    let runs = |pass| {
        job.moves
            .iter()
            .filter(|m| m.op == 1 && m.pass == pass && m.power > 0)
            .map(|m| (m.from, m.to, m.power))
            .collect::<Vec<_>>()
    };
    assert!(runs(1).len() > 5);
    assert_eq!(runs(1), runs(2));
}

#[test]
fn invalid_images_and_empty_marks_do_not_fall_back_to_tracing() {
    let p = Profile::default();
    for (pixels, w, dx, spacing) in [
        ([255; 4], 1, 1., 1.),
        ([0, 0, 0, 255], u32::MAX, 1., 1.),
        ([0, 0, 0, 255], 1, 0., 1.),
        ([0, 0, 0, 255], 1, f64::NAN, 1.),
        ([0, 0, 0, 255], 1, 1., 0.),
        ([0, 0, 0, 255], 1, 1., f64::NAN),
    ] {
        let mut op = operation(Geometry::Image {
            rgba: &pixels,
            width: w,
            height: w,
            origin: (5., 10.),
            x_axis: (dx, 0.),
            y_axis: (0., 1.),
        });
        op.interval = spacing;
        assert!(plan(&p, &[op]).is_err());
    }
}
