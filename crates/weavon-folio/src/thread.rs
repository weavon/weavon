//! Purl's thread elements: loops, running bumps, and knots.

use std::f64::consts::PI;

/// Ring shapes for loops from size 0 (closed) to size 5 (full eye).
pub const RINGS: [&[&str]; 6] = [
    &[],
    &[".KKKK."],
    &[".KKKK.", "KK..KK"],
    &[".KKKK.", "KK..KK", ".KKKK."],
    &[".KKKKKK.", "KK....KK", "KK....KK", ".KKKKKK."],
    &[
        "..KKKKKK..",
        ".KK....KK.",
        "KK......KK",
        ".KK....KK.",
        "..KKKKKK..",
    ],
];

/// Bump shapes along the thread from size 0 (ripple) to size 2 (large bump).
pub const BUMPS: [&[&str]; 3] = [
    &["KKKKKK"],
    &["..KKKK..", "KKK..KKK"],
    &["..KKKKKK..", "KKK....KKK", "K........K"],
];

/// Knot shapes for error tangles from size 1 to size 6.
pub const KNOTS: [&[&str]; 6] = [
    &["KKKKKK"],
    &["..KKKKKK..", "KKK....KKK"],
    &["...KKKKKKKK...", ".KKK..KK..KKK.", "KKKKKKKKKKKKKK"],
    &[
        "....KKKKKKKK....",
        "..KK..KKKK..KK..",
        ".KKKKK.KK.KKKKK.",
        "KKKKKKK..KKKKKKK",
    ],
    &[
        "....KKKKKKKKKK....",
        "..KKK..KK..KK.KKK.",
        ".KK..KKKKKKKK..KK.",
        "..KK.KKKKKKKK.KK..",
        "KKKKKKK....KKKKKKK",
    ],
    &[
        "....KKKKKKKKKK....",
        "..KKK..KK..KK.KKK.",
        ".KK..KKKKKKKK..KK.",
        ".KKKKK..KK..KKKKK.",
        "..KK.KKKKKKKK.KK..",
        "KKKKKKK....KKKKKKK",
    ],
];

/// Stable handle to a thread element stored inside a [`crate::Folio`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThreadItemId(pub(crate) u64);

/// Element standing on or travelling along the thread of Purl.
#[derive(Debug, Clone, PartialEq)]
pub enum ThreadKind {
    /// Spring-driven loop that can optionally display a Purl pupil (`-1`, `0`, `1`).
    Loop {
        /// Horizontal centre in half-cell pixels.
        x: f64,
        /// Target size (`0.0..=5.0`).
        goal: f64,
        /// Current size.
        size: f64,
        /// Current size velocity.
        speed: f64,
        /// Spring frequency in Hz.
        hertz: f64,
        /// Spring damping ratio.
        damping: f64,
        /// Optional gaze direction (`-1`, `0`, or `1`) when full size.
        look: Option<i8>,
    },
    /// Travelling wave running along the thread.
    Bump {
        /// Horizontal centre in half-cell pixels.
        x: f64,
        /// Horizontal velocity in half-cells per second.
        speed: f64,
        /// Optional stop coordinate in half-cells.
        stop: Option<f64>,
        /// Size index (`0`, `1`, or `2`).
        size: usize,
    },
    /// Spring-driven tangled knot used for error states.
    Knot {
        /// Horizontal centre in half-cell pixels.
        x: f64,
        /// Target size (`0.0..=6.0`).
        goal: f64,
        /// Current size.
        size: f64,
        /// Current size velocity.
        speed: f64,
        /// Spring frequency in Hz.
        hertz: f64,
        /// Spring damping ratio.
        damping: f64,
    },
}

/// One live thread element tracked with its identifier, age, and lifetime flag.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadItem {
    /// Unique identifier within a `Folio` instance.
    pub id: ThreadItemId,
    /// Underlying thread element data.
    pub kind: ThreadKind,
    /// Seconds elapsed since creation.
    pub age: f64,
    /// Set to `true` once the element has closed or travelled off-screen.
    pub gone: bool,
}

impl ThreadItem {
    pub(crate) fn new_loop(
        id: ThreadItemId,
        x: f64,
        goal: f64,
        hertz: f64,
        damping: f64,
        look: Option<i8>,
    ) -> Self {
        Self {
            id,
            kind: ThreadKind::Loop {
                x,
                goal,
                size: 0.0,
                speed: 0.0,
                hertz,
                damping,
                look,
            },
            age: 0.0,
            gone: false,
        }
    }

    pub(crate) fn new_bump(
        id: ThreadItemId,
        x: f64,
        speed: f64,
        stop: Option<f64>,
        size: usize,
    ) -> Self {
        Self {
            id,
            kind: ThreadKind::Bump {
                x,
                speed,
                stop,
                size: size.min(BUMPS.len() - 1),
            },
            age: 0.0,
            gone: false,
        }
    }

    pub(crate) fn new_knot(id: ThreadItemId, x: f64, goal: f64, hertz: f64, damping: f64) -> Self {
        Self {
            id,
            kind: ThreadKind::Knot {
                x,
                goal,
                size: 0.0,
                speed: 0.0,
                hertz,
                damping,
            },
            age: 0.0,
            gone: false,
        }
    }

    /// Returns `true` for loops and knots (excluding bumps).
    #[must_use]
    pub const fn is_loop_or_knot(&self) -> bool {
        matches!(self.kind, ThreadKind::Loop { .. } | ThreadKind::Knot { .. })
    }

    /// Returns `true` for knots.
    #[must_use]
    pub const fn is_knot(&self) -> bool {
        matches!(self.kind, ThreadKind::Knot { .. })
    }

    /// Horizontal centre in half-cell pixels.
    #[must_use]
    pub const fn x(&self) -> f64 {
        match self.kind {
            ThreadKind::Loop { x, .. }
            | ThreadKind::Bump { x, .. }
            | ThreadKind::Knot { x, .. } => x,
        }
    }

    /// Vertical drop in half-rows (`1` for bumps so feet touch the thread, `0` otherwise).
    #[must_use]
    pub const fn drop_offset(&self) -> i32 {
        match self.kind {
            ThreadKind::Bump { .. } => 1,
            ThreadKind::Loop { .. } | ThreadKind::Knot { .. } => 0,
        }
    }

    /// Sets the target size and damping on loops and knots (bumps ignore this).
    pub fn close(&mut self, goal: f64, damping: f64) {
        match &mut self.kind {
            ThreadKind::Loop {
                goal: g,
                damping: d,
                ..
            }
            | ThreadKind::Knot {
                goal: g,
                damping: d,
                ..
            } => {
                *g = goal;
                *d = damping;
            }
            ThreadKind::Bump { .. } => {}
        }
    }

    /// Adds `delta` to the spring speed (for loops and knots) or travel speed (for bumps).
    pub fn add_speed(&mut self, delta: f64) {
        match &mut self.kind {
            ThreadKind::Loop { speed, .. }
            | ThreadKind::Bump { speed, .. }
            | ThreadKind::Knot { speed, .. } => {
                *speed += delta;
            }
        }
    }

    /// Returns the loop/knot target goal, or `0.0` for bumps.
    #[must_use]
    pub const fn goal(&self) -> f64 {
        match self.kind {
            ThreadKind::Loop { goal, .. } | ThreadKind::Knot { goal, .. } => goal,
            ThreadKind::Bump { .. } => 0.0,
        }
    }

    /// Sets the loop/knot target goal (no-op for bumps).
    pub fn set_goal(&mut self, new_goal: f64) {
        match &mut self.kind {
            ThreadKind::Loop { goal, .. } | ThreadKind::Knot { goal, .. } => {
                *goal = new_goal;
            }
            ThreadKind::Bump { .. } => {}
        }
    }

    /// Sets the gaze pupil direction on a [`ThreadKind::Loop`].
    pub fn set_look(&mut self, new_look: Option<i8>) {
        if let ThreadKind::Loop { look, .. } = &mut self.kind {
            *look = new_look;
        }
    }

    /// Advances physics by `dt` seconds.
    pub fn step(&mut self, dt: f64) {
        self.age += dt;
        match &mut self.kind {
            ThreadKind::Loop {
                goal,
                size,
                speed,
                hertz,
                damping,
                ..
            }
            | ThreadKind::Knot {
                goal,
                size,
                speed,
                hertz,
                damping,
                ..
            } => {
                let w = 2.0 * PI * *hertz;
                for _ in 0..8 {
                    *speed += (w * w * (*goal - *size) - 2.0 * *damping * w * *speed) * dt / 8.0;
                    *size += *speed * dt / 8.0;
                }
                self.gone = *goal == 0.0 && *size < 0.4;
            }
            ThreadKind::Bump { x, speed, stop, .. } => {
                *x += *speed * dt;
                let done = stop.is_some_and(|s| (*x - s) * *speed >= 0.0);
                self.gone = done || !(-10.0 < *x && *x < 98.0);
            }
        }
    }

    /// Returns `true` when this bump lifts the thin thread at column `cell`.
    #[must_use]
    pub fn lifts(&self, cell: i32) -> bool {
        let ThreadKind::Bump { x, size, .. } = self.kind else {
            return false;
        };
        let left = 2 * (((x - 3.0 - size as f64) / 2.0).round_ties_even() as i32);
        left <= 2 * cell && 2 * cell < left + 6 + 2 * size as i32
    }

    /// Computes pixel-grid origin `x` and bitmap rows for rendering.
    pub(crate) fn pixels(&self) -> (i32, Vec<String>) {
        match self.kind {
            ThreadKind::Loop { x, size, look, .. } => {
                let idx = ((size + 0.5) as i32).clamp(0, 5) as usize;
                let base = RINGS[idx];
                let mut rows: Vec<Vec<u8>> = base.iter().map(|r| r.as_bytes().to_vec()).collect();
                if let Some(look_dir) = look
                    && rows.len() == 5
                {
                    let c0 = (4 + i32::from(look_dir)) as usize;
                    let c1 = (5 + i32::from(look_dir)) as usize;
                    if let Some(mid) = rows.get_mut(2)
                        && c1 < mid.len()
                    {
                        mid[c0] = b'K';
                        mid[c1] = b'K';
                    }
                }
                let width = rows.first().map_or(0, Vec::len) as i32;
                let origin = x.round_ties_even() as i32 - width / 2;
                let out = rows
                    .into_iter()
                    .map(|r| String::from_utf8(r).unwrap_or_default())
                    .collect();
                (origin, out)
            }
            ThreadKind::Bump { x, size, .. } => {
                let origin = 2 * (((x - 3.0 - size as f64) / 2.0).round_ties_even() as i32);
                let out = BUMPS[size].iter().map(|&s| s.to_owned()).collect();
                (origin, out)
            }
            ThreadKind::Knot { x, size, .. } => {
                let idx = (((size + 0.5) as i32) - 1).clamp(0, (KNOTS.len() - 1) as i32) as usize;
                let base = KNOTS[idx];
                let width = base.first().map_or(0, |r| r.len()) as i32;
                let origin = x.round_ties_even() as i32 - width / 2;
                let out = base.iter().map(|&s| s.to_owned()).collect();
                (origin, out)
            }
        }
    }
}
