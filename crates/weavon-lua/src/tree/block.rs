//! Shared block nodes and the `STable` payload of the document tree.

use super::*;

/// Shared `Table` payload inside `SBlockKind::Table`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct STable {
    pub(crate) attr: Attr,
    pub(crate) caption: SCaption,
    pub(crate) col_specs: Vec<ColSpec>,
    pub(crate) head: STableSection,
    pub(crate) bodies: Vec<STableBody>,
    pub(crate) foot: STableSection,
}

/// Shared block element payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SBlockKind {
    Plain(Vec<SInline>),
    Para(Vec<SInline>),
    LineBlock(Vec<Vec<SInline>>),
    CodeBlock(Attr, Text),
    RawBlock(Format, Text),
    BlockQuote(Vec<SBlock>),
    OrderedList(ListAttributes, Vec<Vec<SBlock>>),
    BulletList(Vec<Vec<SBlock>>),
    DefinitionList(Vec<(Vec<SInline>, Vec<Vec<SBlock>>)>),
    Header(i64, Attr, Vec<SInline>),
    HorizontalRule,
    Table(Box<STable>),
    Figure(Attr, SCaption, Vec<SBlock>),
    Div(Attr, Vec<SBlock>),
}

/// Reference-counted copy-on-write `Block`.
pub(crate) type SBlock = Shared<SBlockKind>;

fn block_lists_stats_and_heap(lists: &[Vec<SBlock>]) -> (ListStats, usize) {
    let mut combined = ListStats::default();
    let mut heap = lists.len().saturating_mul(size_of::<Vec<SBlock>>());
    for list in lists {
        combined = combined.combine(blocks_stats(list));
        heap = heap.saturating_add(list.capacity().saturating_mul(size_of::<SBlock>()));
    }
    combined.expanded_nodes = combined.expanded_nodes.saturating_add(lists.len());
    (combined, heap)
}

impl Measure for SBlockKind {
    fn measure(&self) -> (Stats, usize) {
        let base_heap = RC_OVERHEAD.saturating_add(size_of::<SharedInner<Self>>());
        match self {
            SBlockKind::Plain(items) | SBlockKind::Para(items) => {
                let ls = inlines_stats(items);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(ls.expanded_nodes),
                        expanded_bytes: ls.expanded_bytes,
                    },
                    base_heap.saturating_add(items.capacity().saturating_mul(size_of::<SInline>())),
                )
            }
            SBlockKind::LineBlock(lines) => {
                let mut combined = ListStats::default();
                let mut heap = base_heap
                    .saturating_add(lines.capacity().saturating_mul(size_of::<Vec<SInline>>()));
                for line in lines {
                    combined = combined.combine(inlines_stats(line));
                    heap =
                        heap.saturating_add(line.capacity().saturating_mul(size_of::<SInline>()));
                }
                (
                    Stats {
                        child_height: combined.list_height,
                        expanded_nodes: 1usize
                            .saturating_add(lines.len())
                            .saturating_add(combined.expanded_nodes),
                        expanded_bytes: combined.expanded_bytes,
                    },
                    heap,
                )
            }
            SBlockKind::CodeBlock(attr, text) => {
                let (an, ab) = attr_counts(attr);
                (
                    Stats {
                        child_height: 0,
                        expanded_nodes: 2usize.saturating_add(an),
                        expanded_bytes: ab.saturating_add(text.len()),
                    },
                    base_heap
                        .saturating_add(attr_heap_bytes(attr))
                        .saturating_add(text_heap_bytes(text)),
                )
            }
            SBlockKind::RawBlock(fmt, text) => (
                Stats {
                    child_height: 0,
                    expanded_nodes: 3,
                    expanded_bytes: fmt.0.len().saturating_add(text.len()),
                },
                base_heap
                    .saturating_add(text_heap_bytes(&fmt.0))
                    .saturating_add(text_heap_bytes(text)),
            ),
            SBlockKind::BlockQuote(items) => {
                let ls = blocks_stats(items);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(ls.expanded_nodes),
                        expanded_bytes: ls.expanded_bytes,
                    },
                    base_heap.saturating_add(items.capacity().saturating_mul(size_of::<SBlock>())),
                )
            }
            SBlockKind::OrderedList(_, items) | SBlockKind::BulletList(items) => {
                let (ls, heap) = block_lists_stats_and_heap(items);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(ls.expanded_nodes),
                        expanded_bytes: ls.expanded_bytes,
                    },
                    base_heap.saturating_add(heap),
                )
            }
            SBlockKind::DefinitionList(items) => {
                let mut combined = ListStats::default();
                let mut heap = base_heap.saturating_add(
                    items
                        .capacity()
                        .saturating_mul(size_of::<(Vec<SInline>, Vec<Vec<SBlock>>)>()),
                );
                for (term, defs) in items {
                    combined = combined.combine(inlines_stats(term));
                    heap =
                        heap.saturating_add(term.capacity().saturating_mul(size_of::<SInline>()));
                    let (ds, dheap) = block_lists_stats_and_heap(defs);
                    combined = combined.combine(ds);
                    heap = heap.saturating_add(dheap);
                }
                (
                    Stats {
                        child_height: combined.list_height,
                        expanded_nodes: 1usize
                            .saturating_add(items.len())
                            .saturating_add(combined.expanded_nodes),
                        expanded_bytes: combined.expanded_bytes,
                    },
                    heap,
                )
            }
            SBlockKind::Header(_, attr, items) => {
                let (an, ab) = attr_counts(attr);
                let ls = inlines_stats(items);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(an).saturating_add(ls.expanded_nodes),
                        expanded_bytes: ab.saturating_add(ls.expanded_bytes),
                    },
                    base_heap
                        .saturating_add(attr_heap_bytes(attr))
                        .saturating_add(items.capacity().saturating_mul(size_of::<SInline>())),
                )
            }
            SBlockKind::HorizontalRule => (
                Stats {
                    child_height: 0,
                    expanded_nodes: 1,
                    expanded_bytes: 0,
                },
                base_heap,
            ),
            SBlockKind::Table(table) => table_stats_and_heap(table, base_heap),
            SBlockKind::Figure(attr, cap, items) => {
                let (an, ab) = attr_counts(attr);
                let cs = cap.stats();
                let ls = blocks_stats(items);
                (
                    Stats {
                        child_height: cs.child_height.max(ls.list_height),
                        expanded_nodes: 1usize
                            .saturating_add(an)
                            .saturating_add(cs.expanded_nodes)
                            .saturating_add(ls.expanded_nodes),
                        expanded_bytes: ab
                            .saturating_add(cs.expanded_bytes)
                            .saturating_add(ls.expanded_bytes),
                    },
                    base_heap
                        .saturating_add(attr_heap_bytes(attr))
                        .saturating_add(items.capacity().saturating_mul(size_of::<SBlock>())),
                )
            }
            SBlockKind::Div(attr, items) => {
                let (an, ab) = attr_counts(attr);
                let ls = blocks_stats(items);
                (
                    Stats {
                        child_height: ls.list_height,
                        expanded_nodes: 1usize.saturating_add(an).saturating_add(ls.expanded_nodes),
                        expanded_bytes: ab.saturating_add(ls.expanded_bytes),
                    },
                    base_heap
                        .saturating_add(attr_heap_bytes(attr))
                        .saturating_add(items.capacity().saturating_mul(size_of::<SBlock>())),
                )
            }
        }
    }
}

fn table_stats_and_heap(table: &STable, base_heap: usize) -> (Stats, usize) {
    let (an, ab) = attr_counts(&table.attr);
    let cap = table.caption.stats();
    let head = table.head.stats();
    let foot = table.foot.stats();
    let mut height = cap
        .child_height
        .max(head.child_height)
        .max(foot.child_height);
    let mut nodes = 1usize
        .saturating_add(an)
        .saturating_add(table.col_specs.len())
        .saturating_add(cap.expanded_nodes)
        .saturating_add(head.expanded_nodes)
        .saturating_add(foot.expanded_nodes);
    let mut bytes = ab
        .saturating_add(cap.expanded_bytes)
        .saturating_add(head.expanded_bytes)
        .saturating_add(foot.expanded_bytes);
    for body in &table.bodies {
        let s = body.stats();
        height = height.max(s.child_height);
        nodes = nodes.saturating_add(s.expanded_nodes);
        bytes = bytes.saturating_add(s.expanded_bytes);
    }
    let heap = base_heap
        .saturating_add(size_of::<STable>())
        .saturating_add(attr_heap_bytes(&table.attr))
        .saturating_add(
            table
                .col_specs
                .capacity()
                .saturating_mul(size_of::<ColSpec>()),
        )
        .saturating_add(
            table
                .bodies
                .capacity()
                .saturating_mul(size_of::<STableBody>()),
        );
    (
        Stats {
            child_height: height,
            expanded_nodes: nodes,
            expanded_bytes: bytes,
        },
        heap,
    )
}

impl SBlock {
    pub(crate) fn tag(&self) -> &'static str {
        match self.data() {
            SBlockKind::Plain(_) => "Plain",
            SBlockKind::Para(_) => "Para",
            SBlockKind::LineBlock(_) => "LineBlock",
            SBlockKind::CodeBlock(..) => "CodeBlock",
            SBlockKind::RawBlock(..) => "RawBlock",
            SBlockKind::BlockQuote(_) => "BlockQuote",
            SBlockKind::OrderedList(..) => "OrderedList",
            SBlockKind::BulletList(_) => "BulletList",
            SBlockKind::DefinitionList(_) => "DefinitionList",
            SBlockKind::Header(..) => "Header",
            SBlockKind::HorizontalRule => "HorizontalRule",
            SBlockKind::Table(_) => "Table",
            SBlockKind::Figure(..) => "Figure",
            SBlockKind::Div(..) => "Div",
        }
    }

    pub(crate) fn from_ast(lua: &Lua, block: &Block) -> Peek<Self> {
        let kind = match block {
            Block::Plain(c) => SBlockKind::Plain(inlines_from_ast(lua, c)?),
            Block::Para(c) => SBlockKind::Para(inlines_from_ast(lua, c)?),
            Block::LineBlock(lines) => {
                let mut out = Vec::with_capacity(lines.len());
                for line in lines {
                    out.push(inlines_from_ast(lua, line)?);
                }
                SBlockKind::LineBlock(out)
            }
            Block::CodeBlock(b) => SBlockKind::CodeBlock(b.0.clone(), b.1.clone()),
            Block::RawBlock(b) => SBlockKind::RawBlock(b.0.clone(), b.1.clone()),
            Block::BlockQuote(c) => SBlockKind::BlockQuote(blocks_from_ast(lua, c)?),
            Block::OrderedList(b) => {
                let mut items = Vec::with_capacity(b.1.len());
                for item in &b.1 {
                    items.push(blocks_from_ast(lua, item)?);
                }
                SBlockKind::OrderedList(b.0, items)
            }
            Block::BulletList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(blocks_from_ast(lua, item)?);
                }
                SBlockKind::BulletList(out)
            }
            Block::DefinitionList(items) => {
                let mut out = Vec::with_capacity(items.len());
                for (term, defs) in items {
                    let sterm = inlines_from_ast(lua, term)?;
                    let mut sdefs = Vec::with_capacity(defs.len());
                    for def in defs {
                        sdefs.push(blocks_from_ast(lua, def)?);
                    }
                    out.push((sterm, sdefs));
                }
                SBlockKind::DefinitionList(out)
            }
            Block::Header(b) => SBlockKind::Header(b.0, b.1.clone(), inlines_from_ast(lua, &b.2)?),
            Block::HorizontalRule => SBlockKind::HorizontalRule,
            Block::Table(t) => {
                let mut bodies = Vec::with_capacity(t.bodies.len());
                for body in &t.bodies {
                    bodies.push(STableBody::from_ast(lua, body)?);
                }
                SBlockKind::Table(Box::new(STable {
                    attr: t.attr.clone(),
                    caption: SCaption::from_ast(lua, &t.caption)?,
                    col_specs: t.col_specs.clone(),
                    head: STableSection::from_ast(lua, &t.head.attr, &t.head.rows)?,
                    bodies,
                    foot: STableSection::from_ast(lua, &t.foot.attr, &t.foot.rows)?,
                }))
            }
            Block::Figure(b) => SBlockKind::Figure(
                b.0.clone(),
                SCaption::from_ast(lua, &b.1)?,
                blocks_from_ast(lua, &b.2)?,
            ),
            Block::Div(b) => SBlockKind::Div(b.0.clone(), blocks_from_ast(lua, &b.1)?),
        };
        Self::new_lua(lua, kind)
    }

    pub(crate) fn to_ast(&self) -> Block {
        match self.data() {
            SBlockKind::Plain(c) => Block::Plain(inlines_to_ast(c)),
            SBlockKind::Para(c) => Block::Para(inlines_to_ast(c)),
            SBlockKind::LineBlock(lines) => {
                Block::LineBlock(lines.iter().map(|l| inlines_to_ast(l)).collect())
            }
            SBlockKind::CodeBlock(a, t) => Block::code_block(a.clone(), t.clone()),
            SBlockKind::RawBlock(f, t) => Block::raw_block(f.clone(), t.clone()),
            SBlockKind::BlockQuote(c) => Block::BlockQuote(blocks_to_ast(c)),
            SBlockKind::OrderedList(la, items) => {
                Block::ordered_list(*la, items.iter().map(|i| blocks_to_ast(i)).collect())
            }
            SBlockKind::BulletList(items) => {
                Block::BulletList(items.iter().map(|i| blocks_to_ast(i)).collect())
            }
            SBlockKind::DefinitionList(items) => Block::DefinitionList(
                items
                    .iter()
                    .map(|(t, defs)| {
                        (
                            inlines_to_ast(t),
                            defs.iter().map(|d| blocks_to_ast(d)).collect(),
                        )
                    })
                    .collect(),
            ),
            SBlockKind::Header(l, a, c) => Block::header(*l, a.clone(), inlines_to_ast(c)),
            SBlockKind::HorizontalRule => Block::HorizontalRule,
            SBlockKind::Table(t) => Block::Table(Box::new(Table {
                attr: t.attr.clone(),
                caption: t.caption.to_ast(),
                col_specs: t.col_specs.clone(),
                head: t.head.to_head(),
                bodies: t.bodies.iter().map(STableBody::to_ast).collect(),
                foot: t.foot.to_foot(),
            })),
            SBlockKind::Figure(a, cap, c) => {
                Block::figure(a.clone(), cap.to_ast(), blocks_to_ast(c))
            }
            SBlockKind::Div(a, c) => Block::div(a.clone(), blocks_to_ast(c)),
        }
    }
}

pub(crate) fn blocks_from_ast(lua: &Lua, items: &[Block]) -> Peek<Vec<SBlock>> {
    crate::bridge::ensure_stack(0)?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(SBlock::from_ast(lua, item)?);
    }
    Ok(out)
}

pub(crate) fn blocks_to_ast(items: &[SBlock]) -> Vec<Block> {
    items.iter().map(SBlock::to_ast).collect()
}
