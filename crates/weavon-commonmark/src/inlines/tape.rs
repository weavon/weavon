use std::ops::Range;

use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Inline, Text};

use super::emphasis::Delim;
use super::links::Bracket;
use crate::attrs::Pairs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gap {
    None,
    Space,
    SoftBreak,
}

impl Gap {
    pub(super) fn inline(self) -> Option<Inline> {
        match self {
            Gap::None => None,
            Gap::Space => Some(Inline::Space),
            Gap::SoftBreak => Some(Inline::SoftBreak),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Event {
    Word { gap: Gap, start: u32, end: u32 },
    Gap { gap: Gap, start: u32, end: u32 },
    Char(char),
    Bracket { image: bool, start: u32 },
    Delim(u32),
    Made(u32),
    Attrs(u32),
}

const _: () = assert!(std::mem::size_of::<Event>() == 12);

#[derive(Debug)]
pub(super) enum Piece {
    One(Inline),
    /// Several inlines, from a delimiter pair without a constructor.
    Many(Vec<Inline>),
    Text(Text),
    Taken,
}

#[derive(Debug)]
pub(super) struct Made {
    pub(super) piece: Piece,
    pub(super) depth: usize,
    pub(super) next: usize,
    pub(super) source: Range<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Tape {
    pub(super) events: Vec<Event>,
    pub(super) made: Vec<Made>,
    pub(super) delims: Vec<Delim>,
    pub(super) attrs: Vec<Pairs>,
    pub(super) brackets: Vec<Bracket>,
    pub(super) openers: Vec<super::emphasis::Opener>,
    /// The nesting limit changed the inlines of the last text.
    pub(crate) exhausted: bool,
}

impl Tape {
    pub(super) fn clear(&mut self) {
        self.events.clear();
        self.made.clear();
        self.delims.clear();
        self.attrs.clear();
        self.brackets.clear();
        self.exhausted = false;
    }

    pub(super) fn push_made(&mut self, piece: Piece, depth: usize, source: Range<usize>) {
        let at = self.events.len();
        self.events.push(Event::Gap {
            gap: Gap::None,
            start: 0,
            end: 0,
        });
        self.finish(at, piece, depth, at + 1, source);
    }

    pub(super) fn finish(
        &mut self,
        at: usize,
        piece: Piece,
        depth: usize,
        next: usize,
        source: Range<usize>,
    ) {
        *self.events.at_mut(at) = Event::Made(offset(self.made.len()));
        self.made.push(Made {
            piece,
            depth,
            next,
            source,
        });
    }

    pub(super) fn next(&self, at: usize) -> usize {
        match self.events.get(at) {
            Some(&Event::Made(index)) => self.made.get(index as usize).map_or(at + 1, |m| m.next),
            _ => at + 1,
        }
    }

    pub(super) fn words(&self, text: &str) -> Vec<Inline> {
        let word = |start: u32, end: u32| {
            Inline::Str(Text::new(
                text.get(start as usize..end as usize).unwrap_or(""),
            ))
        };
        let Some((&Event::Word { start, end, .. }, words)) = self.events.split_last() else {
            return Vec::new();
        };
        crate::steps::add(self.events.len() as u64);
        if words.is_empty() {
            return vec![word(start, end)];
        }
        let mut pairs: Vec<[Inline; 2]> = Vec::with_capacity(self.events.len());
        pairs.extend(words.iter().map(|event| match *event {
            Event::Word { gap, start, end } => [
                word(start, end),
                if gap == Gap::SoftBreak {
                    Inline::SoftBreak
                } else {
                    Inline::Space
                },
            ],
            _ => [Inline::Space, Inline::Space],
        }));
        let mut out = pairs.into_flattened();
        out.push(word(start, end));
        out
    }

    pub(super) fn measure(&self, from: usize, until: usize) -> (usize, usize) {
        let mut count = 0;
        let mut depth = 0;
        let mut at = from;
        while at < until {
            crate::steps::add(1);
            let mut next = at + 1;
            match self.events.get(at) {
                Some(Event::Word { gap, .. }) => {
                    count += 1 + usize::from(*gap != Gap::None);
                    depth = depth.max(usize::from(*gap == Gap::SoftBreak));
                }
                Some(Event::Gap { gap, .. }) => {
                    count += 1;
                    depth = depth.max(usize::from(*gap == Gap::SoftBreak));
                }
                Some(&Event::Made(index)) => {
                    if let Some(made) = self.made.get(index as usize) {
                        count += match &made.piece {
                            Piece::Many(inlines) => inlines.len(),
                            _ => 1,
                        };
                        depth = depth.max(made.depth);
                        next = made.next;
                    }
                }
                Some(Event::Attrs(_)) => {}
                _ => count += 1,
            }
            at = next;
        }
        (count, depth)
    }
}

pub(super) fn offset(at: usize) -> u32 {
    at as u32
}
