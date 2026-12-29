use crate::folio::{EyeKind, Folio, SpringId};
use crate::moves::{MoveFrame, MoveId, MoveParams, StepOutcome};

const EAR_SPRINGS: [SpringId; 2] = [SpringId::EarL, SpringId::EarR];

fn over_eye(f: &Folio, side: usize, y: f64) -> (f64, f64) {
    let x = if side == 0 { 3.0 } else { 11.0 };
    (x, 5.4 - 2.0 * f.goal(SpringId::H) + y)
}

fn set_one_paw(f: &mut Folio, side: usize, place: (f64, f64)) {
    if side == 0 {
        f.paws(Some(place), None);
    } else {
        f.paws(None, Some(place));
    }
}

pub(crate) fn step_with_you(
    frame: &mut MoveFrame,
    f: &mut Folio,
    id: MoveId,
    params: MoveParams,
) -> StepOutcome {
    match id {
        MoveId::Startle => step_startle(frame, f, params.shy),
        MoveId::Boop => step_boop(frame, f),
        MoveId::PokeEye => step_poke_eye(frame, f, params.side.min(1)),
        MoveId::Guard => step_guard(frame, f, params.side.min(1)),
        MoveId::TouchEar => step_touch_ear(frame, f, params.side.min(1)),
        MoveId::FoldEars => step_fold_ears(frame, f, params.side.min(1)),
        MoveId::Pat => step_pat(frame, f, params.love),
        MoveId::Tickle => step_tickle(frame, f, params.times.unwrap_or(8)),
        MoveId::ShowBow => step_show_bow(frame, f),
        MoveId::HighFive => step_high_five(frame, f, params.side.min(1)),
        MoveId::HighTen => step_high_ten(frame, f),
        MoveId::Pop => step_pop(frame, f, params.power),
        MoveId::Busy => step_busy(frame, f),
        MoveId::Comfort => step_comfort(frame, f, params.more),
        MoveId::Drowsy => step_drowsy(frame, f),
        MoveId::BigYawn => step_big_yawn(frame),
        MoveId::Enough => step_enough(frame),
        MoveId::Flinch => step_flinch(frame, f, params.side.min(1)),
        MoveId::Drop => step_drop(frame, f, params.hard),
        MoveId::HelloAgain => step_hello_again(frame, f, params.long),
        MoveId::Wobble => step_wobble(frame, f),
        _ => StepOutcome::Done,
    }
}

fn step_startle(frame: &mut MoveFrame, f: &mut Folio, shy: bool) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Wide);
            f.ears_both(1.4);
            f.kick(SpringId::H, 11.0);
            StepOutcome::Wait(0.55)
        }
        1 if shy => {
            f.eyes_both(EyeKind::Open);
            f.look(0.9, 1.0);
            f.ears_both(-0.7);
            f.paws(Some((0.0, -1.0)), Some((16.0, -1.0)));
            StepOutcome::Wait(0.8)
        }
        2 if shy => {
            f.look(0.0, 0.0);
            StepOutcome::Wait(0.35)
        }
        1 | 3 if (s == 1 && !shy) || (s == 3 && shy) => {
            f.eyes_both(EyeKind::Glad);
            f.ears_both(0.5);
            StepOutcome::Wait(0.8)
        }
        2 | 4 if (s == 2 && !shy) || (s == 4 && shy) => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_boop(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const WIGGLES: [f64; 5] = [1.0, -1.0, 1.0, -1.0, 0.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.to_many(&[
                (SpringId::Cross, 1.0),
                (SpringId::Gy, 1.0),
                (SpringId::Fx, 0.0),
            ]);
            f.eyes_both(EyeKind::Wide);
            f.kick_many(&[
                (SpringId::H, -6.0),
                (SpringId::EarL, 16.0),
                (SpringId::EarR, 16.0),
            ]);
            StepOutcome::Wait(0.4)
        }
        1..=5 => {
            f.to(SpringId::Nose, WIGGLES[(s - 1) as usize]);
            StepOutcome::Wait(0.08)
        }
        6 => {
            f.to_many(&[(SpringId::Cross, 0.0), (SpringId::Gy, 0.0)]);
            f.eyes_both(EyeKind::Glad);
            f.ears_both(0.9);
            f.kick(SpringId::H, 5.0);
            StepOutcome::Wait(0.8)
        }
        7 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_poke_eye(frame: &mut MoveFrame, f: &mut Folio, side: usize) -> StepOutcome {
    const RUBS: [f64; 5] = [0.0, -0.9, 0.0, -0.9, 0.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            let mut pair = [EyeKind::Wide, EyeKind::Wide];
            pair[side] = EyeKind::Tight;
            f.eyes(pair[0], pair[1]);
            f.kick(SpringId::H, -6.0);
            f.to(SpringId::Fx, if side == 0 { 0.9 } else { -0.9 });
            f.ears_both(-0.7);
            StepOutcome::Wait(0.35)
        }
        1..=5 => {
            let place = over_eye(f, side, RUBS[(s - 1) as usize]);
            set_one_paw(f, side, place);
            StepOutcome::Wait(0.13)
        }
        6 => {
            f.paws(None, None);
            f.eyes_both(EyeKind::Sly);
            f.look(if side == 0 { -0.9 } else { 0.9 }, 0.0);
            StepOutcome::Wait(0.6)
        }
        7 => {
            f.eyes_both(EyeKind::Glad);
            f.look(0.0, 0.0);
            f.ears_both(0.5);
            StepOutcome::Wait(0.6)
        }
        8 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_guard(frame: &mut MoveFrame, f: &mut Folio, side: usize) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Shut);
            f.ears_both(-0.8);
            f.paws(Some(over_eye(f, 0, 0.0)), Some(over_eye(f, 1, 0.0)));
            StepOutcome::Wait(1.0)
        }
        1 => {
            let look = 1 - side;
            if look == 0 {
                f.eyes(EyeKind::Sly, EyeKind::Shut);
            } else {
                f.eyes(EyeKind::Shut, EyeKind::Sly);
            }
            let place = over_eye(f, side, 0.0);
            set_one_paw(f, side, place);
            f.ears(
                if look == 0 { 0.6 } else { -0.8 },
                if look == 1 { 0.6 } else { -0.8 },
            );
            StepOutcome::Wait(0.9)
        }
        2 => {
            f.paws(None, None);
            f.eyes_both(EyeKind::Glad);
            f.ears_both(0.5);
            StepOutcome::Wait(0.6)
        }
        3 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_touch_ear(frame: &mut MoveFrame, f: &mut Folio, side: usize) -> StepOutcome {
    let ear = EAR_SPRINGS[side];
    let look = if side == 0 { -1.0 } else { 1.0 };
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(look, -1.0);
            f.to(ear, -0.9);
            StepOutcome::Wait(0.16)
        }
        1 => {
            f.to(ear, 1.3);
            StepOutcome::Wait(0.18)
        }
        2 => {
            f.to(ear, -0.6);
            f.blink(Some(side));
            StepOutcome::Wait(0.18)
        }
        3 => {
            f.to(ear, 1.0);
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::Tilt, if side == 0 { 1.0 } else { -1.0 });
            StepOutcome::Wait(0.8)
        }
        4 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_fold_ears(frame: &mut MoveFrame, f: &mut Folio, side: usize) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.ears_both(-2.0);
            f.eyes_both(EyeKind::Sly);
            f.look(if side == 0 { -1.0 } else { 1.0 }, 0.0);
            StepOutcome::Wait(1.1)
        }
        1 => {
            f.look(0.0, 0.0);
            f.to(EAR_SPRINGS[1 - side], 0.8);
            StepOutcome::Wait(0.5)
        }
        2 => {
            f.eyes_both(EyeKind::Glad);
            f.ears_both(0.6);
            StepOutcome::Wait(0.6)
        }
        3 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_pat(frame: &mut MoveFrame, f: &mut Folio, love: bool) -> StepOutcome {
    let pats = if love { 3 } else { 2 };
    let s = frame.step;
    frame.step += 1;
    if s < pats {
        if s == 0 {
            f.eyes_both(if love { EyeKind::Love } else { EyeKind::Glad });
            f.ears_both(-0.9);
        }
        f.kick(SpringId::H, -10.0);
        return StepOutcome::Wait(0.26);
    }
    if s == pats {
        f.ears_both(0.9);
        f.kick(SpringId::H, 6.0);
        return StepOutcome::Wait(0.8);
    }
    if s == pats + 1 {
        f.rest();
        return StepOutcome::Wait(0.2);
    }
    StepOutcome::Done
}

fn step_tickle(frame: &mut MoveFrame, f: &mut Folio, times: u32) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    if s < times {
        if s == 0 {
            f.eyes_both(EyeKind::Tight);
            f.ears_both(0.5);
        }
        let side = if s % 2 == 1 { 1.0 } else { -1.0 };
        f.kick_many(&[(SpringId::H, 5.0), (SpringId::Bow, 3.0 * side)]);
        f.to_many(&[(SpringId::Fx, 0.9 * side), (SpringId::Tilt, side)]);
        if f.goal(SpringId::Bow) == 0.0 {
            let paw_side = (s % 2) as usize;
            set_one_paw(f, paw_side, (2.0 + 12.0 * paw_side as f64, -1.0));
        }
        return StepOutcome::Wait(0.1);
    }
    if s == times {
        f.paws(None, None);
        f.to_many(&[(SpringId::Fx, 0.0), (SpringId::Tilt, 0.0)]);
        f.eyes_both(EyeKind::Glad);
        return StepOutcome::Wait(0.6);
    }
    if s == times + 1 {
        f.rest();
        return StepOutcome::Wait(0.2);
    }
    StepOutcome::Done
}

fn step_show_bow(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const SIDES: [f64; 3] = [1.0, -1.0, 1.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Star);
            f.look(0.0, 1.0);
            f.to(SpringId::H, 6.0);
            f.kick_many(&[(SpringId::Bow, 9.0), (SpringId::H, 4.0)]);
            StepOutcome::Wait(0.5)
        }
        1..=3 => {
            if s == 1 {
                f.eyes_both(EyeKind::Glad);
            }
            f.to(SpringId::Tilt, SIDES[(s - 1) as usize]);
            f.kick(SpringId::Bow, 5.0);
            StepOutcome::Wait(0.32)
        }
        4 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_high_five(frame: &mut MoveFrame, f: &mut Folio, side: usize) -> StepOutcome {
    let x = if side == 0 { -4.0 } else { 20.0 };
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(if side == 0 { -0.9 } else { 0.9 }, 0.0);
            f.eyes_both(EyeKind::Star);
            f.ears_both(0.9);
            set_one_paw(f, side, (x, -4.0));
            StepOutcome::Wait(0.42)
        }
        1 => {
            set_one_paw(f, side, (x, -7.0));
            f.kick(SpringId::H, 8.0);
            f.eyes_both(EyeKind::Glad);
            StepOutcome::Wait(0.2)
        }
        2 => {
            set_one_paw(f, side, (x, -5.0));
            StepOutcome::Wait(0.5)
        }
        3 => {
            f.rest();
            StepOutcome::Wait(0.25)
        }
        _ => StepOutcome::Done,
    }
}

fn step_high_ten(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const HEIGHTS: [f64; 4] = [-7.0, -5.0, -7.0, -5.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Star);
            f.ears_both(1.0);
            f.paws(Some((-4.0, -4.0)), Some((20.0, -4.0)));
            StepOutcome::Wait(0.42)
        }
        1..=4 => {
            if s == 1 {
                f.eyes_both(EyeKind::Glad);
            }
            let y = HEIGHTS[(s - 1) as usize];
            f.paws(Some((-4.0, y)), Some((20.0, y)));
            f.kick(SpringId::H, 6.0);
            StepOutcome::Wait(0.2)
        }
        5 => StepOutcome::Wait(0.3),
        6 => {
            f.rest();
            StepOutcome::Wait(0.25)
        }
        _ => StepOutcome::Done,
    }
}

fn step_pop(frame: &mut MoveFrame, f: &mut Folio, power: f64) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.rest();
            f.eyes_both(EyeKind::Wide);
            f.ears_both(1.4);
            f.kick(SpringId::H, 9.0 + 7.0 * power);
            StepOutcome::Wait(0.5)
        }
        1 => {
            f.eyes_both(EyeKind::Glad);
            f.kick(SpringId::H, 5.0);
            StepOutcome::Wait(0.7)
        }
        2 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_busy(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.kick_many(&[(SpringId::EarL, 8.0), (SpringId::EarR, 8.0)]);
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Open);
            StepOutcome::Wait(0.35)
        }
        1 => {
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::Fy, 1.0);
            StepOutcome::Wait(0.13)
        }
        2 => {
            f.to(SpringId::Fy, 0.0);
            StepOutcome::Wait(0.13)
        }
        3 => StepOutcome::Wait(0.35),
        4 => {
            f.eyes_both(EyeKind::Open);
            f.look(-1.0, 1.0);
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_comfort(frame: &mut MoveFrame, f: &mut Folio, more: bool) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Plead);
            f.look(0.0, 0.0);
            f.ears_both(-1.0);
            f.kick(SpringId::H, 4.0);
            StepOutcome::Wait(0.6)
        }
        1 => {
            f.eyes_both(EyeKind::Glad);
            f.ears(if more { 0.0 } else { -0.8 }, if more { 0.5 } else { -0.5 });
            f.to_many(&[
                (SpringId::Tilt, 1.0),
                (SpringId::H, if more { 5.0 } else { 4.0 }),
            ]);
            StepOutcome::Wait(if more { 1.1 } else { 0.7 })
        }
        2 => {
            f.rest();
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_drowsy(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes(EyeKind::Sly, EyeKind::Shut);
            f.ears_both(-0.5);
            StepOutcome::Wait(0.6)
        }
        1 => {
            f.eyes_both(EyeKind::Dream);
            f.to(SpringId::Tilt, 1.0);
            f.kick(SpringId::H, -3.0);
            StepOutcome::Wait(0.9)
        }
        2 => {
            f.to(SpringId::Tilt, 0.0);
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_big_yawn(frame: &mut MoveFrame) -> StepOutcome {
    if frame.step == 0 {
        frame.step = 1;
        return StepOutcome::Push(MoveFrame::new_move(MoveId::Yawn, MoveParams::default()));
    }
    StepOutcome::Done
}

fn step_enough(frame: &mut MoveFrame) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => StepOutcome::Push(MoveFrame::new_move(MoveId::Dizzy, MoveParams::default())),
        1 => StepOutcome::Push(MoveFrame::new_move(MoveId::Hide, MoveParams::default())),
        _ => StepOutcome::Done,
    }
}

fn step_flinch(frame: &mut MoveFrame, f: &mut Folio, side: usize) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Wide);
            f.ears_both(1.3);
            f.look(if side == 0 { -0.9 } else { 0.9 }, 0.0);
            f.to(SpringId::Fx, if side == 0 { 0.9 } else { -0.9 });
            f.kick(SpringId::H, -5.0);
            StepOutcome::Wait(0.5)
        }
        1 => {
            f.blink(None);
            f.to(SpringId::Fx, 0.0);
            StepOutcome::Wait(0.35)
        }
        _ => StepOutcome::Done,
    }
}

fn step_drop(frame: &mut MoveFrame, f: &mut Folio, hard: bool) -> StepOutcome {
    const SHAKES: [f64; 5] = [1.0, -1.0, 1.0, -1.0, 0.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            let low = f.at(SpringId::H) < 2.6;
            f.rest();
            f.eyes_both(EyeKind::Tight);
            if low {
                f.kick(SpringId::H, 12.0);
            }
            StepOutcome::Wait(0.35)
        }
        1 => {
            f.eyes_both(EyeKind::Dot);
            f.ears_both(-0.5);
            if !hard {
                frame.step = 7;
            }
            StepOutcome::Wait(0.4)
        }
        2..=6 => {
            let side = SHAKES[(s - 2) as usize];
            f.to_many(&[(SpringId::Fx, 0.9 * side), (SpringId::Tilt, side)]);
            f.kick_many(&[(SpringId::EarL, 8.0 * side), (SpringId::EarR, -8.0 * side)]);
            StepOutcome::Wait(0.13)
        }
        7 => {
            f.eyes_both(EyeKind::Glad);
            f.ears_both(0.8);
            f.to(SpringId::Tilt, 1.0);
            StepOutcome::Wait(0.45)
        }
        8 => {
            if f.x() != f.home {
                let tilt = if f.x() < f.home { 1.0 } else { -1.0 };
                f.to_many(&[(SpringId::X, f64::from(f.home)), (SpringId::Tilt, tilt)]);
                f.kick(SpringId::H, 5.0);
                StepOutcome::Wait(0.3)
            } else {
                f.rest();
                frame.step = 12;
                StepOutcome::Wait(0.2)
            }
        }
        9..=10 => {
            f.kick(SpringId::H, 5.0);
            StepOutcome::Wait(0.3)
        }
        11 => {
            f.rest();
            StepOutcome::Wait(0.2)
        }
        _ => StepOutcome::Done,
    }
}

fn step_hello_again(frame: &mut MoveFrame, f: &mut Folio, long: bool) -> StepOutcome {
    const WAVES: [f64; 4] = [-5.0, -4.0, -5.0, -4.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Star);
            f.ears_both(1.3);
            StepOutcome::Push(MoveFrame::hop(9.0))
        }
        1 => {
            if long {
                f.eyes_both(EyeKind::Love);
                StepOutcome::Push(MoveFrame::hop(7.0))
            } else {
                f.eyes_both(EyeKind::Glad);
                f.paws(Some((-4.0, WAVES[0])), None);
                frame.step = 4;
                StepOutcome::Wait(0.16)
            }
        }
        2 => StepOutcome::Wait(0.3),
        3..=6 => {
            if s == 3 {
                f.eyes_both(EyeKind::Glad);
            }
            f.paws(Some((-4.0, WAVES[(s - 3) as usize])), None);
            StepOutcome::Wait(0.16)
        }
        7 => {
            f.rest();
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_wobble(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const SIDES: [f64; 5] = [1.0, -1.0, 1.0, -1.0, 0.0];
    let s = frame.step;
    frame.step += 1;
    if s < 5 {
        if s == 0 {
            f.eyes_both(EyeKind::Open);
        }
        let side = SIDES[s as usize];
        f.to_many(&[(SpringId::Tilt, side), (SpringId::Fx, 0.9 * side)]);
        f.kick_many(&[(SpringId::EarL, 9.0 * side), (SpringId::EarR, -9.0 * side)]);
        return StepOutcome::Wait(0.12);
    }
    if s == 5 {
        f.rest();
        return StepOutcome::Wait(0.2);
    }
    StepOutcome::Done
}
