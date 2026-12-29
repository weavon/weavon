//! Zero-dependency terminal animation and interactive reaction engine for Folio and Purl.
//!
//! Folio is the animated page character and Purl is the thread in front of it. This crate
//! implements the spring physics, block-character rasterizer, all 63 moves, session memory,
//! mouse interaction rules, one-line faces for sub-second commands, and terminal hygiene
//! primitives (colour downgrade, synchronized diffs, non-blocking OSC 11 theme probing, and
//! guaranteed mouse-mode teardown).

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![warn(missing_docs)]

pub mod canvas;
pub mod director;
pub mod faces;
pub mod folio;
pub mod life;
pub mod moves;
mod render;
pub mod rng;
pub mod terminal;
pub mod thread;
pub mod touch;

pub use canvas::{Canvas, CanvasError, Cell, ColorDepth, Colour, QUADS, Style};
pub use director::{Director, Event};
pub use faces::{SmallFace, draw_small_face, render_small_face_line};
pub use folio::{
    ActiveSmallFace, COLS, COMPACT_COLS, EyeKind, FPS, Folio, FrameMetrics, Mood, RAIL, ROWS,
    SPRINGS, SSH_FPS, SpringId, TextSpan, Theme, WIDE, nearest,
};
pub use life::{Life, TouchPart};
pub use moves::{MoveGroup, MoveId, MoveParams, set_ending, set_words};
pub use rng::Rng;
pub use terminal::{
    ALT_SCREEN_TEARDOWN_SEQ, FolioConfig, FrameDiff, InputEvent, InputParser, MOUSE_DISABLE_SEQ,
    MOUSE_ENABLE_SEQ, MouseController, MouseEvent, OSC_11_PROBE, SYNC_BEGIN, SYNC_END, SessionMode,
    TERMINAL_TEARDOWN_SEQ, TerminalEnv, TerminalGuard, write_teardown,
};
pub use thread::{BUMPS, KNOTS, RINGS, ThreadItem, ThreadItemId, ThreadKind};
pub use touch::{HitPart, Touch};
