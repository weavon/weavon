//! All 63 Folio and Purl animation moves as a deterministic clock-driven state machine.

use std::ops::Range;

use crate::faces::SmallFace;
use crate::folio::{ActiveSmallFace, Folio, SpringId, TextSpan};
use crate::thread::{ThreadItem, ThreadItemId};

/// Calls methods of [`Folio`] as part of the next beat of a [`Script`].
macro_rules! cue {
    ($t:ident $($call:ident $args:tt),+) => {
        if $t.due() { $($t.f.$call $args;)+ }
    };
}

/// Plays one beat of a [`Script`]. A beat calls methods of [`Folio`], and then
/// it waits some seconds or plays the frame of a constructor of [`MoveFrame`].
macro_rules! beat {
    ($t:ident $wait:literal $(, $call:ident $args:tt)*) => {
        beat!($t ($wait) $(, $call $args)*)
    };
    ($t:ident ($wait:expr) $(, $call:ident $args:tt)*) => {
        if $t.turn() { $($t.f.$call $args;)* $t.next = Some(StepOutcome::Wait($wait)); }
    };
    ($t:ident $frame:ident $with:tt $(, $call:ident $args:tt)*) => {
        if $t.turn() {
            $($t.f.$call $args;)*
            $t.next = Some(StepOutcome::Push(MoveFrame::$frame $with));
        }
    };
}

mod alone;
mod thread_moves;
mod with_you;
mod work;

/// Logical category of a move matching the reference prototype groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoveGroup {
    /// Autonomous idle moves performed alone.
    Alone,
    /// Playful interactions with Purl's thread.
    WithTheThread,
    /// Moves driven by active Weavon work.
    AtWork,
    /// Moves showing completion, warnings, errors, sleep, or exit.
    HowItEnds,
    /// Interactive moves answering user mouse and window actions.
    WithYou,
}

impl MoveGroup {
    /// Canonical display name matching `MOVES[name][0]`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alone => "Alone",
            Self::WithTheThread => "With the thread",
            Self::AtWork => "At work",
            Self::HowItEnds => "How it ends",
            Self::WithYou => "With you",
        }
    }
}

/// Declares [`MoveId`] from the moves of each group and the functions that
/// play them, which have the names of the reference prototype.
macro_rules! moves {
    ($($group:ident $module:ident { $($(#[$doc:meta])* $id:ident $name:ident)+ })+) => {
        /// Identifier for all 63 approved Folio and Purl moves.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum MoveId { $($($(#[$doc])* $id,)+)+ }

        impl MoveId {
            /// Total number of moves (`63`).
            pub const COUNT: usize = [$($(Self::$id),+),+].len();

            /// Ordered list of all 63 moves matching `MOVES` registration order.
            pub const ALL: [Self; Self::COUNT] = [$($(Self::$id),+),+];

            /// Canonical snake_case identifier matching the Python function name.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $($(Self::$id => stringify!($name),)+)+ }
            }

            /// Parses a snake_case move name into a [`MoveId`].
            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|m| m.name() == name)
            }

            /// Category group of this move.
            #[must_use]
            pub const fn group(self) -> MoveGroup {
                match self { $($(Self::$id)|+ => MoveGroup::$group,)+ }
            }

            fn play(self, t: &mut Script<'_>) {
                match self { $($(Self::$id => $module::$name(t),)+)+ }
            }
        }
    };
}

moves! {
    Alone alone {
        /// Single blink.
        Blink blink
        /// Double blink.
        BlinkTwice blink_twice
        /// Looks left, down-left, right, up, and centre.
        LookAround look_around
        /// Flicks the right ear and glances over.
        EarFlick ear_flick
        /// Crosses eyes and wiggles nose.
        Sniff sniff
        /// Tilts head right then left.
        Tilt tilt
        /// Stretches upward and spreads paws.
        Stretch stretch
        /// Wide yawn.
        Yawn yawn
        /// Hums with swaying ears and alternating paws.
        Hum hum
        /// Covers eyes with paws and pops out.
        Peekaboo peekaboo
        /// Ducks under the thread and pops up elsewhere.
        Hide hide
        /// Winks right eye.
        Wink wink
        /// Builds up and sneezes a bump along the thread.
        Sneeze sneeze
        /// Circles eyes in dizziness.
        Dizzy dizzy
        /// Short bouncy giggle.
        Giggle giggle
        /// Shy glances with folded ears.
        Shy shy
        /// Heart eyes with gentle head tilt.
        Love love
        /// Happy three-nod yes.
        Yes yes
        /// Side-to-side head shake no.
        No no
    }
    WithTheThread thread_moves {
        /// Plucks the thread and reacts to the returning bump.
        Pluck pluck
        /// Purl opens two loop eyes and Folio waves at them.
        Purl purl
        /// Pulls bumps in along the thread.
        Pull pull
        /// Slides across the thread and returns home.
        Slide slide
        /// Chases a bump down the thread and hops back.
        Chase chase
        /// Rides a bump passing underneath.
        Ride ride
    }
    AtWork work {
        /// Startup greeting: Purl's eyes open, then Folio rises and waves.
        Hello hello
        /// Multi-file build progress with thread stitches.
        Build build
        /// Long single-file conversion pulling the thread.
        Convert convert
        /// Thoughtful glances upward.
        Think think
        /// Impatient paw tapping while waiting.
        Bored bored
        /// File-change bump alert in watch mode.
        Change change
    }
    HowItEnds work {
        /// Standard completion with bow tie.
        Success success
        /// Sub-second completion with four rotating joys (calm after 12 wins).
        Quick quick
        /// Third consecutive error: sad, deep breath, determined nods.
        Courage courage
        /// Long (>30s) completion celebration.
        Party party
        /// Warning snag loop on the thread.
        Warning warning
        /// First error: knot ties on the thread.
        Error error
        /// Second consecutive error: hides face behind paws.
        Again again
        /// First success after an error: knot unties and thread fills.
        Relief relief
        /// Drifts off to sleep with a breathing loop bubble.
        Sleep sleep
        /// Wakes up with a bump and head shake.
        Wake wake
        /// Farewell wave and dip below the thread.
        Goodbye goodbye
    }
    WithYou with_you {
        /// Startled jump on first touch or double click.
        Startle startle
        /// Nose wiggle reaction.
        Boop boop
        /// Rubs poked eye.
        PokeEye poke_eye
        /// Covers both eyes and peeks with one.
        Guard guard
        /// Flicks touched ear.
        TouchEar touch_ear
        /// Folds both ears down after repeated ear pokes.
        FoldEars fold_ears
        /// Enjoys a head pat.
        Pat pat
        /// Laughs and wiggles when tickled.
        Tickle tickle
        /// Shows off the bow tie.
        ShowBow show_bow
        /// Gives a high five with one paw.
        HighFive high_five
        /// Gives a high ten with both paws.
        HighTen high_ten
        /// Springs upward after being held down.
        Pop pop
        /// Quick nod during active work before returning to the thread.
        Busy busy
        /// Comforted response after an error.
        Comfort comfort
        /// Sleepy smile when touched while tired.
        Drowsy drowsy
        /// Big yawn when touched repeatedly while tired.
        BigYawn big_yawn
        /// Dizzy retreat after excessive touches.
        Enough enough
        /// Flinches away from a fast incoming pointer.
        Flinch flinch
        /// Recovery after being dragged and dropped.
        Drop drop
        /// Joyful welcome back after absence.
        HelloAgain hello_again
        /// Loses balance on terminal resize.
        Wobble wobble
    }
}

/// Optional parameters passed when starting a move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoveParams {
    /// Repetition count (`pull`, `convert`, `quick`, `tickle`).
    pub times: Option<u32>,
    /// File count for `build` (default `24`).
    pub total: u32,
    /// Per-file duration in seconds for `build` (default `0.27`).
    pub pace: f64,
    /// Triggers an appended `party` after `relief`.
    pub big: bool,
    /// Breath cycles for `sleep` (default `3`, `1_000_000` for endless).
    pub breaths: u32,
    /// Whether `startle` follows up with a shy pause (default `true`).
    pub shy: bool,
    /// Left (`0`) or right (`1`) side for sided interactive moves.
    pub side: usize,
    /// Heart eyes for `pat` when friendly.
    pub love: bool,
    /// Launch power multiplier for `pop` (default `1.0`).
    pub power: f64,
    /// Stronger comfort reaction on repeated touch or friendship.
    pub more: bool,
    /// Hard throw flag for `drop`.
    pub hard: bool,
    /// Extended welcome-back flag for `hello_again`.
    pub long: bool,
}

impl Default for MoveParams {
    fn default() -> Self {
        Self {
            times: None,
            total: 24,
            pace: 0.27,
            big: false,
            breaths: 3,
            shy: true,
            side: 0,
            love: false,
            power: 1.0,
            more: false,
            hard: false,
            long: false,
        }
    }
}

/// Sets title and detail lines below the thread, clearing any active small face.
pub fn set_words(f: &mut Folio, title: &str, detail: &str) {
    f.small = None;
    f.words.clear();
    if !title.is_empty() {
        f.words.push(TextSpan {
            x: 0,
            y: 9,
            text: title.to_owned(),
            bold: true,
            faint: false,
        });
    }
    if !detail.is_empty() {
        f.words.push(TextSpan {
            x: 0,
            y: 10,
            text: detail.to_owned(),
            bold: false,
            faint: true,
        });
    }
}

/// Sets the ending summary lines with an animated one-line small face.
pub fn set_ending(f: &mut Folio, face: SmallFace, title: &str, detail: &str, note: &str) {
    f.small = Some(ActiveSmallFace { face, time: 0.0 });
    f.words.clear();
    if !note.is_empty() {
        f.words.push(TextSpan {
            x: 0,
            y: 9,
            text: note.to_owned(),
            bold: false,
            faint: false,
        });
    }
    let title_chars = title.chars().count() as isize;
    f.words.push(TextSpan {
        x: 6,
        y: 10,
        text: title.to_owned(),
        bold: true,
        faint: false,
    });
    f.words.push(TextSpan {
        x: 7 + title_chars,
        y: 10,
        text: detail.to_owned(),
        bold: false,
        faint: true,
    });
}

#[derive(Debug, Clone)]
enum FrameKind {
    Home,
    Hop { high: f64 },
    Nod { times: u32 },
    Move { id: MoveId, params: MoveParams },
}

#[derive(Debug, Clone)]
struct MoveFrame {
    kind: FrameKind,
    step: u32,
    items: [Option<ThreadItemId>; 2],
}

impl MoveFrame {
    const fn new(kind: FrameKind) -> Self {
        Self {
            kind,
            step: 0,
            items: [None, None],
        }
    }

    const fn new_move(id: MoveId, params: MoveParams) -> Self {
        Self::new(FrameKind::Move { id, params })
    }

    fn play(id: MoveId) -> Self {
        Self::new_move(id, MoveParams::default())
    }

    const fn hop(high: f64) -> Self {
        Self::new(FrameKind::Hop { high })
    }

    const fn nod(times: u32) -> Self {
        Self::new(FrameKind::Nod { times })
    }
}

enum StepOutcome {
    Wait(f64),
    /// Waits for the last time in this frame.
    End(f64),
    Push(MoveFrame),
}

/// The script of a move. A script runs from its start for each beat, passes
/// over the beats that it played before and plays the next one. So the code
/// between two beats runs again each time and must not change Folio.
struct Script<'a> {
    f: &'a mut Folio,
    params: MoveParams,
    items: &'a mut [Option<ThreadItemId>; 2],
    step: u32,
    seen: u32,
    next: Option<StepOutcome>,
}

impl Script<'_> {
    /// Tells whether the next beat of the script is the one to play.
    fn due(&self) -> bool {
        self.next.is_none() && self.seen == self.step
    }

    /// [`Self::due`], and passes over the beat.
    fn turn(&mut self) -> bool {
        let due = self.due();
        self.seen += 1;
        due
    }

    /// The rounds of a loop that can hold the beat to play. A script for an
    /// endless loop would not return without this limit.
    fn rounds(&self, times: u32) -> Range<u32> {
        0..times.min(self.step.saturating_add(1))
    }

    /// The side of the move as an index and as a direction.
    fn side(&self) -> (usize, f64) {
        match self.params.side {
            0 => (0, -1.0),
            _ => (1, 1.0),
        }
    }

    fn px(&self, x: f64) -> f64 {
        f64::from(self.f.px(x))
    }

    /// The pixel column `dx` pixels from the home of the page.
    fn beside(&self, dx: i32) -> f64 {
        f64::from(2 * self.f.home + dx)
    }

    /// Opens the two eyes of Purl as part of the next beat.
    fn open_eyes(&mut self, at: [f64; 2], hertz: f64) {
        if self.due() {
            *self.items = at.map(|x| Some(self.f.push_loop(x, 5.0, hertz, 0.5, Some(0))));
        }
    }

    /// Changes the thread items of this move as part of the next beat.
    fn items(&mut self, change: impl Fn(&mut ThreadItem)) {
        if self.due() {
            for id in self.items.iter().flatten() {
                if let Some(item) = self.f.thread_item_mut(*id) {
                    change(item);
                }
            }
        }
    }
}

/// `-1` for an even beat and `1` for an odd one.
fn swing(i: u32) -> f64 {
    if i.is_multiple_of(2) { -1.0 } else { 1.0 }
}

/// Stack-based deterministic runner executing a move and its composed sub-moves.
#[derive(Debug, Clone)]
pub(crate) struct MoveRunner {
    stack: Vec<MoveFrame>,
}

impl MoveRunner {
    pub(crate) fn new(id: MoveId, params: MoveParams, return_home_first: bool) -> Self {
        let mut stack = Vec::with_capacity(4);
        stack.push(MoveFrame::new_move(id, params));
        if return_home_first {
            stack.push(MoveFrame::new(FrameKind::Home));
        }
        Self { stack }
    }

    /// Advances until the next wait duration, or returns `None` when finished.
    pub(crate) fn next_wait(&mut self, f: &mut Folio) -> Option<f64> {
        loop {
            let top = self.stack.last_mut()?;
            let mut script = Script {
                f: &mut *f,
                params: MoveParams::default(),
                items: &mut top.items,
                step: top.step,
                seen: 0,
                next: None,
            };
            match top.kind {
                FrameKind::Home => home(&mut script),
                FrameKind::Hop { high } => hop(&mut script, high),
                FrameKind::Nod { times } => nod(&mut script, times),
                FrameKind::Move { id, params } => {
                    script.params = params;
                    id.play(&mut script);
                }
            }
            let next = script.next;
            top.step += 1;
            match next {
                Some(StepOutcome::Wait(seconds)) => return Some(seconds),
                Some(StepOutcome::Push(child)) => self.stack.push(child),
                Some(StepOutcome::End(seconds)) => {
                    self.stack.pop();
                    return Some(seconds);
                }
                None => {
                    self.stack.pop();
                }
            }
        }
    }
}

fn home(t: &mut Script<'_>) {
    if t.due() && t.f.x() != t.f.home {
        t.f.to(SpringId::X, f64::from(t.f.home));
        t.next = Some(StepOutcome::End(0.7));
    }
}

fn hop(t: &mut Script<'_>, high: f64) {
    beat!(t 0.1, kick(SpringId::H, -0.45 * high));
    cue!(t kick(SpringId::H, high));
    beat!(t 0.32, kick(SpringId::EarL, -3.0), kick(SpringId::EarR, -3.0));
}

fn nod(t: &mut Script<'_>, times: u32) {
    for _ in t.rounds(times) {
        beat!(t 0.13, to(SpringId::Fy, 1.0));
        beat!(t 0.15, to(SpringId::Fy, 0.0));
    }
}
