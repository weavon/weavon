use std::collections::VecDeque;

use weavon_ast::Inline;

use super::super::formatting::is_space;
use super::children;
use super::layers::{Edge, Layers};

#[derive(Debug, Default)]
#[cfg_attr(test, derive(Clone))]
pub(in super::super) struct Parts {
    pub(super) list: VecDeque<Part>,
    pub(super) depth_bound: usize,
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) enum Part {
    /// One or more inlines that are not in a wrapper that joins.
    Plain(Vec<Inline>),
    Chain(Chain),
}

/// Wrappers that each hold only the next one. The innermost wrapper holds
/// `content`, which is never one chain alone.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Chain {
    pub(super) layers: Layers,
    pub(super) content: Parts,
}

impl Chain {
    pub(super) fn depth(&self) -> usize {
        self.layers.depth() + self.content.depth_bound
    }

    fn close(self, out: &mut Vec<Inline>) {
        let mut inner = self.content.into_inlines();
        for layer in self.layers.into_innermost_first() {
            for _ in 1..layer.count {
                inner = vec![with_children(layer.wrapper.clone(), inner)];
            }
            inner = vec![with_children(layer.wrapper, inner)];
        }
        out.append(&mut inner);
    }
}

impl From<Chain> for Parts {
    fn from(chain: Chain) -> Self {
        Parts {
            depth_bound: chain.depth(),
            list: VecDeque::from([Part::Chain(chain)]),
        }
    }
}

impl Parts {
    pub(in super::super) fn plain(inlines: Vec<Inline>, depth_bound: usize) -> Self {
        let part = (!inlines.is_empty()).then_some(Part::Plain(inlines));
        let list = part.into_iter().collect();
        Parts { list, depth_bound }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub(in super::super) fn depth_bound(&self) -> usize {
        self.depth_bound
    }

    pub(in super::super) fn edit_plain(&mut self, add: impl FnOnce(&mut Vec<Inline>)) {
        if let Some(Part::Plain(last)) = self.list.back_mut() {
            add(last);
            return;
        }
        let mut inlines = Vec::new();
        add(&mut inlines);
        self.extend(Parts::plain(inlines, 0));
    }

    pub(super) fn push(&mut self, chain: Chain) {
        self.depth_bound = self.depth_bound.max(chain.depth());
        self.list.push_back(Part::Chain(chain));
    }

    pub(in super::super) fn extend(&mut self, mut parts: Parts) {
        self.depth_bound = self.depth_bound.max(parts.depth_bound);
        if self.list.len() < parts.list.len() {
            for part in self.list.drain(..).rev() {
                parts.list.push_front(part);
            }
            self.list = parts.list;
        } else {
            self.list.append(&mut parts.list);
        }
    }

    pub(super) fn pop_chain(&mut self, edge: Edge) -> Option<Chain> {
        let part = match edge {
            Edge::Start => self.list.pop_front(),
            Edge::End => self.list.pop_back(),
        };
        match (part, edge) {
            (Some(Part::Chain(chain)), _) => return Some(chain),
            (Some(plain), Edge::Start) => self.list.push_front(plain),
            (Some(plain), Edge::End) => self.list.push_back(plain),
            (None, _) => {}
        }
        None
    }

    pub(super) fn has_space(&self, edge: Edge) -> bool {
        let inline = match (edge, self.list.front(), self.list.back()) {
            (Edge::Start, Some(Part::Plain(inlines)), _) => inlines.first(),
            (Edge::End, _, Some(Part::Plain(inlines))) => inlines.last(),
            _ => None,
        };
        inline.is_some_and(is_space)
    }

    pub(super) fn is_all_spaces(&self) -> bool {
        self.list
            .iter()
            .all(|part| matches!(part, Part::Plain(inlines) if inlines.iter().all(is_space)))
    }

    pub(super) fn take_spaces(&mut self, edge: Edge) -> Vec<Inline> {
        let mut spaces = Vec::new();
        while let Some(Part::Plain(inlines)) = match edge {
            Edge::Start => self.list.front_mut(),
            Edge::End => self.list.back_mut(),
        } {
            if edge == Edge::Start {
                let count = inlines.iter().take_while(|inline| is_space(inline)).count();
                spaces.extend(inlines.drain(..count));
            } else {
                spaces.extend(std::iter::from_fn(|| inlines.pop_if(|i| is_space(i))));
            }
            if !inlines.is_empty() {
                break;
            }
            match edge {
                Edge::Start => self.list.pop_front(),
                Edge::End => self.list.pop_back(),
            };
        }
        spaces
    }

    pub(in super::super) fn into_inlines(self) -> Vec<Inline> {
        let mut out = Vec::new();
        for part in self.list {
            match part {
                Part::Plain(inlines) if out.is_empty() => out = inlines,
                Part::Plain(mut inlines) => out.append(&mut inlines),
                Part::Chain(chain) => chain.close(&mut out),
            }
        }
        out
    }
}

pub(super) fn with_children(mut wrapper: Inline, inlines: Vec<Inline>) -> Inline {
    if let Some(children) = children(&mut wrapper) {
        *children = inlines;
    }
    wrapper
}
