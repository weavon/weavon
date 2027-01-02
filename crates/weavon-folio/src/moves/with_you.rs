//! Moves that answer the pointer, the clicks and the window.

use super::{MoveFrame, MoveId, Script, StepOutcome, swing};
use crate::folio::EyeKind::{Dot, Dream, Glad, Love, Open, Plead, Shut, Sly, Star, Tight, Wide};
use crate::folio::SpringId::{Bow, Cross, EarL, EarR, Fx, Fy, Gy, H, Nose, Tilt, X};
use crate::folio::{Folio, SpringId};

const EARS: [SpringId; 2] = [EarL, EarR];

fn over_eye(f: &Folio, side: usize, y: f64) -> (f64, f64) {
    let x = if side == 0 { 3.0 } else { 11.0 };
    (x, 5.4 - 2.0 * f.goal(H) + y)
}

/// The places of both paws when only the paw of `side` leaves the thread.
fn one_paw(side: usize, place: (f64, f64)) -> [Option<(f64, f64)>; 2] {
    let mut paws = [None; 2];
    paws[side] = Some(place);
    paws
}

pub(crate) fn startle(t: &mut Script<'_>) {
    beat!(t 0.55, eyes_both(Wide), ears_both(1.4), kick(H, 11.0));
    if t.params.shy {
        cue!(t eyes_both(Open), look(0.9, 1.0), ears_both(-0.7));
        beat!(t 0.8, paws(Some((0.0, -1.0)), Some((16.0, -1.0))));
        beat!(t 0.35, look(0.0, 0.0));
    }
    beat!(t 0.8, eyes_both(Glad), ears_both(0.5));
    beat!(t 0.2, rest());
}

pub(crate) fn boop(t: &mut Script<'_>) {
    cue!(t to(Cross, 1.0), to(Gy, 1.0), to(Fx, 0.0), eyes_both(Wide));
    beat!(t 0.4, kick(H, -6.0), kick(EarL, 16.0), kick(EarR, 16.0));
    for x in [1.0, -1.0, 1.0, -1.0, 0.0] {
        beat!(t 0.08, to(Nose, x));
    }
    beat!(t 0.8, to(Cross, 0.0), to(Gy, 0.0), eyes_both(Glad), ears_both(0.9), kick(H, 5.0));
    beat!(t 0.2, rest());
}

pub(crate) fn poke_eye(t: &mut Script<'_>) {
    let (side, sign) = t.side();
    let mut eyes = [Wide; 2];
    eyes[side] = Tight;
    beat!(t 0.35, eyes(eyes[0], eyes[1]), kick(H, -6.0), to(Fx, -0.9 * sign), ears_both(-0.7));
    for y in [0.0, -0.9, 0.0, -0.9, 0.0] {
        let [left, right] = one_paw(side, over_eye(t.f, side, y));
        beat!(t 0.13, paws(left, right));
    }
    beat!(t 0.6, paws(None, None), eyes_both(Sly), look(0.9 * sign, 0.0));
    beat!(t 0.6, eyes_both(Glad), look(0.0, 0.0), ears_both(0.5));
    beat!(t 0.2, rest());
}

pub(crate) fn guard(t: &mut Script<'_>) {
    let (side, _) = t.side();
    let [left, right] = [0, 1].map(|side| Some(over_eye(t.f, side, 0.0)));
    beat!(t 1.0, eyes_both(Shut), ears_both(-0.8), paws(left, right));
    if side == 1 {
        beat!(t 0.9, eyes(Sly, Shut), paws(None, right), ears(0.6, -0.8));
    } else {
        beat!(t 0.9, eyes(Shut, Sly), paws(left, None), ears(-0.8, 0.6));
    }
    beat!(t 0.6, paws(None, None), eyes_both(Glad), ears_both(0.5));
    beat!(t 0.2, rest());
}

pub(crate) fn touch_ear(t: &mut Script<'_>) {
    let (side, sign) = t.side();
    let ear = EARS[side];
    beat!(t 0.16, look(sign, -1.0), to(ear, -0.9));
    beat!(t 0.18, to(ear, 1.3));
    beat!(t 0.18, to(ear, -0.6), blink(Some(side)));
    beat!(t 0.8, to(ear, 1.0), eyes_both(Glad), to(Tilt, -sign));
    beat!(t 0.2, rest());
}

pub(crate) fn fold_ears(t: &mut Script<'_>) {
    let (side, sign) = t.side();
    beat!(t 1.1, ears_both(-2.0), eyes_both(Sly), look(sign, 0.0));
    beat!(t 0.5, look(0.0, 0.0), to(EARS[1 - side], 0.8));
    beat!(t 0.6, eyes_both(Glad), ears_both(0.6));
    beat!(t 0.2, rest());
}

pub(crate) fn pat(t: &mut Script<'_>) {
    let (pats, eyes) = if t.params.love { (3, Love) } else { (2, Glad) };
    cue!(t eyes_both(eyes), ears_both(-0.9));
    for _ in 0..pats {
        beat!(t 0.26, kick(H, -10.0));
    }
    beat!(t 0.8, ears_both(0.9), kick(H, 6.0));
    beat!(t 0.2, rest());
}

pub(crate) fn tickle(t: &mut Script<'_>) {
    for i in t.rounds(t.params.times.unwrap_or(8)) {
        if i == 0 {
            cue!(t eyes_both(Tight), ears_both(0.5));
        }
        let side = swing(i);
        cue!(t kick(H, 5.0), kick(Bow, 3.0 * side), to(Fx, 0.9 * side), to(Tilt, side));
        if t.f.goal(Bow) == 0.0 {
            let paw = (i % 2) as usize;
            let [left, right] = one_paw(paw, (2.0 + 12.0 * paw as f64, -1.0));
            cue!(t paws(left, right));
        }
        beat!(t 0.1);
    }
    beat!(t 0.6, paws(None, None), to(Fx, 0.0), to(Tilt, 0.0), eyes_both(Glad));
    beat!(t 0.2, rest());
}

pub(crate) fn show_bow(t: &mut Script<'_>) {
    beat!(t 0.5, eyes_both(Star), look(0.0, 1.0), to(H, 6.0), kick(Bow, 9.0), kick(H, 4.0));
    cue!(t eyes_both(Glad));
    for side in [1.0, -1.0, 1.0] {
        beat!(t 0.32, to(Tilt, side), kick(Bow, 5.0));
    }
    beat!(t 0.2, rest());
}

pub(crate) fn high_five(t: &mut Script<'_>) {
    let (side, sign) = t.side();
    let x = if side == 0 { -4.0 } else { 20.0 };
    let [(l0, r0), (l1, r1), (l2, r2)] = [-4.0, -7.0, -5.0].map(|y| one_paw(side, (x, y)).into());
    beat!(t 0.42, look(0.9 * sign, 0.0), eyes_both(Star), ears_both(0.9), paws(l0, r0));
    beat!(t 0.2, paws(l1, r1), kick(H, 8.0), eyes_both(Glad));
    beat!(t 0.5, paws(l2, r2));
    beat!(t 0.25, rest());
}

pub(crate) fn high_ten(t: &mut Script<'_>) {
    cue!(t look(0.0, 0.0), eyes_both(Star), ears_both(1.0));
    beat!(t 0.42, paws(Some((-4.0, -4.0)), Some((20.0, -4.0))));
    cue!(t eyes_both(Glad));
    for y in [-7.0, -5.0, -7.0, -5.0] {
        beat!(t 0.2, paws(Some((-4.0, y)), Some((20.0, y))), kick(H, 6.0));
    }
    beat!(t 0.3);
    beat!(t 0.25, rest());
}

pub(crate) fn pop(t: &mut Script<'_>) {
    beat!(t 0.5, rest(), eyes_both(Wide), ears_both(1.4), kick(H, 9.0 + 7.0 * t.params.power));
    beat!(t 0.7, eyes_both(Glad), kick(H, 5.0));
    beat!(t 0.2, rest());
}

pub(crate) fn busy(t: &mut Script<'_>) {
    beat!(t 0.35, kick(EarL, 8.0), kick(EarR, 8.0), look(0.0, 0.0), eyes_both(Open));
    beat!(t 0.13, eyes_both(Glad), to(Fy, 1.0));
    beat!(t 0.13, to(Fy, 0.0));
    beat!(t 0.35);
    beat!(t 0.3, eyes_both(Open), look(-1.0, 1.0));
}

pub(crate) fn comfort(t: &mut Script<'_>) {
    beat!(t 0.6, eyes_both(Plead), look(0.0, 0.0), ears_both(-1.0), kick(H, 4.0));
    if t.params.more {
        beat!(t 1.1, eyes_both(Glad), ears(0.0, 0.5), to(Tilt, 1.0), to(H, 5.0));
    } else {
        beat!(t 0.7, eyes_both(Glad), ears(-0.8, -0.5), to(Tilt, 1.0), to(H, 4.0));
    }
    beat!(t 0.3, rest());
}

pub(crate) fn drowsy(t: &mut Script<'_>) {
    beat!(t 0.6, eyes(Sly, Shut), ears_both(-0.5));
    beat!(t 0.9, eyes_both(Dream), to(Tilt, 1.0), kick(H, -3.0));
    beat!(t 0.2, to(Tilt, 0.0), rest());
}

pub(crate) fn big_yawn(t: &mut Script<'_>) {
    beat!(t play(MoveId::Yawn));
}

pub(crate) fn enough(t: &mut Script<'_>) {
    beat!(t play(MoveId::Dizzy));
    beat!(t play(MoveId::Hide));
}

pub(crate) fn flinch(t: &mut Script<'_>) {
    let (_, sign) = t.side();
    cue!(t eyes_both(Wide), ears_both(1.3), look(0.9 * sign, 0.0));
    beat!(t 0.5, to(Fx, -0.9 * sign), kick(H, -5.0));
    beat!(t 0.35, blink(None), to(Fx, 0.0));
}

pub(crate) fn drop(t: &mut Script<'_>) {
    let low = t.f.at(H) < 2.6;
    cue!(t rest(), eyes_both(Tight));
    if low {
        cue!(t kick(H, 12.0));
    }
    beat!(t 0.35);
    beat!(t 0.4, eyes_both(Dot), ears_both(-0.5));
    if t.params.hard {
        for side in [1.0, -1.0, 1.0, -1.0, 0.0] {
            cue!(t to(Fx, 0.9 * side), to(Tilt, side));
            beat!(t 0.13, kick(EarL, 8.0 * side), kick(EarR, -8.0 * side));
        }
    }
    beat!(t 0.45, eyes_both(Glad), ears_both(0.8), to(Tilt, 1.0));
    if t.due() && t.f.x() == t.f.home {
        t.f.rest();
        t.next = Some(StepOutcome::End(0.2));
    }
    let tilt = if t.f.x() < t.f.home { 1.0 } else { -1.0 };
    beat!(t 0.3, to(X, f64::from(t.f.home)), to(Tilt, tilt), kick(H, 5.0));
    beat!(t 0.3, kick(H, 5.0));
    beat!(t 0.3, kick(H, 5.0));
    beat!(t 0.2, rest());
}

pub(crate) fn hello_again(t: &mut Script<'_>) {
    beat!(t hop(9.0), eyes_both(Star), ears_both(1.3));
    if t.params.long {
        beat!(t hop(7.0), eyes_both(Love));
        beat!(t 0.3);
    }
    cue!(t eyes_both(Glad));
    for y in [-5.0, -4.0, -5.0, -4.0] {
        beat!(t 0.16, paws(Some((-4.0, y)), None));
    }
    beat!(t 0.3, rest());
}

pub(crate) fn wobble(t: &mut Script<'_>) {
    cue!(t eyes_both(Open));
    for side in [1.0, -1.0, 1.0, -1.0, 0.0] {
        cue!(t to(Tilt, side), to(Fx, 0.9 * side));
        beat!(t 0.12, kick(EarL, 9.0 * side), kick(EarR, -9.0 * side));
    }
    beat!(t 0.2, rest());
}
