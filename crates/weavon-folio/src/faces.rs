//! One-line Folio faces for short jobs and status footers.

use crate::canvas::{Canvas, CanvasError, ColorDepth, Colour, Style};

const UP: (char, char) = ('▛', '▜');
const HANG: (char, char) = ('█', '█');
const FLAT: (char, char) = ('▀', '▀');

/// Expression preset for Folio's 5-cell one-line face.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SmallFace {
    /// Waiting between actions.
    Wait,
    /// Actively working.
    Work,
    /// Job succeeded.
    Done,
    /// Job finished with warnings.
    Warn,
    /// Job failed.
    Fail,
    /// Surprised face.
    Wow,
    /// Asleep face.
    Sleep,
}

impl SmallFace {
    /// All seven one-line face presets.
    pub const ALL: [Self; 7] = [
        Self::Wait,
        Self::Work,
        Self::Done,
        Self::Warn,
        Self::Fail,
        Self::Wow,
        Self::Sleep,
    ];

    /// Canonical lowercase name matching the reference prototype.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Wait => "wait",
            Self::Work => "work",
            Self::Done => "done",
            Self::Warn => "warn",
            Self::Fail => "fail",
            Self::Wow => "wow",
            Self::Sleep => "sleep",
        }
    }

    const fn steps(self) -> &'static [(f64, char, char, (char, char))] {
        match self {
            Self::Wait => &[
                (1.6, '•', '•', UP),
                (0.12, '-', '-', UP),
                (0.7, '•', '•', UP),
                (0.12, '-', '-', UP),
            ],
            Self::Work => &[
                (0.5, '•', '•', UP),
                (0.3, '>', '<', FLAT),
                (0.4, '•', '•', UP),
                (0.3, '>', '<', FLAT),
            ],
            Self::Done => &[
                (0.18, '>', '<', FLAT),
                (2.4, '^', '^', UP),
                (0.6, '•', '^', UP),
                (1.2, '^', '^', UP),
            ],
            Self::Warn => &[
                (1.8, 'o', '•', UP),
                (0.12, '-', '-', UP),
                (1.0, 'o', '•', UP),
            ],
            Self::Fail => &[
                (0.4, 'o', 'o', UP),
                (2.4, ';', ';', HANG),
                (0.16, '-', '-', HANG),
            ],
            Self::Wow => &[(0.9, 'o', 'o', UP), (0.12, '-', '-', UP)],
            Self::Sleep => &[(1.3, '-', '-', FLAT), (1.3, '-', '-', UP)],
        }
    }

    /// Cycle duration in seconds before the one-line animation repeats.
    #[must_use]
    pub fn cycle_seconds(self) -> f64 {
        self.steps().iter().map(|step| step.0).sum()
    }

    fn frame_at(self, time: f64) -> (char, char, (char, char)) {
        let steps = self.steps();
        let total = self.cycle_seconds();
        let mut t = time.rem_euclid(total);
        for &(seconds, left, right, ears) in steps {
            if t < seconds {
                return (left, right, ears);
            }
            t -= seconds;
        }
        let &(_, left, right, ears) = steps.last().unwrap_or(&(0.0, '•', '•', UP));
        (left, right, ears)
    }
}

/// Draws a one-line face at `(x, y)` on `canvas` and returns the next column (`x + 5`).
pub fn draw_small_face(
    canvas: &mut Canvas,
    x: isize,
    y: isize,
    face: SmallFace,
    time: f64,
) -> Result<isize, CanvasError> {
    let (left, right, (ear_l, ear_r)) = face.frame_at(time);
    let ear_style = Style {
        fg: Some(Colour::Fold),
        bg: Some(Colour::Paper),
        bold: false,
        faint: false,
    };
    let eye_style = Style {
        fg: Some(Colour::Ink),
        bg: Some(Colour::Paper),
        bold: true,
        faint: false,
    };
    canvas.put(x, y, ear_l, ear_style)?;
    canvas.put(x + 1, y, left, eye_style)?;
    canvas.put(x + 2, y, ' ', eye_style)?;
    canvas.put(x + 3, y, right, eye_style)?;
    canvas.put(x + 4, y, ear_r, ear_style)?;
    Ok(x + 5)
}

/// Renders a standalone 5-cell one-line face as an ANSI string for sub-second commands.
#[must_use]
pub fn render_small_face_line(face: SmallFace, time: f64, depth: ColorDepth) -> String {
    let mut canvas = Canvas::new(5, 1);
    let _ = draw_small_face(&mut canvas, 0, 0, face, time);
    canvas.lines(depth).into_iter().next().unwrap_or_default()
}
