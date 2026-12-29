use crate::folio::{EyeKind, Folio, SpringId};
use crate::moves::{MoveFrame, MoveId, MoveParams, StepOutcome};

pub(crate) fn step_thread_move(
    frame: &mut MoveFrame,
    f: &mut Folio,
    id: MoveId,
    params: MoveParams,
) -> StepOutcome {
    match id {
        MoveId::Pluck => step_pluck(frame, f),
        MoveId::Purl => step_purl(frame, f),
        MoveId::Pull => step_pull(frame, f, params.times.unwrap_or(3)),
        MoveId::Slide => step_slide(frame, f),
        MoveId::Chase => step_chase(frame, f),
        MoveId::Ride => step_ride(frame, f),
        _ => StepOutcome::Done,
    }
}

fn step_pluck(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(-1.0, 1.0);
            f.paws(Some((-4.0, -1.0)), None);
            StepOutcome::Wait(0.35)
        }
        1 => {
            f.paws(Some((-4.0, 0.0)), None);
            let x = f64::from(2 * f.home - 4);
            let speed = -f64::from(f.px(104.0));
            f.push_bump(x, speed, None, 1);
            f.ears_both(0.6);
            StepOutcome::Wait(0.75)
        }
        2 => {
            f.paws(None, None);
            let speed = f64::from(f.px(84.0));
            let stop = f64::from(2 * f.home - 4);
            f.push_bump(-4.0, speed, Some(stop), 1);
            f.to(SpringId::Tilt, 1.0);
            StepOutcome::Wait(0.75)
        }
        3 => {
            f.to(SpringId::Tilt, 0.0);
            f.eyes_both(EyeKind::Wide);
            f.ears_both(1.3);
            StepOutcome::Push(MoveFrame::hop(11.0))
        }
        4 => {
            f.eyes_both(EyeKind::Glad);
            StepOutcome::Wait(0.8)
        }
        5 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_purl(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const WAVES: [f64; 4] = [-5.0, -4.0, -5.0, -4.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            let center = f64::from(f.px(25.0));
            let left = f.push_loop(center - 5.0, 5.0, 3.0, 0.5, Some(0));
            let right = f.push_loop(center + 5.0, 5.0, 3.0, 0.5, Some(0));
            frame.items = [Some(left), Some(right)];
            f.look(0.0, 0.0);
            StepOutcome::Wait(0.6)
        }
        1 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.set_look(Some(1));
                }
            }
            StepOutcome::Wait(0.4)
        }
        2 => {
            f.eyes_both(EyeKind::Wide);
            f.look(-1.0, 0.0);
            f.ears_both(1.2);
            f.kick(SpringId::H, 5.0);
            StepOutcome::Wait(0.8)
        }
        3 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.set_goal(1.0);
                }
            }
            StepOutcome::Wait(0.14)
        }
        4 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.set_goal(5.0);
                }
            }
            StepOutcome::Wait(0.4)
        }
        5 => {
            f.to(SpringId::Tilt, 1.0);
            f.eyes_both(EyeKind::Open);
            f.blink(None);
            StepOutcome::Wait(0.6)
        }
        6 => {
            f.to_many(&[(SpringId::Tilt, 0.0), (SpringId::H, 5.0)]);
            f.eyes_both(EyeKind::Glad);
            f.paws(Some((-4.0, -4.0)), None);
            StepOutcome::Wait(0.25)
        }
        7..=10 => {
            f.paws(Some((-4.0, WAVES[(s - 7) as usize])), None);
            StepOutcome::Wait(0.16)
        }
        11 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.set_look(Some(0));
                }
            }
            f.paws(None, None);
            StepOutcome::Wait(0.3)
        }
        12 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.close(0.0, 0.9);
                }
            }
            StepOutcome::Wait(0.3)
        }
        13 => {
            f.rest();
            f.look(-1.0, 0.0);
            StepOutcome::Wait(0.4)
        }
        14 => {
            f.look(0.0, 0.0);
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_pull(frame: &mut MoveFrame, f: &mut Folio, times: u32) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    let total_loop = times * 3;
    if s < total_loop {
        if s == 0 {
            f.eyes_both(EyeKind::Open);
            f.to(SpringId::H, 5.0);
        }
        let iter = s / 3;
        match s % 3 {
            0 => {
                let speed = f64::from(f.px(62.0));
                let stop = f64::from(2 * f.home - 4);
                f.push_bump(-4.0, speed, Some(stop), 2);
                f.look(-1.0, 1.0);
                f.paws(Some((-3.0, -1.0)), Some((14.0, 0.0)));
                StepOutcome::Wait(0.5)
            }
            1 => {
                f.paws(Some((-1.0, 0.0)), Some((14.0, 0.0)));
                f.eyes_both(EyeKind::Tight);
                f.to(SpringId::H, 4.0);
                StepOutcome::Wait(0.42)
            }
            _ => {
                f.eyes_both(if iter + 1 == times {
                    EyeKind::Glad
                } else {
                    EyeKind::Open
                });
                f.to(SpringId::H, 5.0);
                f.look(0.0, 0.0);
                f.kick_many(&[
                    (SpringId::EarL, 9.0),
                    (SpringId::EarR, 9.0),
                    (SpringId::H, 4.0),
                ]);
                StepOutcome::Wait(0.26)
            }
        }
    } else if s == total_loop {
        f.paws(None, None);
        StepOutcome::Wait(0.35)
    } else if s == total_loop + 1 {
        f.rest();
        StepOutcome::Wait(0.3)
    } else {
        StepOutcome::Done
    }
}

fn step_slide(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(-1.0, 0.0);
            f.eyes_both(EyeKind::Glad);
            f.ears(0.8, 0.4);
            StepOutcome::Wait(0.25)
        }
        1 => {
            f.to_many(&[(SpringId::X, 3.0), (SpringId::Tilt, -1.0)]);
            StepOutcome::Wait(0.95)
        }
        2 => {
            f.to(SpringId::Tilt, 0.0);
            f.look(1.0, 0.0);
            f.eyes_both(EyeKind::Star);
            f.kick(SpringId::H, 6.0);
            f.ears(0.4, 0.8);
            StepOutcome::Wait(0.5)
        }
        3 => {
            f.eyes_both(EyeKind::Glad);
            f.to_many(&[(SpringId::X, f64::from(f.home)), (SpringId::Tilt, 1.0)]);
            StepOutcome::Wait(0.95)
        }
        4 => {
            f.rest();
            f.kick(SpringId::H, 6.0);
            StepOutcome::Wait(0.5)
        }
        _ => StepOutcome::Done,
    }
}

fn step_chase(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(-1.0, 1.0);
            f.ears_both(0.9);
            let x = f64::from(2 * f.home - 10);
            let speed = -f64::from(f.px(46.0));
            let ball = f.push_bump(x, speed, None, 2);
            frame.items[0] = Some(ball);
            StepOutcome::Wait(0.3)
        }
        1..=44 => {
            let i = s - 1;
            if i == 0 {
                f.eyes_both(EyeKind::Star);
            }
            let target_x = frame.items[0]
                .and_then(|id| f.thread_item(id))
                .map_or(2.0, |ball| (ball.x() / 2.0 + 5.0).max(2.0));
            f.to(SpringId::X, target_x);
            if i.is_multiple_of(9) {
                f.kick_many(&[
                    (SpringId::H, 8.0),
                    (SpringId::EarL, -3.0),
                    (SpringId::EarR, -3.0),
                ]);
            }
            StepOutcome::Wait(1.0 / 30.0)
        }
        45 => {
            f.eyes_both(EyeKind::Dot);
            f.look(0.0, 0.0);
            f.ears_both(0.0);
            StepOutcome::Wait(0.7)
        }
        46 => {
            f.to(SpringId::Tilt, 1.0);
            let speed = f64::from(f.px(62.0));
            f.push_bump(-6.0, speed, None, 2);
            StepOutcome::Wait(0.14)
        }
        47 => {
            f.eyes_both(EyeKind::Wide);
            f.to_many(&[(SpringId::H, 6.0), (SpringId::Tilt, 0.0)]);
            f.ears_both(1.3);
            StepOutcome::Wait(0.35)
        }
        48..=50 => {
            if s == 48 {
                f.eyes_both(EyeKind::Glad);
                f.look(1.0, 0.0);
                f.to_many(&[(SpringId::H, 5.0), (SpringId::X, f64::from(f.home))]);
            }
            f.kick_many(&[
                (SpringId::H, 7.0),
                (SpringId::EarL, -3.0),
                (SpringId::EarR, -3.0),
            ]);
            StepOutcome::Wait(0.3)
        }
        51 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_ride(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            let speed = f64::from(f.px(56.0));
            f.push_bump(-6.0, speed, None, 2);
            f.look(-1.0, 1.0);
            StepOutcome::Wait(0.8)
        }
        1 => {
            f.eyes_both(EyeKind::Wide);
            f.ears_both(1.0);
            StepOutcome::Wait(0.32)
        }
        2 => {
            f.to(SpringId::H, 6.0);
            f.eyes_both(EyeKind::Glad);
            f.kick_many(&[(SpringId::EarL, -6.0), (SpringId::EarR, -6.0)]);
            f.to(SpringId::Tilt, -1.0);
            StepOutcome::Wait(0.22)
        }
        3 => {
            f.to(SpringId::Tilt, 1.0);
            StepOutcome::Wait(0.2)
        }
        4 => {
            f.to_many(&[(SpringId::H, 4.0), (SpringId::Tilt, 0.0)]);
            f.eyes_both(EyeKind::Star);
            f.look(1.0, 1.0);
            StepOutcome::Wait(0.8)
        }
        5 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}
