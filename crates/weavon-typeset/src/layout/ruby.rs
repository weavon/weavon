//! The boxes of a line that hold a text and do not break. A box has a base with
//! its ruby annotation, or a number in one cell of a vertical line.

use super::super::cjk::tategaki::{self, Before};
use super::*;

pub(super) struct RubyAccum {
    pub(super) base: String,
    pub(super) annotation: String,
    pub(super) base_style: RunStyle,
    pub(super) in_rt: bool,
    pub(super) in_rp: bool,
}

impl<'d> Layout<'d, '_> {
    pub(super) fn flush_ruby(&mut self, acc: &mut RubyAccum, out: &mut Vec<Piece>) -> Result<()> {
        if acc.base.is_empty() && acc.annotation.is_empty() {
            return Ok(());
        }
        let base = normalize_nfc(&acc.base).into_owned();
        let annotation = normalize_nfc(&acc.annotation).into_owned();
        acc.base.clear();
        acc.annotation.clear();
        if annotation.is_empty() {
            return self.words(out, &base, &acc.base_style);
        }
        let style = self.ts.intern(&acc.base_style)?;
        let size = acc.base_style.font_size();
        let cell = self.s.vertical && tategaki::fits_in_a_cell(&base);
        let base_width = if cell {
            size
        } else {
            self.ts.measure(&base, style)
        };
        let ruby_size = (size * 0.42).max(4.0);
        let ruby_width = self.ts.fonts.measure(&annotation, acc.base_style.font()) * ruby_size;
        let (rise, room) = if self.s.vertical {
            (size * 0.94, size * 1.11 + ruby_size * 0.88)
        } else {
            let font = acc.base_style.font();
            let base_asc = self
                .ts
                .fonts
                .ink_bounds(&base, font, false)
                .map_or(0.86, |(asc, _)| asc.max(0.0))
                * size;
            let (rt_asc, rt_desc) = self
                .ts
                .fonts
                .ink_bounds(&annotation, font, false)
                .map_or_else(
                    || (0.80, fallback_ink_descent(&annotation)),
                    |(asc, desc)| (asc.max(0.0), desc.max(0.0)),
                );
            let gap = (size * 0.035).max(0.35);
            let rise = (base_asc + rt_desc * ruby_size + gap).max(size * 0.88);
            let ruby_top = rise + rt_asc * ruby_size + gap;
            (rise, ruby_top)
        };
        out.push(Piece::Ruby(Box::new(RubyPiece {
            base,
            annotation,
            style,
            base_width,
            ruby_width,
            width: base_width.max(ruby_width),
            ruby_size,
            rise,
            room,
            left_overhang: 0.0,
            right_overhang: 0.0,
            cell,
        })));
        Ok(())
    }

    /// Splits `text` at the first number that stands upright in one cell of a
    /// vertical line. Returns the text before the number, its box, and the
    /// text after it. `pieces` is the content before `text`.
    pub(super) fn split_cell<'t>(
        &self,
        text: &'t str,
        id: StyleId,
        pieces: &[Piece],
    ) -> Option<(&'t str, RubyPiece, &'t str)> {
        let style = self.ts.style(id);
        if !self.s.vertical || style.mono || style.rise != 0.0 {
            return None;
        }
        let mut content = pieces.iter().rev().peekable();
        let space = content.next_if(|piece| matches!(piece, Piece::Space(_)));
        let character = content.next().and_then(|piece| match piece {
            Piece::Text(text, _) => text.chars().next_back(),
            Piece::Ruby(ruby) => ruby.base.chars().next_back(),
            Piece::Soft | Piece::Break | Piece::Anchor(_) => None,
            _ => Some(' '),
        });
        let before = Before {
            character,
            space_after: space.is_some(),
        };
        let cell = tategaki::digit_cell(text, before)?;
        let size = style.font_size();
        let number = RubyPiece {
            base: str_range(text, cell.start, cell.end).to_owned(),
            annotation: String::new(),
            style: id,
            base_width: size,
            ruby_width: 0.0,
            width: size,
            ruby_size: 0.0,
            rise: 0.0,
            room: 0.0,
            left_overhang: 0.0,
            right_overhang: 0.0,
            cell: true,
        };
        Some((
            str_range(text, 0, cell.start),
            number,
            str_from(text, cell.end),
        ))
    }
}
