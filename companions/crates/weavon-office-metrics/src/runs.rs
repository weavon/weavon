//! Splits the runs of a paragraph into segments that have one font each, and
//! gives the height of each wrapped line from the segments that are on it.

use std::ops::Range;

use crate::word_leading::LineBox;

/// The font that Word uses for an attribute of `w:rFonts` with no value.
const DEFAULT_FONT: &str = "Times New Roman";

/// The attributes of `w:rFonts`, after the styles and the theme are resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunFonts<'a> {
    /// `w:ascii`.
    pub ascii: &'a str,
    /// `w:hAnsi`.
    pub high_ansi: &'a str,
    /// `w:eastAsia`.
    pub east_asia: &'a str,
    /// `w:cs`.
    pub complex: &'a str,
}

impl Default for RunFonts<'_> {
    fn default() -> Self {
        Self {
            ascii: DEFAULT_FONT,
            high_ansi: DEFAULT_FONT,
            east_asia: DEFAULT_FONT,
            complex: DEFAULT_FONT,
        }
    }
}

/// The value of `w:rFonts w:hint`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EastAsiaHint {
    /// No hint.
    #[default]
    Off,
    /// `w:hint="eastAsia"`.
    On,
    /// `w:hint="eastAsia"` in a run with a Chinese language or a Chinese
    /// `w:eastAsia` font. Accented Latin letters are then East Asian too.
    Chinese,
}

/// The weight, the slope and the size of a run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotFormat {
    /// `w:b`, or `w:bCs` for complex script.
    pub bold: bool,
    /// `w:i`, or `w:iCs` for complex script.
    pub italic: bool,
    /// `w:sz`, or `w:szCs` for complex script, in points.
    pub size: f64,
}

/// The resolved character format of a run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunFormat<'a> {
    /// The fonts of the run.
    pub fonts: RunFonts<'a>,
    /// The hint for characters that East Asian and Latin text both use.
    pub hint: EastAsiaHint,
    /// The format of Latin and East Asian text.
    pub text: SlotFormat,
    /// The format of complex script text.
    pub complex: SlotFormat,
    /// The run has `w:cs` or `w:rtl`, so all its text is complex script.
    pub is_complex: bool,
}

/// A run of a paragraph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Run<'a> {
    /// The text of the run. A tab is `\t` and a line break is `\n`.
    pub text: &'a str,
    /// The format of the run.
    pub format: RunFormat<'a>,
}

/// The font of a segment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle<'a> {
    /// The family name that the document gives.
    pub family: &'a str,
    /// The text is bold.
    pub bold: bool,
    /// The text is italic.
    pub italic: bool,
    /// The font size in points.
    pub size: f64,
}

/// A part of a run that has one font.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment<'a> {
    /// The index of the run.
    pub run: usize,
    /// The bytes of the segment in the text of the paragraph, which is the text
    /// of all runs together.
    pub range: Range<usize>,
    /// The text of the segment.
    pub text: &'a str,
    /// The font of the segment.
    pub style: TextStyle<'a>,
}

impl Segment<'_> {
    fn is_visible_in(&self, line: Range<usize>) -> bool {
        let from = line.start.saturating_sub(self.range.start);
        let to = line
            .end
            .min(self.range.end)
            .saturating_sub(self.range.start);
        self.text
            .as_bytes()
            .get(from..to)
            .is_some_and(|bytes| bytes.iter().any(|byte| !b" \t\r\n".contains(byte)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Ascii,
    HighAnsi,
    EastAsia,
}

/// The slot of a character in a run without `w:cs` and `w:rtl`, from the table
/// for section 17.3.2.26 in [MS-OI29500]. A character outside the table takes
/// `w:hAnsi`.
///
/// [MS-OI29500]: https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/aef3c9a6-5d6c-434b-90b7-85e761fd8e62
fn slot(c: char, hint: EastAsiaHint) -> Slot {
    let hinted = |hint_applies: bool| {
        if hint_applies {
            Slot::EastAsia
        } else {
            Slot::HighAnsi
        }
    };
    match u32::from(c) {
        0x0000..=0x007F | 0x0590..=0x07BF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE => Slot::Ascii,
        0x1100..=0x11FF
        | 0x2F00..=0x2FDF
        | 0x2FF0..=0x319F
        | 0x3200..=0x4DBF
        | 0x4E00..=0x9FAF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7AF
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F
        | 0xFF00..=0xFFEF
        | 0x1_0000.. => Slot::EastAsia,
        0x00E0
        | 0x00E1
        | 0x00E8..=0x00EA
        | 0x00EC
        | 0x00ED
        | 0x00F2
        | 0x00F3
        | 0x00F9
        | 0x00FA
        | 0x00FC
        | 0x0100..=0x02AF
        | 0x1E00..=0x1EFF => hinted(hint == EastAsiaHint::Chinese),
        0x00A1
        | 0x00A4
        | 0x00A7
        | 0x00A8
        | 0x00AA
        | 0x00AD
        | 0x00AF
        | 0x00B0..=0x00B4
        | 0x00B6..=0x00BA
        | 0x00BC..=0x00BF
        | 0x00D7
        | 0x00F7
        | 0x02B0..=0x03CF
        | 0x0400..=0x04FF
        | 0x2000..=0x27BF
        | 0x2E80..=0x2EFF
        | 0xE000..=0xF8FF
        | 0xFB00..=0xFB1C => hinted(hint != EastAsiaHint::Off),
        _ => Slot::HighAnsi,
    }
}

impl<'a> RunFormat<'a> {
    /// The font that Word uses for the character `c` of the run.
    pub fn style(&self, c: char) -> TextStyle<'a> {
        let fonts = self.fonts;
        let family = match slot(c, self.hint) {
            _ if self.is_complex => fonts.complex,
            Slot::HighAnsi => fonts.high_ansi,
            Slot::EastAsia if !self.east_asia_is_unset() => fonts.east_asia,
            Slot::Ascii | Slot::EastAsia => fonts.ascii,
        };
        let SlotFormat { bold, italic, size } = if self.is_complex {
            self.complex
        } else {
            self.text
        };
        TextStyle {
            family,
            bold,
            italic,
            size,
        }
    }

    /// Word draws East Asian text in the Latin font when `w:eastAsia` is Times
    /// New Roman and the two Latin fonts are equal.
    fn east_asia_is_unset(&self) -> bool {
        let RunFonts {
            ascii,
            high_ansi,
            east_asia,
            ..
        } = self.fonts;
        east_asia.eq_ignore_ascii_case(DEFAULT_FONT) && ascii.eq_ignore_ascii_case(high_ansi)
    }
}

/// Splits the runs of a paragraph where the font, the weight, the slope or the
/// size changes. Two runs are always in different segments.
pub fn segments<'a>(runs: &[Run<'a>]) -> Vec<Segment<'a>> {
    let mut out = Vec::with_capacity(runs.len());
    let mut start = 0;
    for (index, run) in runs.iter().enumerate() {
        let mut rest = run.text;
        while let Some(first) = rest.chars().next() {
            let style = run.format.style(first);
            let len = if run.format.is_complex {
                rest.len()
            } else {
                rest.char_indices()
                    .skip(1)
                    .find(|(_, c)| run.format.style(*c).family != style.family)
                    .map_or(rest.len(), |(at, _)| at)
            };
            let (text, tail) = rest.split_at(len);
            let end = start + text.len();
            out.push(Segment {
                run: index,
                range: start..end,
                text,
                style,
            });
            (start, rest) = (end, tail);
        }
    }
    out
}

/// The box of each line of a paragraph, before its line spacing.
///
/// `line_ends` has the end of each wrapped line as a byte offset in the text of
/// the paragraph. An end at or before the largest previous end gives an
/// empty line there. An empty paragraph has one line that ends at 0.
/// Segments can overlap and occur in any order. Empty and reversed segments
/// do not contribute to the line height.
/// `mark` is the box of the paragraph mark. `box_of` gives the box of a font,
/// and the function calls it one time for each segment.
///
/// A line is as high as its highest visible segment above the baseline plus its
/// deepest visible segment below it. Spaces, tabs and the paragraph mark do not
/// count on a line with visible text. They set the height of a blank line.
pub fn line_boxes<'a>(
    segments: &[Segment<'a>],
    line_ends: &[usize],
    mark: LineBox,
    mut box_of: impl FnMut(&TextStyle<'a>) -> LineBox,
) -> Vec<LineBox> {
    let mut placed: Vec<_> = segments.iter().map(|s| (s, box_of(&s.style))).collect();
    placed.sort_unstable_by_key(|(s, _)| s.range.start);
    let mut pending = placed.into_iter().peekable();
    let mut active: Vec<(&Segment<'a>, LineBox)> = Vec::new();
    let mut out = Vec::with_capacity(line_ends.len());
    let mut start = 0;
    for (index, &end) in line_ends.iter().enumerate() {
        if start >= end {
            out.push(mark);
            continue;
        }
        active.retain(|(s, _)| s.range.end > start);
        while let Some((segment, bounds)) = pending.next_if(|(s, _)| s.range.start < end) {
            if !segment.range.is_empty() {
                active.push((segment, bounds));
            }
        }
        let mut visible = None;
        let mut blank = (index + 1 == line_ends.len()).then_some(mark);
        for (segment, bounds) in &active {
            let part = if segment.is_visible_in(start..end) {
                &mut visible
            } else {
                &mut blank
            };
            *part = Some(part.map_or(*bounds, |other: LineBox| other.union(*bounds)));
        }
        out.push(match (visible, blank) {
            (Some(bounds), _) | (None, Some(bounds)) => bounds,
            (None, None) => mark,
        });
        start = end;
    }
    out
}

/// Run properties of the paragraph mark on the final line.
#[derive(Clone, Copy, Debug, Default)]
pub struct ParagraphMark {
    /// The resolved mark box, including inherited properties.
    pub bounds: LineBox,
    /// Whether the document overrides the mark size.
    pub explicit_size: bool,
    /// Whether the paragraph ends in an empty run.
    pub trailing_empty: bool,
}
impl ParagraphMark {
    /// Extend a visible final line when its mark contributes height.
    pub fn finish(self, visible: LineBox, mode: u8) -> LineBox {
        if mode <= 15 && (self.explicit_size || self.trailing_empty) {
            visible.union(self.bounds)
        } else {
            visible
        }
    }
}

/// Measure wrapped runs with the paragraph mark on the last line.
pub fn line_boxes_with_mark<'a>(
    segments: &[Segment<'a>],
    ends: &[usize],
    mark: ParagraphMark,
    mode: u8,
    box_of: impl FnMut(&TextStyle<'a>) -> LineBox,
) -> Vec<LineBox> {
    let mut lines = line_boxes(segments, ends, mark.bounds, box_of);
    if let Some(last) = lines.last_mut() {
        *last = mark.finish(*last, mode);
    }
    lines
}
