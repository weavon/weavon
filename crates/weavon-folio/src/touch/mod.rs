//! Mouse pointer tracking, hit testing, gestures, and interactive reaction selection.

mod gestures;

use std::f64::consts::PI;

use crate::director::Director;
use crate::folio::{Mood, RAIL, SpringId, WIDE};
use crate::life::TouchPart;
use crate::moves::{MoveId, MoveParams};

pub(crate) const AWAKE: f64 = 2.5;
pub(crate) const PETS: f64 = 10.0;
pub(crate) const ROUGH: f64 = 95.0;
pub(crate) const HOLD: f64 = 0.45;
const DOUBLE: f64 = 0.3;
const FAST: f64 = 260.0;
const DEEP: f64 = 15.0;

pub(crate) use gestures::step_touch;

/// Interactive region hit by a pointer coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HitPart {
    /// Folio's nose.
    Nose,
    /// Either eye.
    Eye,
    /// Either folded ear.
    Ear,
    /// Top of the page between the ears.
    Head,
    /// Lower body area (also where the bow tie sits).
    Belly,
    /// Either paw on the thread.
    Paw,
    /// Purl's thread line.
    Thread,
    /// A loop or knot standing on the thread.
    Loop,
}

impl HitPart {
    /// Returns `true` for parts on Folio's body (excluding thread and loops).
    #[must_use]
    pub const fn is_body(self) -> bool {
        matches!(
            self,
            Self::Nose | Self::Eye | Self::Ear | Self::Head | Self::Belly | Self::Paw
        )
    }

    const fn as_touch_part(self) -> Option<TouchPart> {
        match self {
            Self::Nose => Some(TouchPart::Nose),
            Self::Eye => Some(TouchPart::Eye),
            Self::Ear => Some(TouchPart::Ear),
            Self::Head => Some(TouchPart::Head),
            Self::Belly => Some(TouchPart::Belly),
            Self::Paw => Some(TouchPart::Paw),
            Self::Thread | Self::Loop => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PressState {
    pub(crate) point: (f64, f64),
    pub(crate) part: Option<HitPart>,
    pub(crate) height: f64,
    pub(crate) since: f64,
}

/// Interactive touch, pointer, drag, scroll, and window-focus state for a [`Director`].
#[derive(Debug, Clone)]
pub struct Touch {
    /// Last pointer coordinate in half-cell / half-row pixels relative to the thread.
    pub point: Option<(f64, f64)>,
    /// Seconds elapsed since the last pointer movement.
    pub quiet: f64,
    pub(crate) press: Option<PressState>,
    pub(crate) held: u8,
    pub(crate) clock: f64,
    last: (f64, Option<HitPart>),
    place: Option<HitPart>,
    pub(crate) stroke: f64,
    pub(crate) speed: f64,
    /// Seconds of continuous gentle petting on the head.
    pub pet: f64,
    pub(crate) glow: f64,
    pub(crate) turn: f64,
    angle: Option<f64>,
    pub(crate) later: Vec<(f64, i8)>,
    moved: f64,
    scared: f64,
    wheel: f64,
    pub(crate) gazes: bool,
    pub(crate) away: Option<f64>,
    on_side: usize,
    pub(crate) seen: bool,
    pub(crate) offset: f64,
}

impl Default for Touch {
    fn default() -> Self {
        Self::new()
    }
}

impl Touch {
    /// Creates an idle touch state with no active pointer or press.
    #[must_use]
    pub fn new() -> Self {
        Self {
            point: None,
            quiet: 99.0,
            press: None,
            held: 0,
            clock: 0.0,
            last: (-9.0, None),
            place: None,
            stroke: 0.0,
            speed: 0.0,
            pet: 0.0,
            glow: 0.0,
            turn: 0.0,
            angle: None,
            later: Vec::new(),
            moved: -9.0,
            scared: -9.0,
            wheel: -9.0,
            gazes: false,
            away: None,
            on_side: 0,
            seen: false,
            offset: 0.0,
        }
    }

    /// Returns `true` when a mouse button is currently pressed.
    #[must_use]
    pub const fn is_pressed(&self) -> bool {
        self.press.is_some()
    }

    /// Clears any in-flight button press.
    pub fn clear_press(&mut self) {
        self.press = None;
    }
}

pub(crate) fn limit(x: f64, low: f64, high: f64) -> f64 {
    x.clamp(low, high)
}

fn is_uninterruptible(name: Option<MoveId>) -> bool {
    matches!(
        name,
        Some(MoveId::Hello | MoveId::Goodbye | MoveId::Wake | MoveId::Enough)
    )
}

pub(crate) fn part_at(d: &Director, point: (f64, f64)) -> Option<HitPart> {
    let f = &d.folio;
    let (px, py) = point;
    let x = px - f64::from(2 * f.x());
    let y = py + 2.0 * f.at(SpringId::H);
    for item in &f.thread {
        if item.is_loop_or_knot()
            && (px - item.x()).abs() <= 6.0
            && (-7.0..0.0).contains(&py)
            && !(0.0..f64::from(WIDE)).contains(&x)
        {
            return Some(HitPart::Loop);
        }
    }
    if py >= 0.0 {
        let on = if x < f64::from(WIDE) / 2.0 { 2.0 } else { 14.0 };
        if (on..on + 4.0).contains(&x) && py < 2.0 {
            return Some(HitPart::Paw);
        }
        return if py < 2.0 {
            Some(HitPart::Thread)
        } else {
            None
        };
    }
    if !(0.0..f64::from(WIDE)).contains(&x) || y < -3.0 {
        return if py >= -2.0 {
            Some(HitPart::Thread)
        } else {
            None
        };
    }
    if y < 2.0 || (y < 3.0 && !(6.0..14.0).contains(&x)) {
        return if !(6.0..14.0).contains(&x) {
            Some(HitPart::Ear)
        } else {
            Some(HitPart::Head)
        };
    }
    if (8.0..12.0).contains(&x) && (6.0..8.5).contains(&y) {
        return Some(HitPart::Nose);
    }
    if (4.0..16.0).contains(&x) && (3.0..7.0).contains(&y) {
        return Some(HitPart::Eye);
    }
    Some(if y < 4.0 {
        HitPart::Head
    } else {
        HitPart::Belly
    })
}

pub(crate) fn side_at(d: &Director, point: (f64, f64)) -> usize {
    if point.0 < f64::from(2 * d.folio.x()) + f64::from(WIDE) / 2.0 {
        0
    } else {
        1
    }
}

pub(crate) fn reach(d: &Director, point: (f64, f64)) -> (f64, f64) {
    (
        point.0 - f64::from(2 * d.folio.x()) - f64::from(WIDE) / 2.0,
        point.1 + 2.0 * d.folio.at(SpringId::H) - 5.0,
    )
}

pub(crate) fn can_play(d: &Director) -> bool {
    let busy = d.has_move() && is_uninterruptible(d.name());
    !busy && d.folio.sleepy.is_none() && d.folio.at(SpringId::H) > 1.6
}

pub(crate) fn react(d: &mut Director, name: MoveId, params: MoveParams) {
    d.life.alone = 0.0;
    d.play_with(name, params);
}

pub(crate) fn on_move(d: &mut Director, col: i32, row: i32) {
    let new = (
        f64::from(2 * col + 1),
        f64::from(2 * (row - RAIL as i32) + 1),
    );
    let old = d.touch.point;
    d.touch.point = Some(new);
    if old == Some(new) {
        return;
    }
    let path = old.map_or(0.0, |o| (new.0 - o.0).hypot(new.1 - o.1));
    let fast = path / (d.touch.clock - d.touch.moved).max(0.016);
    d.touch.moved = d.touch.clock;
    d.touch.quiet = 0.0;
    let (x, y) = reach(d, new);
    let place = match part_at(d, new) {
        Some(HitPart::Ear) => Some(HitPart::Head),
        other => other,
    };
    if place != d.touch.place {
        d.touch.place = place;
        d.touch.stroke = 0.0;
        d.touch.speed = 0.0;
    } else if matches!(place, Some(HitPart::Head | HitPart::Belly)) && d.touch.press.is_none() {
        d.touch.stroke = (d.touch.stroke + path).min(2.2 * PETS);
        d.touch.speed += 0.3 * (fast - d.touch.speed);
    }
    around(d, x, y);
    if !d.leisure() || !can_play(d) || d.has_over() || d.touch.press.is_some() {
        return;
    }
    if d.life.alone > 600.0 {
        let long = d.life.alone > 1800.0;
        react(
            d,
            MoveId::HelloAgain,
            MoveParams {
                long,
                ..MoveParams::default()
            },
        );
        return;
    }
    let near = x.abs() < 16.0 && y.abs() < 9.0;
    if near
        && fast > FAST
        && path > 5.0
        && d.touch.clock - d.touch.scared > 5.0
        && !d.life.friend()
        && let Some(prev) = old
    {
        d.touch.scared = d.touch.clock;
        let side = side_at(d, prev);
        react(
            d,
            MoveId::Flinch,
            MoveParams {
                side,
                ..MoveParams::default()
            },
        );
    }
}

fn around(d: &mut Director, x: f64, y: f64) {
    let angle = y.atan2(x);
    let dist = x.hypot(y);
    if let Some(prev) = d.touch.angle
        && dist > 5.0
        && dist < 40.0
    {
        d.touch.turn += (angle - prev + PI).rem_euclid(2.0 * PI) - PI;
    }
    d.touch.angle = Some(angle);
    if d.touch.turn.abs() > 4.5 * PI && can_play(d) && !d.works() {
        d.touch.turn = 0.0;
        react(d, MoveId::Dizzy, MoveParams::default());
    }
}

pub(crate) fn on_down(d: &mut Director, col: i32, row: i32) {
    on_move(d, col, row);
    let Some(point) = d.touch.point else {
        return;
    };
    let part = part_at(d, point);
    d.touch.press = Some(PressState {
        point,
        part,
        height: d.folio.at(SpringId::H),
        since: d.touch.clock,
    });
    d.touch.held = 0;
    if part.is_some_and(HitPart::is_body) && can_play(d) {
        d.folio.kick(SpringId::H, -4.0);
    }
}

pub(crate) fn on_up(d: &mut Director, col: i32, row: i32, right: bool) {
    on_move(d, col, row);
    let press = d.touch.press.take();
    if d.folio.grip {
        d.folio.grip = false;
        let vx = d.folio.speed(SpringId::X);
        let hard = vx.abs() > 24.0;
        d.life.feel(if hard { -0.05 } else { 0.03 });
        let target = limit(
            d.folio.at(SpringId::X) + 0.16 * vx,
            2.0,
            (d.folio.cols as i32 - 13) as f64,
        );
        d.folio.to(SpringId::X, target);
        react(
            d,
            MoveId::Drop,
            MoveParams {
                hard,
                ..MoveParams::default()
            },
        );
    } else if let Some(press) = press {
        click(d, press, right);
    }
}

pub(crate) fn on_scroll(d: &mut Director, up: bool) {
    if d.touch.clock - d.touch.wheel < 0.09 || !can_play(d) {
        return;
    }
    d.touch.wheel = d.touch.clock;
    d.touch.quiet = 0.0;
    d.life.alone = 0.0;
    let on_thread_or_empty = d
        .touch
        .point
        .is_some_and(|p| matches!(part_at(d, p), Some(HitPart::Thread) | None));
    if on_thread_or_empty {
        if up {
            let stop = f64::from(2 * d.folio.x() - 4);
            d.folio.push_bump(-4.0, 90.0, Some(stop), 1);
        } else {
            let start = f64::from(2 * d.folio.x() - 4);
            d.folio.push_bump(start, -90.0, None, 1);
        }
    } else {
        let dh = if up { 7.0 } else { -7.0 };
        let de = if up { -6.0 } else { 6.0 };
        d.folio.kick_many(&[
            (SpringId::H, dh),
            (SpringId::EarL, de),
            (SpringId::EarR, de),
        ]);
    }
}

pub(crate) fn on_key(d: &mut Director) {
    d.life.alone = 0.0;
    if can_play(d) {
        let ear = if d.rng.next_f64() < 0.5 {
            SpringId::EarL
        } else {
            SpringId::EarR
        };
        d.folio.kick(ear, 9.0);
    }
}

pub(crate) fn on_focus(d: &mut Director, here: bool) {
    if !here {
        d.touch.away = Some(d.touch.clock);
        d.touch.quiet = 99.0;
        if d.folio.grip {
            d.folio.grip = false;
            react(d, MoveId::Drop, MoveParams::default());
        }
        d.touch.press = None;
    } else if let Some(away_since) = d.touch.away.take() {
        let gone = d.touch.clock - away_since;
        if d.folio.sleepy.is_some() {
            d.start(MoveId::Wake);
        } else if gone > 2.0 && can_play(d) && !d.works() {
            react(
                d,
                MoveId::HelloAgain,
                MoveParams {
                    long: gone > 1800.0,
                    ..MoveParams::default()
                },
            );
        }
    }
}

pub(crate) fn on_resize(d: &mut Director) {
    if can_play(d) {
        react(d, MoveId::Wobble, MoveParams::default());
    }
}

fn click(d: &mut Director, press: PressState, right: bool) {
    match press.part {
        Some(HitPart::Loop) => {
            let mut closest_idx: Option<usize> = None;
            let mut closest_dist = f64::INFINITY;
            for (idx, item) in d.folio.thread.iter().enumerate() {
                if item.is_loop_or_knot() {
                    let dist = (item.x() - press.point.0).abs();
                    if dist < closest_dist {
                        closest_dist = dist;
                        closest_idx = Some(idx);
                    }
                }
            }
            if let Some(idx) = closest_idx
                && let Some(item) = d.folio.thread.get_mut(idx)
            {
                let delta = if item.is_knot() { -30.0 } else { -60.0 };
                item.add_speed(delta);
            }
            d.folio
                .kick_many(&[(SpringId::EarL, 8.0), (SpringId::EarR, 8.0)]);
        }
        Some(HitPart::Thread) => twang(d, press.point.0),
        Some(part) if !(d.has_move() && is_uninterruptible(d.name())) => {
            let Some(touch_part) = part.as_touch_part() else {
                return;
            };
            let times = d.life.touch(touch_part);
            let side = side_at(d, press.point);
            if let Some(sleepy) = d.folio.sleepy {
                if sleepy > DEEP && times == 1 {
                    let ear = if side != 0 {
                        SpringId::EarR
                    } else {
                        SpringId::EarL
                    };
                    d.folio.kick(ear, 16.0);
                    return;
                }
                d.start(MoveId::Wake);
                return;
            }
            if !can_play(d) {
                react(
                    d,
                    MoveId::Startle,
                    MoveParams {
                        shy: false,
                        ..MoveParams::default()
                    },
                );
                return;
            }
            let double = d.touch.clock - d.touch.last.0 < DOUBLE && d.touch.last.1 == Some(part);
            let ten = part == HitPart::Paw
                && d.touch.clock - d.touch.last.0 < 1.6
                && d.touch.last.1 == Some(HitPart::Paw)
                && side != d.touch.on_side;
            d.touch.last = (d.touch.clock, Some(part));
            d.touch.on_side = side;
            let info = ClickInfo {
                part,
                side,
                times,
                double,
                ten,
                right,
                held: d.touch.clock - press.since,
            };
            let (name, params) = choose(d, info);
            if name == MoveId::Enough {
                d.life.nerves = 0.0;
                d.start(MoveId::Enough);
                return;
            }
            react(d, name, params);
        }
        _ => {}
    }
}

struct ClickInfo {
    part: HitPart,
    side: usize,
    times: u32,
    double: bool,
    ten: bool,
    right: bool,
    held: f64,
}

fn choose(d: &mut Director, info: ClickInfo) -> (MoveId, MoveParams) {
    let ClickInfo {
        part,
        side,
        times,
        double,
        ten,
        right,
        held,
    } = info;
    let dice = d.rng.next_f64();
    if d.folio.mood == Some(Mood::Sorry) {
        d.life.feel(0.08);
        return (
            MoveId::Comfort,
            MoveParams {
                more: times > 1 || d.life.friend(),
                ..MoveParams::default()
            },
        );
    }
    if d.busy() && !d.touch.seen {
        d.touch.seen = true;
        return (MoveId::Busy, MoveParams::default());
    }
    if d.life.nerves > 1.0 {
        d.life.feel(-0.15);
        return if d.works() {
            (
                MoveId::FoldEars,
                MoveParams {
                    side,
                    ..MoveParams::default()
                },
            )
        } else {
            (MoveId::Enough, MoveParams::default())
        };
    }
    if d.life.touches == 1 {
        return (MoveId::Startle, MoveParams::default());
    }
    if right {
        return (MoveId::Wink, MoveParams::default());
    }
    if held > HOLD && d.touch.held > 0 {
        return (
            MoveId::Pop,
            MoveParams {
                power: f64::from(d.touch.held) / 2.0,
                ..MoveParams::default()
            },
        );
    }
    if ten {
        d.life.feel(0.1);
        return (MoveId::HighTen, MoveParams::default());
    }
    if part == HitPart::Eye {
        d.life.feel(-0.12);
        d.life.nerves += 0.12;
        let id = if times == 1 {
            MoveId::PokeEye
        } else {
            MoveId::Guard
        };
        return (
            id,
            MoveParams {
                side,
                ..MoveParams::default()
            },
        );
    }
    if double {
        return (
            MoveId::Startle,
            MoveParams {
                shy: false,
                ..MoveParams::default()
            },
        );
    }
    if d.life.sleepy() && part != HitPart::Paw {
        let id = if times % 2 == 1 {
            MoveId::Drowsy
        } else {
            MoveId::BigYawn
        };
        return (id, MoveParams::default());
    }
    if part == HitPart::Nose {
        d.life.feel(0.02);
        let id = if times % 3 != 0 {
            MoveId::Boop
        } else if d.life.tired() {
            MoveId::BigYawn
        } else {
            MoveId::Sneeze
        };
        return (id, MoveParams::default());
    }
    if part == HitPart::Ear {
        let id = if times > 2 {
            MoveId::FoldEars
        } else {
            MoveId::TouchEar
        };
        return (
            id,
            MoveParams {
                side,
                ..MoveParams::default()
            },
        );
    }
    if part == HitPart::Paw {
        d.life.feel(0.08);
        return (
            MoveId::HighFive,
            MoveParams {
                side,
                ..MoveParams::default()
            },
        );
    }
    if part == HitPart::Head {
        d.life.feel(0.06);
        if d.life.tired() {
            return (MoveId::Drowsy, MoveParams::default());
        }
        return if d.life.friend() && dice < 0.3 {
            (MoveId::Shy, MoveParams::default())
        } else {
            (
                MoveId::Pat,
                MoveParams {
                    love: d.life.friend(),
                    ..MoveParams::default()
                },
            )
        };
    }
    d.life.feel(0.03);
    if d.folio.goal(SpringId::Bow) != 0.0 {
        return (MoveId::ShowBow, MoveParams::default());
    }
    if dice < 0.25 {
        (MoveId::Giggle, MoveParams::default())
    } else {
        let fresh_bonus = if d.life.fresh() { 2 } else { 0 };
        (
            MoveId::Tickle,
            MoveParams {
                times: Some((4 + 4 * times + fresh_bonus).min(18)),
                ..MoveParams::default()
            },
        )
    }
}

fn twang(d: &mut Director, x: f64) {
    d.life.alone = 0.0;
    for way in [-1i8, 1i8] {
        let edge = if way > 0 {
            f64::from(2 * d.folio.x() - 4)
        } else {
            f64::from(2 * d.folio.x() + WIDE + 4)
        };
        let meets = (edge - x) * f64::from(way) > 0.0;
        let stop = meets.then_some(edge);
        d.folio.push_bump(x, 104.0 * f64::from(way), stop, 1);
        if meets && d.folio.at(SpringId::H) > 1.0 {
            d.touch
                .later
                .push((d.touch.clock + (edge - x).abs() / 104.0, way));
        }
    }
}
