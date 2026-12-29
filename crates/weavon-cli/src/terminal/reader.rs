//! Map command events and elapsed time to Folio frames.

use std::sync::OnceLock;
use weavon_folio::TerminalEnv;
use weavon_folio::command::{DURATION_SECONDS, Motion, Palette};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Poke,
    Success,
    Failure,
}

fn palette() -> Palette {
    static PALETTE: OnceLock<Palette> = OnceLock::new();
    *PALETTE.get_or_init(|| {
        let text = |name: &str| std::env::var(name).unwrap_or_default();
        let depth = TerminalEnv::command_depth(&text("TERM"), &text("COLORTERM"));
        Palette::new(depth, &text("WEAVON_THEME"), &text("COLORFGBG"))
    })
}

pub(super) fn welcome(at: f32, width: usize) -> Vec<String> {
    Motion::Welcome.rows(at, width, palette())
}

pub(super) struct Reader {
    since: f32,
    reaction: Option<Motion>,
}

impl Reader {
    pub(super) fn new(since: f32) -> Self {
        Self {
            since,
            reaction: None,
        }
    }

    pub(super) fn react(&mut self, event: Event, now: f32) {
        self.since = now;
        self.reaction = Some(match event {
            Event::Poke => Motion::Change,
            Event::Success => Motion::Success,
            Event::Failure => Motion::Failure,
        });
    }

    pub(super) fn rows(&self, now: f32, width: usize, waiting: bool, build: bool) -> Vec<String> {
        let elapsed = now - self.since;
        let motion = match self.reaction {
            Some(motion) if elapsed < DURATION_SECONDS => motion,
            _ if waiting => Motion::Wait,
            _ if build => Motion::Build,
            _ => Motion::Convert,
        };
        motion.rows(elapsed, width, palette())
    }
}
