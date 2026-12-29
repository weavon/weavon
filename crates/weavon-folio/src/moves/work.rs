use crate::folio::{EyeKind, Folio, Mood, SpringId};
use crate::moves::{MoveFrame, MoveId, MoveParams, StepOutcome, set_words};

pub(crate) fn step_work(
    frame: &mut MoveFrame,
    f: &mut Folio,
    id: MoveId,
    params: MoveParams,
) -> StepOutcome {
    match id {
        MoveId::Hello => step_hello(frame, f),
        MoveId::Build => step_build(frame, f, params.total, params.pace),
        MoveId::Convert => step_convert(frame, f, params.times.unwrap_or(4)),
        MoveId::Think => step_think(frame, f),
        MoveId::Bored => step_bored(frame, f),
        MoveId::Change => step_change(frame, f),
        MoveId::Success => step_success(frame, f),
        MoveId::Quick => step_quick(frame, f, params.times.unwrap_or(0)),
        MoveId::Courage => step_courage(frame, f),
        MoveId::Party => step_party(frame, f),
        MoveId::Warning => step_warning(frame, f),
        MoveId::Error => step_error(frame, f),
        MoveId::Again => step_again(frame, f),
        MoveId::Relief => step_relief(frame, f, params.big),
        MoveId::Sleep => step_sleep(frame, f, params.breaths),
        MoveId::Wake => step_wake(frame, f),
        MoveId::Goodbye => step_goodbye(frame, f),
        _ => StepOutcome::Done,
    }
}

fn stitch(f: &mut Folio, share: f64) {
    f.to(SpringId::Done, share);
    let tip = 2.0 * f64::from(f.long) * share;
    if tip < f64::from(2 * f.home - 8) {
        f.push_loop(tip, 3.4, 5.5, 0.55, None);
    } else {
        f.kick_many(&[(SpringId::EarL, 5.0), (SpringId::EarR, 5.0)]);
    }
}

fn tighten(f: &mut Folio) {
    for item in &mut f.thread {
        if item.age > 0.12 {
            item.close(0.0, 1.0);
        }
    }
}

fn step_hello(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const WAVES: [f64; 4] = [-4.0, -5.0, -4.0, -5.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.set(SpringId::H, -1.6);
            f.bar = None;
            f.eye = [EyeKind::Shut, EyeKind::Shut];
            f.next = [EyeKind::Shut, EyeKind::Shut];
            let left = f.push_loop(f64::from(2 * f.home + 5), 5.0, 3.4, 0.5, Some(0));
            let right = f.push_loop(f64::from(2 * f.home + 15), 5.0, 3.4, 0.5, Some(0));
            frame.items = [Some(left), Some(right)];
            StepOutcome::Wait(0.42)
        }
        1 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.set_look(Some(-1));
                }
            }
            StepOutcome::Wait(0.24)
        }
        2 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.set_look(Some(1));
                }
            }
            StepOutcome::Wait(0.24)
        }
        3 => {
            for id in frame.items.into_iter().flatten() {
                if let Some(eye) = f.thread_item_mut(id) {
                    eye.close(0.0, 1.0);
                }
            }
            StepOutcome::Wait(0.14)
        }
        4 => {
            f.to(SpringId::H, 5.0);
            f.ears_both(1.0);
            f.eyes_both(EyeKind::Open);
            StepOutcome::Wait(0.42)
        }
        5 => {
            f.eyes_both(EyeKind::Glad);
            f.paws(Some((-4.0, -5.0)), None);
            StepOutcome::Wait(0.15)
        }
        6..=9 => {
            f.paws(Some((-4.0, WAVES[(s - 6) as usize])), None);
            StepOutcome::Wait(0.15)
        }
        10 => {
            f.paws(None, None);
            StepOutcome::Wait(0.2)
        }
        11 => {
            f.eyes_both(EyeKind::Open);
            f.look(-1.0, 0.0);
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_build(frame: &mut MoveFrame, f: &mut Folio, total: u32, pace: f64) -> StepOutcome {
    const NAMES: [&str; 3] = ["chapter-03.md", "chapter-12.md", "chapter-21.md"];
    let s = frame.step;
    frame.step += 1;
    let total_steps = total * 2;
    if s < total_steps {
        if s == 0 {
            f.set(SpringId::Done, 0.0);
            f.fills = true;
            f.faint = true;
            f.look(-1.0, 1.0);
            f.eyes_both(EyeKind::Open);
            f.to(SpringId::H, 3.0);
        }
        if s.is_multiple_of(2) {
            let i = s / 2 + 1;
            let share = f64::from(i) / f64::from(total);
            stitch(f, share);
            let name_idx = ((share * 3.0) as usize).min(2);
            let title = format!("Building {total} files");
            let detail = format!(
                "{i}/{total}  {:.1}s  {}",
                f64::from(i) * 0.3,
                NAMES[name_idx]
            );
            set_words(f, &title, &detail);
            if i == total / 4 {
                f.to(SpringId::H, 4.0);
                f.ears(0.7, 0.0);
            } else if i == total / 3 {
                f.blink(None);
            } else if i == total / 2 {
                f.to(SpringId::H, 5.0);
                f.eyes_both(EyeKind::Glad);
                f.ears_both(0.9);
                f.kick(SpringId::H, 6.0);
            } else if i == total / 2 + 2 {
                f.eyes_both(EyeKind::Open);
                f.look(-1.0, 1.0);
                f.ears(0.0, 0.7);
            } else if i == total * 3 / 4 {
                f.to(SpringId::H, 5.0);
                f.eyes_both(EyeKind::Wide);
                f.look(0.0, 1.0);
                f.ears_both(1.0);
            } else if share > 0.8 {
                if i % 2 == 1 {
                    f.paws(Some((2.0, -1.0)), None);
                } else {
                    f.paws(None, Some((14.0, -1.0)));
                }
                f.eyes_both(EyeKind::Star);
                f.look(0.0, 0.0);
            }
            StepOutcome::Wait(pace / 2.0)
        } else {
            tighten(f);
            StepOutcome::Wait(pace / 2.0)
        }
    } else if s == total_steps {
        f.paws(None, None);
        StepOutcome::Wait(0.1)
    } else {
        StepOutcome::Done
    }
}

fn step_convert(frame: &mut MoveFrame, f: &mut Folio, times: u32) -> StepOutcome {
    if frame.step == 0 {
        frame.step = 1;
        f.faint = true;
        f.clock = 46.0;
        set_words(f, "Typesetting book.pdf", "{s}");
        return StepOutcome::Push(MoveFrame::new_move(
            MoveId::Pull,
            MoveParams {
                times: Some(times),
                ..MoveParams::default()
            },
        ));
    }
    StepOutcome::Done
}

fn step_think(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(1.0, -1.0);
            f.to(SpringId::H, 5.0);
            f.ears(0.6, 0.0);
            f.paws(None, Some((14.0, -1.0)));
            StepOutcome::Wait(0.8)
        }
        1 => {
            f.look(-1.0, -1.0);
            f.ears(0.0, 0.6);
            f.blink(None);
            StepOutcome::Wait(0.8)
        }
        2 => {
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Star);
            f.ears_both(1.2);
            f.to_many(&[(SpringId::Tilt, 0.0), (SpringId::H, 5.0)]);
            f.paws(None, None);
            StepOutcome::Wait(0.6)
        }
        3 => {
            f.rest();
            StepOutcome::Wait(0.3)
        }
        _ => StepOutcome::Done,
    }
}

fn step_bored(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    if s < 14 {
        if s == 0 {
            f.faint = true;
            f.eyes_both(EyeKind::Sly);
            f.look(0.0, 0.0);
            f.ears(-0.5, 0.0);
        }
        let sub = s % 7;
        if sub < 6 {
            if sub.is_multiple_of(2) {
                f.paws(Some((-4.0, -1.0)), None);
            } else {
                f.paws(Some((-4.0, 0.0)), None);
            }
            StepOutcome::Wait(0.15)
        } else {
            let next_gx = if f.goal(SpringId::Gx) < 1.0 {
                1.0
            } else {
                -1.0
            };
            f.look(next_gx, 0.0);
            StepOutcome::Wait(0.5)
        }
    } else if s == 14 {
        f.look(0.0, 0.0);
        f.paws(None, None);
        f.eyes_both(EyeKind::Dot);
        StepOutcome::Wait(0.7)
    } else if s == 15 {
        f.rest();
        StepOutcome::Wait(0.4)
    } else {
        StepOutcome::Done
    }
}

fn step_change(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            set_words(f, "Watching 2 files", "");
            let speed = f64::from(f.px(78.0));
            let stop = f64::from(2 * f.home - 4);
            f.push_bump(-4.0, speed, Some(stop), 2);
            StepOutcome::Wait(0.45)
        }
        1 => {
            f.look(-1.0, 0.0);
            f.ears(0.8, 0.0);
            StepOutcome::Wait(0.4)
        }
        2 => {
            f.eyes_both(EyeKind::Wide);
            f.ears_both(1.3);
            f.to(SpringId::H, 6.0);
            f.kick(SpringId::H, 8.0);
            set_words(f, "Rebuilding notes.html", "");
            StepOutcome::Wait(0.6)
        }
        3 => {
            f.to(SpringId::H, 5.0);
            f.eyes_both(EyeKind::Open);
            f.look(-1.0, 1.0);
            StepOutcome::Wait(0.5)
        }
        _ => StepOutcome::Done,
    }
}

fn step_success(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.mood = Some(Mood::Proud);
            f.bar = Some((0, f64::from(f.long)));
            f.faint = false;
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Tight);
            f.to(SpringId::H, 3.6);
            f.ears_both(-0.6);
            StepOutcome::Wait(0.22)
        }
        1 => {
            f.to(SpringId::H, 6.0);
            f.ears_both(1.2);
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::Bow, 1.0);
            StepOutcome::Wait(0.5)
        }
        2 => StepOutcome::Push(MoveFrame::hop(8.0)),
        3 => StepOutcome::Wait(0.12),
        4 => {
            f.eyes_both(EyeKind::Star);
            StepOutcome::Wait(0.6)
        }
        5 => {
            f.look(0.0, 1.0);
            f.eyes_both(EyeKind::Open);
            f.to(SpringId::Cross, 0.6);
            StepOutcome::Wait(0.7)
        }
        6 => {
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::Cross, 0.0);
            f.look(0.0, 0.0);
            f.to(SpringId::Tilt, 1.0);
            StepOutcome::Wait(0.6)
        }
        7 => {
            f.to(SpringId::Tilt, 0.0);
            StepOutcome::Wait(0.6)
        }
        _ => StepOutcome::Done,
    }
}

fn step_quick(frame: &mut MoveFrame, f: &mut Folio, times: u32) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    if times > 12 {
        if s == 0 {
            f.bar = Some((0, f64::from(f.long)));
            f.faint = false;
            f.eyes_both(EyeKind::Glad);
            return StepOutcome::Wait(0.9);
        }
        return StepOutcome::Done;
    }
    let way = times % 4;
    match s {
        0 => {
            f.bar = Some((0, f64::from(f.long)));
            f.faint = false;
            f.to(SpringId::H, 5.0);
            f.ears_both(1.0);
            let left = match way {
                1 => EyeKind::Open,
                3 => EyeKind::Star,
                _ => EyeKind::Glad,
            };
            let right = if way == 3 {
                EyeKind::Star
            } else {
                EyeKind::Glad
            };
            f.eyes(left, right);
            StepOutcome::Wait(0.25)
        }
        1 => match way {
            0 => StepOutcome::Push(MoveFrame::nod(2)),
            1 => {
                f.to(SpringId::Tilt, 1.0);
                StepOutcome::Wait(0.5)
            }
            2 => StepOutcome::Push(MoveFrame::hop(8.0)),
            _ => {
                f.paws(Some((-4.0, -5.0)), None);
                StepOutcome::Wait(0.35)
            }
        },
        2 => {
            if way == 1 {
                f.to(SpringId::Tilt, 0.0);
            } else if way == 3 {
                f.paws(None, None);
            }
            f.eyes_both(EyeKind::Glad);
            StepOutcome::Wait(0.5)
        }
        _ => StepOutcome::Done,
    }
}

fn step_courage(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.mood = Some(Mood::Sorry);
            f.bar = Some((0, f64::from(f.px(13.0))));
            f.faint = true;
            if !f.thread.iter().any(|item| item.is_knot()) {
                let x = f64::from(f.px(34.0));
                f.push_knot(x, 6.0, 3.2, 0.4);
            }
            f.eyes_both(EyeKind::Sad);
            f.ears_both(-2.0);
            StepOutcome::Wait(0.7)
        }
        1 => {
            f.eyes_both(EyeKind::Shut);
            f.to_many(&[(SpringId::H, 5.0), (SpringId::Fy, -1.0)]);
            f.ears_both(-0.6);
            StepOutcome::Wait(0.6)
        }
        2 => {
            f.to_many(&[(SpringId::H, 4.0), (SpringId::Fy, 0.0)]);
            f.eyes_both(EyeKind::Tight);
            f.paws(Some((-6.0, -1.0)), None);
            for item in &mut f.thread {
                item.add_speed(-30.0);
            }
            StepOutcome::Wait(0.35)
        }
        3 => {
            for item in &mut f.thread {
                item.add_speed(-30.0);
            }
            StepOutcome::Wait(0.35)
        }
        4 => {
            f.paws(None, None);
            f.eyes_both(EyeKind::Open);
            f.look(0.0, 0.0);
            f.ears_both(0.5);
            StepOutcome::Push(MoveFrame::nod(2))
        }
        5 => StepOutcome::Wait(0.6),
        6 => {
            f.ears_both(-1.0);
            f.eyes_both(EyeKind::Plead);
            StepOutcome::Wait(0.4)
        }
        _ => StepOutcome::Done,
    }
}

fn step_party(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.mood = Some(Mood::Proud);
            f.bar = Some((0, f64::from(f.long)));
            f.faint = false;
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Star);
            f.ears_both(1.3);
            f.to(SpringId::H, 6.0);
            f.to(SpringId::Bow, 1.0);
            StepOutcome::Wait(0.4)
        }
        1..=4 => {
            let i = s - 1;
            if i % 2 == 1 {
                f.paws(Some((-4.0, -6.0)), Some((14.0, 0.0)));
                f.to_many(&[(SpringId::Tilt, 1.0), (SpringId::H, 6.0)]);
            } else {
                f.paws(Some((2.0, 0.0)), Some((20.0, -6.0)));
                f.to_many(&[(SpringId::Tilt, -1.0), (SpringId::H, 6.0)]);
            }
            f.eyes_both(EyeKind::Glad);
            f.kick(SpringId::H, 5.0);
            StepOutcome::Wait(0.34)
        }
        5 => {
            f.paws(Some((-4.0, -7.0)), Some((20.0, -7.0)));
            f.eyes_both(EyeKind::Love);
            f.to(SpringId::Tilt, 0.0);
            StepOutcome::Wait(1.1)
        }
        6 => {
            f.paws(None, None);
            f.eyes(EyeKind::Star, EyeKind::Glad);
            f.to(SpringId::Tilt, 1.0);
            StepOutcome::Wait(0.9)
        }
        7 => {
            f.to(SpringId::Tilt, 0.0);
            f.eyes_both(EyeKind::Glad);
            StepOutcome::Wait(0.5)
        }
        _ => StepOutcome::Done,
    }
}

fn step_warning(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.bar = Some((0, f64::from(f.long)));
            f.faint = false;
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Open);
            f.to(SpringId::H, 5.0);
            let x = f64::from(f.px(34.0));
            let snag = f.push_loop(x, 3.0, 3.0, 0.3, None);
            frame.items[0] = Some(snag);
            f.kick(SpringId::EarL, 18.0);
            StepOutcome::Wait(0.35)
        }
        1 => {
            f.look(-1.0, 0.0);
            f.ears(1.0, -0.2);
            StepOutcome::Wait(0.5)
        }
        2 => {
            f.eyes(EyeKind::Open, EyeKind::Sly);
            f.to(SpringId::Tilt, 1.0);
            StepOutcome::Wait(0.6)
        }
        3 => {
            f.paws(Some((-5.0, -1.0)), None);
            StepOutcome::Wait(0.22)
        }
        4 => {
            if let Some(snag) = frame.items[0].and_then(|id| f.thread_item_mut(id)) {
                snag.add_speed(34.0);
            }
            StepOutcome::Wait(0.2)
        }
        5 => {
            if let Some(snag) = frame.items[0].and_then(|id| f.thread_item_mut(id)) {
                snag.add_speed(-30.0);
            }
            f.paws(None, None);
            StepOutcome::Wait(0.5)
        }
        6 => {
            f.look(0.0, 0.0);
            StepOutcome::Wait(0.7)
        }
        7 => {
            f.to(SpringId::Tilt, 0.0);
            f.eyes_both(EyeKind::Sly);
            f.look(-1.0, 0.0);
            StepOutcome::Wait(0.8)
        }
        _ => StepOutcome::Done,
    }
}

fn step_error(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.mood = Some(Mood::Sorry);
            f.bar = Some((0, f64::from(f.px(13.0))));
            f.faint = true;
            let x = f64::from(f.px(34.0));
            let knot = f.push_knot(x, 6.0, 3.2, 0.4);
            frame.items[0] = Some(knot);
            f.eyes_both(EyeKind::Wide);
            f.look(-1.0, 0.0);
            f.ears_both(1.4);
            f.to(SpringId::H, 5.0);
            f.kick(SpringId::H, 8.0);
            StepOutcome::Wait(0.6)
        }
        1 => {
            f.eyes_both(EyeKind::Dot);
            f.ears_both(-1.0);
            StepOutcome::Wait(0.4)
        }
        2 => {
            f.ears_both(-2.0);
            f.to(SpringId::H, 4.0);
            f.eyes_both(EyeKind::Plead);
            StepOutcome::Wait(0.8)
        }
        3 => {
            f.eyes_both(EyeKind::Sad);
            f.look(-1.0, 1.0);
            f.to(SpringId::Fy, 0.0);
            StepOutcome::Wait(0.7)
        }
        4 => {
            f.paws(Some((-6.0, -1.0)), None);
            StepOutcome::Wait(0.25)
        }
        5 => {
            if let Some(knot) = frame.items[0].and_then(|id| f.thread_item_mut(id)) {
                knot.add_speed(-30.0);
            }
            f.paws(Some((-4.0, 0.0)), None);
            StepOutcome::Wait(0.5)
        }
        6 => {
            f.paws(None, None);
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Plead);
            f.kick_many(&[(SpringId::EarL, 4.0), (SpringId::EarR, 4.0)]);
            StepOutcome::Wait(1.0)
        }
        _ => StepOutcome::Done,
    }
}

fn step_again(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const SHAKES: [f64; 5] = [0.9, -0.9, 0.9, -0.9, 0.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.mood = Some(Mood::Sorry);
            f.bar = Some((0, f64::from(f.px(13.0))));
            f.faint = true;
            if !f.thread.iter().any(|item| item.is_knot()) {
                let x = f64::from(f.px(34.0));
                f.push_knot(x, 6.0, 3.2, 0.4);
            }
            f.ears_both(-2.0);
            f.to(SpringId::H, 5.0);
            f.eyes_both(EyeKind::Shut);
            f.paws(Some((3.0, -4.6)), Some((11.0, -4.6)));
            StepOutcome::Wait(0.9)
        }
        1..=5 => {
            f.to(SpringId::Fx, SHAKES[(s - 1) as usize]);
            StepOutcome::Wait(0.16)
        }
        6 => {
            f.paws(Some((3.0, -1.0)), Some((11.0, -4.6)));
            f.eyes(EyeKind::Plead, EyeKind::Shut);
            StepOutcome::Wait(0.9)
        }
        7 => {
            f.paws(None, None);
            f.eyes_both(EyeKind::Plead);
            f.to(SpringId::H, 4.0);
            StepOutcome::Wait(0.8)
        }
        _ => StepOutcome::Done,
    }
}

fn step_relief(frame: &mut MoveFrame, f: &mut Folio, big: bool) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.mood = Some(Mood::Proud);
            for item in &mut f.thread {
                item.close(0.0, 0.8);
            }
            f.eyes_both(EyeKind::Open);
            f.ears_both(-0.8);
            f.look(-1.0, 0.0);
            StepOutcome::Wait(0.45)
        }
        1 => {
            let start_done = f64::from(f.px(13.0)) / f64::from(f.long);
            f.set(SpringId::Done, start_done);
            f.fills = true;
            f.to(SpringId::Done, 1.0);
            f.faint = true;
            f.ears_both(0.4);
            StepOutcome::Wait(0.45)
        }
        2 => {
            f.eyes_both(EyeKind::Shut);
            f.to_many(&[(SpringId::H, 5.0), (SpringId::Fy, -1.0)]);
            StepOutcome::Wait(0.5)
        }
        3 => {
            f.to_many(&[(SpringId::H, 3.8), (SpringId::Fy, 0.0)]);
            f.ears_both(-0.6);
            StepOutcome::Wait(0.45)
        }
        4 => {
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::H, 6.0);
            f.ears_both(1.0);
            f.to(SpringId::Bow, 1.0);
            StepOutcome::Wait(1.2)
        }
        5 => {
            f.eyes_both(EyeKind::Star);
            StepOutcome::Wait(0.8)
        }
        6 if big => StepOutcome::Push(MoveFrame::new_move(MoveId::Party, MoveParams::default())),
        _ => StepOutcome::Done,
    }
}

fn step_sleep(frame: &mut MoveFrame, f: &mut Folio, breaths: u32) -> StepOutcome {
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
            f.to(SpringId::H, 3.6);
            StepOutcome::Wait(0.35)
        }
        2 => {
            f.eyes_both(EyeKind::Sly);
            f.to(SpringId::H, 4.2);
            StepOutcome::Wait(0.4)
        }
        _ => {
            let breath_step = s - 3;
            let total_breath_steps = breaths.saturating_mul(2);
            if breath_step == 0 {
                f.eyes_both(EyeKind::Dream);
                f.to(SpringId::H, 4.0);
                f.ears_both(-1.0);
                f.sleepy = Some(0.0);
                f.time = 0.0;
                let bubble = f.push_loop(f64::from(2 * f.home - 6), 1.0, 0.9, 0.9, None);
                frame.items[0] = Some(bubble);
            }
            if breath_step < total_breath_steps {
                let goal = if breath_step.is_multiple_of(2) {
                    4.2
                } else {
                    1.2
                };
                if let Some(bubble) = frame.items[0].and_then(|id| f.thread_item_mut(id)) {
                    bubble.set_goal(goal);
                }
                StepOutcome::Wait(f.pace / 2.0)
            } else if breath_step == total_breath_steps && breaths > 2 {
                f.kick(SpringId::EarL, -14.0);
                StepOutcome::Wait(0.8)
            } else {
                StepOutcome::Done
            }
        }
    }
}

fn step_wake(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const SHAKES: [f64; 5] = [0.9, -0.9, 0.9, -0.9, 0.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.sleepy = None;
            f.eyes_both(EyeKind::Dot);
            f.to(SpringId::H, 6.0);
            f.ears_both(1.4);
            f.kick(SpringId::H, 9.0);
            let x = f64::from(2 * f.home - 4);
            let speed = -f64::from(f.px(100.0));
            f.push_bump(x, speed, None, 1);
            StepOutcome::Wait(0.55)
        }
        1..=5 => {
            if s == 1 {
                f.eyes_both(EyeKind::Tight);
                f.to(SpringId::H, 4.0);
                f.ears_both(0.0);
            }
            let x = SHAKES[(s - 1) as usize];
            f.to(SpringId::Fx, x);
            f.kick_many(&[(SpringId::EarL, 6.0 * x), (SpringId::EarR, -6.0 * x)]);
            StepOutcome::Wait(0.1)
        }
        6 => {
            f.eyes_both(EyeKind::Open);
            StepOutcome::Wait(0.5)
        }
        _ => StepOutcome::Done,
    }
}

fn step_goodbye(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    const WAVES: [f64; 4] = [-4.0, -5.0, -4.0, -5.0];
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.look(0.0, 0.0);
            f.eyes_both(EyeKind::Glad);
            f.to(SpringId::H, 5.0);
            f.ears_both(0.8);
            f.paws(None, Some((20.0, -5.0)));
            StepOutcome::Wait(0.16)
        }
        1..=4 => {
            f.paws(None, Some((20.0, WAVES[(s - 1) as usize])));
            StepOutcome::Wait(0.16)
        }
        5 => {
            f.paws(None, None);
            f.to(SpringId::H, 1.4);
            f.eyes_both(EyeKind::Open);
            f.ears_both(0.3);
            StepOutcome::Wait(0.5)
        }
        6 => {
            f.blink(None);
            StepOutcome::Wait(0.35)
        }
        7 => {
            f.to(SpringId::H, -2.2);
            let x = f64::from(2 * f.home + 10);
            let speed = -f64::from(f.px(110.0));
            f.push_bump(x, speed, None, 1);
            StepOutcome::Wait(0.9)
        }
        _ => StepOutcome::Done,
    }
}
