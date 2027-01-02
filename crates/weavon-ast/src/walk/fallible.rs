//! A fallible walk that can replace each node with zero or more nodes.

use std::error::Error;
use std::fmt;
use std::mem::take;

use crate::{Block, Inline, Meta, MetaValue, Pandoc, PartMut};

/// The time at which a [`TryVisitorMut`] sees a node, relative to its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WalkOrder {
    /// The visit of a node comes after the walk of its children, as in the
    /// Haskell function `walk` and the default Lua filter order.
    #[default]
    BottomUp,
    /// The visit of a node comes before the walk of its children. The walk
    /// then goes into the children of each node that the visit returns, as
    /// with `traverse = 'topdown'` in a Lua filter.
    TopDown,
}

/// The result of an `enter_*` method of a [`TryVisitorMut`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VisitAction {
    /// Walk the children of the node.
    #[default]
    Continue,
    /// Do not walk the children of the node. The visit of the node itself
    /// still occurs.
    SkipChildren,
}

/// The error of a fallible walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalkError<E> {
    /// A visitor method returned an error.
    Visitor(E),
    /// The walk reached more nodes than [`WalkConfig::max_steps`] permits.
    StepLimitExceeded {
        /// The step limit.
        limit: usize,
    },
}

impl<E: fmt::Display> fmt::Display for WalkError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WalkError::Visitor(error) => error.fmt(f),
            WalkError::StepLimitExceeded { limit } => {
                write!(f, "the walk reached more than {limit} nodes")
            }
        }
    }
}

impl<E: Error + 'static> Error for WalkError<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            WalkError::Visitor(error) => Some(error),
            WalkError::StepLimitExceeded { .. } => None,
        }
    }
}

/// The settings of a fallible walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct WalkConfig {
    /// The time of each visit relative to the children.
    pub order: WalkOrder,
    /// The maximum number of nodes that the walk reaches.
    ///
    /// Each block and each inline that the walk reaches is one step, also
    /// when its children are skipped. Nodes that a visit returns are not new
    /// steps. `None` means no limit.
    pub max_steps: Option<usize>,
}

/// A fallible transformation of the document tree.
///
/// Each method has a default that changes nothing. Implement the methods
/// that you need. For each block and each inline in a list, the walk:
///
/// 1. calls `enter_block` or `enter_inline` with the node,
/// 2. in [`WalkOrder::BottomUp`], walks the children of the node unless the
///    enter method returned [`VisitAction::SkipChildren`],
/// 3. calls `visit_block` or `visit_inline` with the node, and puts the
///    returned nodes into the list in place of the node,
/// 4. in [`WalkOrder::TopDown`], walks the children of each returned node
///    unless the enter method returned [`VisitAction::SkipChildren`].
///
/// The walk does not visit a returned node again.
///
/// An error stops the walk at once. The tree then holds the changes up to
/// the error, and the nodes after the failed node stay in their lists. A
/// node that a failed `visit_block` or `visit_inline` took is lost.
pub trait TryVisitorMut {
    /// The error of the visitor.
    type Error;

    /// Called for each block before its children.
    fn enter_block(&mut self, _block: &mut Block) -> Result<VisitAction, Self::Error> {
        Ok(VisitAction::Continue)
    }

    /// Returns the blocks that replace `block`: none, one or more.
    fn visit_block(&mut self, block: Block) -> Result<Vec<Block>, Self::Error> {
        Ok(vec![block])
    }

    /// Called for each inline before its children.
    fn enter_inline(&mut self, _inline: &mut Inline) -> Result<VisitAction, Self::Error> {
        Ok(VisitAction::Continue)
    }

    /// Returns the inlines that replace `inline`: none, one or more.
    fn visit_inline(&mut self, inline: Inline) -> Result<Vec<Inline>, Self::Error> {
        Ok(vec![inline])
    }

    /// Called one time for the metadata of a document: after the metadata
    /// values in bottom-up order, and before them in top-down order.
    fn visit_meta(&mut self, _meta: &mut Meta) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Called one time for a document: at the end in bottom-up order, and at
    /// the start in top-down order.
    fn visit_pandoc(&mut self, _doc: &mut Pandoc) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Walks a document with a fallible visitor.
///
/// In bottom-up order, the walk does the metadata values, `visit_meta`, the
/// blocks and then `visit_pandoc`. In top-down order, the walk does
/// `visit_pandoc`, `visit_meta`, the metadata values and then the blocks.
pub fn try_walk_pandoc<V: TryVisitorMut + ?Sized>(
    doc: &mut Pandoc,
    visitor: &mut V,
    config: WalkConfig,
) -> Result<(), WalkError<V::Error>> {
    let mut walker = Walker::new(visitor, config);
    match config.order {
        WalkOrder::BottomUp => {
            walker.meta(&mut doc.meta)?;
            walker
                .visitor
                .visit_meta(&mut doc.meta)
                .map_err(WalkError::Visitor)?;
            walker.list(&mut doc.blocks)?;
            walker.visitor.visit_pandoc(doc).map_err(WalkError::Visitor)
        }
        WalkOrder::TopDown => {
            walker
                .visitor
                .visit_pandoc(doc)
                .map_err(WalkError::Visitor)?;
            walker
                .visitor
                .visit_meta(&mut doc.meta)
                .map_err(WalkError::Visitor)?;
            walker.meta(&mut doc.meta)?;
            walker.list(&mut doc.blocks)
        }
    }
}

/// Walks a list of blocks with a fallible visitor.
pub fn try_walk_blocks<V: TryVisitorMut + ?Sized>(
    blocks: &mut Vec<Block>,
    visitor: &mut V,
    config: WalkConfig,
) -> Result<(), WalkError<V::Error>> {
    Walker::new(visitor, config).list(blocks)
}

/// Walks a list of inlines with a fallible visitor.
pub fn try_walk_inlines<V: TryVisitorMut + ?Sized>(
    inlines: &mut Vec<Inline>,
    visitor: &mut V,
    config: WalkConfig,
) -> Result<(), WalkError<V::Error>> {
    Walker::new(visitor, config).list(inlines)
}

struct Walker<'v, V: ?Sized> {
    visitor: &'v mut V,
    config: WalkConfig,
    steps: usize,
}

/// The error of one node, with the node when the walk still owns it.
type NodeError<E, N> = (WalkError<E>, Option<N>);

/// A node type that a list slot holds.
trait Node: Sized {
    fn enter<V: TryVisitorMut + ?Sized>(&mut self, v: &mut V) -> Result<VisitAction, V::Error>;
    fn visit<V: TryVisitorMut + ?Sized>(self, v: &mut V) -> Result<Vec<Self>, V::Error>;
    fn children<V: TryVisitorMut + ?Sized>(
        &mut self,
        walker: &mut Walker<'_, V>,
    ) -> Result<(), WalkError<V::Error>>;
}

impl Node for Block {
    fn enter<V: TryVisitorMut + ?Sized>(&mut self, v: &mut V) -> Result<VisitAction, V::Error> {
        v.enter_block(self)
    }

    fn visit<V: TryVisitorMut + ?Sized>(self, v: &mut V) -> Result<Vec<Self>, V::Error> {
        v.visit_block(self)
    }

    fn children<V: TryVisitorMut + ?Sized>(
        &mut self,
        walker: &mut Walker<'_, V>,
    ) -> Result<(), WalkError<V::Error>> {
        self.try_each_part_mut(&mut |part| walker.part(part))
    }
}

impl Node for Inline {
    fn enter<V: TryVisitorMut + ?Sized>(&mut self, v: &mut V) -> Result<VisitAction, V::Error> {
        v.enter_inline(self)
    }

    fn visit<V: TryVisitorMut + ?Sized>(self, v: &mut V) -> Result<Vec<Self>, V::Error> {
        v.visit_inline(self)
    }

    fn children<V: TryVisitorMut + ?Sized>(
        &mut self,
        walker: &mut Walker<'_, V>,
    ) -> Result<(), WalkError<V::Error>> {
        self.try_each_part_mut(&mut |part| walker.part(part))
    }
}

impl<'v, V: TryVisitorMut + ?Sized> Walker<'v, V> {
    fn new(visitor: &'v mut V, config: WalkConfig) -> Self {
        Walker {
            visitor,
            config,
            steps: 0,
        }
    }

    fn step(&mut self) -> Result<(), WalkError<V::Error>> {
        self.steps = self.steps.saturating_add(1);
        match self.config.max_steps {
            Some(limit) if self.steps > limit => Err(WalkError::StepLimitExceeded { limit }),
            _ => Ok(()),
        }
    }

    /// Walks each node of a list slot and splices the returned nodes in.
    fn list<N: Node>(&mut self, slot: &mut Vec<N>) -> Result<(), WalkError<V::Error>> {
        if slot.is_empty() {
            return Ok(());
        }
        let mut rest = take(slot).into_iter();
        let mut out = Vec::with_capacity(rest.len());
        while let Some(node) = rest.next() {
            if let Err((error, kept)) = self.node(node, &mut out) {
                out.extend(kept);
                out.extend(rest);
                *slot = out;
                return Err(error);
            }
        }
        *slot = out;
        Ok(())
    }

    fn node<N: Node>(
        &mut self,
        mut node: N,
        out: &mut Vec<N>,
    ) -> Result<(), NodeError<V::Error, N>> {
        if let Err(error) = self.step() {
            return Err((error, Some(node)));
        }
        let action = match node.enter(self.visitor) {
            Ok(action) => action,
            Err(error) => return Err((WalkError::Visitor(error), Some(node))),
        };
        let walk_children = action == VisitAction::Continue;
        if walk_children
            && self.config.order == WalkOrder::BottomUp
            && let Err(error) = node.children(self)
        {
            return Err((error, Some(node)));
        }
        let start = out.len();
        let replaced = node
            .visit(self.visitor)
            .map_err(|error| (WalkError::Visitor(error), None))?;
        out.extend(replaced);
        if walk_children && self.config.order == WalkOrder::TopDown {
            for node in &mut out[start..] {
                node.children(self).map_err(|error| (error, None))?;
            }
        }
        Ok(())
    }

    fn part(&mut self, part: PartMut<'_>) -> Result<(), WalkError<V::Error>> {
        match part {
            PartMut::Inlines(list) | PartMut::ShortCaption(list) => self.list(list),
            PartMut::Blocks(list) | PartMut::Caption(list) => self.list(list),
        }
    }

    fn meta(&mut self, meta: &mut Meta) -> Result<(), WalkError<V::Error>> {
        meta.0
            .values_mut()
            .try_for_each(|value| self.meta_value(value))
    }

    fn meta_value(&mut self, value: &mut MetaValue) -> Result<(), WalkError<V::Error>> {
        match value {
            MetaValue::MetaMap(map) => map.values_mut().try_for_each(|v| self.meta_value(v)),
            MetaValue::MetaList(list) => list.iter_mut().try_for_each(|v| self.meta_value(v)),
            MetaValue::MetaInlines(inlines) => self.list(inlines),
            MetaValue::MetaBlocks(blocks) => self.list(blocks),
            MetaValue::MetaBool(_) | MetaValue::MetaString(_) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walk::query_inlines;
    use crate::{
        Attr, Caption, Cell, Citation, CitationMode, Row, Table, TableBody, TableFoot, TableHead,
        Target,
    };

    fn s(text: &str) -> Inline {
        Inline::Str(text.into())
    }

    fn plain(text: &str) -> Block {
        Block::Plain(vec![s(text)])
    }

    fn cell(text: &str) -> Cell {
        Cell {
            content: vec![plain(text), Block::HorizontalRule],
            ..Cell::default()
        }
    }

    fn row(text: &str) -> Row {
        Row {
            attr: Attr::default(),
            cells: vec![cell(text)],
        }
    }

    /// A document with each kind of list slot. Each slot holds one `Str`.
    fn sample() -> Pandoc {
        let table = Table {
            caption: Caption {
                short: Some(vec![s("short")]),
                long: vec![plain("long")],
            },
            head: TableHead {
                attr: Attr::default(),
                rows: vec![row("head")],
            },
            bodies: vec![TableBody {
                head: vec![row("bodyhead")],
                body: vec![row("body")],
                ..TableBody::default()
            }],
            foot: TableFoot {
                attr: Attr::default(),
                rows: vec![row("foot")],
            },
            ..Table::default()
        };
        let mut doc = Pandoc::default();
        doc.meta.insert(
            "map",
            MetaValue::MetaMap(
                [(
                    "list".into(),
                    MetaValue::MetaList(vec![
                        MetaValue::MetaInlines(vec![s("metainl")]),
                        MetaValue::MetaBlocks(vec![plain("metablk"), Block::HorizontalRule]),
                    ]),
                )]
                .into(),
            ),
        );
        doc.blocks = vec![
            Block::Para(vec![
                Inline::Emph(vec![s("emph")]),
                Inline::link(Attr::default(), vec![s("link")], Target::new("u", "")),
                Inline::image(Attr::default(), vec![s("image")], Target::new("u", "")),
                Inline::span(Attr::default(), vec![s("span")]),
                Inline::Quoted(crate::QuoteType::DoubleQuote, vec![s("quoted")]),
                Inline::Note(vec![plain("note"), Block::HorizontalRule]),
                Inline::cite(
                    vec![Citation {
                        id: "k".into(),
                        prefix: vec![s("pre")],
                        suffix: vec![s("suf")],
                        mode: CitationMode::NormalCitation,
                        note_num: 0,
                        hash: 0,
                    }],
                    vec![s("cite")],
                ),
            ]),
            Block::header(1, Attr::default(), vec![s("header")]),
            Block::LineBlock(vec![vec![s("line")]]),
            Block::DefinitionList(vec![(
                vec![s("term")],
                vec![vec![plain("def"), Block::HorizontalRule]],
            )]),
            Block::BulletList(vec![vec![plain("bullet"), Block::HorizontalRule]]),
            Block::ordered_list(
                crate::ListAttributes::default(),
                vec![vec![plain("ordered"), Block::HorizontalRule]],
            ),
            Block::Table(Box::new(table)),
            Block::figure(
                Attr::default(),
                Caption {
                    short: None,
                    long: vec![plain("figcap")],
                },
                vec![plain("fig"), Block::HorizontalRule],
            ),
            Block::div(
                Attr::default(),
                vec![Block::BlockQuote(vec![
                    plain("quote"),
                    Block::HorizontalRule,
                ])],
            ),
            Block::HorizontalRule,
        ];
        doc
    }

    fn strings(doc: &Pandoc) -> Vec<String> {
        let mut found = Vec::new();
        query_inlines(doc, |inline| {
            if let Inline::Str(text) = inline {
                found.push(text.to_string());
            }
        });
        found
    }

    fn rules(doc: &Pandoc) -> usize {
        let mut count = 0;
        crate::walk::query_blocks(doc, |block| {
            count += usize::from(*block == Block::HorizontalRule);
        });
        count
    }

    fn both_orders() -> [WalkConfig; 2] {
        [
            WalkConfig::default(),
            WalkConfig {
                order: WalkOrder::TopDown,
                max_steps: None,
            },
        ]
    }

    /// Splices: each `Str` becomes two, each `HorizontalRule` becomes none.
    struct Splice;
    impl TryVisitorMut for Splice {
        type Error = ();
        fn visit_inline(&mut self, inline: Inline) -> Result<Vec<Inline>, ()> {
            Ok(match inline {
                Inline::Str(text) => vec![Inline::Str(text.clone()), Inline::Str(text + "!")],
                other => vec![other],
            })
        }
        fn visit_block(&mut self, block: Block) -> Result<Vec<Block>, ()> {
            Ok(match block {
                Block::HorizontalRule => vec![],
                other => vec![other],
            })
        }
    }

    #[test]
    fn splicing_reaches_every_list_slot_in_both_orders() {
        for config in both_orders() {
            let mut doc = sample();
            let before = strings(&doc);
            assert_eq!(before.len(), 26);
            assert_eq!(rules(&doc), 12);
            try_walk_pandoc(&mut doc, &mut Splice, config).unwrap();
            let expected: Vec<String> = before
                .iter()
                .flat_map(|text| [text.clone(), format!("{text}!")])
                .collect();
            assert_eq!(strings(&doc), expected, "{config:?}");
            assert_eq!(rules(&doc), 0, "{config:?}");
        }
    }

    #[derive(Default)]
    struct Record {
        events: Vec<String>,
        skip_class: Option<&'static str>,
    }
    impl TryVisitorMut for Record {
        type Error = ();
        fn enter_block(&mut self, block: &mut Block) -> Result<VisitAction, ()> {
            if let (Block::Div(b), Some(class)) = (&*block, self.skip_class)
                && b.0.has_class(class)
            {
                return Ok(VisitAction::SkipChildren);
            }
            Ok(VisitAction::Continue)
        }
        fn visit_block(&mut self, block: Block) -> Result<Vec<Block>, ()> {
            let name = match &block {
                Block::Div(..) => "Div",
                Block::Para(_) => "Para",
                _ => "Block",
            };
            self.events.push(name.into());
            Ok(vec![block])
        }
        fn visit_inline(&mut self, inline: Inline) -> Result<Vec<Inline>, ()> {
            self.events.push(match &inline {
                Inline::Str(text) => text.to_string(),
                Inline::Emph(_) => "Emph".into(),
                _ => "Inline".into(),
            });
            Ok(vec![inline])
        }
        fn visit_meta(&mut self, _: &mut Meta) -> Result<(), ()> {
            self.events.push("Meta".into());
            Ok(())
        }
        fn visit_pandoc(&mut self, _: &mut Pandoc) -> Result<(), ()> {
            self.events.push("Pandoc".into());
            Ok(())
        }
    }

    fn nested() -> Pandoc {
        let mut doc = Pandoc::default();
        doc.meta
            .insert("m", MetaValue::MetaInlines(vec![s("meta")]));
        doc.blocks = vec![
            Block::div(
                Attr::default(),
                vec![Block::Para(vec![Inline::Emph(vec![s("a")])])],
            ),
            Block::div(
                Attr::new("", vec!["skip".into()], vec![]),
                vec![Block::Para(vec![s("hidden")])],
            ),
        ];
        doc
    }

    #[test]
    fn bottom_up_visits_children_first_and_top_down_parents_first() {
        let mut record = Record::default();
        try_walk_pandoc(&mut nested(), &mut record, WalkConfig::default()).unwrap();
        assert_eq!(
            record.events,
            [
                "meta", "Meta", "a", "Emph", "Para", "Div", "hidden", "Para", "Div", "Pandoc"
            ]
        );
        let mut record = Record::default();
        let config = WalkConfig {
            order: WalkOrder::TopDown,
            max_steps: None,
        };
        try_walk_pandoc(&mut nested(), &mut record, config).unwrap();
        assert_eq!(
            record.events,
            [
                "Pandoc", "Meta", "meta", "Div", "Para", "Emph", "a", "Div", "Para", "hidden"
            ]
        );
    }

    #[test]
    fn skip_children_prunes_the_subtree_but_visits_the_node() {
        for config in both_orders() {
            let mut record = Record {
                skip_class: Some("skip"),
                ..Record::default()
            };
            try_walk_pandoc(&mut nested(), &mut record, config).unwrap();
            assert!(!record.events.iter().any(|e| e == "hidden"), "{config:?}");
            assert_eq!(
                record.events.iter().filter(|e| *e == "Div").count(),
                2,
                "{config:?}"
            );
        }
    }

    /// Unwraps each `Div` and makes each `Str` uppercase.
    struct Unwrap;
    impl TryVisitorMut for Unwrap {
        type Error = ();
        fn visit_block(&mut self, block: Block) -> Result<Vec<Block>, ()> {
            Ok(match block {
                Block::Div(b) => b.1,
                other => vec![other],
            })
        }
        fn visit_inline(&mut self, inline: Inline) -> Result<Vec<Inline>, ()> {
            Ok(match inline {
                Inline::Str(text) => vec![Inline::Str(text.to_uppercase())],
                other => vec![other],
            })
        }
    }

    #[test]
    fn top_down_walks_the_children_of_the_replacement_nodes() {
        let mut blocks = vec![Block::div(
            Attr::default(),
            vec![plain("x"), Block::div(Attr::default(), vec![plain("y")])],
        )];
        let config = WalkConfig {
            order: WalkOrder::TopDown,
            max_steps: None,
        };
        try_walk_blocks(&mut blocks, &mut Unwrap, config).unwrap();
        // The inner `Div` is a returned node, so it is not visited again,
        // but the walk goes into its children.
        assert_eq!(
            blocks,
            [plain("X"), Block::div(Attr::default(), vec![plain("Y")])]
        );
        let mut blocks = vec![Block::div(
            Attr::default(),
            vec![plain("x"), Block::div(Attr::default(), vec![plain("y")])],
        )];
        try_walk_blocks(&mut blocks, &mut Unwrap, WalkConfig::default()).unwrap();
        assert_eq!(blocks, [plain("X"), plain("Y")]);
    }

    #[test]
    fn a_list_slot_can_get_zero_one_or_many_nodes() {
        struct Count;
        impl TryVisitorMut for Count {
            type Error = ();
            fn visit_inline(&mut self, inline: Inline) -> Result<Vec<Inline>, ()> {
                Ok(match &inline {
                    Inline::Str(text) => {
                        let n: usize = text.parse().unwrap();
                        (0..n).map(|i| Inline::Str(i.to_string().into())).collect()
                    }
                    _ => vec![inline],
                })
            }
        }
        let mut inlines = vec![s("0"), Inline::Space, s("1"), Inline::Space, s("3")];
        try_walk_inlines(&mut inlines, &mut Count, WalkConfig::default()).unwrap();
        assert_eq!(
            inlines,
            [Inline::Space, s("0"), Inline::Space, s("0"), s("1"), s("2")]
        );
    }

    #[derive(Debug, PartialEq)]
    struct Bad(String);

    struct FailOn {
        text: &'static str,
        in_enter: bool,
        seen: Vec<String>,
    }
    impl TryVisitorMut for FailOn {
        type Error = Bad;
        fn enter_inline(&mut self, inline: &mut Inline) -> Result<VisitAction, Bad> {
            match inline {
                Inline::Str(text) if self.in_enter && text == self.text => {
                    Err(Bad(text.to_string()))
                }
                _ => Ok(VisitAction::Continue),
            }
        }
        fn visit_inline(&mut self, inline: Inline) -> Result<Vec<Inline>, Bad> {
            if let Inline::Str(text) = &inline {
                if !self.in_enter && text == self.text {
                    return Err(Bad(text.to_string()));
                }
                self.seen.push(text.to_string());
            }
            Ok(vec![inline])
        }
    }

    #[test]
    fn an_error_stops_the_walk_and_keeps_the_rest_of_the_tree() {
        for in_enter in [true, false] {
            let mut doc = Pandoc {
                meta: Meta::default(),
                blocks: vec![
                    Block::Para(vec![s("a"), Inline::Emph(vec![s("bad"), s("b")]), s("c")]),
                    plain("d"),
                ],
            };
            let mut visitor = FailOn {
                text: "bad",
                in_enter,
                seen: Vec::new(),
            };
            let result = try_walk_pandoc(&mut doc, &mut visitor, WalkConfig::default());
            assert_eq!(result, Err(WalkError::Visitor(Bad("bad".into()))));
            assert_eq!(visitor.seen, ["a"]);
            let mut expected = vec!["a", "bad", "b", "c", "d"];
            if !in_enter {
                // The failed visit took the node.
                expected.retain(|text| *text != "bad");
            }
            assert_eq!(strings(&doc), expected, "in_enter: {in_enter}");
        }
    }

    #[test]
    fn meta_values_are_walked_and_visit_meta_runs_once() {
        let mut doc = sample();
        let mut record = Record::default();
        try_walk_pandoc(&mut doc, &mut record, WalkConfig::default()).unwrap();
        let meta = record.events.iter().position(|e| e == "Meta").unwrap();
        assert_eq!(record.events.iter().filter(|e| *e == "Meta").count(), 1);
        assert_eq!(
            record.events[..meta],
            ["metainl", "metablk", "Block", "Block"]
        );
    }

    #[test]
    fn the_step_limit_counts_each_reached_node_exactly() {
        struct Steps(usize);
        impl TryVisitorMut for Steps {
            type Error = ();
            fn enter_block(&mut self, _: &mut Block) -> Result<VisitAction, ()> {
                self.0 += 1;
                Ok(VisitAction::Continue)
            }
            fn enter_inline(&mut self, _: &mut Inline) -> Result<VisitAction, ()> {
                self.0 += 1;
                Ok(VisitAction::Continue)
            }
        }
        for config in both_orders() {
            let mut counter = Steps(0);
            try_walk_pandoc(&mut sample(), &mut counter, config).unwrap();
            let nodes = counter.0;
            assert_eq!(nodes, 68);
            let exact = WalkConfig {
                max_steps: Some(nodes),
                ..config
            };
            assert_eq!(try_walk_pandoc(&mut sample(), &mut Splice, exact), Ok(()));
            let short = WalkConfig {
                max_steps: Some(nodes - 1),
                ..config
            };
            let mut doc = sample();
            assert_eq!(
                try_walk_pandoc(&mut doc, &mut Steps(0), short),
                Err(WalkError::StepLimitExceeded { limit: nodes - 1 })
            );
            // The node at the limit stays in the tree.
            assert_eq!(doc, sample());
        }
    }

    #[test]
    fn walk_errors_display_and_chain() {
        let error: WalkError<std::fmt::Error> = WalkError::StepLimitExceeded { limit: 3 };
        assert_eq!(error.to_string(), "the walk reached more than 3 nodes");
        let error = WalkError::Visitor(std::fmt::Error);
        assert!(Error::source(&error).is_some());
    }
}
