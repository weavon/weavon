use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Inline};

use super::document::is_change;
use super::formatting::{is_space, push_merging_space};

/// The most wrappers that one join opens. A join compares and closes each open
/// wrapper, so this limit keeps the work for each run constant.
const MAX_OPEN: usize = 32;

#[derive(Clone, Copy)]
pub(super) struct Joiner {
    pub(super) native: bool,
    pub(super) max_depth: usize,
}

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

    pub(super) fn end_part(self, left: &mut Vec<Inline>) {
        if let Some(prev) = left.pop_if(|prev| self.wrapper_children(prev).is_some()) {
            self.push_all(left, self.lift(self.open(prev), Edge::End));
        }
    }

    fn push_all(self, out: &mut Vec<Inline>, inlines: impl IntoIterator<Item = Inline>) {
        for inline in inlines {
            self.push(out, inline);
        }
    }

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

    fn shared(self, prev: &Chain, next: &Chain) -> Vec<Inline> {
        let shares = |wrapper: &&Inline| {
            next.wrappers.contains(wrapper) && !(self.native && matches!(wrapper, Inline::Link(_)))
        };
        prev.wrappers.iter().filter(shares).cloned().collect()
    }

    fn open(self, mut inline: Inline) -> Chain {
        let mut wrappers = Vec::new();
        loop {
            let Some(children) = self.wrapper_children(&mut inline) else {
                let content = vec![inline];
                return Chain { wrappers, content };
            };
            let content = std::mem::take(children);
            wrappers.push(inline);
            if wrappers.len() == MAX_OPEN {
                return Chain { wrappers, content };
            }
            match <[Inline; 1]>::try_from(content) {
                Ok([only]) => inline = only,
                Err(content) => return Chain { wrappers, content },
            }
        }
    }

    fn wrapper_children(self, inline: &mut Inline) -> Option<&mut Vec<Inline>> {
        match inline {
            Inline::Span(b) if self.native && !is_run_formatting(&b.0) => None,
            Inline::Span(b) if b.0.has_class("comment-start") && !b.1.is_empty() => None,
            _ => children(inline),
        }
    }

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
            && prev.wrappers.len() + next.wrappers.len() <= self.max_depth.min(MAX_OPEN)
    }

    /// Puts each part with no content in the part before it that also has no
    /// content. `join` leaves such parts next to each other at `MAX_OPEN`.
    pub(super) fn nest_empty_parts(self, inlines: &mut Vec<Inline>) {
        if self.native {
            return;
        }
        let mut after_empty = false;
        let is_split = inlines.iter_mut().any(|inline| {
            let before = std::mem::replace(&mut after_empty, self.is_empty_part(inline));
            before && after_empty
        });
        if !is_split {
            return;
        }
        let mut nested = Vec::with_capacity(inlines.len());
        let mut depth = 0;
        for inline in inlines.drain(..).rev() {
            let mut part = self.open(inline);
            let own = part.wrappers.len();
            if !part.content.is_empty() {
                depth = 0;
            } else if depth > 0 && depth + own <= self.max_depth {
                part.content.extend(nested.pop());
                depth += own;
            } else {
                depth = own;
            }
            nested.extend(part.close());
        }
        inlines.extend(nested.into_iter().rev());
    }

    fn is_empty_part(self, mut inline: &mut Inline) -> bool {
        for _ in 0..MAX_OPEN {
            match self.wrapper_children(inline).map(Vec::as_mut_slice) {
                Some([]) => return true,
                Some([only]) => inline = only,
                _ => return false,
            }
        }
        false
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

    fn remove(&mut self, shared: &[Inline]) {
        for wrapper in shared {
            if let Some(index) = self.wrappers.iter().position(|own| own == wrapper) {
                self.wrappers.remove(index);
            }
        }
    }
}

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

fn is_run_formatting(attr: &Attr) -> bool {
    attr.id.is_empty()
        && match (attr.classes.as_slice(), attr.attributes.as_slice()) {
            ([class], []) => class == "mark",
            ([], [(key, _)]) => key == "custom-style" || key == "dir",
            _ => false,
        }
}
