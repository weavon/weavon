use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Inline, QuoteType};

use super::Parser;
use super::tape::Piece;
use crate::Config;
use crate::builder::Inlines;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ctor {
    Emph,
    Strong,
    Strikeout,
    Subscript,
    Superscript,
    SingleQuoted,
    DoubleQuoted,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DelimSpec {
    pub(super) intraword: bool,
    pub(super) ignore_punct: bool,
    pub(super) single: Option<Ctor>,
    double: Option<Ctor>,
    pub(super) unmatched: char,
}

pub(super) fn delim_spec(config: &Config, ch: u8) -> Option<DelimSpec> {
    match ch {
        b'*' => Some(DelimSpec {
            intraword: true,
            ignore_punct: false,
            single: Some(Ctor::Emph),
            double: Some(Ctor::Strong),
            unmatched: '*',
        }),
        b'_' => Some(DelimSpec {
            intraword: false,
            ignore_punct: false,
            single: Some(Ctor::Emph),
            double: Some(Ctor::Strong),
            unmatched: '_',
        }),
        b'~' if config.strikeout || config.subscript => Some(DelimSpec {
            intraword: true,
            ignore_punct: true,
            single: config.subscript.then_some(Ctor::Subscript),
            double: config.strikeout.then_some(Ctor::Strikeout),
            unmatched: '~',
        }),
        b'^' if config.superscript => Some(DelimSpec {
            intraword: true,
            ignore_punct: true,
            single: Some(Ctor::Superscript),
            double: None,
            unmatched: '^',
        }),
        b'\'' if config.smart => Some(DelimSpec {
            intraword: false,
            ignore_punct: false,
            single: Some(Ctor::SingleQuoted),
            double: None,
            unmatched: '\u{2019}',
        }),
        b'"' if config.smart => Some(DelimSpec {
            intraword: false,
            ignore_punct: false,
            single: Some(Ctor::DoubleQuoted),
            double: None,
            unmatched: '\u{201C}',
        }),
        _ => None,
    }
}

/// A run of one delimiter character (`Delim` in `Commonmark/Inlines.hs`).
#[derive(Debug, Clone, Copy)]
pub(super) struct Delim {
    pub(super) ch: u8,
    /// The characters that no element has used yet.
    pub(super) count: usize,
    /// The length of the run in the source (`delimLength`).
    pub(super) orig: usize,
    pub(super) can_open: bool,
    pub(super) can_close: bool,
    pub(super) spec: DelimSpec,
    pub(super) at: usize,
    pub(super) start: usize,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Opener {
    delim: usize,
    /// An element has the place of its own opener, as `chunkPos` in
    /// `Commonmark/Inlines.hs`.
    first_element: Option<usize>,
}

fn delim_bottom_slot(ch: u8, can_open: bool, rem: usize) -> usize {
    let ch_idx = match ch {
        b'*' => 0,
        b'_' => 1,
        b'~' => 2,
        b'^' => 3,
        b'\'' => 4,
        _ => 5,
    };
    ch_idx * 6 + usize::from(can_open) * 3 + rem
}

/// The rule of `delimsMatch` in `Commonmark/Inlines.hs`. It uses the lengths of the runs
/// in the source, not the lengths that are left.
fn delims_match(open: &Delim, close: &Delim) -> bool {
    let both = (open.can_open && open.can_close) || (close.can_open && close.can_close);
    open.can_open
        && close.can_close
        && open.ch == close.ch
        && (open.spec.single.is_some() || open.count.min(close.count) >= 2)
        && (!both || close.orig.is_multiple_of(3) || !(open.orig + close.orig).is_multiple_of(3))
}

fn make(ctor: Option<Ctor>, mark: u8, children: Vec<Inline>) -> Piece {
    Piece::One(match ctor {
        Some(Ctor::Emph) => Inline::Emph(children),
        Some(Ctor::Strong) => Inline::Strong(children),
        Some(Ctor::Strikeout) => Inline::Strikeout(children),
        Some(Ctor::Subscript) => Inline::Subscript(children),
        Some(Ctor::Superscript) => Inline::Superscript(children),
        Some(Ctor::SingleQuoted) => Inline::Quoted(QuoteType::SingleQuote, children),
        Some(Ctor::DoubleQuoted) => Inline::Quoted(QuoteType::DoubleQuote, children),
        None => {
            let mark = (mark as char).to_string();
            let mut out = Inlines::new();
            out.text(&mark);
            out.extend(children);
            out.text(&mark);
            return Piece::Many(out.into_vec());
        }
    })
}

impl Parser<'_, '_> {
    /// This is a port of `processEmphasis` and `processEm` of `Commonmark/Inlines.hs`
    /// (`commonmark` 0.3.1). There the search for an opener goes left over each chunk, not
    /// only over the runs, so the place of an element can stop the search.
    pub(super) fn process_emphasis(&mut self, first: usize) {
        // For each kind of closer, the place after the last closer that found no opener
        // (`stackBottoms`). 6 delimiter chars x 2 `can_open` x 3 `count % 3` = 36 slots.
        let mut bottoms = [0usize; 36];
        self.tape.openers.clear();
        for index in first..self.tape.delims.len() {
            crate::steps::add(1);
            let close = self.tape.delims.copy_at(index);
            while self.tape.delims.at(index).can_close && self.tape.delims.at(index).count > 0 {
                if self.exhausted || !self.close_delim(index, &mut bottoms) {
                    break;
                }
            }
            if (close.can_open || close.can_close) && self.tape.delims.at(index).count > 0 {
                self.tape.openers.push(Opener {
                    delim: index,
                    first_element: None,
                });
            }
        }
    }

    fn close_delim(&mut self, index: usize, bottoms: &mut [usize; 36]) -> bool {
        let mut close = self.tape.delims.copy_at(index);
        let slot = delim_bottom_slot(close.ch, close.can_open, close.count % 3);
        let bottom = bottoms.copy_at(slot);
        let mut found = None;
        for (level, opener) in self.tape.openers.iter().enumerate().rev() {
            crate::steps::add(1);
            if opener.first_element.is_some_and(|at| at < bottom) {
                break;
            }
            let open = self.tape.delims.at(opener.delim);
            if delims_match(open, &close) {
                found = Some((level, opener.delim));
                break;
            }
            if open.at < bottom {
                break;
            }
        }
        let Some((level, opener)) = found else {
            *bottoms.at_mut(slot) = close.at + 1;
            return false;
        };
        let mut open = self.tape.delims.copy_at(opener);
        let (count, depth) = self.tape.measure(open.at + 1, close.at);
        if depth + 1 >= self.env.depth_budget {
            self.exhausted = true;
            return false;
        }
        let (ctor, used) = match (close.spec.single, close.spec.double) {
            (_, Some(double)) if open.count.min(close.count) >= 2 => (Some(double), 2),
            (Some(single), _) => (Some(single), 1),
            _ => (None, 1),
        };
        let children = self.emit(open.at + 1, close.at, count);
        open.count -= used;
        close.count -= used;
        self.tape.finish(
            open.at + 1,
            make(ctor, close.ch, children),
            depth + usize::from(ctor.is_some()),
            close.at + usize::from(close.count == 0),
            open.start + open.count..close.start + used,
        );
        self.tape.openers.truncate(level + 1);
        if open.count == 0 {
            self.tape.openers.pop();
        }
        if let Some(last) = self.tape.openers.last_mut() {
            let first = last.first_element.unwrap_or(open.at);
            last.first_element = Some(first.min(open.at));
        }
        *self.tape.delims.at_mut(opener) = open;
        *self.tape.delims.at_mut(index) = close;
        true
    }
}
