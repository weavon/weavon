use crate::director::Director;
use crate::folio::{EyeKind, Mood, SpringId};
use crate::life::TouchPart;
use crate::moves::{MoveId, MoveParams};
use crate::touch::{
    AWAKE, HOLD, HitPart, PETS, PressState, ROUGH, can_play, limit, part_at, reach, react, side_at,
};

pub(crate) fn step_touch(d: &mut Director, dt: f64) -> bool {
    d.touch.clock += dt;
    d.touch.quiet += dt;
    d.touch.stroke = (d.touch.stroke - 9.0 * dt).max(0.0);
    d.touch.turn *= 1.0 - 0.1 * dt;
    let clock = d.touch.clock;
    let mut fired = 0usize;
    d.touch.later.retain(|&(due, _)| {
        if due <= clock {
            fired += 1;
            false
        } else {
            true
        }
    });
    for _ in 0..fired {
        d.folio.kick_many(&[
            (SpringId::H, 16.0),
            (SpringId::EarL, -7.0),
            (SpringId::EarR, -7.0),
        ]);
    }
    if !d.busy() {
        d.touch.seen = false;
    }
    if let Some(away_since) = d.touch.away
        && d.touch.clock - away_since > 6.0
        && !d.has_move()
        && d.folio.sleepy.is_none()
    {
        d.start_with(
            MoveId::Sleep,
            MoveParams {
                breaths: 1_000_000,
                ..MoveParams::default()
            },
        );
    }
    let Some(point) = d.touch.point else {
        return d.has_over();
    };
    if d.folio.sleepy.is_some() {
        if d.touch.stroke > 3.0 {
            d.touch.stroke = 0.0;
            let ear = if side_at(d, point) != 0 {
                SpringId::EarR
            } else {
                SpringId::EarL
            };
            d.folio.kick(ear, 16.0);
        }
        return false;
    }
    if let Some(press) = d.touch.press
        && press.part.is_some_and(HitPart::is_body)
        && can_play(d)
    {
        if d.folio.grip || pulled(press, point) {
            return carry(d, press, point);
        }
        if d.touch.clock - press.since > HOLD {
            return squeeze(d, press);
        }
    }
    if d.has_over() {
        return true;
    }
    if can_play(d) && ((d.touch.quiet < AWAKE && d.leisure()) || d.touch.pet > 0.0) {
        if !d.touch.gazes {
            d.touch.gazes = true;
            d.folio.rest();
        }
        if !petting(d, dt, point) {
            gaze(d, point);
        }
        return !d.has_over();
    }
    if d.touch.gazes {
        d.touch.gazes = false;
        d.folio.rest();
    }
    false
}

fn pulled(press: PressState, point: (f64, f64)) -> bool {
    (point.0 - press.point.0).abs() >= 4.0 || (point.1 - press.point.1).abs() >= 4.0
}

fn carry(d: &mut Director, press: PressState, point: (f64, f64)) -> bool {
    if !d.folio.grip {
        d.stop_free();
        d.folio.grip = true;
        d.clear_over();
        d.touch.offset = press.point.0 / 2.0 - d.folio.at(SpringId::X);
        d.life.touch(TouchPart::Carry);
        d.folio.rest();
        let eye = if d.life.friend() {
            EyeKind::Glad
        } else {
            EyeKind::Wide
        };
        d.folio.eyes_both(eye);
        d.folio.ears_both(0.6);
    }
    let (px, py) = point;
    let target_x = limit(
        px / 2.0 - d.touch.offset,
        2.0,
        (d.folio.cols as i32 - 13) as f64,
    );
    let target_h = limit(press.height + (press.point.1 - py) / 2.0, 1.0, 6.0);
    d.folio.to_many(&[
        (SpringId::X, target_x),
        (SpringId::H, target_h),
        (SpringId::Bow, 0.0),
    ]);
    let vx = d.folio.speed(SpringId::X);
    d.folio.look(
        limit(vx / 14.0, -1.0, 1.0),
        if py < press.point.1 { -1.0 } else { 0.0 },
    );
    d.folio.to(SpringId::Tilt, limit(-vx / 30.0, -1.0, 1.0));
    true
}

fn squeeze(d: &mut Director, press: PressState) -> bool {
    let long = if d.touch.clock - press.since < HOLD + 0.7 {
        1u8
    } else {
        2u8
    };
    if long != d.touch.held {
        d.stop_free();
        d.touch.held = long;
        d.clear_over();
        d.folio.rest();
        d.folio.eyes_both(if long == 1 {
            EyeKind::Sly
        } else {
            EyeKind::Tight
        });
        d.folio.ears_both(if long == 1 { -0.5 } else { -0.9 });
    }
    d.folio.to_many(&[
        (SpringId::H, 3.0),
        (SpringId::Fy, -1.0),
        (SpringId::Bow, 0.0),
    ]);
    if long == 2 {
        let kick = if ((d.touch.clock * 16.0) as i64) % 2 != 0 {
            2.0
        } else {
            -2.0
        };
        d.folio.kick(SpringId::Tilt, kick);
    }
    true
}

fn petting(d: &mut Director, dt: f64, point: (f64, f64)) -> bool {
    let part = part_at(d, point);
    if d.touch.stroke > 2.0 * PETS && part == Some(HitPart::Belly) {
        d.touch.stroke = 0.0;
        d.life.touch(TouchPart::Belly);
        react(
            d,
            MoveId::Tickle,
            MoveParams {
                times: Some(12),
                ..MoveParams::default()
            },
        );
        return true;
    }
    if d.touch.stroke > PETS && matches!(part, Some(HitPart::Head | HitPart::Ear)) {
        d.touch.pet += dt;
        d.touch.quiet = 0.0;
        d.life.alone = 0.0;
        if d.touch.speed > ROUGH {
            d.folio.eyes_both(EyeKind::Tight);
            let side = if ((d.touch.clock * 9.0) as i64) % 2 != 0 {
                1.0
            } else {
                -1.0
            };
            d.folio.to_many(&[
                (SpringId::EarL, side),
                (SpringId::EarR, -side),
                (SpringId::Fx, 0.9 * side),
                (SpringId::Fy, 0.0),
                (SpringId::Nose, 0.0),
                (SpringId::Cross, 0.0),
            ]);
            return true;
        }
        d.life.feel(0.08 * dt);
        let loves = d.touch.pet > if d.life.friend() { 1.0 } else { 2.4 };
        let eye = if d.life.tired() && loves {
            EyeKind::Shut
        } else if loves {
            EyeKind::Love
        } else {
            EyeKind::Dream
        };
        d.folio.eyes_both(eye);
        d.folio.ears_both(if loves { 0.5 } else { -0.8 });
        let fx = limit(
            (point.0 - f64::from(2 * d.folio.x()) - 10.0) / 6.0,
            -1.0,
            1.0,
        ) * 0.9;
        d.folio.to_many(&[
            (SpringId::Fx, fx),
            (SpringId::Fy, 0.0),
            (SpringId::Tilt, 0.0),
            (SpringId::Nose, 0.0),
            (SpringId::Cross, 0.0),
        ]);
        let pulse = if ((d.touch.clock * 14.0) as i64) % 2 != 0 {
            1.1
        } else {
            -1.1
        };
        d.folio.kick(SpringId::H, pulse);
        let has_loop = d.folio.thread.iter().any(|item| item.is_loop_or_knot());
        if !has_loop && d.folio.bar.is_none() {
            let x = f64::from(2 * d.folio.x() - 6);
            d.folio.push_loop(x, 2.4, 3.0, 0.9, None);
        }
        let next_goal = if ((d.touch.clock * 3.0) as i64) % 2 != 0 {
            3.8
        } else {
            2.4
        };
        for item in &mut d.folio.thread {
            let g = item.goal();
            if g == 2.4 || g == 3.8 {
                item.set_goal(next_goal);
            }
        }
        return true;
    }
    if d.touch.pet > 0.0 {
        let slept = d.touch.pet > 4.0 && d.life.tired();
        d.touch.pet = 0.0;
        d.touch.speed = 0.0;
        for item in &mut d.folio.thread {
            let g = item.goal();
            if g == 2.4 || g == 3.8 {
                item.close(0.0, 1.0);
            }
        }
        if slept && !d.has_move() {
            d.start_with(
                MoveId::Sleep,
                MoveParams {
                    breaths: 1_000_000,
                    ..MoveParams::default()
                },
            );
            return true;
        }
        d.folio.eyes_both(EyeKind::Glad);
        d.folio.ears_both(0.8);
        d.touch.glow = d.touch.clock + 0.7;
    }
    d.touch.clock < d.touch.glow
}

fn gaze(d: &mut Director, point: (f64, f64)) {
    let (x, y) = reach(d, point);
    let near = x.abs() < 26.0 && y.abs() < 12.0;
    let on_nose = part_at(d, point) == Some(HitPart::Nose);
    d.folio.look(
        if on_nose {
            0.0
        } else {
            limit(x / 9.0, -1.0, 1.0)
        },
        if on_nose {
            1.0
        } else {
            limit(y / 5.0, -1.0, 1.0)
        },
    );
    d.folio.to_many(&[
        (SpringId::Cross, if on_nose { 1.0 } else { 0.0 }),
        (
            SpringId::Nose,
            if near { limit(x / 8.0, -1.0, 1.0) } else { 0.0 },
        ),
        (SpringId::Tilt, 0.0),
    ]);
    if d.life.friend() && x.abs() > 30.0 && d.touch.quiet > 0.5 && !d.has_move() && point.1 < 6.0 {
        let shift = if x < 0.0 { 2.0 } else { -12.0 };
        let target = limit(point.0 / 2.0 + shift, 2.0, f64::from(d.folio.home));
        d.folio.to(SpringId::X, target);
    }
    if d.folio.mood == Some(Mood::Sorry) {
        d.folio.eyes_both(EyeKind::Plead);
        return;
    }
    let proud = d.folio.mood == Some(Mood::Proud);
    d.folio.eyes_both(if on_nose {
        EyeKind::Wide
    } else {
        EyeKind::Open
    });
    let h = if proud {
        6.0
    } else if y < -7.0 && !d.life.tired() {
        5.0
    } else {
        4.0
    };
    d.folio.to(SpringId::H, h);
    let lift: f64 = if proud {
        1.0
    } else if d.life.tired() {
        -0.4
    } else {
        0.2
    };
    let left_ear = if near && x < -3.0 {
        lift.max(0.8)
    } else {
        lift
    };
    let right_ear = if near && x > 3.0 { lift.max(0.8) } else { lift };
    d.folio.ears(left_ear, right_ear);
}
