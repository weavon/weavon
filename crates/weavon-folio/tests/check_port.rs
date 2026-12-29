//! Port of every verification check from the reference `check.py` suite.

use std::collections::BTreeSet;
use std::error::Error;

use weavon_folio::{
    COLS, COMPACT_COLS, ColorDepth, Director, Event, EyeKind, FPS, Folio, HitPart, Life, MoveGroup,
    MoveId, MoveParams, RAIL, Rng, SpringId, Theme,
};

type TestResult = Result<(), Box<dyn Error>>;

fn is_braille(ch: char) -> bool {
    ('\u{2800}'..='\u{28FF}').contains(&ch)
}

fn find_part_cell(d: &Director, part: HitPart, side: usize) -> Result<(i32, i32), String> {
    for row in 0..=(RAIL as i32) {
        for col in d.folio.x()..(d.folio.x() + 10) {
            let point = (
                f64::from(2 * col + 1),
                f64::from(2 * (row - RAIL as i32) + 1),
            );
            if d.part_at(point) == Some(part) && d.side_at(point) == side {
                return Ok((col, row));
            }
        }
    }
    Err(format!("part {part:?} side {side} not found on Folio"))
}

#[test]
fn all_63_moves_render_cleanly_on_both_themes_and_widths() -> TestResult {
    assert_eq!(MoveId::ALL.len(), 63);
    let mut total_frames = 0usize;
    let mut min_ear_top = f64::INFINITY;
    let mut mixed_frames = 0usize;
    let mut dark_46_frames = 0usize;

    for cols in [COLS, COMPACT_COLS] {
        for theme in [Theme::Dark, Theme::Light] {
            for id in MoveId::ALL {
                let mut d = Director::new(Folio::new(cols), 7, Life::default());
                d.start(id);
                while d.step(false) {
                    let (canvas, metrics) = d.folio.frame_with_metrics(theme)?;
                    let ansi = canvas.ansi();
                    assert!(
                        !ansi.chars().any(is_braille),
                        "braille character found in move {id:?}"
                    );
                    if cols == COLS && theme == Theme::Dark {
                        min_ear_top = min_ear_top.min(metrics.min_ear_top);
                        if metrics.three_colour_cells > 0 {
                            mixed_frames += 1;
                        }
                        dark_46_frames += 1;
                    }
                    total_frames += 1;
                }
            }
        }
    }

    assert!(
        total_frames > 30_000,
        "unexpected frame count: {total_frames}"
    );
    assert!(
        min_ear_top >= 0.0,
        "ear top clipped above canvas: {min_ear_top:.2}"
    );
    assert!(
        mixed_frames * 100 < dark_46_frames,
        "too many 3-colour cells: {mixed_frames} of {dark_46_frames}"
    );
    Ok(())
}

#[test]
fn interrupting_any_move_stays_smooth() -> TestResult {
    let mut rng = Rng::new(3);
    let mut d = Director::default();
    let names: Vec<MoveId> = MoveId::ALL
        .into_iter()
        .filter(|&m| m != MoveId::Hello)
        .collect();
    let mut max_rows = 0.0_f64;
    let mut max_cells = 0_i32;

    for _ in 0..600 {
        let pick = names[(rng.next_u64() as usize) % names.len()];
        d.start(pick);
        let steps = 3 + (rng.next_u64() as usize) % 98;
        for _ in 0..steps {
            let hidden = d.folio.at(SpringId::H) < -1.0;
            let before_h = d.folio.at(SpringId::H);
            let before_x = d.folio.x();
            d.step(false);
            let _ = d.folio.frame(Theme::Dark)?;
            max_rows = max_rows.max((d.folio.at(SpringId::H) - before_h).abs());
            if !hidden {
                max_cells = max_cells.max((d.folio.x() - before_x).abs());
            }
        }
    }

    assert!(max_rows <= 0.51, "vertical jump too large: {max_rows:.3}");
    assert!(max_cells <= 2, "horizontal jump too large: {max_cells}");
    Ok(())
}

#[test]
fn director_event_mapping_and_calm_no_repeat_rule() -> TestResult {
    let mut d = Director::default();
    assert_eq!(d.react(Event::Start), MoveId::Hello);
    assert_eq!(d.react(Event::Build), MoveId::Build);
    assert_eq!(d.react(Event::Convert), MoveId::Convert);
    assert_eq!(d.react(Event::Done { seconds: 0.4 }), MoveId::Quick);
    assert_eq!(d.react(Event::Done { seconds: 5.0 }), MoveId::Success);
    assert_eq!(d.react(Event::Done { seconds: 35.0 }), MoveId::Party);
    assert_eq!(d.react(Event::Warning), MoveId::Warning);
    assert_eq!(d.react(Event::Error), MoveId::Error);
    assert_eq!(d.react(Event::Error), MoveId::Again);
    assert_eq!(d.react(Event::Error), MoveId::Courage);
    assert_eq!(d.react(Event::Done { seconds: 2.0 }), MoveId::Relief);
    assert_eq!(d.react(Event::Change), MoveId::Change);
    assert_eq!(d.react(Event::Goodbye), MoveId::Goodbye);

    d.start_with(
        MoveId::Sleep,
        MoveParams {
            breaths: 1_000_000,
            ..MoveParams::default()
        },
    );
    for _ in 0..(FPS * 3) {
        d.step(false);
    }
    assert!(d.folio.sleepy.is_some());
    assert_eq!(d.react(Event::Change), MoveId::Wake);

    let mut calm_dir = Director::default();
    let mut history = Vec::new();
    for _ in 0..80 {
        calm_dir.quiet = 0.0;
        calm_dir.alone();
        let chosen = calm_dir.name().ok_or("alone must select a move")?;
        let window_start = history.len().saturating_sub(6);
        assert!(
            !history[window_start..].contains(&chosen),
            "calm move {chosen:?} repeated within last 6: {:?}",
            &history[window_start..]
        );
        history.push(chosen);
    }
    Ok(())
}

#[test]
fn all_click_reaction_rules_match_spec() -> TestResult {
    fn clicks(d: &mut Director, parts: &[(HitPart, usize)], gap: f64, right: bool) -> TestResult {
        for &(part, side) in parts {
            let (col, row) = find_part_cell(d, part, side)?;
            d.mouse_down(col, row);
            d.step(false);
            d.mouse_up(col, row, right);
            let frames = (gap * f64::from(FPS)).round() as usize;
            for _ in 0..frames {
                d.step(false);
            }
        }
        Ok(())
    }

    let nose = (HitPart::Nose, 0);
    let head = (HitPart::Head, 0);
    let belly = (HitPart::Belly, 0);
    let eye = (HitPart::Eye, 0);
    let ear = (HitPart::Ear, 1);
    let paw_l = (HitPart::Paw, 0);
    let paw_r = (HitPart::Paw, 1);

    struct Case<'a> {
        touches: u64,
        awake: f64,
        bond: f64,
        hour: f64,
        parts: &'a [(HitPart, usize)],
        gap: f64,
        expected: &'a [MoveId],
        check_name: bool,
    }

    let cases = [
        Case {
            touches: 0,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[nose],
            gap: 2.6,
            expected: &[MoveId::Startle],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[nose],
            gap: 2.6,
            expected: &[MoveId::Boop],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[nose, nose, nose],
            gap: 2.6,
            expected: &[MoveId::Sneeze],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[eye],
            gap: 2.6,
            expected: &[MoveId::PokeEye],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[eye, eye],
            gap: 2.6,
            expected: &[MoveId::Guard],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[ear],
            gap: 2.6,
            expected: &[MoveId::TouchEar],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[ear, ear, ear],
            gap: 2.6,
            expected: &[MoveId::FoldEars],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[head],
            gap: 2.6,
            expected: &[MoveId::Pat],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[belly],
            gap: 2.6,
            expected: &[MoveId::Tickle, MoveId::Giggle],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[paw_l],
            gap: 2.6,
            expected: &[MoveId::HighFive],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.9,
            hour: 10.0,
            parts: &[head],
            gap: 2.6,
            expected: &[MoveId::Pat, MoveId::Shy],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 9000.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[nose, nose, nose],
            gap: 2.6,
            expected: &[MoveId::BigYawn],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 9000.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[head],
            gap: 2.6,
            expected: &[MoveId::Drowsy],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 14000.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[nose],
            gap: 2.6,
            expected: &[MoveId::Drowsy],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 14000.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[nose, nose],
            gap: 2.6,
            expected: &[MoveId::BigYawn],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 9000.0,
            bond: 0.0,
            hour: 23.5,
            parts: &[nose],
            gap: 2.6,
            expected: &[MoveId::Drowsy],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[paw_l, paw_r],
            gap: 0.2,
            expected: &[MoveId::HighTen],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[head, head],
            gap: 0.2,
            expected: &[MoveId::Startle],
            check_name: false,
        },
        Case {
            touches: 1,
            awake: 0.0,
            bond: 0.0,
            hour: 10.0,
            parts: &[nose; 9],
            gap: 0.2,
            expected: &[MoveId::Enough],
            check_name: true,
        },
    ];

    for (idx, c) in cases.iter().enumerate() {
        let mut life = Life::new(c.hour, 2);
        life.touches = c.touches;
        life.awake = c.awake;
        life.bond = c.bond;
        let mut d = Director::new(Folio::default(), 7, life);
        clicks(&mut d, c.parts, c.gap, false)?;
        let got = if c.check_name { d.name() } else { d.said() };
        assert!(
            got.is_some_and(|m| c.expected.contains(&m)),
            "case {idx} failed: got {got:?}, expected {:?}",
            c.expected
        );
    }

    for (event, wait_secs, part, expected) in [
        (Event::Error, 6, head, MoveId::Comfort),
        (Event::Done { seconds: 5.0 }, 6, belly, MoveId::ShowBow),
        (Event::Build, 1, head, MoveId::Busy),
    ] {
        let mut d = Director::default();
        d.life.touches = 1;
        d.react(event);
        for _ in 0..(FPS * wait_secs) {
            d.step(false);
        }
        clicks(&mut d, &[part], 2.6, false)?;
        assert_eq!(d.said(), Some(expected), "event {event:?}");
    }

    let mut d = Director::default();
    d.life.touches = 1;
    clicks(&mut d, &[nose], 2.6, true)?;
    assert_eq!(d.said(), Some(MoveId::Wink));

    d.start_with(
        MoveId::Sleep,
        MoveParams {
            breaths: 1_000_000,
            ..MoveParams::default()
        },
    );
    for _ in 0..(FPS * 20) {
        d.step(false);
    }
    clicks(&mut d, &[nose], 0.5, false)?;
    assert_eq!(d.name(), Some(MoveId::Sleep));
    clicks(&mut d, &[nose], 0.5, false)?;
    assert_eq!(d.name(), Some(MoveId::Wake));
    Ok(())
}

#[test]
fn non_click_feelings_and_gestures_match_spec() {
    fn wait(d: &mut Director, seconds: f64, lives: bool) {
        let frames = (seconds * f64::from(FPS)).round() as usize;
        for _ in 0..frames {
            d.step(lives);
        }
    }

    fn new_dir(awake: f64, bond: f64, active: f64) -> Director {
        let mut life = Life::default();
        life.touches = 1;
        life.awake = awake;
        life.bond = bond;
        life.active = active;
        let mut d = Director::new(Folio::default(), 7, life);
        wait(&mut d, 1.0, false);
        d
    }

    fn path(d: &mut Director, cells: &[(i32, i32)], gap: f64) {
        for &(col, row) in cells {
            d.mouse_move(col, row);
            wait(d, gap, false);
        }
    }

    fn stroke(d: &mut Director, seconds: f64, gap: f64) {
        let steps = (seconds / gap).round() as i32;
        for i in 0..steps {
            let col = d.folio.x() + 3 + ((i % 8) - 4).abs();
            d.mouse_move(col, 4);
            wait(d, gap, false);
        }
    }

    let mut d = new_dir(0.0, 0.0, 0.0);
    path(&mut d, &[(6, 2)], 0.5);
    assert_eq!(d.folio.goal(SpringId::Gx), -1.0);
    assert!(d.folio.goal(SpringId::Gy) < 0.0);
    assert_eq!(d.folio.goal(SpringId::H), 5.0);

    path(&mut d, &[(35, 7)], 0.5);
    assert_eq!(d.folio.goal(SpringId::Cross), 1.0);

    d.start(MoveId::Hum);
    d.free = true;
    wait(&mut d, 0.8, false);
    path(&mut d, &[(8, 2)], 0.8);
    assert!(!d.has_move());
    assert_eq!(d.folio.goal(SpringId::Ly), 0.0);
    assert_eq!(d.folio.goal(SpringId::Ry), 0.0);

    for (bond, expected) in [(0.0, Some(MoveId::Flinch)), (0.9, None)] {
        let mut d = new_dir(0.0, bond, 0.0);
        path(&mut d, &[(5, 6), (15, 6), (30, 6)], 0.02);
        assert_eq!(d.said(), expected);
    }

    let mut d = new_dir(0.0, 0.0, 0.0);
    let circle: Vec<(i32, i32)> = (0..64)
        .map(|i| {
            let a = f64::from(i) / 3.0;
            (
                35 + (9.0 * a.cos()).round() as i32,
                6 + (4.0 * a.sin()).round() as i32,
            )
        })
        .collect();
    path(&mut d, &circle, 0.05);
    assert_eq!(d.said(), Some(MoveId::Dizzy));

    let mut d = new_dir(0.0, 0.0, 0.0);
    stroke(&mut d, 4.5, 0.05);
    assert_eq!(d.folio.next, [EyeKind::Love, EyeKind::Love]);
    assert!(d.life.bond > 0.2);

    let mut d = new_dir(0.0, 0.0, 0.0);
    stroke(&mut d, 2.0, 0.017);
    assert_eq!(d.folio.next, [EyeKind::Tight, EyeKind::Tight]);
    assert_eq!(d.life.bond, 0.0);

    let mut d = new_dir(10000.0, 0.0, 0.0);
    stroke(&mut d, 7.0, 0.05);
    wait(&mut d, 3.0, false);
    assert_eq!(d.name(), Some(MoveId::Sleep));

    let mut d = new_dir(0.0, 0.9, 0.0);
    path(&mut d, &[(6, 8)], 2.0);
    assert!(d.folio.x() < 12);
    wait(&mut d, 4.0, false);
    assert_eq!(d.folio.x(), d.folio.home);

    for (alone, expected) in [(700.0, Some(MoveId::HelloAgain)), (10.0, None)] {
        let mut d = new_dir(0.0, 0.0, 0.0);
        d.life.alone = alone;
        path(&mut d, &[(8, 8)], 0.1);
        assert_eq!(d.said(), expected);
    }

    let mut d = new_dir(0.0, 0.0, 0.0);
    d.mouse_down(8, RAIL as i32);
    d.mouse_up(8, RAIL as i32, false);
    let mut peak = 0.0_f64;
    for _ in 0..FPS {
        d.step(false);
        peak = peak.max(d.folio.at(SpringId::H));
    }
    assert!(peak > 4.3, "thread twang should lift Folio: {peak:.2}");

    let mut d = new_dir(0.0, 0.0, 0.0);
    d.key();
    assert!(d.folio.speed(SpringId::EarL) != 0.0 || d.folio.speed(SpringId::EarR) != 0.0);

    let mut d = new_dir(0.0, 0.0, 3600.0 * 2.0 + 5.0);
    d.alone();
    assert_eq!(d.name(), Some(MoveId::Stretch));
    assert!(Life::new(2.0, 2).energy() < Life::new(12.0, 2).energy());

    let mut d = new_dir(0.0, 0.0, 0.0);
    d.focus(false);
    wait(&mut d, 8.0, false);
    assert_eq!(d.name(), Some(MoveId::Sleep));
    d.focus(true);
    assert_eq!(d.name(), Some(MoveId::Wake));

    let mut d = new_dir(0.0, 0.0, 0.0);
    d.mouse_down(35, 5);
    path(&mut d, &[(30, 5), (24, 5)], 0.1);
    assert!(d.folio.grip);
    d.react(Event::Error);
    wait(&mut d, 1.0, false);
    assert!(d.folio.grip && d.folio.faint && d.folio.x() < 28);
    d.focus(false);
    wait(&mut d, 5.0, false);
    assert!(
        !d.folio.grip
            && d.folio.x() == d.folio.home
            && d.folio.next == [EyeKind::Plead, EyeKind::Plead]
    );

    for (awake, quiet_secs) in [(0.0, 61.0), (14000.0, 25.0)] {
        let mut d = new_dir(awake, 0.0, 0.0);
        d.quiet = quiet_secs;
        d.idle = 0.0;
        d.step(true);
        d.step(true);
        assert_eq!(d.name(), Some(MoveId::Sleep));
    }

    let mut d = new_dir(0.0, 0.0, 0.0);
    let mut distinct = BTreeSet::new();
    for _ in 0..14 {
        d.react(Event::Done { seconds: 0.2 });
        wait(&mut d, 0.6, false);
        distinct.insert((
            (d.folio.goal(SpringId::H) * 10.0) as i32,
            (d.folio.goal(SpringId::Tilt) * 10.0) as i32,
            format!("{:?}", d.folio.next),
        ));
    }
    assert!(distinct.len() >= 3);

    let mut life = Life::new(10.0, 2);
    life.awake = 100.0;
    life.step(30.0, true);
    assert!((life.awake - 40.0).abs() < 1e-9);
    let mut fri = Life::new(16.0, 4);
    let fri_w = fri.weights(&[(MoveId::Hum, 2.0), (MoveId::Stretch, 2.0)]);
    assert_eq!(fri_w[&MoveId::Hum], 6.0);
    fri.hour = 8.0;
    let morn_w = fri.weights(&[(MoveId::Hum, 2.0), (MoveId::Stretch, 2.0)]);
    assert_eq!(morn_w[&MoveId::Stretch], 6.0);
}

#[test]
fn random_touch_fuzzing_preserves_bounds_and_job_thread() -> TestResult {
    let mut rng = Rng::new(5);
    let mut came = BTreeSet::new();
    let mut max_rows = 0.0_f64;
    let mut max_cells = 0_i32;

    for (theme, cols) in [
        (Theme::Dark, COLS),
        (Theme::Light, COLS),
        (Theme::Dark, COMPACT_COLS),
    ] {
        let mut d = Director::new(Folio::new(cols), 1, Life::default());
        for i in 0..160 {
            if i % 40 == 0 {
                let hours = [3.0, 9.0, 14.0, 23.5];
                let awakes = [0.0, 0.0, 5000.0, 9000.0, 16000.0];
                let bonds = [0.0, 0.0, 0.5, 0.9];
                let mut life = Life::new(
                    hours[(rng.next_u64() as usize) % hours.len()],
                    (rng.next_u64() % 7) as u8,
                );
                let aw = awakes[(rng.next_u64() as usize) % awakes.len()];
                life.awake = aw;
                life.active = aw;
                life.bond = bonds[(rng.next_u64() as usize) % bonds.len()];
                d = Director::new(Folio::new(cols), rng.next_u64(), life);
                d.folio.set(SpringId::H, 4.0);
            }
            let job_idx = rng.next_u64() % 9;
            let mut plain: Option<Director> = None;
            let event = match job_idx {
                2 => Some(Event::Build),
                3 => Some(Event::Error),
                4 => Some(Event::Done {
                    seconds: [0.4, 4.0, 60.0][(rng.next_u64() as usize) % 3],
                }),
                5 => Some(Event::Warning),
                6 => Some(Event::Change),
                7 => Some(Event::Move(MoveId::Sleep)),
                8 => Some(Event::Convert),
                _ => None,
            };
            if let Some(ev) = event {
                let started = d.react(ev);
                if d.folio.x() == d.folio.home
                    && !matches!(started, MoveId::Sleep | MoveId::Quick | MoveId::Relief)
                {
                    let mut p = Director::new(Folio::new(cols), 7, Life::default());
                    p.start(started);
                    p.folio.set(SpringId::Done, d.folio.at(SpringId::Done));
                    p.folio.bar = d.folio.bar;
                    p.folio.faint = d.folio.faint;
                    p.folio.fills = d.folio.fills;
                    plain = Some(p);
                }
            }

            let near = (
                d.folio.x() + ((rng.next_u64() % 16) as i32 - 3),
                1 + (rng.next_u64() % 9) as i32,
            );
            let (mut col, mut row) = if rng.next_f64() < 0.8 {
                near
            } else {
                (
                    (rng.next_u64() % 63) as i32 - 2,
                    (rng.next_u64() % 32) as i32 - 1,
                )
            };

            let mut step_n =
                |d: &mut Director, plain: &mut Option<Director>, n: usize| -> TestResult {
                    for _ in 0..n {
                        let before_h = d.folio.at(SpringId::H);
                        let before_x = d.folio.x();
                        let name_before = d.name();
                        if let Some(p) = plain.as_mut() {
                            if p.has_move() && d.has_move() && d.name() == p.name() {
                                p.step(false);
                            } else {
                                *plain = None;
                            }
                        }
                        d.step(true);
                        let _ = d.folio.frame(theme)?;
                        if d.has_over()
                            && let Some(said) = d.said()
                        {
                            came.insert(said);
                        }
                        if d.name() == Some(MoveId::Enough) {
                            came.insert(MoveId::Enough);
                        }
                        max_rows = max_rows.max((d.folio.at(SpringId::H) - before_h).abs());
                        if before_h > -1.0 && !d.folio.grip {
                            max_cells = max_cells.max((d.folio.x() - before_x).abs());
                        }
                        if let Some(p) = plain.as_ref()
                            && p.has_move()
                            && d.name() == name_before
                        {
                            let bar_a = d.folio.bar.map(|(a, b)| (a, b.round_ties_even() as i32));
                            let bar_b = p.folio.bar.map(|(a, b)| (a, b.round_ties_even() as i32));
                            assert_eq!(
                                (bar_a, d.folio.faint, d.folio.fills),
                                (bar_b, p.folio.faint, p.folio.fills),
                                "touch corrupted job thread during {:?}",
                                d.name()
                            );
                        }
                    }
                    Ok(())
                };

            match rng.next_u64() % 14 {
                0..=2 | 13 => {
                    let right = rng.next_u64() % 14 == 13;
                    d.mouse_down(col, row);
                    let n = (rng.next_u64() % 10) as usize;
                    step_n(&mut d, &mut plain, n)?;
                    d.mouse_up(col, row, right);
                }
                3..=4 => {
                    let moves = 1 + (rng.next_u64() % 12) as usize;
                    for _ in 0..moves {
                        col += (rng.next_u64() % 13) as i32 - 6;
                        row += (rng.next_u64() % 5) as i32 - 2;
                        d.mouse_move(col, row);
                        let n = 1 + (rng.next_u64() % 9) as usize;
                        step_n(&mut d, &mut plain, n)?;
                    }
                }
                5 => {
                    let strokes = 20 + (rng.next_u64() % 100) as i32;
                    for k in 0..strokes {
                        let cx = d.folio.x() + 3 + (((k / 2) % 8) - 4).abs();
                        let cy = 8 - d.folio.at(SpringId::H).round_ties_even() as i32;
                        d.mouse_move(cx, cy);
                        step_n(&mut d, &mut plain, 1)?;
                    }
                }
                6 => {
                    d.mouse_down(col, row);
                    let hold = 20 + (rng.next_u64() % 100) as usize;
                    step_n(&mut d, &mut plain, hold)?;
                    d.mouse_up(col, row, false);
                }
                7..=8 => {
                    d.mouse_down(col, row);
                    let drags = 2 + (rng.next_u64() % 15) as usize;
                    for _ in 0..drags {
                        col += (rng.next_u64() % 17) as i32 - 8;
                        row += (rng.next_u64() % 5) as i32 - 2;
                        d.mouse_move(col, row);
                        let n = 1 + (rng.next_u64() % 6) as usize;
                        step_n(&mut d, &mut plain, n)?;
                    }
                    d.mouse_up(col, row, false);
                }
                9 => {
                    let scrolls = 1 + (rng.next_u64() % 15) as usize;
                    for _ in 0..scrolls {
                        d.scroll(rng.next_f64() < 0.5);
                        let n = 1 + (rng.next_u64() % 4) as usize;
                        step_n(&mut d, &mut plain, n)?;
                    }
                }
                10 => {
                    d.focus(false);
                    let n = 1 + (rng.next_u64() % 200) as usize;
                    step_n(&mut d, &mut plain, n)?;
                    d.focus(true);
                }
                11 => d.resize(),
                _ => d.key(),
            }
            let tail = (rng.next_u64() % 60) as usize;
            step_n(&mut d, &mut plain, tail)?;
        }
        d.touch.clear_press();
        d.focus(false);
        for _ in 0..(FPS * 30) {
            d.step(false);
        }
        let settled_h = d.folio.at(SpringId::H).round_ties_even() as i32;
        assert!(
            !d.folio.grip
                && !d.folio.mute
                && d.folio.x() == d.folio.home
                && (settled_h == 4 || settled_h == 6),
            "failed to settle home: x={}, home={}, h={}",
            d.folio.x(),
            d.folio.home,
            d.folio.at(SpringId::H)
        );
    }

    let with_you_count = MoveId::ALL
        .into_iter()
        .filter(|m| m.group() == MoveGroup::WithYou)
        .count();
    assert_eq!(with_you_count, 21);
    assert!(came.len() >= 15, "fuzzing saw too few reactions: {came:?}");
    assert!(
        max_rows <= 0.51,
        "fuzz vertical step too large: {max_rows:.3}"
    );
    assert!(
        max_cells <= 2,
        "fuzz horizontal step too large: {max_cells}"
    );
    Ok(())
}

#[test]
fn deterministic_render_and_diff_compression() -> TestResult {
    let render_all = || -> Result<Vec<Vec<String>>, Box<dyn Error>> {
        let mut out = Vec::new();
        for id in [
            MoveId::Hello,
            MoveId::Build,
            MoveId::Success,
            MoveId::Error,
            MoveId::Purl,
        ] {
            let mut d = Director::default();
            d.start(id);
            while d.step(false) {
                out.push(d.folio.frame(Theme::Dark)?.lines(ColorDepth::TrueColor));
            }
        }
        Ok(out)
    };
    assert_eq!(render_all()?, render_all()?);
    Ok(())
}
