use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Inline};

use self::layers::{Edge, Layer, Layers};
pub(super) use self::parts::Parts;
use self::parts::{Chain, Part, with_children};
use super::document::is_change;
use super::formatting::{is_space, push_merging_space};

mod deque;
mod layers;
mod parts;

#[derive(Clone, Copy)]
pub(super) struct Joiner {
    pub(super) native: bool,
    pub(super) depth_left: usize,
}

impl Joiner {
    pub(super) fn inside(self, count: usize) -> Self {
        let depth_left = self.depth_left.saturating_sub(count);
        Joiner { depth_left, ..self }
    }

    pub(super) fn join(self, left: &mut Parts, mut right: Parts) {
        let Some(next) = right.pop_chain(Edge::Start) else {
            self.end_part(left);
            self.append(left, right);
            return;
        };
        let next = match left.pop_chain(Edge::End) {
            None => next,
            Some(prev) => match self.common_places(&prev, &next) {
                Some(places) => {
                    left.extend(self.merge(prev, next, places));
                    left.extend(right);
                    return;
                }
                None => {
                    self.push_unjoined(left, prev, Edge::End);
                    next
                }
            },
        };
        self.push_unjoined(left, next, Edge::Start);
        self.append(left, right);
    }

    pub(super) fn join_inlines(self, left: &mut Vec<Inline>, right: Vec<Inline>) {
        let mut right = right.into_iter();
        let Some(first) = right.next() else {
            return;
        };
        let last = left.pop_if(|last| self.wrapper_children(last).is_some());
        let mut parts = self.parts_iter(&mut last.into_iter());
        self.join(&mut parts, self.parts_one(first));
        for inline in parts.into_inlines() {
            self.push(left, inline);
        }
        if let Some(next) = right.next() {
            self.push(left, next);
        }
        left.extend(right);
    }

    pub(super) fn end_part(self, left: &mut Parts) {
        if let Some(prev) = left.pop_chain(Edge::End) {
            self.push_unjoined(left, prev, Edge::End);
        }
    }

    fn push_unjoined(self, left: &mut Parts, chain: Chain, edge: Edge) {
        if chain.content.is_empty() || chain.content.has_space(edge) {
            self.append(left, self.lift(chain, edge));
        } else {
            left.push(chain);
        }
    }

    fn append(self, left: &mut Parts, mut right: Parts) {
        if let Some(Part::Plain(last)) = left.list.back_mut()
            && let Some(Part::Plain(first)) = right.list.front_mut()
            && let Some(next) = first.first_mut()
            && let Some(prev) = last.pop()
        {
            let mut pair = vec![prev];
            self.push(&mut pair, std::mem::replace(next, Inline::Space));
            if let Some(joined) = pair.pop() {
                *next = joined;
            }
            last.append(&mut pair);
            if first.len() <= last.len() {
                last.append(first);
                right.list.pop_front();
            } else if last.is_empty() {
                left.list.pop_back();
            }
        }
        left.extend(right);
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

    /// The places in `prev` of the wrappers that both chains have. There are
    /// none when two empty chains nest. Returns `None` for chains that stay
    /// apart.
    fn common_places(self, prev: &Chain, next: &Chain) -> Option<Vec<i64>> {
        let is_shared = |wrapper: &Inline| !(self.native && matches!(wrapper, Inline::Link(_)));
        let places = prev.layers.shared_places(&next.layers, &is_shared);
        let joins = if prev.depth() + next.depth() > self.depth_left {
            let more = prev.layers.copies_missing_from(&places, &next.layers);
            !places.is_empty() && next.depth() + more <= self.depth_left
        } else if places.is_empty() {
            !self.native && prev.content.is_empty() && next.content.is_empty()
        } else {
            true
        };
        joins.then_some(places)
    }

    fn merge(self, mut prev: Chain, mut next: Chain, places: Vec<i64>) -> Parts {
        if places.is_empty() {
            prev.layers.remove_needing_content();
            next.layers.remove_needing_content();
            return nest(prev.layers, nest(next.layers, next.content));
        }
        let mut shared = Layers::default();
        for layer in prev.layers.remove_all(&mut places.into_iter()) {
            next.layers
                .remove_outermost_copies(&layer.wrapper, layer.count);
            shared.push(Edge::End, layer);
        }
        let mut content = nest(prev.layers, prev.content);
        let rest = nest(next.layers, next.content);
        self.inside(shared.depth()).join(&mut content, rest);
        nest(shared, content)
    }

    fn layer(self, wrapper: Inline) -> Layer {
        let keeps_empty =
            matches!(&wrapper, Inline::Span(b) if !self.native || b.0.classes.is_empty());
        Layer {
            wrapper,
            count: 1,
            needs_content: !keeps_empty,
        }
    }

    pub(super) fn wrap(self, wrapper: Inline, mut content: Parts) -> Parts {
        if !self.joins(&wrapper) {
            let depth = content.depth_bound + 1;
            let inline = with_children(wrapper, content.into_inlines());
            return Parts::plain(vec![inline], depth);
        }
        let layer = self.layer(wrapper);
        if content.list.len() == 1
            && let Some(Part::Chain(chain)) = content.list.front_mut()
        {
            chain.layers.push(Edge::Start, layer);
            content.depth_bound += 1;
            return content;
        }
        let mut layers = Layers::default();
        layers.push(Edge::End, layer);
        nest(layers, content)
    }

    pub(super) fn parts_one(self, inline: Inline) -> Parts {
        self.parts_iter(&mut std::iter::once(inline))
    }

    #[inline(never)]
    pub(super) fn parts_iter(self, inlines: &mut dyn Iterator<Item = Inline>) -> Parts {
        let mut parts = Parts::default();
        for mut inline in inlines {
            if let Some(children) = self.wrapper_children(&mut inline) {
                let mut taken = std::mem::take(children).into_iter();
                let content = self.parts_iter(&mut taken);
                parts.extend(self.wrap(inline, content));
            } else {
                parts.depth_bound = parts.depth_bound.max(depth(&inline));
                parts.edit_plain(|plain| plain.push(inline));
            }
        }
        parts
    }

    fn wrapper_children(self, inline: &mut Inline) -> Option<&mut Vec<Inline>> {
        let joins = self.joins(inline);
        children(inline).filter(|_| joins)
    }

    fn joins(self, wrapper: &Inline) -> bool {
        match wrapper {
            Inline::Cite(_) => false,
            Inline::Span(b) => !self.native || is_run_formatting(&b.0),
            _ => true,
        }
    }

    fn lift(self, mut chain: Chain, edge: Edge) -> Parts {
        if chain.content.is_empty() {
            chain.layers.remove_needing_content();
            return nest(chain.layers, chain.content);
        }
        let stays = edge == Edge::End && chain.content.is_all_spaces();
        let mut inner = chain.layers.split_after(is_change_span);
        if inner.is_empty() || (stays && inner.any_stays_empty()) {
            chain.layers.append(inner);
            return chain.into();
        }
        let spaces = Parts::plain(chain.content.take_spaces(edge), 0);
        if chain.content.is_empty() {
            inner.remove_needing_content();
        }
        let content = nest(inner, chain.content);
        let (mut first, last) = match edge {
            Edge::Start => (spaces, content),
            Edge::End => (content, spaces),
        };
        first.extend(last);
        nest(chain.layers, first)
    }
}

fn nest(mut layers: Layers, mut content: Parts) -> Parts {
    if layers.is_empty() {
        return content;
    }
    if content.list.len() == 1
        && let Some(inner) = content.pop_chain(Edge::Start)
    {
        layers.append(inner.layers);
        content = inner.content;
    }
    Chain { layers, content }.into()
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
        Inline::Cite(b) => Some(&mut b.1),
        Inline::Link(b) => Some(&mut b.1),
        _ => None,
    }
}

fn depth(inline: &Inline) -> usize {
    let content = match inline {
        Inline::Emph(v)
        | Inline::Strong(v)
        | Inline::Underline(v)
        | Inline::Strikeout(v)
        | Inline::SmallCaps(v)
        | Inline::Superscript(v)
        | Inline::Subscript(v)
        | Inline::Quoted(_, v) => v,
        Inline::Span(b) => &b.1,
        Inline::Cite(b) => &b.1,
        Inline::Link(b) | Inline::Image(b) => &b.1,
        _ => return 0,
    };
    1 + content.iter().map(depth).max().unwrap_or(0)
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
