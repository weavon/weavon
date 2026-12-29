use crate::folio::{EyeKind, Folio, SpringId};
use crate::moves::{MoveFrame, MoveId, StepOutcome};

pub(crate) fn step_alone(frame: &mut MoveFrame, f: &mut Folio, id: MoveId) -> StepOutcome {
    match id {
        MoveId::Blink => step_blink(frame, f),
        MoveId::BlinkTwice => step_blink_twice(frame, f),
        MoveId::LookAround => step_look_around(frame, f),
        MoveId::EarFlick => step_ear_flick(frame, f),
        MoveId::Sniff => step_sniff(frame, f),
        MoveId::Tilt => step_tilt(frame, f),
        MoveId::Stretch => step_stretch(frame, f),
        MoveId::Yawn => step_yawn(frame, f),
        MoveId::Hum => step_hum(frame, f),
        MoveId::Peekaboo => step_peekaboo(frame, f),
        MoveId::Hide => step_hide(frame, f),
        MoveId::Wink => step_wink(frame, f),
        MoveId::Sneeze => step_sneeze(frame, f),
        MoveId::Dizzy => step_dizzy(frame, f),
        MoveId::Giggle => step_giggle(frame, f),
        MoveId::Shy => step_shy(frame, f),
        MoveId::Love => step_love(frame, f),
        MoveId::Yes => step_yes(frame, f),
        MoveId::No => step_no(frame, f),
        _ => StepOutcome::Done,
    }
}

fn step_blink(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    if frame.step == 0 {
        frame.step = 1;
        f.blink(None);
        return StepOutcome::Wait(0.7);
    }
    StepOutcome::Done
}

fn step_blink_twice(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.blink(None);
            StepOutcome::Wait(0.24)
        }
        1 => {
            f.blink(None);
            StepOutcome::Wait(0.7)
        }
        _ => StepOutcome::Done,
    }
}

fn step_look_around(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(-1.0, 0.0);
            StepOutcome::Wait(0.7)
        }
        1 => {
            f.look(-1.0, 1.0);
            StepOutcome::Wait(0.35)
        }
        2 => {
            f.look(1.0, 0.0);
            f.ears(0.0, 0.7);
            StepOutcome::Wait(0.8)
        }
        3 => {
            f.look(0.0, -1.0);
            f.ears_both(0.4);
            StepOutcome::Wait(0.6)
        }
        4 => {
            f.look(0.0, 0.0);
            f.ears_both(0.0);
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_ear_flick(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.kick(SpringId::EarR, -26.0);
            StepOutcome::Wait(0.22)
        }
        1 => {
            f.kick(SpringId::EarR, 20.0);
            f.look(1.0, -1.0);
            StepOutcome::Wait(0.7)
        }
        2 => {
            f.look(0.0, 0.0);
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_sniff(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const WIGGLES: [f64; 5] = [1.0, -1.0, 1.0, -1.0, 0.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.to_many(&[(SpringId::Cross, 1.0), (SpringId::Gy, 1.0)]);
            f.ears_both(0.4);
            StepOutcome::Wait(0.3)
        }
        1..=5 => {
            f.to(SpringId::Nose, WIGGLES[(s - 1) as usize]);
            StepOutcome::Wait(0.13)
        }
        6 => StepOutcome::Wait(0.3),
        7 => {
            f.to_many(&[(SpringId::Cross, 0.0), (SpringId::Gy, 0.0)]);
            f.ears_both(0.0);
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_tilt(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.to_many(&[(SpringId::Tilt, 1.0), (SpringId::H, 5.0)]);
            f.ears(0.8, -0.3);
            StepOutcome::Wait(0.9)
        }
        1 => {
            f.blink(None);
            StepOutcome::Wait(0.5)
        }
        2 => {
            f.to(SpringId::Tilt, -1.0);
            f.ears(-0.3, 0.8);
            StepOutcome::Wait(0.9)
        }
        3 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_stretch(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Tight);
            f.to(SpringId::H, 3.6);
            f.ears_both(-0.8);
            StepOutcome::Wait(0.45)
        }
        1 => {
            f.to(SpringId::H, 6.0);
            f.ears_both(1.4);
            f.paws(Some((0.0, 0.0)), Some((16.0, 0.0)));
            StepOutcome::Wait(0.75)
        }
        2 => {
            f.to(SpringId::H, 4.0);
            f.ears_both(0.0);
            f.eyes_both(EyeKind::Glad);
            f.paws(None, None);
            StepOutcome::Wait(0.7)
        }
        3 => {
            f.eyes_both(EyeKind::Open);
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_yawn(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Sly);
            f.ears_both(-0.4);
            StepOutcome::Wait(0.6)
        }
        1 => {
            f.eyes_both(EyeKind::Shut);
            f.to_many(&[
                (SpringId::H, 6.0),
                (SpringId::Mouth, 2.2),
                (SpringId::Fy, -1.0),
            ]);
            f.ears_both(-1.0);
            StepOutcome::Wait(1.0)
        }
        2 => {
            f.to_many(&[
                (SpringId::H, 4.0),
                (SpringId::Mouth, 0.0),
                (SpringId::Fy, 0.0),
            ]);
            f.ears_both(0.0);
            StepOutcome::Wait(0.45)
        }
        3 => {
            f.eyes_both(EyeKind::Sly);
            StepOutcome::Wait(0.5)
        }
        4 => {
            f.eyes_both(EyeKind::Open);
            StepOutcome::Wait(0.5)
        }
        _ => StepOutcome::Done,
    }
}

fn step_hum(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    if s < 6 {
        if s == 0 {
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::H, 5.0);
        }
        let side = if s % 2 == 1 { 1.0 } else { -1.0 };
        f.to_many(&[(SpringId::Fx, side), (SpringId::Tilt, side)]);
        f.ears(
            if side > 0.0 { 0.9 } else { -0.2 },
            if side < 0.0 { 0.9 } else { -0.2 },
        );
        if side < 0.0 {
            f.paws(Some((2.0, -1.0)), None);
        } else {
            f.paws(None, Some((14.0, -1.0)));
        }
        return StepOutcome::Wait(0.36);
    }
    if s == 6 {
        f.rest();
        return StepOutcome::Wait(0.4);
    }
    StepOutcome::Done
}

fn step_peekaboo(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.to(SpringId::H, 5.0);
            StepOutcome::Wait(0.2)
        }
        1 => {
            f.eyes_both(EyeKind::Shut);
            f.paws(Some((3.0, -4.6)), Some((11.0, -4.6)));
            StepOutcome::Wait(1.0)
        }
        2 => {
            f.paws(Some((3.0, -1.0)), Some((11.0, -4.6)));
            f.eyes(EyeKind::Open, EyeKind::Shut);
            f.ears(0.7, 0.0);
            StepOutcome::Wait(0.8)
        }
        3 => {
            f.eyes_both(EyeKind::Shut);
            f.paws(Some((3.0, -4.6)), Some((11.0, -4.6)));
            f.ears_both(0.0);
            StepOutcome::Wait(0.6)
        }
        4 => {
            f.paws(None, None);
            f.eyes_both(EyeKind::Star);
            f.ears_both(1.2);
            StepOutcome::Push(MoveFrame::hop(9.0))
        }
        5 => StepOutcome::Wait(0.7),
        6 => {
            f.rest();
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_hide(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(-1.0, 0.0);
            StepOutcome::Wait(0.3)
        }
        1 => {
            f.to(SpringId::H, -1.6);
            StepOutcome::Wait(0.5)
        }
        2 => {
            let target = f64::from(f.px(6.0));
            f.set(SpringId::X, target);
            StepOutcome::Wait(0.25)
        }
        3 => {
            f.to(SpringId::H, 1.0);
            f.look(0.0, 0.0);
            StepOutcome::Wait(0.4)
        }
        4 => {
            f.kick(SpringId::EarL, 22.0);
            StepOutcome::Wait(0.22)
        }
        5 => {
            f.kick(SpringId::EarR, 22.0);
            StepOutcome::Wait(0.22)
        }
        6 => {
            f.to(SpringId::H, 3.0);
            f.look(1.0, 0.0);
            StepOutcome::Wait(0.6)
        }
        7 => {
            f.blink(None);
            StepOutcome::Wait(0.5)
        }
        8 => {
            f.look(-1.0, 0.0);
            StepOutcome::Wait(0.5)
        }
        9 => {
            f.to(SpringId::H, -1.6);
            StepOutcome::Wait(0.5)
        }
        10 => {
            f.set(SpringId::X, f64::from(f.home));
            StepOutcome::Wait(0.2)
        }
        11 => {
            f.eyes_both(EyeKind::Star);
            f.look(0.0, 0.0);
            f.to(SpringId::H, 5.0);
            f.ears_both(1.0);
            StepOutcome::Wait(0.9)
        }
        12 => {
            f.rest();
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_wink(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(0.0, 0.0);
            f.eyes(EyeKind::Open, EyeKind::Glad);
            f.to_many(&[(SpringId::Tilt, 1.0), (SpringId::H, 5.0)]);
            f.ears(0.9, 0.0);
            StepOutcome::Wait(0.8)
        }
        1 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_sneeze(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Half);
            f.to_many(&[(SpringId::Cross, 1.0), (SpringId::Nose, 1.0)]);
            StepOutcome::Wait(0.3)
        }
        1 => {
            f.to_many(&[(SpringId::Nose, -1.0), (SpringId::H, 4.6)]);
            f.eyes_both(EyeKind::Shut);
            f.ears_both(-0.6);
            StepOutcome::Wait(0.5)
        }
        2 => {
            f.eyes_both(EyeKind::Tight);
            f.to_many(&[(SpringId::Nose, 0.0), (SpringId::H, 3.6)]);
            f.kick_many(&[
                (SpringId::EarL, 24.0),
                (SpringId::EarR, 24.0),
                (SpringId::H, -9.0),
            ]);
            let x = f64::from(2 * f.x() - 4);
            let speed = -f64::from(f.px(110.0));
            f.push_bump(x, speed, None, 1);
            StepOutcome::Wait(0.5)
        }
        3 => {
            f.to_many(&[(SpringId::H, 4.0), (SpringId::Cross, 0.0)]);
            f.ears_both(0.0);
            f.eyes_both(EyeKind::Dot);
            StepOutcome::Wait(0.6)
        }
        4 => {
            f.eyes_both(EyeKind::Open);
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_dizzy(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const DIRS: [(f64, f64); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    let s = frame.step;
    frame.step += 1;
    if s < 14 {
        if s == 0 {
            f.eyes_both(EyeKind::Wide);
            f.ears_both(-0.5);
        }
        let (x, y) = DIRS[(s % 4) as usize];
        f.to_many(&[
            (SpringId::Gx, x),
            (SpringId::Gy, y),
            (SpringId::Fx, 0.8 * x),
        ]);
        return StepOutcome::Wait(0.09);
    }
    match s {
        14 => {
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Tight);
            f.to(SpringId::Fx, 0.0);
            StepOutcome::Wait(0.35)
        }
        15 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_giggle(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    if s < 8 {
        if s == 0 {
            f.eyes_both(EyeKind::Tight);
            f.to(SpringId::H, 5.0);
            f.ears_both(0.5);
        }
        f.kick(SpringId::H, 4.0);
        f.to(SpringId::Fx, if s % 2 == 1 { 0.9 } else { -0.9 });
        return StepOutcome::Wait(0.11);
    }
    match s {
        8 => {
            f.to(SpringId::Fx, 0.0);
            f.eyes_both(EyeKind::Glad);
            StepOutcome::Wait(0.6)
        }
        9 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_shy(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(1.0, 1.0);
            f.to(SpringId::H, 5.0);
            f.ears_both(-0.7);
            f.paws(Some((0.0, -1.0)), Some((16.0, -1.0)));
            StepOutcome::Wait(0.8)
        }
        1 => {
            f.blink(None);
            f.look(-1.0, 1.0);
            StepOutcome::Wait(0.7)
        }
        2 => {
            f.eyes_both(EyeKind::Glad);
            f.look(0.0, 0.0);
            f.ears_both(0.2);
            StepOutcome::Wait(0.8)
        }
        3 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_love(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const SIDES: [f64; 4] = [-1.0, 1.0, -1.0, 1.0];
    let s = frame.step;
    frame.step += 1;
    if s < 4 {
        if s == 0 {
            f.eyes_both(EyeKind::Love);
            f.to(SpringId::H, 5.0);
            f.ears_both(0.9);
        }
        f.to(SpringId::Tilt, SIDES[s as usize]);
        return StepOutcome::Wait(0.36);
    }
    match s {
        4 => {
            f.to(SpringId::Tilt, 0.0);
            StepOutcome::Wait(0.3)
        }
        5 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_yes(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::H, 5.0);
            f.ears_both(0.5);
            StepOutcome::Wait(0.2)
        }
        1 => StepOutcome::Push(MoveFrame::nod(3)),
        2 => StepOutcome::Wait(0.3),
        3 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_no(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const SHAKES: [f64; 5] = [0.9, -0.9, 0.9, -0.9, 0.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.eyes_both(EyeKind::Shut);
            f.to(SpringId::H, 5.0);
            f.ears_both(-0.4);
            StepOutcome::Wait(0.2)
        }
        1..=5 => {
            f.to(SpringId::Fx, SHAKES[(s - 1) as usize]);
            StepOutcome::Wait(0.17)
        }
        6 => {
            f.eyes_both(EyeKind::Sly);
            StepOutcome::Wait(0.7)
        }
        7 => {
            f.rest();
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}
