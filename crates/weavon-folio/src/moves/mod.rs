//! All 63 Folio and Purl animation moves as a deterministic clock-driven state machine.

mod alone;
mod thread_moves;
mod with_you;
mod work;

use crate::faces::SmallFace;
use crate::folio::{ActiveSmallFace, Folio, SpringId, TextSpan};
use crate::thread::ThreadItemId;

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

/// Identifier for all 63 approved Folio and Purl moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MoveId {
    /// Single blink.
    Blink,
    /// Double blink.
    BlinkTwice,
    /// Looks left, down-left, right, up, and centre.
    LookAround,
    /// Flicks the right ear and glances over.
    EarFlick,
    /// Crosses eyes and wiggles nose.
    Sniff,
    /// Tilts head right then left.
    Tilt,
    /// Stretches upward and spreads paws.
    Stretch,
    /// Wide yawn.
    Yawn,
    /// Hums with swaying ears and alternating paws.
    Hum,
    /// Covers eyes with paws and pops out.
    Peekaboo,
    /// Ducks under the thread and pops up elsewhere.
    Hide,
    /// Winks right eye.
    Wink,
    /// Builds up and sneezes a bump along the thread.
    Sneeze,
    /// Circles eyes in dizziness.
    Dizzy,
    /// Short bouncy giggle.
    Giggle,
    /// Shy glances with folded ears.
    Shy,
    /// Heart eyes with gentle head tilt.
    Love,
    /// Happy three-nod yes.
    Yes,
    /// Side-to-side head shake no.
    No,

    /// Plucks the thread and reacts to the returning bump.
    Pluck,
    /// Purl opens two loop eyes and Folio waves at them.
    Purl,
    /// Pulls bumps in along the thread.
    Pull,
    /// Slides across the thread and returns home.
    Slide,
    /// Chases a bump down the thread and hops back.
    Chase,
    /// Rides a bump passing underneath.
    Ride,

    /// Startup greeting: Purl's eyes open, then Folio rises and waves.
    Hello,
    /// Multi-file build progress with thread stitches.
    Build,
    /// Long single-file conversion pulling the thread.
    Convert,
    /// Thoughtful glances upward.
    Think,
    /// Impatient paw tapping while waiting.
    Bored,
    /// File-change bump alert in watch mode.
    Change,

    /// Standard completion with bow tie.
    Success,
    /// Sub-second completion with four rotating joys (calm after 12 wins).
    Quick,
    /// Third consecutive error: sad, deep breath, determined nods.
    Courage,
    /// Long (>30s) completion celebration.
    Party,
    /// Warning snag loop on the thread.
    Warning,
    /// First error: knot ties on the thread.
    Error,
    /// Second consecutive error: hides face behind paws.
    Again,
    /// First success after an error: knot unties and thread fills.
    Relief,
    /// Drifts off to sleep with a breathing loop bubble.
    Sleep,
    /// Wakes up with a bump and head shake.
    Wake,
    /// Farewell wave and dip below the thread.
    Goodbye,

    /// Startled jump on first touch or double click.
    Startle,
    /// Nose wiggle reaction.
    Boop,
    /// Rubs poked eye.
    PokeEye,
    /// Covers both eyes and peeks with one.
    Guard,
    /// Flicks touched ear.
    TouchEar,
    /// Folds both ears down after repeated ear pokes.
    FoldEars,
    /// Enjoys a head pat.
    Pat,
    /// Laughs and wiggles when tickled.
    Tickle,
    /// Shows off the bow tie.
    ShowBow,
    /// Gives a high five with one paw.
    HighFive,
    /// Gives a high ten with both paws.
    HighTen,
    /// Springs upward after being held down.
    Pop,
    /// Quick nod during active work before returning to the thread.
    Busy,
    /// Comforted response after an error.
    Comfort,
    /// Sleepy smile when touched while tired.
    Drowsy,
    /// Big yawn when touched repeatedly while tired.
    BigYawn,
    /// Dizzy retreat after excessive touches.
    Enough,
    /// Flinches away from a fast incoming pointer.
    Flinch,
    /// Recovery after being dragged and dropped.
    Drop,
    /// Joyful welcome back after absence.
    HelloAgain,
    /// Loses balance on terminal resize.
    Wobble,
}

impl MoveId {
    /// Total number of moves (`63`).
    pub const COUNT: usize = 63;

    /// Ordered list of all 63 moves matching `MOVES` registration order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Blink,
        Self::BlinkTwice,
        Self::LookAround,
        Self::EarFlick,
        Self::Sniff,
        Self::Tilt,
        Self::Stretch,
        Self::Yawn,
        Self::Hum,
        Self::Peekaboo,
        Self::Hide,
        Self::Wink,
        Self::Sneeze,
        Self::Dizzy,
        Self::Giggle,
        Self::Shy,
        Self::Love,
        Self::Yes,
        Self::No,
        Self::Pluck,
        Self::Purl,
        Self::Pull,
        Self::Slide,
        Self::Chase,
        Self::Ride,
        Self::Hello,
        Self::Build,
        Self::Convert,
        Self::Think,
        Self::Bored,
        Self::Change,
        Self::Success,
        Self::Quick,
        Self::Courage,
        Self::Party,
        Self::Warning,
        Self::Error,
        Self::Again,
        Self::Relief,
        Self::Sleep,
        Self::Wake,
        Self::Goodbye,
        Self::Startle,
        Self::Boop,
        Self::PokeEye,
        Self::Guard,
        Self::TouchEar,
        Self::FoldEars,
        Self::Pat,
        Self::Tickle,
        Self::ShowBow,
        Self::HighFive,
        Self::HighTen,
        Self::Pop,
        Self::Busy,
        Self::Comfort,
        Self::Drowsy,
        Self::BigYawn,
        Self::Enough,
        Self::Flinch,
        Self::Drop,
        Self::HelloAgain,
        Self::Wobble,
    ];

    /// Canonical snake_case identifier matching the Python function name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Blink => "blink",
            Self::BlinkTwice => "blink_twice",
            Self::LookAround => "look_around",
            Self::EarFlick => "ear_flick",
            Self::Sniff => "sniff",
            Self::Tilt => "tilt",
            Self::Stretch => "stretch",
            Self::Yawn => "yawn",
            Self::Hum => "hum",
            Self::Peekaboo => "peekaboo",
            Self::Hide => "hide",
            Self::Wink => "wink",
            Self::Sneeze => "sneeze",
            Self::Dizzy => "dizzy",
            Self::Giggle => "giggle",
            Self::Shy => "shy",
            Self::Love => "love",
            Self::Yes => "yes",
            Self::No => "no",
            Self::Pluck => "pluck",
            Self::Purl => "purl",
            Self::Pull => "pull",
            Self::Slide => "slide",
            Self::Chase => "chase",
            Self::Ride => "ride",
            Self::Hello => "hello",
            Self::Build => "build",
            Self::Convert => "convert",
            Self::Think => "think",
            Self::Bored => "bored",
            Self::Change => "change",
            Self::Success => "success",
            Self::Quick => "quick",
            Self::Courage => "courage",
            Self::Party => "party",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Again => "again",
            Self::Relief => "relief",
            Self::Sleep => "sleep",
            Self::Wake => "wake",
            Self::Goodbye => "goodbye",
            Self::Startle => "startle",
            Self::Boop => "boop",
            Self::PokeEye => "poke_eye",
            Self::Guard => "guard",
            Self::TouchEar => "touch_ear",
            Self::FoldEars => "fold_ears",
            Self::Pat => "pat",
            Self::Tickle => "tickle",
            Self::ShowBow => "show_bow",
            Self::HighFive => "high_five",
            Self::HighTen => "high_ten",
            Self::Pop => "pop",
            Self::Busy => "busy",
            Self::Comfort => "comfort",
            Self::Drowsy => "drowsy",
            Self::BigYawn => "big_yawn",
            Self::Enough => "enough",
            Self::Flinch => "flinch",
            Self::Drop => "drop",
            Self::HelloAgain => "hello_again",
            Self::Wobble => "wobble",
        }
    }

    /// Parses a snake_case move name into a [`MoveId`].
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.name() == name)
    }

    /// Category group of this move.
    #[must_use]
    pub const fn group(self) -> MoveGroup {
        match self {
            Self::Blink
            | Self::BlinkTwice
            | Self::LookAround
            | Self::EarFlick
            | Self::Sniff
            | Self::Tilt
            | Self::Stretch
            | Self::Yawn
            | Self::Hum
            | Self::Peekaboo
            | Self::Hide
            | Self::Wink
            | Self::Sneeze
            | Self::Dizzy
            | Self::Giggle
            | Self::Shy
            | Self::Love
            | Self::Yes
            | Self::No => MoveGroup::Alone,
            Self::Pluck | Self::Purl | Self::Pull | Self::Slide | Self::Chase | Self::Ride => {
                MoveGroup::WithTheThread
            }
            Self::Hello
            | Self::Build
            | Self::Convert
            | Self::Think
            | Self::Bored
            | Self::Change => MoveGroup::AtWork,
            Self::Success
            | Self::Quick
            | Self::Courage
            | Self::Party
            | Self::Warning
            | Self::Error
            | Self::Again
            | Self::Relief
            | Self::Sleep
            | Self::Wake
            | Self::Goodbye => MoveGroup::HowItEnds,
            Self::Startle
            | Self::Boop
            | Self::PokeEye
            | Self::Guard
            | Self::TouchEar
            | Self::FoldEars
            | Self::Pat
            | Self::Tickle
            | Self::ShowBow
            | Self::HighFive
            | Self::HighTen
            | Self::Pop
            | Self::Busy
            | Self::Comfort
            | Self::Drowsy
            | Self::BigYawn
            | Self::Enough
            | Self::Flinch
            | Self::Drop
            | Self::HelloAgain
            | Self::Wobble => MoveGroup::WithYou,
        }
    }

    /// Human-readable short caption matching the prototype metadata.
    #[must_use]
    pub const fn caption(self) -> &'static str {
        match self {
            Self::Blink => "Blinks",
            Self::BlinkTwice => "Blinks two times",
            Self::LookAround => "Looks around",
            Self::EarFlick => "Flicks one ear",
            Self::Sniff => "Sniffs",
            Self::Tilt => "Tilts its head",
            Self::Stretch => "Stretches",
            Self::Yawn => "Yawns",
            Self::Hum => "Hums a song",
            Self::Peekaboo => "Plays peekaboo",
            Self::Hide => "Hides, and comes up somewhere else",
            Self::Wink => "Winks",
            Self::Sneeze => "Sneezes",
            Self::Dizzy => "Gets dizzy",
            Self::Giggle => "Giggles",
            Self::Shy => "Is shy",
            Self::Love => "Loves you",
            Self::Yes => "Says yes",
            Self::No => "Says no",
            Self::Pluck => "Plucks the thread, and the thread answers",
            Self::Purl => "The thread looks back",
            Self::Pull => "Pulls the thread in",
            Self::Slide => "Slides along the thread",
            Self::Chase => "Runs after a bump",
            Self::Ride => "Rides a bump",
            Self::Hello => "Says hello",
            Self::Build => "Builds many files",
            Self::Convert => "Converts one long file",
            Self::Think => "Thinks",
            Self::Bored => "Waits a long time",
            Self::Change => "Sees a file change",
            Self::Success => "Success",
            Self::Quick => "Success after a short job",
            Self::Courage => "The third error in a row",
            Self::Party => "Success after a very long job",
            Self::Warning => "Warning",
            Self::Error => "Error",
            Self::Again => "The same error again",
            Self::Relief => "The error is gone",
            Self::Sleep => "Falls asleep",
            Self::Wake => "Wakes up",
            Self::Goodbye => "Says goodbye",
            Self::Startle => "The first touch",
            Self::Boop => "You touch its nose",
            Self::PokeEye => "You touch its eye",
            Self::Guard => "You touch its eye again",
            Self::TouchEar => "You touch its ear",
            Self::FoldEars => "You touch its ear too many times",
            Self::Pat => "You pat its head",
            Self::Tickle => "You tickle it",
            Self::ShowBow => "You touch its bow tie",
            Self::HighFive => "You give it five",
            Self::HighTen => "You give it ten",
            Self::Pop => "You hold it down, and then you let go",
            Self::Busy => "You touch it while it works",
            Self::Comfort => "You touch it after an error",
            Self::Drowsy => "You touch it when it is tired",
            Self::BigYawn => "You touch it again when it is tired",
            Self::Enough => "You touch it too much",
            Self::Flinch => "The pointer comes fast",
            Self::Drop => "You let it go",
            Self::HelloAgain => "You come back",
            Self::Wobble => "You change the size of the window",
        }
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
pub(crate) enum FrameKind {
    Home,
    Hop { high: f64 },
    Nod { times: u32 },
    Move { id: MoveId, params: MoveParams },
}

#[derive(Debug, Clone)]
pub(crate) struct MoveFrame {
    pub(crate) kind: FrameKind,
    pub(crate) step: u32,
    pub(crate) items: [Option<ThreadItemId>; 2],
}

impl MoveFrame {
    pub(crate) const fn new_move(id: MoveId, params: MoveParams) -> Self {
        Self {
            kind: FrameKind::Move { id, params },
            step: 0,
            items: [None, None],
        }
    }

    pub(crate) const fn home() -> Self {
        Self {
            kind: FrameKind::Home,
            step: 0,
            items: [None, None],
        }
    }

    pub(crate) const fn hop(high: f64) -> Self {
        Self {
            kind: FrameKind::Hop { high },
            step: 0,
            items: [None, None],
        }
    }

    pub(crate) const fn nod(times: u32) -> Self {
        Self {
            kind: FrameKind::Nod { times },
            step: 0,
            items: [None, None],
        }
    }
}

pub(crate) enum StepOutcome {
    Wait(f64),
    Push(MoveFrame),
    Done,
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
            stack.push(MoveFrame::home());
        }
        Self { stack }
    }

    /// Advances until the next wait duration, or returns `None` when finished.
    pub(crate) fn next_wait(&mut self, f: &mut Folio) -> Option<f64> {
        loop {
            let top = self.stack.last_mut()?;
            let outcome = match top.kind {
                FrameKind::Home => step_home(top, f),
                FrameKind::Hop { high } => step_hop(top, f, high),
                FrameKind::Nod { times } => step_nod(top, f, times),
                FrameKind::Move { id, params } => match id.group() {
                    MoveGroup::Alone => alone::step_alone(top, f, id),
                    MoveGroup::WithTheThread => thread_moves::step_thread_move(top, f, id, params),
                    MoveGroup::AtWork | MoveGroup::HowItEnds => work::step_work(top, f, id, params),
                    MoveGroup::WithYou => with_you::step_with_you(top, f, id, params),
                },
            };
            match outcome {
                StepOutcome::Wait(seconds) => return Some(seconds),
                StepOutcome::Push(child) => self.stack.push(child),
                StepOutcome::Done => {
                    self.stack.pop();
                }
            }
        }
    }
}

fn step_home(frame: &mut MoveFrame, f: &mut Folio) -> StepOutcome {
    if frame.step == 0 && f.x() != f.home {
        f.to(SpringId::X, f64::from(f.home));
        frame.step = 1;
        return StepOutcome::Wait(0.7);
    }
    StepOutcome::Done
}

fn step_hop(frame: &mut MoveFrame, f: &mut Folio, high: f64) -> StepOutcome {
    let s = frame.step;
    frame.step += 1;
    match s {
        0 => {
            f.kick(SpringId::H, -0.45 * high);
            StepOutcome::Wait(0.1)
        }
        1 => {
            f.kick_many(&[
                (SpringId::H, high),
                (SpringId::EarL, -3.0),
                (SpringId::EarR, -3.0),
            ]);
            StepOutcome::Wait(0.32)
        }
        _ => StepOutcome::Done,
    }
}

fn step_nod(frame: &mut MoveFrame, f: &mut Folio, times: u32) -> StepOutcome {
    let s = frame.step;
    if s >= times * 2 {
        return StepOutcome::Done;
    }
    frame.step += 1;
    if s.is_multiple_of(2) {
        f.to(SpringId::Fy, 1.0);
        StepOutcome::Wait(0.13)
    } else {
        f.to(SpringId::Fy, 0.0);
        StepOutcome::Wait(0.15)
    }
}
