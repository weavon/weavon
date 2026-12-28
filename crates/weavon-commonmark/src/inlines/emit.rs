use std::ops::Range;

use weavon_ast::Inline;
use weavon_ast::slicing::CellExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_commonmark_cold::cold_helpers::add_inline_attrs;
use weavon_core::shared::text_from;

use super::Parser;
use super::tape::{Event, Gap, Piece};
use crate::attrs::Pairs;
use crate::builder::Inlines;

impl Parser<'_, '_> {
    pub(super) fn emit(&mut self, from: usize, until: usize, capacity: usize) -> Vec<Inline> {
        let mut out = Inlines(Vec::with_capacity(capacity));
        let mut at = from;
        if self.positions.is_some() || !self.tape.attrs.is_empty() {
            while at < until {
                crate::steps::add(1);
                at = self.emit_token(at, until, &mut out);
            }
            return out.into_vec();
        }
        let text = self.text;
        let mut joins = true;
        while at < until {
            for event in self.tape.events.get(at..until).unwrap_or(&[]) {
                let Event::Word { gap, start, end } = *event else {
                    break;
                };
                crate::steps::add(1);
                at += 1;
                let word = text.get(start as usize..end as usize).unwrap_or("");
                if joins {
                    out.word(word);
                } else {
                    out.0.push(Inline::Str(weavon_ast::Text::new(word)));
                }
                joins = gap == Gap::None;
                if let Some(inline) = gap.inline() {
                    out.0.push(inline);
                }
            }
            if at < until {
                crate::steps::add(1);
                self.emit_event(self.tape.events.copy_at(at), &mut out);
                at = self.tape.next(at);
                joins = true;
            }
        }
        out.into_vec()
    }

    fn emit_token(&mut self, at: usize, until: usize, out: &mut Inlines) -> usize {
        let next = self.tape.next(at);
        let pairs = match self.tape.events.get(next) {
            Some(&Event::Attrs(index)) if next < until => {
                Some(std::mem::take(self.tape.attrs.at_mut(index as usize)))
            }
            _ => None,
        };
        let mut event = self.tape.events.copy_at(at);
        if pairs.is_none() && self.positions.is_none() {
            self.emit_event(event, out);
            return next;
        }
        if let Event::Bracket { image: true, start } = event {
            // The `!` and the `[` are two tokens.
            let bang = Event::Word {
                gap: Gap::None,
                start,
                end: start + 1,
            };
            self.emit_with(bang, None, out);
            event = Event::Bracket {
                image: false,
                start: start + 1,
            };
        }
        self.emit_with(event, pairs.as_ref(), out);
        next
    }

    fn emit_with(&mut self, event: Event, pairs: Option<&Pairs>, out: &mut Inlines) {
        let mut position = self
            .positions
            .as_ref()
            .map(|p| p.render(self.source_of(event)));
        if let Event::Made(index) = event
            && let Piece::One(Inline::Link(b) | Inline::Image(b)) =
                &mut self.tape.made.at_mut(index as usize).piece
            && let Some(position) = position.take()
        {
            b.0.attributes
                .push(("data-pos".into(), text_from(&position)));
        }
        let position = position.map(|p| vec![("data-pos".to_owned(), p)]);
        let mut inlines = Inlines::new();
        self.emit_event(event, &mut inlines);
        for mut inline in inlines.into_vec() {
            for pairs in [position.as_ref(), pairs].into_iter().flatten() {
                inline = add_inline_attrs(pairs, inline);
            }
            out.push(inline);
        }
    }

    fn source_of(&self, event: Event) -> Range<usize> {
        match event {
            Event::Word { start, end, .. } => start as usize..end as usize,
            // The line ending is not a part of the position.
            Event::Gap { gap, start, end } => {
                start as usize..end as usize - usize::from(gap == Gap::SoftBreak)
            }
            Event::Bracket { start, .. } => start as usize..start as usize + 1,
            Event::Delim(index) => {
                let run = self.tape.delims.at(index as usize);
                run.start..run.start + run.count
            }
            Event::Made(index) => {
                let made = self.tape.made.at(index as usize);
                let mut source = made.source.clone();
                if matches!(made.piece, Piece::One(Inline::LineBreak))
                    && self.byte(source.end.saturating_sub(1)) == b'\n'
                {
                    source.end -= 1;
                }
                source
            }
            Event::Char(_) | Event::Attrs(_) => 0..0,
        }
    }

    fn emit_event(&mut self, event: Event, out: &mut Inlines) {
        match event {
            Event::Word { gap, start, end } => {
                out.word(self.slice(start as usize, end as usize));
                if let Some(inline) = gap.inline() {
                    out.push(inline);
                }
            }
            Event::Gap { gap, .. } => {
                if let Some(inline) = gap.inline() {
                    out.push(inline);
                }
            }
            Event::Char(c) => out.word(c.encode_utf8(&mut [0; 4])),
            Event::Bracket { image, .. } => out.word(if image { "![" } else { "[" }),
            Event::Delim(index) => {
                let run = self.tape.delims.at(index as usize);
                if run.count > 0 {
                    out.push(Inline::Str(
                        std::iter::repeat_n(run.spec.unmatched, run.count).collect(),
                    ));
                }
            }
            Event::Made(index) => {
                let made = self.tape.made.at_mut(index as usize);
                match std::mem::replace(&mut made.piece, Piece::Taken) {
                    Piece::One(inline) => {
                        if let Some(sink) = self.env.spans
                            && !matches!(inline, Inline::Str(_) | Inline::Space | Inline::SoftBreak)
                        {
                            sink.write_ref().push((
                                weavon_core::NodeKind::of_inline(&inline),
                                made.source.clone(),
                            ));
                        }
                        out.push(inline);
                    }
                    Piece::Many(inlines) => out.extend(inlines),
                    Piece::Text(text) => out.text(&text),
                    Piece::Taken => {}
                }
            }
            Event::Attrs(_) => {}
        }
    }
}
