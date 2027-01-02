//! Moves that show the work of a command and how it ends.

use super::{MoveFrame, MoveId, MoveParams, Script, StepOutcome, set_words, swing};
use crate::folio::EyeKind::{
    Dot, Dream, Glad, Love, Open, Plead, Sad, Shut, Sly, Star, Tight, Wide,
};
use crate::folio::SpringId::{Bow, Cross, EarL, EarR, Fx, Fy, Gx, H, Tilt};
use crate::folio::{Folio, Mood, SpringId};

fn stitch(f: &mut Folio, share: f64) {
    f.to(SpringId::Done, share);
    let tip = 2.0 * f64::from(f.long) * share;
    if tip < f64::from(2 * f.home - 8) {
        f.push_loop(tip, 3.4, 5.5, 0.55, None);
    } else {
        f.kick_many(&[(EarL, 5.0), (EarR, 5.0)]);
    }
}

fn tighten(f: &mut Folio) {
    for item in &mut f.thread {
        if item.age > 0.12 {
            item.close(0.0, 1.0);
        }
    }
}

/// Fills the thread at the end of a job.
fn fill_thread(f: &mut Folio) {
    f.bar = Some((0, f64::from(f.long)));
    f.faint = false;
}

/// Stops the thread at the place of an error.
fn stop_thread(f: &mut Folio) {
    f.mood = Some(Mood::Sorry);
    f.bar = Some((0, f64::from(f.px(13.0))));
    f.faint = true;
}

/// [`stop_thread`] with a knot, which stays from an earlier error.
fn stop_at_knot(f: &mut Folio) {
    stop_thread(f);
    if !f.thread.iter().any(|item| item.is_knot()) {
        let x = f64::from(f.px(34.0));
        f.push_knot(x, 6.0, 3.2, 0.4);
    }
}

pub(crate) fn hello(t: &mut Script<'_>) {
    if t.due() {
        t.f.set(H, -1.6);
        t.f.bar = None;
        t.f.eye = [Shut, Shut];
        t.f.next = [Shut, Shut];
    }
    t.open_eyes([t.beside(5), t.beside(15)], 3.4);
    beat!(t 0.42);
    for look in [-1, 1] {
        t.items(|eye| eye.set_look(Some(look)));
        beat!(t 0.24);
    }
    t.items(|eye| eye.close(0.0, 1.0));
    beat!(t 0.14);
    beat!(t 0.42, to(H, 5.0), ears_both(1.0), eyes_both(Open));
    cue!(t eyes_both(Glad));
    for y in [-5.0, -4.0, -5.0, -4.0, -5.0] {
        beat!(t 0.15, paws(Some((-4.0, y)), None));
    }
    beat!(t 0.2, paws(None, None));
    beat!(t 0.3, eyes_both(Open), look(-1.0, 0.0));
}

pub(crate) fn build(t: &mut Script<'_>) {
    let MoveParams { total, pace, .. } = t.params;
    if t.due() {
        t.f.set(SpringId::Done, 0.0);
        t.f.fills = true;
        t.f.faint = true;
    }
    cue!(t look(-1.0, 1.0), eyes_both(Open), to(H, 3.0));
    for i in t.rounds(total) {
        if t.due() {
            show_file(t.f, i + 1, total);
        }
        beat!(t(pace / 2.0));
        if t.due() {
            tighten(t.f);
        }
        beat!(t(pace / 2.0));
    }
    beat!(t 0.1, paws(None, None));
}

/// Shows that file `i` of `total` is done.
fn show_file(f: &mut Folio, i: u32, total: u32) {
    const NAMES: [&str; 3] = ["chapter-03.md", "chapter-12.md", "chapter-21.md"];
    let share = f64::from(i) / f64::from(total);
    stitch(f, share);
    let name = NAMES[((share * 3.0) as usize).min(2)];
    let seconds = f64::from(i) * 0.3;
    let detail = format!("{i}/{total}  {seconds:.1}s  {name}");
    set_words(f, &format!("Building {total} files"), &detail);
    if i == total / 4 {
        f.to(H, 4.0);
        f.ears(0.7, 0.0);
    } else if i == total / 3 {
        f.blink(None);
    } else if i == total / 2 {
        f.to(H, 5.0);
        f.eyes_both(Glad);
        f.ears_both(0.9);
        f.kick(H, 6.0);
    } else if i == total / 2 + 2 {
        f.eyes_both(Open);
        f.look(-1.0, 1.0);
        f.ears(0.0, 0.7);
    } else if i == total * 3 / 4 {
        f.to(H, 5.0);
        f.eyes_both(Wide);
        f.look(0.0, 1.0);
        f.ears_both(1.0);
    } else if share > 0.8 {
        if i % 2 == 1 {
            f.paws(Some((2.0, -1.0)), None);
        } else {
            f.paws(None, Some((14.0, -1.0)));
        }
        f.eyes_both(Star);
        f.look(0.0, 0.0);
    }
}

pub(crate) fn convert(t: &mut Script<'_>) {
    if t.due() {
        t.f.faint = true;
        t.f.clock = 46.0;
        set_words(t.f, "Typesetting book.pdf", "{s}");
    }
    let params = MoveParams {
        times: Some(t.params.times.unwrap_or(4)),
        ..MoveParams::default()
    };
    beat!(t new_move(MoveId::Pull, params));
}

pub(crate) fn think(t: &mut Script<'_>) {
    beat!(t 0.8, look(1.0, -1.0), to(H, 5.0), ears(0.6, 0.0), paws(None, Some((14.0, -1.0))));
    beat!(t 0.8, look(-1.0, -1.0), ears(0.0, 0.6), blink(None));
    cue!(t look(0.0, 0.0), eyes_both(Star), ears_both(1.2));
    beat!(t 0.6, to(Tilt, 0.0), to(H, 5.0), paws(None, None));
    beat!(t 0.3, rest());
}

pub(crate) fn bored(t: &mut Script<'_>) {
    if t.due() {
        t.f.faint = true;
    }
    cue!(t eyes_both(Sly), look(0.0, 0.0), ears(-0.5, 0.0));
    for _ in 0..2 {
        for y in [-1.0, 0.0, -1.0, 0.0, -1.0, 0.0] {
            beat!(t 0.15, paws(Some((-4.0, y)), None));
        }
        let x = if t.f.goal(Gx) < 1.0 { 1.0 } else { -1.0 };
        beat!(t 0.5, look(x, 0.0));
    }
    beat!(t 0.7, look(0.0, 0.0), paws(None, None), eyes_both(Dot));
    beat!(t 0.4, rest());
}

pub(crate) fn change(t: &mut Script<'_>) {
    if t.due() {
        set_words(t.f, "Watching 2 files", "");
    }
    beat!(t 0.45, push_bump(-4.0, t.px(78.0), Some(t.beside(-4)), 2));
    beat!(t 0.4, look(-1.0, 0.0), ears(0.8, 0.0));
    if t.due() {
        set_words(t.f, "Rebuilding notes.html", "");
    }
    beat!(t 0.6, eyes_both(Wide), ears_both(1.3), to(H, 6.0), kick(H, 8.0));
    beat!(t 0.5, to(H, 5.0), eyes_both(Open), look(-1.0, 1.0));
}

pub(crate) fn success(t: &mut Script<'_>) {
    if t.due() {
        t.f.mood = Some(Mood::Proud);
        fill_thread(t.f);
    }
    beat!(t 0.22, look(0.0, 0.0), eyes_both(Tight), to(H, 3.6), ears_both(-0.6));
    beat!(t 0.5, to(H, 6.0), ears_both(1.2), eyes_both(Glad), to(Bow, 1.0));
    beat!(t hop(8.0));
    beat!(t 0.12);
    beat!(t 0.6, eyes_both(Star));
    beat!(t 0.7, look(0.0, 1.0), eyes_both(Open), to(Cross, 0.6));
    beat!(t 0.6, eyes_both(Glad), to(Cross, 0.0), look(0.0, 0.0), to(Tilt, 1.0));
    beat!(t 0.6, to(Tilt, 0.0));
}

pub(crate) fn quick(t: &mut Script<'_>) {
    let times = t.params.times.unwrap_or(0);
    if t.due() {
        fill_thread(t.f);
    }
    if times > 12 {
        beat!(t 0.9, eyes_both(Glad));
        return;
    }
    let (left, right) = match times % 4 {
        1 => (Open, Glad),
        3 => (Star, Star),
        _ => (Glad, Glad),
    };
    beat!(t 0.25, to(H, 5.0), ears_both(1.0), eyes(left, right));
    match times % 4 {
        0 => beat!(t nod(2)),
        1 => {
            beat!(t 0.5, to(Tilt, 1.0));
            cue!(t to(Tilt, 0.0));
        }
        2 => beat!(t hop(8.0)),
        _ => {
            beat!(t 0.35, paws(Some((-4.0, -5.0)), None));
            cue!(t paws(None, None));
        }
    }
    beat!(t 0.5, eyes_both(Glad));
}

pub(crate) fn courage(t: &mut Script<'_>) {
    if t.due() {
        stop_at_knot(t.f);
    }
    beat!(t 0.7, eyes_both(Sad), ears_both(-2.0));
    beat!(t 0.6, eyes_both(Shut), to(H, 5.0), to(Fy, -1.0), ears_both(-0.6));
    cue!(t to(H, 4.0), to(Fy, 0.0), eyes_both(Tight), paws(Some((-6.0, -1.0)), None));
    for _ in 0..2 {
        if t.due() {
            t.f.thread.iter_mut().for_each(|item| item.add_speed(-30.0));
        }
        beat!(t 0.35);
    }
    beat!(t nod(2), paws(None, None), eyes_both(Open), look(0.0, 0.0), ears_both(0.5));
    beat!(t 0.6);
    beat!(t 0.4, ears_both(-1.0), eyes_both(Plead));
}

pub(crate) fn party(t: &mut Script<'_>) {
    if t.due() {
        t.f.mood = Some(Mood::Proud);
        fill_thread(t.f);
    }
    cue!(t look(0.0, 0.0), eyes_both(Star), ears_both(1.3));
    beat!(t 0.4, to(H, 6.0), to(Bow, 1.0));
    for i in 0..4 {
        let (left, right) = if i % 2 == 1 {
            ((-4.0, -6.0), (14.0, 0.0))
        } else {
            ((2.0, 0.0), (20.0, -6.0))
        };
        cue!(t paws(Some(left), Some(right)), to(Tilt, swing(i)), to(H, 6.0));
        beat!(t 0.34, eyes_both(Glad), kick(H, 5.0));
    }
    cue!(t paws(Some((-4.0, -7.0)), Some((20.0, -7.0))));
    beat!(t 1.1, eyes_both(Love), to(Tilt, 0.0));
    beat!(t 0.9, paws(None, None), eyes(Star, Glad), to(Tilt, 1.0));
    beat!(t 0.5, to(Tilt, 0.0), eyes_both(Glad));
}

pub(crate) fn warning(t: &mut Script<'_>) {
    if t.due() {
        fill_thread(t.f);
        let snag = t.f.push_loop(t.px(34.0), 3.0, 3.0, 0.3, None);
        t.items[0] = Some(snag);
    }
    beat!(t 0.35, look(0.0, 0.0), eyes_both(Open), to(H, 5.0), kick(EarL, 18.0));
    beat!(t 0.5, look(-1.0, 0.0), ears(1.0, -0.2));
    beat!(t 0.6, eyes(Open, Sly), to(Tilt, 1.0));
    beat!(t 0.22, paws(Some((-5.0, -1.0)), None));
    t.items(|snag| snag.add_speed(34.0));
    beat!(t 0.2);
    t.items(|snag| snag.add_speed(-30.0));
    beat!(t 0.5, paws(None, None));
    beat!(t 0.7, look(0.0, 0.0));
    beat!(t 0.8, to(Tilt, 0.0), eyes_both(Sly), look(-1.0, 0.0));
}

pub(crate) fn error(t: &mut Script<'_>) {
    if t.due() {
        stop_thread(t.f);
        let knot = t.f.push_knot(t.px(34.0), 6.0, 3.2, 0.4);
        t.items[0] = Some(knot);
    }
    beat!(t 0.6, eyes_both(Wide), look(-1.0, 0.0), ears_both(1.4), to(H, 5.0), kick(H, 8.0));
    beat!(t 0.4, eyes_both(Dot), ears_both(-1.0));
    beat!(t 0.8, ears_both(-2.0), to(H, 4.0), eyes_both(Plead));
    beat!(t 0.7, eyes_both(Sad), look(-1.0, 1.0), to(Fy, 0.0));
    beat!(t 0.25, paws(Some((-6.0, -1.0)), None));
    t.items(|knot| knot.add_speed(-30.0));
    beat!(t 0.5, paws(Some((-4.0, 0.0)), None));
    cue!(t paws(None, None), look(0.0, 0.0), eyes_both(Plead));
    beat!(t 1.0, kick(EarL, 4.0), kick(EarR, 4.0));
}

pub(crate) fn again(t: &mut Script<'_>) {
    if t.due() {
        stop_at_knot(t.f);
    }
    cue!(t ears_both(-2.0), to(H, 5.0), eyes_both(Shut));
    beat!(t 0.9, paws(Some((3.0, -4.6)), Some((11.0, -4.6))));
    for x in [0.9, -0.9, 0.9, -0.9, 0.0] {
        beat!(t 0.16, to(Fx, x));
    }
    beat!(t 0.9, paws(Some((3.0, -1.0)), Some((11.0, -4.6))), eyes(Plead, Shut));
    beat!(t 0.8, paws(None, None), eyes_both(Plead), to(H, 4.0));
}

pub(crate) fn relief(t: &mut Script<'_>) {
    if t.due() {
        t.f.mood = Some(Mood::Proud);
        t.f.thread.iter_mut().for_each(|item| item.close(0.0, 0.8));
    }
    beat!(t 0.45, eyes_both(Open), ears_both(-0.8), look(-1.0, 0.0));
    if t.due() {
        t.f.set(SpringId::Done, t.px(13.0) / f64::from(t.f.long));
        t.f.fills = true;
        t.f.faint = true;
    }
    beat!(t 0.45, to(SpringId::Done, 1.0), ears_both(0.4));
    beat!(t 0.5, eyes_both(Shut), to(H, 5.0), to(Fy, -1.0));
    beat!(t 0.45, to(H, 3.8), to(Fy, 0.0), ears_both(-0.6));
    beat!(t 1.2, eyes_both(Glad), to(H, 6.0), ears_both(1.0), to(Bow, 1.0));
    beat!(t 0.8, eyes_both(Star));
    if t.params.big {
        beat!(t play(MoveId::Party));
    }
}

pub(crate) fn sleep(t: &mut Script<'_>) {
    beat!(t 0.6, eyes_both(Sly), ears_both(-0.4));
    beat!(t 0.35, eyes_both(Shut), to(H, 3.6));
    beat!(t 0.4, eyes_both(Sly), to(H, 4.2));
    cue!(t eyes_both(Dream), to(H, 4.0), ears_both(-1.0));
    if t.due() {
        t.f.sleepy = Some(0.0);
        t.f.time = 0.0;
        let bubble = t.f.push_loop(t.beside(-6), 1.0, 0.9, 0.9, None);
        t.items[0] = Some(bubble);
    }
    let breath = t.f.pace / 2.0;
    for _ in t.rounds(t.params.breaths) {
        for size in [4.2, 1.2] {
            t.items(|bubble| bubble.set_goal(size));
            beat!(t(breath));
        }
    }
    if t.params.breaths > 2 {
        beat!(t 0.8, kick(EarL, -14.0));
    }
}

pub(crate) fn wake(t: &mut Script<'_>) {
    if t.due() {
        t.f.sleepy = None;
    }
    cue!(t eyes_both(Dot), to(H, 6.0), ears_both(1.4), kick(H, 9.0));
    beat!(t 0.55, push_bump(t.beside(-4), -t.px(100.0), None, 1));
    cue!(t eyes_both(Tight), to(H, 4.0), ears_both(0.0));
    for x in [0.9, -0.9, 0.9, -0.9, 0.0] {
        beat!(t 0.1, to(Fx, x), kick(EarL, 6.0 * x), kick(EarR, -6.0 * x));
    }
    beat!(t 0.5, eyes_both(Open));
}

pub(crate) fn goodbye(t: &mut Script<'_>) {
    cue!(t look(0.0, 0.0), eyes_both(Glad), to(H, 5.0), ears_both(0.8));
    for y in [-5.0, -4.0, -5.0, -4.0, -5.0] {
        beat!(t 0.16, paws(None, Some((20.0, y))));
    }
    beat!(t 0.5, paws(None, None), to(H, 1.4), eyes_both(Open), ears_both(0.3));
    beat!(t 0.35, blink(None));
    beat!(t 0.9, to(H, -2.2), push_bump(t.beside(10), -t.px(110.0), None, 1));
}
