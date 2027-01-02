//! Moves that Folio performs with the thread of Purl.

use super::{MoveFrame, Script, StepOutcome};
use crate::folio::EyeKind::{Dot, Glad, Open, Star, Tight, Wide};
use crate::folio::SpringId::{EarL, EarR, H, Tilt, X};

pub(crate) fn pluck(t: &mut Script<'_>) {
    beat!(t 0.35, look(-1.0, 1.0), paws(Some((-4.0, -1.0)), None));
    cue!(t paws(Some((-4.0, 0.0)), None), ears_both(0.6));
    beat!(t 0.75, push_bump(t.beside(-4), -t.px(104.0), None, 1));
    cue!(t paws(None, None), to(Tilt, 1.0));
    beat!(t 0.75, push_bump(-4.0, t.px(84.0), Some(t.beside(-4)), 1));
    beat!(t hop(11.0), to(Tilt, 0.0), eyes_both(Wide), ears_both(1.3));
    beat!(t 0.8, eyes_both(Glad));
    beat!(t 0.4, rest());
}

pub(crate) fn purl(t: &mut Script<'_>) {
    let center = t.px(25.0);
    t.open_eyes([center - 5.0, center + 5.0], 3.0);
    beat!(t 0.6, look(0.0, 0.0));
    t.items(|eye| eye.set_look(Some(1)));
    beat!(t 0.4);
    beat!(t 0.8, eyes_both(Wide), look(-1.0, 0.0), ears_both(1.2), kick(H, 5.0));
    t.items(|eye| eye.set_goal(1.0));
    beat!(t 0.14);
    t.items(|eye| eye.set_goal(5.0));
    beat!(t 0.4);
    beat!(t 0.6, to(Tilt, 1.0), eyes_both(Open), blink(None));
    beat!(t 0.25, to(Tilt, 0.0), to(H, 5.0), eyes_both(Glad), paws(Some((-4.0, -4.0)), None));
    for y in [-5.0, -4.0, -5.0, -4.0] {
        beat!(t 0.16, paws(Some((-4.0, y)), None));
    }
    t.items(|eye| eye.set_look(Some(0)));
    beat!(t 0.3, paws(None, None));
    t.items(|eye| eye.close(0.0, 0.9));
    beat!(t 0.3);
    beat!(t 0.4, rest(), look(-1.0, 0.0));
    beat!(t 0.4, look(0.0, 0.0));
}

pub(crate) fn pull(t: &mut Script<'_>) {
    let times = t.params.times.unwrap_or(3);
    for i in t.rounds(times) {
        if i == 0 {
            cue!(t eyes_both(Open), to(H, 5.0));
        }
        cue!(t push_bump(-4.0, t.px(62.0), Some(t.beside(-4)), 2));
        beat!(t 0.5, look(-1.0, 1.0), paws(Some((-3.0, -1.0)), Some((14.0, 0.0))));
        cue!(t paws(Some((-1.0, 0.0)), Some((14.0, 0.0))));
        beat!(t 0.42, eyes_both(Tight), to(H, 4.0));
        cue!(t eyes_both(if i + 1 == times { Glad } else { Open }), to(H, 5.0), look(0.0, 0.0));
        beat!(t 0.26, kick(EarL, 9.0), kick(EarR, 9.0), kick(H, 4.0));
    }
    beat!(t 0.35, paws(None, None));
    beat!(t 0.3, rest());
}

pub(crate) fn slide(t: &mut Script<'_>) {
    beat!(t 0.25, look(-1.0, 0.0), eyes_both(Glad), ears(0.8, 0.4));
    beat!(t 0.95, to(X, 3.0), to(Tilt, -1.0));
    beat!(t 0.5, to(Tilt, 0.0), look(1.0, 0.0), eyes_both(Star), kick(H, 6.0), ears(0.4, 0.8));
    beat!(t 0.95, eyes_both(Glad), to(X, f64::from(t.f.home)), to(Tilt, 1.0));
    beat!(t 0.5, rest(), kick(H, 6.0));
}

pub(crate) fn chase(t: &mut Script<'_>) {
    cue!(t look(-1.0, 1.0), ears_both(0.9));
    if t.due() {
        let ball = t.f.push_bump(t.beside(-10), -t.px(46.0), None, 2);
        t.items[0] = Some(ball);
    }
    beat!(t 0.3);
    cue!(t eyes_both(Star));
    for i in 0..44 {
        let ball = t.items[0].and_then(|id| t.f.thread_item(id));
        let x = ball.map_or(2.0, |ball| (ball.x() / 2.0 + 5.0).max(2.0));
        cue!(t to(X, x));
        if i % 9 == 0 {
            cue!(t kick(H, 8.0), kick(EarL, -3.0), kick(EarR, -3.0));
        }
        beat!(t(1.0 / 30.0));
    }
    beat!(t 0.7, eyes_both(Dot), look(0.0, 0.0), ears_both(0.0));
    beat!(t 0.14, to(Tilt, 1.0), push_bump(-6.0, t.px(62.0), None, 2));
    beat!(t 0.35, eyes_both(Wide), to(H, 6.0), to(Tilt, 0.0), ears_both(1.3));
    cue!(t eyes_both(Glad), look(1.0, 0.0), to(H, 5.0), to(X, f64::from(t.f.home)));
    for _ in 0..3 {
        beat!(t 0.3, kick(H, 7.0), kick(EarL, -3.0), kick(EarR, -3.0));
    }
    beat!(t 0.4, rest());
}

pub(crate) fn ride(t: &mut Script<'_>) {
    beat!(t 0.8, push_bump(-6.0, t.px(56.0), None, 2), look(-1.0, 1.0));
    beat!(t 0.32, eyes_both(Wide), ears_both(1.0));
    cue!(t to(H, 6.0), eyes_both(Glad));
    beat!(t 0.22, kick(EarL, -6.0), kick(EarR, -6.0), to(Tilt, -1.0));
    beat!(t 0.2, to(Tilt, 1.0));
    beat!(t 0.8, to(H, 4.0), to(Tilt, 0.0), eyes_both(Star), look(1.0, 1.0));
    beat!(t 0.4, rest());
}
