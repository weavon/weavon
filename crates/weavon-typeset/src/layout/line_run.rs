use super::super::display::{Drawn, TextObject, TextRun};
use super::super::font::WrittenText;
use super::text_show::{LinePiece, plain_line};
use super::*;

/// One part of a line in visual order.
pub(super) struct LinePart {
    /// The index of the segment.
    pub(super) seg: usize,
    /// The bytes of the text of the segment.
    pub(super) text: Range<usize>,
    pub(super) dir: Direction,
}

#[derive(Clone)]
pub(super) struct WrittenRun {
    segs: Range<usize>,
    text: WrittenText,
}

pub(super) struct RunPieces<'l> {
    pub(super) pieces: Vec<LinePiece<'l>>,
    pub(super) width: f64,
}

impl Line {
    pub(super) fn scale_percent(&self, seg: &Seg) -> f64 {
        if seg.boxed.is_none() && seg.expandable {
            self.tz
        } else {
            100.0
        }
    }

    /// Returns the end of the run that starts at `pos`, or `None` when no
    /// other part can join the part at `pos`.
    pub(super) fn run_end(&self, parts: &[LinePart], pos: usize) -> Option<usize> {
        let in_run = |part: &LinePart| {
            let seg = self.segs.get(part.seg)?;
            (seg.boxed.is_none() && !seg.discretionary_hyphen && part.dir == Direction::Ltr)
                .then_some((seg.style, seg.expandable, seg.prefer_cjk_font))
        };
        let mut rest = parts.get(pos..)?.iter();
        let first = in_run(rest.next()?)?;
        let joined = rest.take_while(|part| in_run(part) == Some(first)).count();
        (joined > 0).then_some(pos + 1 + joined)
    }

    /// Moves `cursor` to the end of the run.
    pub(super) fn run_pieces(
        &self,
        ts: &mut Typeset,
        parts: &[LinePart],
        cursor: &mut f64,
    ) -> RunPieces<'_> {
        let mut run = RunPieces {
            pieces: Vec::with_capacity(parts.len()),
            width: 0.0,
        };
        for LinePart {
            seg, text: range, ..
        } in parts
        {
            let Some(seg) = self.segs.get(*seg) else {
                continue;
            };
            let text = str_range(&seg.text, range.start, range.end);
            let whole = range.len() == seg.text.len();
            let width = if whole {
                seg.width
            } else if seg.prefer_cjk_font {
                ts.measure_prefer_cjk(text, seg.style)
            } else {
                ts.measure(text, seg.style)
            };
            let raw_width = if whole { seg.raw_width } else { width };
            let lead = if range.start == 0 {
                seg.lead_shift
            } else {
                0.0
            };
            let space_after = if range.end == seg.text.len() {
                seg.extra_advance
            } else {
                0.0
            };
            let scale = self.scale_percent(seg) / 100.0;
            run.pieces.push(LinePiece {
                text,
                start: *cursor + lead,
                width: raw_width * scale,
                space_after,
            });
            *cursor += width * scale + space_after;
            run.width += width * scale + space_after;
        }
        run
    }

    pub(super) fn write_runs(&mut self, ts: &mut Typeset, write: fn(&mut Drawn, &TextRun)) {
        if !self.justified || !self.known_ltr || self.has_cjk_spacing {
            return;
        }
        let parts = visual_order(self, false);
        let mut runs = Vec::new();
        let mut pos = 0;
        while pos < parts.len() {
            let Some(end) = self.run_end(&parts, pos) else {
                pos += 1;
                continue;
            };
            runs.extend(self.write_run(ts, &parts, pos..end, write));
            pos = end;
        }
        self.written = runs;
    }

    fn write_run(
        &self,
        ts: &mut Typeset,
        parts: &[LinePart],
        range: Range<usize>,
        write: fn(&mut Drawn, &TextRun),
    ) -> Option<WrittenRun> {
        let first = self.segs.get(range.start)?;
        if first.text.is_empty() || first.lead_shift != 0.0 || first.prefer_cjk_font {
            return None;
        }
        let run = self.run_pieces(ts, parts.get(range.clone())?, &mut 0.0);
        let style = ts.style(first.style);
        let (font, size) = (style.font(), style.font_size());
        let tz = self.scale_percent(first);
        let fonts = &mut ts.fonts;
        let object = plain_line(fonts, &run.pieces, font, size, TEXT, 0.0, tz, false)?;
        let texts = run.pieces.iter().map(|piece| piece.text);
        Some(WrittenRun {
            segs: range,
            text: fonts.write_plain(&object, texts, write)?,
        })
    }

    /// Returns a run that a worker wrote and moves `cursor` to its end, or
    /// returns `None` when the layout must make the run.
    pub(super) fn written_run(
        &self,
        fonts: &mut Fonts,
        segs: Range<usize>,
        style: &RunStyle,
        cursor: &mut f64,
        y: f64,
    ) -> Option<(TextObject, RunPieces<'_>)> {
        let run = (self.written.iter())
            .find(|run| run.segs == segs)
            .filter(|_| style.emphasis.is_none())?;
        let (font, size) = (style.font(), style.font_size());
        let at = (*cursor, y);
        let object = fonts.written_object(&run.text, font, size, style.color, at)?;
        let mut width = 0.0;
        for seg in self.segs.get(segs)? {
            let scale = self.scale_percent(seg) / 100.0;
            *cursor += seg.width * scale + seg.extra_advance;
            width += seg.width * scale + seg.extra_advance;
        }
        let pieces = Vec::new();
        Some((object, RunPieces { pieces, width }))
    }
}
