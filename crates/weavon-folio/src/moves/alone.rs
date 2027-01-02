//! Idle moves that Folio performs alone.

use super::{MoveFrame, Script, StepOutcome, swing};
use crate::folio::EyeKind::{Dot, Glad, Half, Love, Open, Shut, Sly, Star, Tight, Wide};
use crate::folio::SpringId::{Cross, EarL, EarR, Fx, Fy, Gx, Gy, H, Mouth, Nose, Tilt, X};

pub(crate) fn blink(t: &mut Script<'_>) {
    beat!(t 0.7, blink(None));
}

pub(crate) fn blink_twice(t: &mut Script<'_>) {
    beat!(t 0.24, blink(None));
    beat!(t 0.7, blink(None));
}

pub(crate) fn look_around(t: &mut Script<'_>) {
    beat!(t 0.7, look(-1.0, 0.0));
    beat!(t 0.35, look(-1.0, 1.0));
    beat!(t 0.8, look(1.0, 0.0), ears(0.0, 0.7));
    beat!(t 0.6, look(0.0, -1.0), ears_both(0.4));
    beat!(t 0.4, look(0.0, 0.0), ears_both(0.0));
}

pub(crate) fn ear_flick(t: &mut Script<'_>) {
    beat!(t 0.22, kick(EarR, -26.0));
    beat!(t 0.7, kick(EarR, 20.0), look(1.0, -1.0));
    beat!(t 0.4, look(0.0, 0.0));
}

pub(crate) fn sniff(t: &mut Script<'_>) {
    beat!(t 0.3, to(Cross, 1.0), to(Gy, 1.0), ears_both(0.4));
    for x in [1.0, -1.0, 1.0, -1.0, 0.0] {
        beat!(t 0.13, to(Nose, x));
    }
    beat!(t 0.3);
    beat!(t 0.4, to(Cross, 0.0), to(Gy, 0.0), ears_both(0.0));
}

pub(crate) fn tilt(t: &mut Script<'_>) {
    beat!(t 0.9, to(Tilt, 1.0), to(H, 5.0), ears(0.8, -0.3));
    beat!(t 0.5, blink(None));
    beat!(t 0.9, to(Tilt, -1.0), ears(-0.3, 0.8));
    beat!(t 0.4, rest());
}

pub(crate) fn stretch(t: &mut Script<'_>) {
    beat!(t 0.45, eyes_both(Tight), to(H, 3.6), ears_both(-0.8));
    beat!(t 0.75, to(H, 6.0), ears_both(1.4), paws(Some((0.0, 0.0)), Some((16.0, 0.0))));
    beat!(t 0.7, to(H, 4.0), ears_both(0.0), eyes_both(Glad), paws(None, None));
    beat!(t 0.3, eyes_both(Open));
}

pub(crate) fn yawn(t: &mut Script<'_>) {
    beat!(t 0.6, eyes_both(Sly), ears_both(-0.4));
    beat!(t 1.0, eyes_both(Shut), to(H, 6.0), to(Mouth, 2.2), to(Fy, -1.0), ears_both(-1.0));
    beat!(t 0.45, to(H, 4.0), to(Mouth, 0.0), to(Fy, 0.0), ears_both(0.0));
    beat!(t 0.5, eyes_both(Sly));
    beat!(t 0.5, eyes_both(Open));
}

pub(crate) fn hum(t: &mut Script<'_>) {
    cue!(t eyes_both(Glad), to(H, 5.0));
    for _ in 0..3 {
        beat!(t 0.36, to(Fx, -1.0), to(Tilt, -1.0), ears(-0.2, 0.9), paws(Some((2.0, -1.0)), None));
        beat!(t 0.36, to(Fx, 1.0), to(Tilt, 1.0), ears(0.9, -0.2), paws(None, Some((14.0, -1.0))));
    }
    beat!(t 0.4, rest());
}

pub(crate) fn peekaboo(t: &mut Script<'_>) {
    const OVER_LEFT: (f64, f64) = (3.0, -4.6);
    const OVER_RIGHT: (f64, f64) = (11.0, -4.6);
    beat!(t 0.2, to(H, 5.0));
    beat!(t 1.0, eyes_both(Shut), paws(Some(OVER_LEFT), Some(OVER_RIGHT)));
    beat!(t 0.8, paws(Some((3.0, -1.0)), Some(OVER_RIGHT)), eyes(Open, Shut), ears(0.7, 0.0));
    beat!(t 0.6, eyes_both(Shut), paws(Some(OVER_LEFT), Some(OVER_RIGHT)), ears_both(0.0));
    beat!(t hop(9.0), paws(None, None), eyes_both(Star), ears_both(1.2));
    beat!(t 0.7);
    beat!(t 0.3, rest());
}

pub(crate) fn hide(t: &mut Script<'_>) {
    beat!(t 0.3, look(-1.0, 0.0));
    beat!(t 0.5, to(H, -1.6));
    beat!(t 0.25, set(X, t.px(6.0)));
    beat!(t 0.4, to(H, 1.0), look(0.0, 0.0));
    beat!(t 0.22, kick(EarL, 22.0));
    beat!(t 0.22, kick(EarR, 22.0));
    beat!(t 0.6, to(H, 3.0), look(1.0, 0.0));
    beat!(t 0.5, blink(None));
    beat!(t 0.5, look(-1.0, 0.0));
    beat!(t 0.5, to(H, -1.6));
    beat!(t 0.2, set(X, f64::from(t.f.home)));
    beat!(t 0.9, eyes_both(Star), look(0.0, 0.0), to(H, 5.0), ears_both(1.0));
    beat!(t 0.3, rest());
}

pub(crate) fn wink(t: &mut Script<'_>) {
    beat!(t 0.8, look(0.0, 0.0), eyes(Open, Glad), to(Tilt, 1.0), to(H, 5.0), ears(0.9, 0.0));
    beat!(t 0.4, rest());
}

pub(crate) fn sneeze(t: &mut Script<'_>) {
    beat!(t 0.3, eyes_both(Half), to(Cross, 1.0), to(Nose, 1.0));
    beat!(t 0.5, to(Nose, -1.0), to(H, 4.6), eyes_both(Shut), ears_both(-0.6));
    cue!(t eyes_both(Tight), to(Nose, 0.0), to(H, 3.6));
    cue!(t kick(EarL, 24.0), kick(EarR, 24.0), kick(H, -9.0));
    beat!(t 0.5, push_bump(f64::from(2 * t.f.x() - 4), -t.px(110.0), None, 1));
    beat!(t 0.6, to(H, 4.0), to(Cross, 0.0), ears_both(0.0), eyes_both(Dot));
    beat!(t 0.4, eyes_both(Open));
}

pub(crate) fn dizzy(t: &mut Script<'_>) {
    const AROUND: [(f64, f64); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    cue!(t eyes_both(Wide), ears_both(-0.5));
    for (x, y) in AROUND.into_iter().cycle().take(14) {
        beat!(t 0.09, to(Gx, x), to(Gy, y), to(Fx, 0.8 * x));
    }
    beat!(t 0.35, look(0.0, 0.0), eyes_both(Tight), to(Fx, 0.0));
    beat!(t 0.4, rest());
}

pub(crate) fn giggle(t: &mut Script<'_>) {
    cue!(t eyes_both(Tight), to(H, 5.0), ears_both(0.5));
    for i in 0..8 {
        beat!(t 0.11, kick(H, 4.0), to(Fx, 0.9 * swing(i)));
    }
    beat!(t 0.6, to(Fx, 0.0), eyes_both(Glad));
    beat!(t 0.4, rest());
}

pub(crate) fn shy(t: &mut Script<'_>) {
    cue!(t look(1.0, 1.0), to(H, 5.0), ears_both(-0.7));
    beat!(t 0.8, paws(Some((0.0, -1.0)), Some((16.0, -1.0))));
    beat!(t 0.7, blink(None), look(-1.0, 1.0));
    beat!(t 0.8, eyes_both(Glad), look(0.0, 0.0), ears_both(0.2));
    beat!(t 0.4, rest());
}

pub(crate) fn love(t: &mut Script<'_>) {
    cue!(t eyes_both(Love), to(H, 5.0), ears_both(0.9));
    for i in 0..4 {
        beat!(t 0.36, to(Tilt, swing(i)));
    }
    beat!(t 0.3, to(Tilt, 0.0));
    beat!(t 0.4, rest());
}

pub(crate) fn yes(t: &mut Script<'_>) {
    beat!(t 0.2, eyes_both(Glad), to(H, 5.0), ears_both(0.5));
    beat!(t nod(3));
    beat!(t 0.3);
    beat!(t 0.4, rest());
}

pub(crate) fn no(t: &mut Script<'_>) {
    beat!(t 0.2, eyes_both(Shut), to(H, 5.0), ears_both(-0.4));
    for x in [0.9, -0.9, 0.9, -0.9, 0.0] {
        beat!(t 0.17, to(Fx, x));
    }
    beat!(t 0.7, eyes_both(Sly));
    beat!(t 0.4, rest());
}
