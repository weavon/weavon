//! Inline animation for non-interactive commands. The frames are sampled
//! from the same director, page and thread as an interactive session.

include!("motion.rs");

use crate::{ColorDepth, QUADS};

const SAMPLES_PER_SECOND: f32 = 10.;
/// Elapsed seconds at the final frame of a reaction or the start of the next loop.
pub const DURATION_SECONDS: f32 = TICKS as f32 / SAMPLES_PER_SECOND;

static CLIPS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/command.bin"));

/// Ink for paper and folds on the terminal background.
#[derive(Clone, Copy, Debug)]
pub struct Palette([&'static str; 2]);

impl Palette {
    /// Select the terminal theme without probing standard input.
    pub fn new(depth: ColorDepth, theme: &str, background: &str) -> Self {
        let dark = match background
            .rsplit(';')
            .next()
            .and_then(|s| s.parse::<u8>().ok())
        {
            Some(0..=6 | 8) => Some(true),
            Some(7 | 9..=15) => Some(false),
            _ => None,
        };
        let fallback = Self(["", "\x1b[35m"]);
        let scheme = match (theme, dark) {
            ("iris", Some(false)) => 2,
            ("apricot", Some(true)) => 3,
            ("iris", _) => 0,
            ("apricot", _) => 1,
            (_, Some(true)) => 0,
            (_, Some(false)) => 1,
            (_, None) => return fallback,
        };
        match depth {
            ColorDepth::TrueColor => Self(
                [
                    ["\x1b[38;2;220;211;255m", "\x1b[38;2;182;155;255m"],
                    ["\x1b[38;2;129;58;36m", "\x1b[38;2;185;67;27m"],
                    ["\x1b[38;2;82;67;129m", "\x1b[38;2;112;68;187m"],
                    ["\x1b[38;2;255;210;175m", "\x1b[38;2;255;144;91m"],
                ][scheme],
            ),
            ColorDepth::Color256 => Self(
                [
                    ["\x1b[38;5;189m", "\x1b[38;5;141m"],
                    ["\x1b[38;5;94m", "\x1b[38;5;130m"],
                    ["\x1b[38;5;60m", "\x1b[38;5;61m"],
                    ["\x1b[38;5;223m", "\x1b[38;5;209m"],
                ][scheme],
            ),
            ColorDepth::Color16 => fallback,
        }
    }
}

impl Motion {
    fn cells(self, tick: usize) -> [u8; WIDTH * HEIGHT] {
        let mut cells = [0; WIDTH * HEIGHT];
        let at = self as usize * 2;
        let mut i = usize::from(u16::from_le_bytes([CLIPS[at], CLIPS[at + 1]]));
        for _ in 0..=tick.min(TICKS) {
            let mut next = 0;
            loop {
                let byte = CLIPS[i];
                i += 1;
                if byte == 1 {
                    break;
                }
                let value = if byte == 0 {
                    next = usize::from(CLIPS[i]);
                    i += 2;
                    CLIPS[i - 1]
                } else {
                    next += usize::from(byte >> 5) - 1;
                    byte & 31
                };
                cells[next] = value;
                next += 1;
            }
        }
        cells
    }

    /// Render the command at the given elapsed time. Work and wait motions
    /// repeat. Short reactions settle on their last frame.
    pub fn rows(self, seconds: f32, width: usize, palette: Palette) -> Vec<String> {
        let tick = (seconds * SAMPLES_PER_SECOND) as usize;
        let repeat = matches!(self, Self::Convert | Self::Build | Self::Wait);
        let cells = self.cells(if repeat { tick % TICKS } else { tick });
        let height = height(width);
        let mut rows = Vec::new();
        for y in 0..height {
            let mut line = String::new();
            let mut current = "";
            let row = (y + 5).wrapping_sub(height / 2);
            for x in 0..width {
                let col = (x + WIDTH / 2).wrapping_sub(width / 2);
                let cell = if row < HEIGHT && col < WIDTH {
                    cells[row * WIDTH + col]
                } else {
                    0
                };
                let glyph = QUADS[usize::from(cell & 15)];
                if glyph != ' ' {
                    let ink = palette.0[usize::from(cell >> 4)];
                    if current != ink {
                        line.push_str(if ink.is_empty() { "\x1b[39m" } else { ink });
                        current = ink;
                    }
                }
                line.push(glyph);
            }
            if !current.is_empty() {
                line.push_str("\x1b[39m");
            }
            rows.push(line);
        }
        rows
    }
}

/// Number of rows reserved for a command page at this width.
pub const fn height(width: usize) -> usize {
    match width {
        24 => 15,
        20 => 12,
        16 => 10,
        _ => 7,
    }
}
