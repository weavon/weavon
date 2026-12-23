//! Joins the parts of a paragraph: runs, links, fields, bookmarks and tracked
//! changes. Two parts next to each other share the wrappers that they have in
//! common. In each other case, the spaces at their edges move out of the
//! wrappers.

use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Inline};

use super::document::is_change;
use super::formatting::{is_space, push_merging_space};

#[derive(Clone, Copy)]
pub(super) struct Joiner {
    pub(super) native: bool,
    pub(super) max_depth: usize,
}

/// An inline as its wrappers (formatting, spans and links), from the outer to
/// the inner one, and the content of the last wrapper. Each wrapper is an
/// inline with no children.
struct Chain {
    wrappers: Vec<Inline>,
    content: Vec<Inline>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Start,
    End,
}

impl Joiner {
    /// Joins `right` to the end of `left`. An empty `right` only ends the
    /// part before it, so that part does not share a wrapper with the next.
    pub(super) fn join(self, left: &mut Vec<Inline>, right: Vec<Inline>) {
        let mut right = right.into_iter();
        let Some(next) = right.next() else {
            self.end_part(left);
            return;
        };
        let mut next = self.open(next);
        if !next.wrappers.is_empty()
            && let Some(prev) = left.pop()
        {
            let mut prev = self.open(prev);
            let shared = self.shared(&prev, &next);
            if !shared.is_empty() {
                prev.remove(&shared);
                next.remove(&shared);
                let mut content = prev.close();
                self.join(&mut content, next.close());
                let wrappers = shared;
                left.extend(Chain { wrappers, content }.close());
                left.extend(right);
                return;
            }
            if self.nests(&prev, &next) {
                prev.wrappers.append(&mut next.wrappers);
                left.extend(self.close_part(prev));
                left.extend(right);
                return;
            }
            self.push_all(left, self.lift(prev, Edge::End));
        } else {
            self.end_part(left);
        }
        self.push_all(left, self.lift(next, Edge::Start));
        self.push_all(left, right);
    }

    /// Moves the spaces at the end of the last part out of its wrappers.
    pub(super) fn end_part(self, left: &mut Vec<Inline>) {
        if let Some(prev) = left.pop_if(|prev| self.children(prev).is_some()) {
            self.push_all(left, self.lift(self.open(prev), Edge::End));
        }
    }

    fn push_all(self, out: &mut Vec<Inline>, inlines: impl IntoIterator<Item = Inline>) {
        for inline in inlines {
            self.push(out, inline);
        }
    }

    /// Adds `inline` to `out` and merges text and spaces. Compat mode also
    /// drops the spaces next to a line break, and keeps two code runs apart.
    pub(super) fn push(self, out: &mut Vec<Inline>, inline: Inline) {
        match (out.last_mut(), inline) {
            (Some(Inline::Str(prev)), Inline::Str(next)) => prev.push_str(&next),
            (Some(Inline::Code(prev)), Inline::Code(next)) if self.native && prev.0 == next.0 => {
                prev.1.push_str(&next.1);
            }
            (Some(Inline::LineBreak), next) if !self.native && is_space(&next) => {}
            (Some(prev), Inline::LineBreak) if !self.native && is_space(prev) => {
                *prev = Inline::LineBreak;
            }
            (_, next) => push_merging_space(out, next),
        }
    }

    /// Returns the wrappers of `prev` that `next` also has. Native mode keeps
    /// two links apart.
    fn shared(self, prev: &Chain, next: &Chain) -> Vec<Inline> {
        let shares = |wrapper: &&Inline| {
            next.wrappers.contains(wrapper) && !(self.native && matches!(wrapper, Inline::Link(_)))
        };
        prev.wrappers.iter().filter(shares).cloned().collect()
    }

    fn open(self, mut inline: Inline) -> Chain {
        let mut wrappers = Vec::new();
        loop {
            let Some(children) = self.children(&mut inline) else {
                let content = vec![inline];
                return Chain { wrappers, content };
            };
            let content = std::mem::take(children);
            wrappers.push(inline);
            match <[Inline; 1]>::try_from(content) {
                Ok([only]) => inline = only,
                Err(content) => return Chain { wrappers, content },
            }
        }
    }

    /// Returns the children of a wrapper. A comment with text is not a
    /// wrapper, so that nested comments take linear time. In native mode, a
    /// span is a wrapper only when it is the formatting of a run.
    fn children(self, inline: &mut Inline) -> Option<&mut Vec<Inline>> {
        match inline {
            Inline::Span(b) if self.native && !is_run_formatting(&b.0) => None,
            Inline::Span(b) if b.0.has_class("comment-start") && !b.1.is_empty() => None,
            _ => children(inline),
        }
    }

    /// Moves the spaces at one edge of the content out of the wrappers. They
    /// stay in a tracked change. Without content, only the spans stay.
    fn lift(self, mut chain: Chain, edge: Edge) -> Vec<Inline> {
        if let Some(change) = chain.wrappers.iter().rposition(is_change_span) {
            if !chain.content.is_empty() {
                let wrappers = chain.wrappers.drain(change + 1..).collect();
                let content = chain.content;
                chain.content = self.lift(Chain { wrappers, content }, edge);
            }
            return self.close_part(chain);
        }
        let content = &mut chain.content;
        let mut spaces = Vec::new();
        let leading = content.iter().take_while(|inline| is_space(inline)).count();
        if edge == Edge::Start {
            spaces.extend(content.drain(..leading));
        } else if leading < content.len() || !chain.wrappers.iter().any(|w| self.keeps_empty(w)) {
            spaces.extend(std::iter::from_fn(|| content.pop_if(|i| is_space(i))));
        }
        let mut lifted = self.close_part(chain);
        if edge == Edge::Start {
            std::mem::swap(&mut lifted, &mut spaces);
        }
        lifted.append(&mut spaces);
        lifted
    }

    fn close_part(self, mut chain: Chain) -> Vec<Inline> {
        if chain.content.is_empty() {
            chain.wrappers.retain(|wrapper| self.keeps_empty(wrapper));
        }
        chain.close()
    }

    fn keeps_empty(self, wrapper: &Inline) -> bool {
        matches!(wrapper, Inline::Span(b) if !self.native || b.0.classes.is_empty())
    }

    /// Returns `true` for two parts with no content, of which Pandoc puts the
    /// second in the first.
    fn nests(self, prev: &Chain, next: &Chain) -> bool {
        !self.native
            && prev.content.is_empty()
            && next.content.is_empty()
            && prev.wrappers.len() + next.wrappers.len() <= self.max_depth
    }
}

impl Chain {
    fn close(self) -> Vec<Inline> {
        let mut inner = self.content;
        for mut wrapper in self.wrappers.into_iter().rev() {
            if let Some(children) = children(&mut wrapper) {
                *children = inner;
            }
            inner = vec![wrapper];
        }
        inner
    }

    /// Removes each wrapper of `shared` one time.
    fn remove(&mut self, shared: &[Inline]) {
        for wrapper in shared {
            if let Some(index) = self.wrappers.iter().position(|own| own == wrapper) {
                self.wrappers.remove(index);
            }
        }
    }
}

/// Puts the content that [`Joiner::join`] put in a bookmark after it, because
/// the pass that removes bookmarks looks for empty ones.
pub(super) fn release_bookmarks(inlines: &mut Vec<Inline>) {
    struct Release;
    impl VisitorMut for Release {
        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            let holds = |inline: &Inline| matches!(inline, Inline::Span(b) if b.0.has_class("anchor") && !b.1.is_empty());
            if !inlines.iter().any(holds) {
                return;
            }
            let mut pending = std::mem::take(inlines);
            pending.reverse();
            while let Some(mut inline) = pending.pop() {
                if let Inline::Span(b) = &mut inline
                    && b.0.has_class("anchor")
                {
                    pending.extend(b.1.drain(..).rev());
                }
                inlines.push(inline);
            }
        }
    }
    walk_mut(inlines, &mut Release);
}

fn children(inline: &mut Inline) -> Option<&mut Vec<Inline>> {
    match inline {
        Inline::Emph(v)
        | Inline::Strong(v)
        | Inline::Underline(v)
        | Inline::Strikeout(v)
        | Inline::SmallCaps(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v) => Some(v),
        Inline::Span(b) => Some(&mut b.1),
        Inline::Link(b) => Some(&mut b.1),
        _ => None,
    }
}

fn is_change_span(wrapper: &Inline) -> bool {
    matches!(wrapper, Inline::Span(b) if is_change(&b.0))
}

/// Returns `true` for the span of a highlight, of a character style or of
/// right-to-left text.
fn is_run_formatting(attr: &Attr) -> bool {
    attr.id.is_empty()
        && match (attr.classes.as_slice(), attr.attributes.as_slice()) {
            ([class], []) => class == "mark",
            ([], [(key, _)]) => key == "custom-style" || key == "dir",
            _ => false,
        }
}
