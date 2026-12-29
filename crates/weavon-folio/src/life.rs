//! Session memory for Folio: time of day, fatigue, friendship, nerves, and streaks.

use std::collections::BTreeMap;

use crate::moves::MoveId;

const NIGHT_START: f64 = 23.0;
const NIGHT_END: f64 = 6.0;

/// Body part categories counted in [`Life::touch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TouchPart {
    /// Folio's nose.
    Nose,
    /// Either eye.
    Eye,
    /// Either folded ear.
    Ear,
    /// Top of the page between the ears.
    Head,
    /// Lower page area.
    Belly,
    /// Either paw on the thread.
    Paw,
    /// Dragging Folio along the thread.
    Carry,
}

/// In-memory session state that shapes Folio's reactions and idle behaviour.
#[derive(Debug, Clone, PartialEq)]
pub struct Life {
    /// Local hour of day (`0.0..24.0`).
    pub hour: f64,
    /// Day of week where Monday is `0` and Friday is `4`.
    pub weekday: u8,
    /// Total active seconds since session start.
    pub active: f64,
    /// Seconds of wakeful work since the last rest; sleep reduces this twice as fast.
    pub awake: f64,
    /// Seconds since the last user input or reaction.
    pub alone: f64,
    /// Friendship level in `0.0..=1.0`.
    pub bond: f64,
    /// Recent touch stress; values above `1.0` trigger retreat.
    pub nerves: f64,
    /// Total touches recorded in this session.
    pub touches: u64,
    places: Vec<(f64, TouchPart)>,
    /// Consecutive successful jobs.
    pub wins: u32,
    /// Consecutive failed jobs.
    pub fails: u32,
}

impl Default for Life {
    fn default() -> Self {
        Self::new(10.0, 2)
    }
}

impl Life {
    /// Creates a fresh session memory at the given `hour` (`0.0..24.0`) and `weekday` (Monday = 0).
    #[must_use]
    pub fn new(hour: f64, weekday: u8) -> Self {
        Self {
            hour,
            weekday,
            active: 0.0,
            awake: 0.0,
            alone: 0.0,
            bond: 0.0,
            nerves: 0.0,
            touches: 0,
            places: Vec::new(),
            wins: 0,
            fails: 0,
        }
    }

    /// Advances clocks, sleep recovery, nerve decay, and bond decay by `dt` seconds.
    pub fn step(&mut self, dt: f64, asleep: bool) {
        self.active += dt;
        self.alone += dt;
        self.hour = (self.hour + dt / 3600.0).rem_euclid(24.0);
        self.awake = if asleep {
            (self.awake - 2.0 * dt).max(0.0)
        } else {
            self.awake + dt
        };
        self.nerves = (self.nerves - 0.1 * dt).max(0.0);
        self.bond = (self.bond - dt / 3600.0).max(0.0);
    }

    /// Returns `true` between 23:00 and 06:00.
    #[must_use]
    pub fn night(&self) -> bool {
        self.hour >= NIGHT_START || self.hour < NIGHT_END
    }

    /// Current energy level in `0.1..=1.0`.
    #[must_use]
    pub fn energy(&self) -> f64 {
        let night_penalty = if self.night() { 0.4 } else { 0.0 };
        (1.0 - 0.65 * (self.awake / 14400.0).min(1.0) - night_penalty).max(0.1)
    }

    /// Returns `true` during the first half hour of a daytime session.
    #[must_use]
    pub fn fresh(&self) -> bool {
        self.energy() > 0.9
    }

    /// Returns `true` after roughly two hours awake or at night.
    #[must_use]
    pub fn tired(&self) -> bool {
        self.energy() < 0.68
    }

    /// Returns `true` after roughly three and a half hours awake or late at night.
    #[must_use]
    pub fn sleepy(&self) -> bool {
        self.energy() < 0.45
    }

    /// Returns `true` once friendship exceeds `0.45`.
    #[must_use]
    pub fn friend(&self) -> bool {
        self.bond > 0.45
    }

    /// Records a touch on `part` and returns how many times `part` was touched during the touch window.
    pub fn touch(&mut self, part: TouchPart) -> u32 {
        let now = self.active;
        self.places.retain(|&(t, _)| now - t < 8.0);
        self.places.push((now, part));
        self.touches += 1;
        self.alone = 0.0;
        self.nerves += if self.friend() { 0.12 } else { 0.17 };
        self.places.iter().filter(|&&(_, p)| p == part).count() as u32
    }

    /// Adjusts friendship clamped to `0.0..=1.0`.
    pub fn feel(&mut self, change: f64) {
        self.bond = (self.bond + change).clamp(0.0, 1.0);
    }

    /// Records a job result and increases fatigue.
    pub fn result(&mut self, good: bool) {
        if good {
            self.wins += 1;
            self.fails = 0;
        } else {
            self.wins = 0;
            self.fails += 1;
        }
        self.awake += 20.0;
    }

    /// Computes adjusted idle-move weights for the current session state.
    #[must_use]
    pub fn weights(&self, base: &[(MoveId, f64)]) -> BTreeMap<MoveId, f64> {
        let mut out: BTreeMap<MoveId, f64> = base.iter().copied().collect();
        if self.tired() {
            for name in [MoveId::Yawn, MoveId::Stretch, MoveId::BlinkTwice] {
                let entry = out.entry(name).or_insert(1.0);
                *entry *= 4.0;
            }
            for name in [
                MoveId::Chase,
                MoveId::Slide,
                MoveId::Ride,
                MoveId::Peekaboo,
                MoveId::Hide,
            ] {
                out.insert(name, 0.2);
            }
        } else if self.fresh() {
            for name in [MoveId::Chase, MoveId::Slide, MoveId::Ride, MoveId::Peekaboo] {
                if let Some(w) = out.get_mut(&name) {
                    *w *= 2.0;
                }
            }
        }
        if (6.0..10.0).contains(&self.hour)
            && let Some(w) = out.get_mut(&MoveId::Stretch)
        {
            *w *= 3.0;
        }
        if self.friend() {
            out.insert(MoveId::Wink, 3.0);
            out.insert(MoveId::Love, 1.0);
        }
        if self.weekday == 4
            && self.hour >= 15.0
            && let Some(w) = out.get_mut(&MoveId::Hum)
        {
            *w *= 3.0;
        }
        out
    }
}
