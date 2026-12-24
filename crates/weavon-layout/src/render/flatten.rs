// Ported from `doclayout` 0.6 (BSD-3-Clause), Copyright John MacFarlane.
// See third_party/licences/doclayout.txt.

use weavon_layout_core::Stop;

use super::{BlockLine, line_starts_blank, stopped, text_starts_blank};
use crate::style::StyleReq;
use crate::width::str_length;
use crate::{Doc, Node};

/// A layout item. Styled and linked content becomes a pair of open and
/// close items around the content.
// The engine moves many items, so a larger item costs time and memory.
const _: () = assert!(std::mem::size_of::<Flat<'static>>() <= 32);

#[derive(Debug, Clone)]
pub(super) enum Flat<'a> {
    Text(isize, &'a str),
    Block(isize, &'a [BlockLine]),
    VFill(isize, &'a str),
    // The boxes keep an item at 32 bytes; the layout engine moves many items.
    Prefixed(Box<(&'a str, Vec<Flat<'a>>)>),
    BeforeNonBlank(Vec<Flat<'a>>),
    Flush(Vec<Flat<'a>>),
    BreakingSpace,
    AfterBreak(Vec<Flat<'a>>),
    CarriageReturn,
    NewLine,
    BlankLines(usize),
    StyleOpen(StyleReq),
    StyleClose,
    LinkOpen(&'a str),
    LinkClose,
}

impl<'a> Flat<'a> {
    pub(super) fn is_breakable(&self) -> bool {
        matches!(
            self,
            Flat::BreakingSpace | Flat::CarriageReturn | Flat::NewLine | Flat::BlankLines(_)
        )
    }

    pub(super) fn is_printable(&self) -> bool {
        !matches!(
            self,
            Flat::StyleOpen(_) | Flat::StyleClose | Flat::LinkOpen(_) | Flat::LinkClose
        )
    }

    pub(super) fn is_block(&self) -> bool {
        matches!(self, Flat::Block(..) | Flat::VFill(..))
    }

    pub(super) fn height(&self) -> usize {
        match self {
            Flat::Block(_, lines) => lines.len(),
            Flat::VFill(..) => 1,
            _ => 0,
        }
    }

    pub(super) fn offset(&self) -> isize {
        match self {
            Flat::Text(width, _) | Flat::Block(width, _) | Flat::VFill(width, _) => *width,
            Flat::BreakingSpace => 1,
            _ => 0,
        }
    }

    pub(super) fn starts_blank(&self) -> bool {
        let mut item = self;
        loop {
            return match item {
                Flat::Text(_, text) => text_starts_blank(text),
                Flat::Block(width, lines) => {
                    *width > 0
                        && lines
                            .iter()
                            .all(|line| line.spaces > 0 || line_starts_blank(&line.line))
                }
                Flat::VFill(width, text) => *width > 0 && text_starts_blank(text),
                Flat::Prefixed(prefixed) => match prefixed.1.first() {
                    Some(first) => {
                        item = first;
                        continue;
                    }
                    None => false,
                },
                Flat::BeforeNonBlank(items) | Flat::Flush(items) | Flat::AfterBreak(items) => {
                    match items.first() {
                        Some(first) => {
                            item = first;
                            continue;
                        }
                        None => false,
                    }
                }
                Flat::BreakingSpace
                | Flat::CarriageReturn
                | Flat::NewLine
                | Flat::BlankLines(_)
                | Flat::StyleOpen(_)
                | Flat::StyleClose
                | Flat::LinkOpen(_)
                | Flat::LinkClose => true,
            };
        }
    }

    fn children_mut(&mut self) -> Option<&mut Vec<Flat<'a>>> {
        match self {
            Flat::Prefixed(prefixed) => Some(&mut prefixed.1),
            Flat::BeforeNonBlank(items) | Flat::Flush(items) | Flat::AfterBreak(items) => {
                Some(items)
            }
            _ => None,
        }
    }
}

struct OpenList<'a> {
    rest: std::slice::Iter<'a, Doc>,
    parent: Option<&'a Node>,
}

pub(super) fn flatten<'a>(
    mut items: Vec<Flat<'a>>,
    doc: &'a Doc,
    stop: &mut Option<Stop>,
) -> Option<Vec<Flat<'a>>> {
    items.reserve(crate::item_count(doc));
    let mut outer: Vec<Vec<Flat<'a>>> = Vec::new();
    let mut open = vec![OpenList {
        rest: one(doc),
        parent: None,
    }];
    while let Some(OpenList { rest, parent }) = open.last_mut() {
        let Some(Doc(node)) = rest.next() else {
            let parent = *parent;
            open.pop();
            match parent {
                None => {}
                Some(Node::Styled(..)) => items.push(Flat::StyleClose),
                Some(Node::Linked(..)) => items.push(Flat::LinkClose),
                Some(parent) => {
                    let inner = std::mem::replace(&mut items, outer.pop().unwrap_or_default());
                    if !inner.is_empty() {
                        items.push(match parent {
                            Node::Prefixed(prefix, _) => Flat::Prefixed(Box::new((prefix, inner))),
                            Node::BeforeNonBlank(..) => Flat::BeforeNonBlank(inner),
                            _ => Flat::Flush(inner),
                        });
                    }
                }
            }
            continue;
        };
        if stopped(stop) {
            outer.push(items);
            outer.into_iter().for_each(dispose);
            return None;
        }
        crate::steps::count(1);
        items.push(match node {
            Node::Empty => continue,
            Node::Text(width, text) => Flat::Text(*width, text.as_str()),
            Node::Block(width, lines) => Flat::Block(*width, lines),
            Node::VFill(width, text) => Flat::VFill(*width, text),
            Node::BreakingSpace => Flat::BreakingSpace,
            Node::CarriageReturn => Flat::CarriageReturn,
            Node::NewLine => Flat::NewLine,
            Node::BlankLines(n) => Flat::BlankLines(*n),
            Node::AfterBreak(text) if text.is_empty() => continue,
            Node::AfterBreak(text) => Flat::AfterBreak(literal_items(text)),
            Node::Concat(docs, _) => {
                open.push(OpenList {
                    rest: docs.iter(),
                    parent: None,
                });
                continue;
            }
            Node::Styled(style, inner) => {
                open.push(OpenList {
                    rest: one(inner),
                    parent: Some(node),
                });
                Flat::StyleOpen(*style)
            }
            Node::Linked(target, inner) => {
                open.push(OpenList {
                    rest: one(inner),
                    parent: Some(node),
                });
                Flat::LinkOpen(target)
            }
            Node::Prefixed(_, inner) | Node::BeforeNonBlank(_, inner) | Node::Flush(_, inner) => {
                let level = Vec::with_capacity(crate::item_count(inner));
                outer.push(std::mem::replace(&mut items, level));
                open.push(OpenList {
                    rest: one(inner),
                    parent: Some(node),
                });
                continue;
            }
        });
    }
    Some(items)
}

fn one(doc: &Doc) -> std::slice::Iter<'_, Doc> {
    std::slice::from_ref(doc).iter()
}

/// Drops nested items without recursion.
pub(super) fn dispose(items: Vec<Flat<'_>>) {
    let mut pending = vec![items];
    while let Some(mut items) = pending.pop() {
        for item in &mut items {
            if let Some(children) = item.children_mut() {
                pending.push(std::mem::take(children));
            }
        }
    }
}

fn literal_items(text: &str) -> Vec<Flat<'_>> {
    let mut items = Vec::new();
    for (index, piece) in text.split('\n').enumerate() {
        if index > 0 {
            items.push(Flat::NewLine);
        }
        if !piece.is_empty() {
            items.push(Flat::Text(str_length(piece), piece));
        }
    }
    items
}

/// Joins two adjacent line-break items into one, or returns `None`.
fn join<'a>(first: &Flat<'a>, second: &Flat<'a>) -> Option<Flat<'a>> {
    use Flat::{BlankLines, BreakingSpace, CarriageReturn, NewLine};
    match (first, second) {
        (BlankLines(m), BlankLines(n)) => Some(BlankLines(*m.max(n))),
        (BlankLines(m), BreakingSpace | CarriageReturn | NewLine) => Some(BlankLines(*m)),
        (NewLine | CarriageReturn | BreakingSpace, BlankLines(m)) => Some(BlankLines(*m)),
        (NewLine, BreakingSpace | CarriageReturn) => Some(NewLine),
        (CarriageReturn, CarriageReturn | BreakingSpace) => Some(CarriageReturn),
        (BreakingSpace, CarriageReturn) => Some(CarriageReturn),
        (BreakingSpace, NewLine) => Some(NewLine),
        (BreakingSpace, BreakingSpace) => Some(BreakingSpace),
        _ => None,
    }
}

/// Joins adjacent line breaks and spaces. A line break at the end becomes a
/// carriage return, and a space at the end goes away.
pub(super) fn normalize(items: Vec<Flat<'_>>) -> Vec<Flat<'_>> {
    trim_list_end(join_breaks(items, 0))
}

pub(super) fn join_breaks(mut items: Vec<Flat<'_>>, already_joined: usize) -> Vec<Flat<'_>> {
    // `join` takes and gives only line-break items, which own no memory, so
    // the list is compacted in place.
    let mut len = already_joined;
    for next in already_joined..items.len() {
        if let Some(joined) = len
            .checked_sub(1)
            .and_then(|last| join(&items[last], &items[next]))
        {
            items[len - 1] = joined;
        } else {
            items.swap(len, next);
            len += 1;
        }
    }
    items.truncate(len);
    items
}

pub(super) fn trim_list_end(mut items: Vec<Flat<'_>>) -> Vec<Flat<'_>> {
    match items.last() {
        Some(Flat::NewLine | Flat::BlankLines(_)) => {
            items.pop();
            items.push(Flat::CarriageReturn);
        }
        Some(Flat::BreakingSpace) => {
            items.pop();
        }
        _ => {}
    }
    items
}
