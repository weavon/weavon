//! Folio's body: springs, eye shapes, and animation physics.

use std::collections::VecDeque;
use std::f64::consts::PI;

use crate::canvas::{Canvas, CanvasError};
use crate::faces::SmallFace;
use crate::render;
use crate::thread::{ThreadItem, ThreadItemId};

/// Default frame width in terminal columns.
pub const COLS: usize = 46;
/// Compact frame width in terminal columns.
pub const COMPACT_COLS: usize = 32;
/// Frame height in terminal rows.
pub const ROWS: usize = 13;
/// Row index of Purl's thread.
pub const RAIL: usize = 8;
/// Width of Folio's page in half-cell pixels (`10` terminal columns).
pub const WIDE: i32 = 20;
/// Local animation rate in frames per second.
pub const FPS: u32 = 60;
/// SSH animation rate in frames per second.
pub const SSH_FPS: u32 = 30;

/// Theme of the terminal background.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Theme {
    /// Dark background (page has no outline so edges align with folded ears).
    Dark,
    /// Light background (page keeps a thin ink outline so it stays visible on light themes).
    #[default]
    Light,
}

/// Persistent mood pose carried after a job completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mood {
    /// Proud pose after a successful job (wears the bow tie).
    Proud,
    /// Sorry pose after a failed job.
    Sorry,
}

/// Named spring channels driving every animated part of Folio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum SpringId {
    /// Rows of the page above the thread.
    H = 0,
    /// Left ear angle (`1` up, `0` rest, `-1` flat, `-2` hanging).
    EarL = 1,
    /// Right ear angle.
    EarR = 2,
    /// Horizontal face offset on the page.
    Fx = 3,
    /// Vertical face offset on the page.
    Fy = 4,
    /// Head tilt.
    Tilt = 5,
    /// Horizontal pupil highlight offset.
    Gx = 6,
    /// Vertical pupil highlight offset.
    Gy = 7,
    /// Inward eye-crossing factor.
    Cross = 8,
    /// Horizontal nose wiggle offset.
    Nose = 9,
    /// Mouth opening height.
    Mouth = 10,
    /// Left paw horizontal pixel coordinate on the page.
    Lx = 11,
    /// Left paw vertical pixel coordinate relative to the thread.
    Ly = 12,
    /// Right paw horizontal pixel coordinate on the page.
    Rx = 13,
    /// Right paw vertical pixel coordinate relative to the thread.
    Ry = 14,
    /// Bow tie expansion (`0.0..=1.0`).
    Bow = 15,
    /// Progress fraction (`0.0..=1.0`) for the thick thread.
    Done = 16,
    /// Leftmost terminal column of the page.
    X = 17,
}

impl SpringId {
    /// Total number of spring channels.
    pub const COUNT: usize = 18;

    /// Ordered list of all springs matching `SPRINGS` in the reference prototype.
    pub const ALL: [Self; Self::COUNT] = [
        Self::H,
        Self::EarL,
        Self::EarR,
        Self::Fx,
        Self::Fy,
        Self::Tilt,
        Self::Gx,
        Self::Gy,
        Self::Cross,
        Self::Nose,
        Self::Mouth,
        Self::Lx,
        Self::Ly,
        Self::Rx,
        Self::Ry,
        Self::Bow,
        Self::Done,
        Self::X,
    ];

    /// `(frequency_hz, damping_ratio)` for this spring channel.
    #[must_use]
    pub const fn params(self) -> (f64, f64) {
        match self {
            Self::H => (2.9, 0.72),
            Self::EarL | Self::EarR => (4.0, 0.34),
            Self::Fx | Self::Fy => (3.6, 0.9),
            Self::Tilt => (3.4, 0.7),
            Self::Gx | Self::Gy | Self::Cross => (6.0, 1.0),
            Self::Nose => (7.0, 0.8),
            Self::Mouth => (4.0, 0.9),
            Self::Lx | Self::Rx => (4.6, 0.85),
            Self::Ly | Self::Ry => (4.6, 0.8),
            Self::Bow => (2.1, 0.5),
            Self::Done => (2.0, 1.0),
            Self::X => (1.1, 0.95),
        }
    }
}

/// Spring constants `(frequency_hz, damping)` indexed by [`SpringId`].
pub const SPRINGS: [(f64, f64); SpringId::COUNT] = [
    SpringId::H.params(),
    SpringId::EarL.params(),
    SpringId::EarR.params(),
    SpringId::Fx.params(),
    SpringId::Fy.params(),
    SpringId::Tilt.params(),
    SpringId::Gx.params(),
    SpringId::Gy.params(),
    SpringId::Cross.params(),
    SpringId::Nose.params(),
    SpringId::Mouth.params(),
    SpringId::Lx.params(),
    SpringId::Ly.params(),
    SpringId::Rx.params(),
    SpringId::Ry.params(),
    SpringId::Bow.params(),
    SpringId::Done.params(),
    SpringId::X.params(),
];

/// Eye expression shapes drawn in half-cell by half-row pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EyeKind {
    /// Default open eye.
    Open,
    /// Wide surprised eye.
    Wide,
    /// Half-closed eye.
    Half,
    /// Closed eye.
    Shut,
    /// Happy curved eye.
    Glad,
    /// Sad slanted eye.
    Sad,
    /// Pleading eye.
    Plead,
    /// Sly narrowed eye.
    Sly,
    /// Tightly squeezed eye (`>` / `<`).
    Tight,
    /// Blank dot eye.
    Dot,
    /// Dreamy contented eye.
    Dream,
    /// Heart-shaped eye.
    Love,
    /// Starry eye (open shape with dual highlights).
    Star,
}

impl EyeKind {
    pub(crate) const fn bitmap(self) -> (i32, &'static [&'static str]) {
        match self {
            Self::Open | Self::Star => (3, &[".KKKK.", "KKKKKK", "KKKKKK", ".KKKK."]),
            Self::Wide => (2, &[".KKKK.", "KKKKKK", "KKKKKK", "KKKKKK", ".KKKK."]),
            Self::Half => (5, &["KKKKKK", ".KKKK."]),
            Self::Shut => (5, &[".KKKK"]),
            Self::Glad => (4, &["..KK.", ".K..K"]),
            Self::Sad => (4, &["....K", "..KKK", ".KKK."]),
            Self::Plead => (3, &["....KK", "..KKKK", "KKKKKK", ".KKKK."]),
            Self::Sly => (4, &["KKKKKK", "KKKKKK", ".KKKK."]),
            Self::Tight => (4, &[".KK..", "...KK", ".KK.."]),
            Self::Dot => (4, &["..KK.", "..KK."]),
            Self::Dream => (4, &["K....K", ".KKKK."]),
            Self::Love => (3, &["KK..KK", "KKKKKK", ".KKKK.", "..KK.."]),
        }
    }

    pub(crate) const fn is_lit(self) -> bool {
        matches!(self, Self::Open | Self::Wide | Self::Star)
    }

    pub(crate) const fn is_low_light(self) -> bool {
        matches!(self, Self::Plead | Self::Sly)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LidStep {
    Level(u8),
    Swap,
}

const BLINK_STEPS: [LidStep; 12] = [
    LidStep::Level(1),
    LidStep::Level(2),
    LidStep::Level(3),
    LidStep::Level(3),
    LidStep::Swap,
    LidStep::Level(3),
    LidStep::Level(3),
    LidStep::Level(2),
    LidStep::Level(2),
    LidStep::Level(1),
    LidStep::Level(1),
    LidStep::Level(0),
];

fn slow_blink_steps() -> impl Iterator<Item = LidStep> {
    std::iter::repeat_n(LidStep::Level(1), 6)
        .chain(std::iter::repeat_n(LidStep::Level(2), 6))
        .chain(std::iter::repeat_n(LidStep::Level(3), 22))
        .chain(std::iter::repeat_n(LidStep::Level(2), 7))
        .chain(std::iter::repeat_n(LidStep::Level(1), 5))
        .chain(std::iter::once(LidStep::Level(0)))
}

/// Styled text label rendered below the thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSpan {
    /// Starting column.
    pub x: isize,
    /// Row index.
    pub y: isize,
    /// Text content (`"{s}"` is formatted from [`Folio::clock`]).
    pub text: String,
    /// Bold attribute.
    pub bold: bool,
    /// Faint attribute.
    pub faint: bool,
}

/// Active one-line face rendered in the footer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveSmallFace {
    /// Face preset.
    pub face: SmallFace,
    /// Elapsed animation time in seconds.
    pub time: f64,
}

/// Diagnostic metrics gathered during frame rasterization.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameMetrics {
    /// Lowest ear top coordinate in half-rows below the top edge of the canvas.
    pub min_ear_top: f64,
    /// Number of cells in this frame whose quadrants contained more than two colours.
    pub three_colour_cells: usize,
}

/// Nearest integer rounding half upward (`floor(x + 0.5)`), matching `folio.nearest`.
#[must_use]
pub fn nearest(x: f64) -> i32 {
    (x + 0.5).floor() as i32
}

/// Folio's animated body, springs, eyelids, thread elements, and text footer.
#[derive(Debug, Clone)]
pub struct Folio {
    /// Canvas width in terminal columns.
    pub cols: usize,
    /// Thread length in terminal columns (`cols - 2`).
    pub long: i32,
    /// Resting left column of the page (`cols - 15`).
    pub home: i32,
    at: [f64; SpringId::COUNT],
    goal: [f64; SpringId::COUNT],
    speed: [f64; SpringId::COUNT],
    /// Currently displayed `[left, right]` eye shapes.
    pub eye: [EyeKind; 2],
    /// Pending `[left, right]` eye shapes swapped in behind a blink.
    pub next: [EyeKind; 2],
    lids: VecDeque<LidStep>,
    /// Current `[left, right]` eyelid closure levels (`0..=3`).
    pub lid: [u8; 2],
    which: [bool; 2],
    /// Breath phase clock in seconds.
    pub time: f64,
    /// Breath amplitude in eighths of a row.
    pub breath: f64,
    /// Breath cycle duration in seconds.
    pub pace: f64,
    /// Live loops, bumps, and knots on Purl's thread.
    pub thread: Vec<ThreadItem>,
    next_thread_id: u64,
    /// Optional thick thread span `(start_col, end_col)`.
    pub bar: Option<(i32, f64)>,
    /// When `true`, the thick thread length tracks [`SpringId::Done`].
    pub fills: bool,
    /// Renders the thin thread faint when `true`.
    pub faint: bool,
    /// Text spans drawn below the thread.
    pub words: Vec<TextSpan>,
    /// Job clock in seconds used to expand `"{s}"` placeholders.
    pub clock: f64,
    /// Optional one-line face drawn in the footer.
    pub small: Option<ActiveSmallFace>,
    /// Elapsed sleep time in seconds, or `None` when awake.
    pub sleepy: Option<f64>,
    /// Persistent post-job mood.
    pub mood: Option<Mood>,
    /// When `true`, job moves only affect [`SpringId::Done`] while the user holds the body.
    pub mute: bool,
    /// When `true`, the user is dragging the page along the thread.
    pub grip: bool,
    /// Energy multiplier (`0.1..=1.0`) scaling kick strength and blink speed.
    pub energy: f64,
}

impl Default for Folio {
    fn default() -> Self {
        Self::new(COLS)
    }
}

impl Folio {
    /// Creates a new Folio body sized for `cols` terminal columns (typically `46` or `32`).
    #[must_use]
    pub fn new(cols: usize) -> Self {
        let cols_i32 = cols as i32;
        let long = cols_i32 - 2;
        let home = cols_i32 - 15;
        let mut at = [0.0; SpringId::COUNT];
        at[SpringId::H as usize] = 4.0;
        at[SpringId::Lx as usize] = 2.0;
        at[SpringId::Rx as usize] = 14.0;
        at[SpringId::X as usize] = f64::from(home);
        Self {
            cols,
            long,
            home,
            at,
            goal: at,
            speed: [0.0; SpringId::COUNT],
            eye: [EyeKind::Open, EyeKind::Open],
            next: [EyeKind::Open, EyeKind::Open],
            lids: VecDeque::new(),
            lid: [0, 0],
            which: [true, true],
            time: 0.0,
            breath: 0.0,
            pace: 3.4,
            thread: Vec::new(),
            next_thread_id: 1,
            bar: None,
            fills: false,
            faint: false,
            words: Vec::new(),
            clock: 0.0,
            small: None,
            sleepy: None,
            mood: None,
            mute: false,
            grip: false,
            energy: 1.0,
        }
    }

    /// Current rounded horizontal cell column of the page.
    #[must_use]
    pub fn x(&self) -> i32 {
        nearest(self.at[SpringId::X as usize])
    }

    /// Current value of spring `id`.
    #[must_use]
    pub const fn at(&self, id: SpringId) -> f64 {
        self.at[id as usize]
    }

    /// Current goal value of spring `id`.
    #[must_use]
    pub const fn goal(&self, id: SpringId) -> f64 {
        self.goal[id as usize]
    }

    /// Current velocity of spring `id`.
    #[must_use]
    pub const fn speed(&self, id: SpringId) -> f64 {
        self.speed[id as usize]
    }

    /// Scales a 46-column pixel position or speed proportionally for this width.
    #[must_use]
    pub fn px(&self, x: f64) -> i32 {
        (x * f64::from(self.home) / f64::from(COLS as i32 - 15)).round_ties_even() as i32
    }

    /// Breath lift in eighths of a row at the current clock time.
    #[must_use]
    pub fn air(&self) -> f64 {
        self.breath * (0.5 - 0.5 * (2.0 * PI * self.time / self.pace).cos())
    }

    /// Sets the target of one spring channel.
    pub fn to(&mut self, id: SpringId, value: f64) {
        if self.mute && id != SpringId::Done {
            return;
        }
        self.goal[id as usize] = value;
    }

    /// Sets targets for multiple spring channels.
    pub fn to_many(&mut self, updates: &[(SpringId, f64)]) {
        for &(id, val) in updates {
            self.to(id, val);
        }
    }

    /// Immediately sets current position, goal, and zeroes velocity for one spring.
    pub fn set(&mut self, id: SpringId, value: f64) {
        if self.mute && id != SpringId::Done {
            return;
        }
        let idx = id as usize;
        self.at[idx] = value;
        self.goal[idx] = value;
        self.speed[idx] = 0.0;
    }

    /// Adds bounded impulse velocity to a spring channel.
    pub fn kick(&mut self, id: SpringId, delta: f64) {
        if self.mute {
            return;
        }
        let idx = id as usize;
        let scaled = delta * (0.5 + 0.8 * self.energy).min(1.0);
        let most = scaled.abs().max(self.speed[idx].abs());
        self.speed[idx] = (self.speed[idx] + scaled).clamp(-most, most);
    }

    /// Applies multiple velocity kicks.
    pub fn kick_many(&mut self, updates: &[(SpringId, f64)]) {
        for &(id, delta) in updates {
            self.kick(id, delta);
        }
    }

    /// Sets both ear targets.
    pub fn ears(&mut self, left: f64, right: f64) {
        self.to(SpringId::EarL, left);
        self.to(SpringId::EarR, right);
    }

    /// Sets both ears to the same angle.
    pub fn ears_both(&mut self, angle: f64) {
        self.ears(angle, angle);
    }

    /// Sets gaze target: highlights lead and face follows.
    pub fn look(&mut self, x: f64, y: f64) {
        self.to(SpringId::Gx, x);
        self.to(SpringId::Gy, y);
        self.to(SpringId::Fx, 0.9 * x);
        self.to(SpringId::Fy, 0.75 * y.min(0.0));
    }

    /// Queues an eye-shape change behind a blink.
    pub fn eyes(&mut self, left: EyeKind, right: EyeKind) {
        let new = [left, right];
        if new != self.next && !self.mute {
            self.next = new;
            self.lids = BLINK_STEPS.into_iter().collect();
            self.which = [true, true];
        }
    }

    /// Queues the same eye shape on both sides behind a blink.
    pub fn eyes_both(&mut self, kind: EyeKind) {
        self.eyes(kind, kind);
    }

    /// Triggers a blink on both eyes (or a single side when `side` is `Some`).
    pub fn blink(&mut self, side: Option<usize>) {
        if !self.lids.is_empty() || self.mute {
            return;
        }
        if self.energy > 0.45 {
            self.lids = BLINK_STEPS.into_iter().collect();
        } else {
            self.lids = slow_blink_steps().collect();
        }
        self.which = match side {
            Some(0) => [true, false],
            Some(1) => [false, true],
            _ => [true, true],
        };
    }

    /// Sets left and right paw targets (`None` places that paw at rest on the thread).
    pub fn paws(&mut self, left: Option<(f64, f64)>, right: Option<(f64, f64)>) {
        let (lx, ly) = left.unwrap_or((2.0, 0.0));
        let (rx, ry) = right.unwrap_or((14.0, 0.0));
        self.to(SpringId::Lx, lx);
        self.to(SpringId::Ly, ly);
        self.to(SpringId::Rx, rx);
        self.to(SpringId::Ry, ry);
    }

    /// Moves all springs back to the resting pose for the current mood and energy.
    pub fn rest(&mut self) {
        let proud = self.mood == Some(Mood::Proud);
        self.to(SpringId::H, if proud { 6.0 } else { 4.0 });
        self.to(SpringId::Tilt, 0.0);
        self.to(SpringId::Mouth, 0.0);
        self.to(SpringId::Bow, if proud { 1.0 } else { 0.0 });
        self.to(SpringId::Nose, 0.0);
        self.to(SpringId::Cross, 0.0);
        let ear = match self.mood {
            Some(Mood::Proud) => 1.0,
            Some(Mood::Sorry) => -2.0,
            None => {
                if self.energy > 0.45 {
                    0.0
                } else {
                    -0.5
                }
            }
        };
        self.ears_both(ear);
        self.look(0.0, 0.0);
        let eye = match self.mood {
            Some(Mood::Proud) => EyeKind::Glad,
            Some(Mood::Sorry) => EyeKind::Plead,
            None => EyeKind::Open,
        };
        self.eyes_both(eye);
        self.paws(None, None);
    }

    /// Appends a new [`crate::ThreadKind::Loop`] and returns its stable handle.
    pub fn push_loop(
        &mut self,
        x: f64,
        goal: f64,
        hertz: f64,
        damping: f64,
        look: Option<i8>,
    ) -> ThreadItemId {
        let id = ThreadItemId(self.next_thread_id);
        self.next_thread_id += 1;
        self.thread
            .push(ThreadItem::new_loop(id, x, goal, hertz, damping, look));
        id
    }

    /// Appends a new [`crate::ThreadKind::Bump`] and returns its stable handle.
    pub fn push_bump(
        &mut self,
        x: f64,
        speed: f64,
        stop: Option<f64>,
        size: usize,
    ) -> ThreadItemId {
        let id = ThreadItemId(self.next_thread_id);
        self.next_thread_id += 1;
        self.thread
            .push(ThreadItem::new_bump(id, x, speed, stop, size));
        id
    }

    /// Appends a new [`crate::ThreadKind::Knot`] and returns its stable handle.
    pub fn push_knot(&mut self, x: f64, goal: f64, hertz: f64, damping: f64) -> ThreadItemId {
        let id = ThreadItemId(self.next_thread_id);
        self.next_thread_id += 1;
        self.thread
            .push(ThreadItem::new_knot(id, x, goal, hertz, damping));
        id
    }

    /// Looks up a thread item by handle.
    #[must_use]
    pub fn thread_item(&self, id: ThreadItemId) -> Option<&ThreadItem> {
        self.thread.iter().find(|item| item.id == id)
    }

    /// Looks up a mutable thread item by handle.
    pub fn thread_item_mut(&mut self, id: ThreadItemId) -> Option<&mut ThreadItem> {
        self.thread.iter_mut().find(|item| item.id == id)
    }

    /// Advances all springs, blink frames, thread elements, and clocks by `dt` seconds.
    pub fn step(&mut self, dt: f64) {
        const PARTS: usize = 4;
        let sub_dt = dt / PARTS as f64;
        for _ in 0..PARTS {
            for id in SpringId::ALL {
                let idx = id as usize;
                let (hertz, damping) = id.params();
                let effective_hz = if id == SpringId::X && self.grip {
                    3.0 * hertz
                } else {
                    hertz
                };
                let w = 2.0 * PI * effective_hz;
                let pull =
                    w * w * (self.goal[idx] - self.at[idx]) - 2.0 * damping * w * self.speed[idx];
                self.speed[idx] += pull * sub_dt;
                if id == SpringId::H {
                    self.speed[idx] = self.speed[idx].clamp(-30.0, 30.0);
                }
                self.at[idx] += self.speed[idx] * sub_dt;
            }
            for id in [SpringId::EarL, SpringId::EarR] {
                let idx = id as usize;
                if self.at[idx] < -1.0 && self.goal[idx] >= -1.0 && self.speed[idx] < 0.0 {
                    self.at[idx] = -1.0;
                    self.speed[idx] *= -0.3;
                }
            }
        }
        while let Some(step) = self.lids.pop_front() {
            match step {
                LidStep::Swap => {
                    self.eye = self.next;
                }
                LidStep::Level(level) => {
                    for side in 0..2 {
                        if self.which[side] {
                            self.lid[side] = level;
                        }
                    }
                    break;
                }
            }
        }
        for item in &mut self.thread {
            item.step(dt);
        }
        self.thread.retain(|item| !item.gone);
        self.time += dt;
        self.clock += dt;
        if let Some(small) = &mut self.small {
            small.time += dt;
        }
    }

    /// Renders one frame onto a [`Canvas`] using the chosen [`Theme`].
    pub fn frame(&self, theme: Theme) -> Result<Canvas, CanvasError> {
        let (canvas, _) = self.frame_with_metrics(theme)?;
        Ok(canvas)
    }

    /// Renders one frame and returns rasterization metrics (ear clearance and 3-colour cells).
    pub fn frame_with_metrics(&self, theme: Theme) -> Result<(Canvas, FrameMetrics), CanvasError> {
        render::draw(self, theme)
    }

    pub(crate) fn hides_thread(&self) -> bool {
        self.at(SpringId::H) > 0.3
    }
}
