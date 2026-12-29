//! High-level choreography director mapping Weavon lifecycle events to Folio moves.

use crate::folio::{EyeKind, FPS, Folio, SpringId};
use crate::life::Life;
use crate::moves::{MoveGroup, MoveId, MoveParams, MoveRunner};
use crate::rng::Rng;
use crate::terminal::{InputEvent, MouseEvent};
use crate::touch::{self, HitPart, Touch};

const LONG_JOB: f64 = 30.0;
const SHORT_JOB: f64 = 1.0;
const SLEEPS_AFTER: f64 = 60.0;

const IDLE_WEIGHTS: [(MoveId, f64); 16] = [
    (MoveId::LookAround, 5.0),
    (MoveId::EarFlick, 5.0),
    (MoveId::BlinkTwice, 4.0),
    (MoveId::Sniff, 4.0),
    (MoveId::Tilt, 4.0),
    (MoveId::Hum, 2.0),
    (MoveId::Stretch, 2.0),
    (MoveId::Pluck, 2.0),
    (MoveId::Purl, 2.0),
    (MoveId::Peekaboo, 1.0),
    (MoveId::Hide, 1.0),
    (MoveId::Slide, 1.0),
    (MoveId::Chase, 1.0),
    (MoveId::Ride, 1.0),
    (MoveId::Sneeze, 1.0),
    (MoveId::Yawn, 1.0),
];

fn keeps_thick_thread(id: MoveId) -> bool {
    matches!(
        id,
        MoveId::Warning
            | MoveId::Error
            | MoveId::Again
            | MoveId::Courage
            | MoveId::Relief
            | MoveId::Success
            | MoveId::Quick
            | MoveId::Party
            | MoveId::Build
    )
}

/// Weavon command or watch event routed into [`Director::react`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Session start (`hello`).
    Start,
    /// Multi-file build (`build`).
    Build,
    /// Long single-file conversion (`convert`).
    Convert,
    /// Job completed successfully after `seconds`.
    Done {
        /// Elapsed job duration in seconds.
        seconds: f64,
    },
    /// Warning emitted during work (`warning`).
    Warning,
    /// Error emitted during work (`error`, `again`, or `courage`).
    Error,
    /// Watched file changed (`change`, or `wake` when asleep).
    Change,
    /// User exit / Ctrl-C (`goodbye`).
    Goodbye,
    /// Direct move trigger by [`MoveId`].
    Move(MoveId),
}

/// Choreographs Folio moves, idle selection, blink cadence, and interactive touch reactions.
#[derive(Debug, Clone)]
pub struct Director {
    /// Animated body and spring state.
    pub folio: Folio,
    /// Session memory (time, fatigue, friendship, nerves, streaks).
    pub life: Life,
    /// Interactive mouse and focus state.
    pub touch: Touch,
    pub(crate) rng: Rng,
    now: Option<MoveRunner>,
    wait: f64,
    name: Option<MoveId>,
    next_blink: f64,
    /// Seconds since the last event or user interaction.
    pub quiet: f64,
    /// Seconds remaining before an autonomous idle move starts.
    pub idle: f64,
    failed: bool,
    last_calm: Vec<MoveId>,
    /// `true` when the active move was chosen autonomously and may be interrupted by touch.
    pub free: bool,
    over: Option<MoveRunner>,
    over_wait: f64,
    said: Option<MoveId>,
    stretched_hours: u64,
    drowsy: bool,
}

impl Default for Director {
    fn default() -> Self {
        Self::new(Folio::default(), 7, Life::default())
    }
}

impl Director {
    /// Creates a new director with the given body, PRNG seed, and session memory.
    #[must_use]
    pub fn new(folio: Folio, seed: u64, life: Life) -> Self {
        Self {
            folio,
            life,
            touch: Touch::new(),
            rng: Rng::new(seed),
            now: None,
            wait: 0.0,
            name: None,
            next_blink: 1.6,
            quiet: 0.0,
            idle: 2.5,
            failed: false,
            last_calm: Vec::new(),
            free: false,
            over: None,
            over_wait: 0.0,
            said: None,
            stretched_hours: 0,
            drowsy: false,
        }
    }

    /// Name of the active primary move, if any has been started.
    #[must_use]
    pub const fn name(&self) -> Option<MoveId> {
        self.name
    }

    /// Name of the latest interactive reaction triggered by user input.
    #[must_use]
    pub const fn said(&self) -> Option<MoveId> {
        self.said
    }

    /// Returns `true` while a primary move is currently running.
    #[must_use]
    pub const fn has_move(&self) -> bool {
        self.now.is_some()
    }

    /// Returns `true` while an interactive overlay reaction is currently running.
    #[must_use]
    pub const fn has_over(&self) -> bool {
        self.over.is_some()
    }

    /// Returns the recent calm-move history (up to the last 6 non-repeating idle moves).
    #[must_use]
    pub fn recent_calm_moves(&self) -> &[MoveId] {
        &self.last_calm
    }

    /// Overrides the timer until the next automatic blink (useful for deterministic testing).
    pub fn set_next_blink(&mut self, seconds: f64) {
        self.next_blink = seconds;
    }

    /// Reacts to a Weavon [`Event`], starts the matching move, and returns its [`MoveId`].
    pub fn react(&mut self, event: Event) -> MoveId {
        let mut params = MoveParams::default();
        let mut prior_fails = self.life.fails;

        let chosen = match event {
            Event::Start => MoveId::Hello,
            Event::Build => MoveId::Build,
            Event::Convert => MoveId::Convert,
            Event::Warning => {
                self.failed = false;
                MoveId::Warning
            }
            Event::Error => {
                prior_fails = self.life.fails;
                self.life.result(false);
                let id = if self.life.fails > 2 {
                    MoveId::Courage
                } else if self.failed {
                    MoveId::Again
                } else {
                    MoveId::Error
                };
                self.failed = true;
                id
            }
            Event::Done { seconds } => {
                prior_fails = self.life.fails;
                self.life.result(true);
                let id = if self.failed {
                    MoveId::Relief
                } else if seconds >= LONG_JOB {
                    MoveId::Party
                } else if seconds < SHORT_JOB {
                    MoveId::Quick
                } else {
                    MoveId::Success
                };
                self.failed = false;
                id
            }
            Event::Change => {
                if self.folio.sleepy.is_some() {
                    MoveId::Wake
                } else {
                    MoveId::Change
                }
            }
            Event::Goodbye => MoveId::Goodbye,
            Event::Move(id) => id,
        };

        if chosen == MoveId::Quick {
            params.times = Some(self.life.wins.saturating_sub(1));
        } else if chosen == MoveId::Relief {
            params.big = prior_fails > 2;
        }

        self.quiet = 0.0;
        self.start_with(chosen, params);
        chosen
    }

    /// Starts a move with default parameters.
    pub fn start(&mut self, id: MoveId) {
        self.start_with(id, MoveParams::default());
    }

    /// Starts a move with explicit [`MoveParams`].
    pub fn start_with(&mut self, id: MoveId, params: MoveParams) {
        if !matches!(id, MoveId::Again | MoveId::Courage | MoveId::Relief) {
            for item in &mut self.folio.thread {
                item.close(0.0, 1.0);
            }
        }
        if !keeps_thick_thread(id) {
            self.folio.bar = None;
            self.folio.faint = false;
        }
        self.folio.fills = false;
        self.folio.mute = false;
        self.folio.mood = None;
        self.free = false;
        self.over = None;
        self.touch.quiet = 99.0;
        self.touch.pet = 0.0;
        if id != MoveId::Sleep {
            self.folio.sleepy = None;
        }
        self.folio.rest();
        self.name = Some(id);
        self.wait = 0.0;
        self.now = Some(MoveRunner::new(id, params, true));
    }

    /// Plays an interactive overlay reaction (keeps a running job's thread moving).
    pub fn play(&mut self, id: MoveId) {
        self.play_with(id, MoveParams::default());
    }

    /// Plays an interactive overlay reaction with explicit [`MoveParams`].
    pub fn play_with(&mut self, id: MoveId, params: MoveParams) {
        self.stop_free();
        self.folio.rest();
        self.over = Some(MoveRunner::new(id, params, false));
        self.over_wait = 0.0;
        self.said = Some(id);
        let x_goal = if id != MoveId::Drop {
            self.folio.at(SpringId::X)
        } else {
            self.folio.goal(SpringId::X)
        };
        self.folio.to(SpringId::X, x_goal);
    }

    /// Immediately runs a completion move to its final settled pose without real-time waiting.
    pub fn finish_immediately(&mut self, event: Event) -> MoveId {
        let id = self.react(event);
        const MAX_FRAMES: usize = FPS as usize * 30;
        for _ in 0..MAX_FRAMES {
            if !self.step(false) {
                break;
            }
        }
        id
    }

    /// Returns `true` when a work or ending move is currently running.
    #[must_use]
    pub fn works(&self) -> bool {
        self.now.is_some()
            && self
                .name
                .is_some_and(|n| matches!(n.group(), MoveGroup::AtWork | MoveGroup::HowItEnds))
    }

    /// Returns `true` when an active work move is currently running.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.now.is_some() && self.name.is_some_and(|n| n.group() == MoveGroup::AtWork)
    }

    /// Returns `true` when Folio has attention to follow the pointer.
    #[must_use]
    pub fn leisure(&self) -> bool {
        self.now.is_none()
            || self.free
            || matches!(
                self.name,
                Some(MoveId::Build | MoveId::Convert | MoveId::Think | MoveId::Bored)
            )
    }

    pub(crate) fn clear_over(&mut self) {
        self.over = None;
    }

    pub(crate) fn stop_free(&mut self) {
        let Some(name) = self.name else {
            return;
        };
        if self.now.is_some()
            && matches!(name.group(), MoveGroup::Alone | MoveGroup::WithTheThread)
            && name != MoveId::Purl
        {
            self.now = None;
            for item in &mut self.folio.thread {
                item.close(0.0, 1.0);
            }
            let x = self.folio.at(SpringId::X);
            self.folio.to(SpringId::X, x);
        }
    }

    /// Selects and starts an autonomous move without repeating any of the last six calm moves.
    pub fn alone(&mut self) {
        if self.quiet > SLEEPS_AFTER * self.life.energy() {
            self.start_with(
                MoveId::Sleep,
                MoveParams {
                    breaths: 1_000_000,
                    ..MoveParams::default()
                },
            );
            return;
        }
        let weights = self.life.weights(&IDLE_WEIGHTS);
        let mut names = Vec::with_capacity(weights.len());
        let mut w_vals = Vec::with_capacity(weights.len());
        for (id, weight) in weights {
            if !self.last_calm.contains(&id) {
                names.push(id);
                w_vals.push(weight);
            }
        }
        let mut chosen = self
            .rng
            .choose_weighted(&w_vals)
            .and_then(|idx| names.get(idx).copied())
            .unwrap_or(MoveId::LookAround);
        let current_hour = (self.life.active / 3600.0).floor() as u64;
        if current_hour > self.stretched_hours {
            self.stretched_hours = current_hour;
            chosen = MoveId::Stretch;
        }
        self.last_calm.push(chosen);
        if self.last_calm.len() > 6 {
            let excess = self.last_calm.len() - 6;
            self.last_calm.drain(..excess);
        }
        self.start(chosen);
        self.free = true;
    }

    /// Advances one frame at the rate set by `FPS`. Returns `false` once the primary move finishes.
    pub fn step(&mut self, lives: bool) -> bool {
        let dt = 1.0 / f64::from(FPS);
        let mut busy = true;
        self.life.step(dt, self.folio.sleepy.is_some());
        self.folio.energy = self.life.energy();
        let yours = touch::step_touch(self, dt);
        if yours {
            self.quiet = 0.0;
            self.idle = self.idle.max(1.5);
            if self.free {
                self.stop_free();
            }
        }
        self.folio.mute = yours;
        while self.now.is_some() && self.wait <= 1e-9 {
            let next_dt = self
                .now
                .as_mut()
                .and_then(|runner| runner.next_wait(&mut self.folio));
            if let Some(add) = next_dt {
                self.wait += add;
            } else {
                self.now = None;
                busy = false;
                self.idle = self.rng.uniform(1.2, 3.6);
            }
        }
        self.folio.mute = false;
        self.wait -= dt;

        while self.over.is_some() && self.over_wait <= 1e-9 {
            let next_dt = self
                .over
                .as_mut()
                .and_then(|runner| runner.next_wait(&mut self.folio));
            if let Some(add) = next_dt {
                self.over_wait += add;
            } else {
                self.over = None;
            }
        }
        self.over_wait -= dt;
        self.quiet += dt;

        if self.now.is_none() && !yours {
            if self.folio.goal(SpringId::X) != f64::from(self.folio.home) {
                self.folio.to(SpringId::X, f64::from(self.folio.home));
            }
            let sleepy_now = self.life.sleepy();
            if sleepy_now != self.drowsy {
                self.drowsy = sleepy_now;
                self.folio.rest();
            }
        }
        if lives && self.now.is_none() && !yours {
            self.idle -= dt;
            if self.idle <= 0.0 {
                self.alone();
            }
        }
        if self.folio.fills {
            let max_len = f64::from(self.folio.long);
            let cur = (max_len * self.folio.at(SpringId::Done)).clamp(0.0, max_len);
            self.folio.bar = Some((0, cur));
        }

        self.next_blink -= dt;
        if self.next_blink <= 0.0 {
            self.next_blink = self.rng.uniform(1.8, 4.2);
            if matches!(self.folio.eye[0], EyeKind::Open | EyeKind::Star)
                && self.folio.eye == self.folio.next
            {
                self.folio.blink(None);
                if self.life.sleepy() && self.over.is_none() {
                    self.folio.kick_many(&[
                        (SpringId::H, -3.0),
                        (SpringId::EarL, -5.0),
                        (SpringId::EarR, -5.0),
                    ]);
                }
            }
        }

        self.folio.breath =
            if self.folio.at(SpringId::H) > 1.0 && self.folio.speed(SpringId::H).abs() < 0.4 {
                1.0
            } else {
                0.0
            };
        self.folio.pace = 3.4;
        if let Some(sleepy) = &mut self.folio.sleepy {
            *sleepy += dt;
            self.folio.breath = 4.0;
            self.folio.pace = 2.6;
        }
        self.folio.step(dt);
        busy
    }

    /// Hit-tests a pixel coordinate `(px, py)` against Folio and Purl's thread.
    #[must_use]
    pub fn part_at(&self, point: (f64, f64)) -> Option<HitPart> {
        touch::part_at(self, point)
    }

    /// Returns `0` for left side of Folio's centre and `1` for right side.
    #[must_use]
    pub fn side_at(&self, point: (f64, f64)) -> usize {
        touch::side_at(self, point)
    }

    /// Handles pointer movement in canvas cell coordinates `(col, row)`.
    pub fn mouse_move(&mut self, col: i32, row: i32) {
        touch::on_move(self, col, row);
    }

    /// Handles mouse button press in canvas cell coordinates `(col, row)`.
    pub fn mouse_down(&mut self, col: i32, row: i32) {
        touch::on_down(self, col, row);
    }

    /// Handles mouse button release in canvas cell coordinates `(col, row)`.
    pub fn mouse_up(&mut self, col: i32, row: i32, right: bool) {
        touch::on_up(self, col, row, right);
    }

    /// Handles scroll wheel movement (`up = true` for wheel up).
    pub fn scroll(&mut self, up: bool) {
        touch::on_scroll(self, up);
    }

    /// Handles an unbound keypress (one ear flicks).
    pub fn key(&mut self) {
        touch::on_key(self);
    }

    /// Handles terminal window focus gain (`here = true`) or loss (`here = false`).
    pub fn focus(&mut self, here: bool) {
        touch::on_focus(self, here);
    }

    /// Handles a terminal window resize.
    pub fn resize(&mut self) {
        touch::on_resize(self);
    }

    /// Dispatches a parsed [`InputEvent`] to the matching touch handler, returning any key char.
    pub fn handle_input(&mut self, event: InputEvent) -> Option<char> {
        match event {
            InputEvent::Mouse(MouseEvent::Move { col, row }) => {
                self.mouse_move(col, row);
                None
            }
            InputEvent::Mouse(MouseEvent::Down { col, row }) => {
                self.mouse_down(col, row);
                None
            }
            InputEvent::Mouse(MouseEvent::Up { col, row, right }) => {
                self.mouse_up(col, row, right);
                None
            }
            InputEvent::Mouse(MouseEvent::HoverOrRelease { col, row }) => {
                if self.touch.is_pressed() {
                    self.mouse_up(col, row, false);
                } else {
                    self.mouse_move(col, row);
                }
                None
            }
            InputEvent::Mouse(MouseEvent::Scroll { up }) => {
                self.scroll(up);
                None
            }
            InputEvent::Focus(here) => {
                self.focus(here);
                None
            }
            InputEvent::Key(ch) => Some(ch),
        }
    }
}
