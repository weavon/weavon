//! The nodes and the attributes directly below a block or an inline.
//!
//! [`Block`] and [`Inline`] have about twenty containers, and most walks treat
//! them all in one way. Such a walk asks a node for its parts and names only
//! the containers that it treats differently. The parts come in document
//! order. The text of a caption comes before the content, and the rows of a
//! table come from the head to the foot.

use crate::{Attr, Block, Caption, Inline, Table};

/// A list of nodes directly below a node.
#[derive(Clone, Copy, Debug)]
pub enum Part<'a> {
    /// Any other list of inlines.
    Inlines(&'a [Inline]),
    /// Any other list of blocks.
    Blocks(&'a [Block]),
    /// The short text of a caption.
    ShortCaption(&'a [Inline]),
    /// The long text of a caption.
    Caption(&'a [Block]),
}

/// A [`Part`] for changes.
#[derive(Debug)]
pub enum PartMut<'a> {
    /// Any other list of inlines.
    Inlines(&'a mut Vec<Inline>),
    /// Any other list of blocks.
    Blocks(&'a mut Vec<Block>),
    /// The short text of a caption.
    ShortCaption(&'a mut Vec<Inline>),
    /// The long text of a caption.
    Caption(&'a mut Vec<Block>),
}

impl Block {
    fn is_leaf(&self) -> bool {
        matches!(
            self,
            Block::CodeBlock(_) | Block::RawBlock(_) | Block::HorizontalRule
        )
    }
}

impl Inline {
    fn is_leaf(&self) -> bool {
        matches!(
            self,
            Inline::Str(_)
                | Inline::Space
                | Inline::SoftBreak
                | Inline::LineBreak
                | Inline::Code(_)
                | Inline::Math(..)
                | Inline::RawInline(_)
        )
    }
}

/// Defines one walk for shared nodes and for changes, so that both have the
/// same order.
macro_rules! walks {
    ($iter:ident, $rows:ident, [$($change:tt)?], $part:ident, $children:ident, $attr:ident,
     $caption_parts:ident, $table_attrs:ident,
     $all_parts:ident, $each_part:ident, $visit_parts:ident, $try_each_part:ident,
     $each_attr:ident) => {
        fn $caption_parts<'a>(
            caption: &'a $($change)? Caption,
            test: &mut dyn FnMut($part<'a>) -> bool,
        ) -> bool {
            let mut short = caption.short.$iter();
            short.all(|short| test($part::ShortCaption(short)))
                && test($part::Caption(&$($change)? caption.long))
        }

        fn $table_attrs(table: &$($change)? Table, visit: &mut dyn FnMut(&$($change)? Attr)) {
            visit(&$($change)? table.attr);
            visit(&$($change)? table.head.attr);
            visit(&$($change)? table.foot.attr);
            for body in &$($change)? table.bodies {
                visit(&$($change)? body.attr);
            }
            for row in table.$rows() {
                visit(&$($change)? row.attr);
                row.cells.$iter().for_each(|cell| visit(&$($change)? cell.attr));
            }
        }

        impl Block {
            /// Gives each part to `test` until one fails. Returns `true` when
            /// none fails.
            #[inline(always)]
            pub fn $all_parts<'a>(
                &'a $($change)? self,
                test: &mut dyn FnMut($part<'a>) -> bool,
            ) -> bool {
                match self {
                    Block::Plain(text) | Block::Para(text) => test($part::Inlines(text)),
                    Block::Header(b) => test($part::Inlines(&$($change)? b.2)),
                    Block::LineBlock(lines) => {
                        lines.$iter().all(|line| test($part::Inlines(line)))
                    }
                    Block::BlockQuote(blocks) => test($part::Blocks(blocks)),
                    Block::Div(b) => test($part::Blocks(&$($change)? b.1)),
                    Block::BulletList(items) => {
                        items.$iter().all(|item| test($part::Blocks(item)))
                    }
                    Block::OrderedList(b) => {
                        b.1.$iter().all(|item| test($part::Blocks(item)))
                    }
                    Block::DefinitionList(items) => items.$iter().all(|(term, definitions)| {
                        test($part::Inlines(term))
                            && definitions.$iter().all(|blocks| test($part::Blocks(blocks)))
                    }),
                    Block::Figure(b) => {
                        let (_, caption, blocks) = &$($change)? **b;
                        $caption_parts(caption, test) && test($part::Blocks(blocks))
                    }
                    Block::Table(table) => {
                        let Table { caption, head, bodies, foot, .. } = &$($change)? **table;
                        let bodies = bodies.$iter();
                        let bodies = bodies
                            .flat_map(|body| body.head.$iter().chain(&$($change)? body.body));
                        let rows = head.rows.$iter().chain(bodies).chain(&$($change)? foot.rows);
                        let mut cells = rows.flat_map(|row| &$($change)? row.cells);
                        $caption_parts(caption, test)
                            && cells.all(|cell| test($part::Blocks(&$($change)? cell.content)))
                    }
                    Block::CodeBlock(_) | Block::RawBlock(_) | Block::HorizontalRule => true,
                }
            }

            /// Returns the attributes of the block, or `None` for a block that
            /// has none.
            pub fn $attr(&$($change)? self) -> Option<&$($change)? Attr> {
                Some(match self {
                    Block::CodeBlock(b) => &$($change)? b.0,
                    Block::Header(b) => &$($change)? b.1,
                    Block::Figure(b) => &$($change)? b.0,
                    Block::Div(b) => &$($change)? b.0,
                    Block::Table(table) => &$($change)? table.attr,
                    _ => return None,
                })
            }

            /// Gives the attributes of the block to `visit`, and for a table
            /// also those of its head, foot, bodies, rows and cells.
            pub fn $each_attr(&$($change)? self, visit: &mut dyn FnMut(&$($change)? Attr)) {
                match self {
                    Block::Table(table) => $table_attrs(table, visit),
                    _ => self.$attr().into_iter().for_each(visit),
                }
            }
        }

        walks!(@visits Block, [$($change)?], $part, $all_parts, $each_part, $visit_parts,
               $try_each_part);
        walks!(@visits Inline, [$($change)?], $part, $all_parts, $each_part, $visit_parts,
               $try_each_part);

        impl Inline {
            /// Returns the inlines that this inline wraps, or `None` for an
            /// inline that cannot wrap other inlines. The blocks of a note and
            /// the prefix and the suffix of a citation do not count.
            pub fn $children(&$($change)? self) -> Option<walks!(@list $($change)?)> {
                Some(match self {
                    Inline::Emph(text)
                    | Inline::Underline(text)
                    | Inline::Strong(text)
                    | Inline::Strikeout(text)
                    | Inline::Superscript(text)
                    | Inline::Subscript(text)
                    | Inline::SmallCaps(text)
                    | Inline::Quoted(_, text) => text,
                    Inline::Cite(b) => &$($change)? b.1,
                    Inline::Link(b) | Inline::Image(b) => &$($change)? b.1,
                    Inline::Span(b) => &$($change)? b.1,
                    _ => return None,
                })
            }

            /// Gives each part to `test` until one fails. Returns `true` when
            /// none fails. The prefix and the suffix of each citation come
            /// before the text of the citation group.
            #[inline(always)]
            pub fn $all_parts<'a>(
                &'a $($change)? self,
                test: &mut dyn FnMut($part<'a>) -> bool,
            ) -> bool {
                match self {
                    Inline::Note(blocks) => test($part::Blocks(blocks)),
                    Inline::Cite(b) => {
                        let (citations, text) = &$($change)? **b;
                        citations.$iter().all(|citation| {
                            test($part::Inlines(&$($change)? citation.prefix))
                                && test($part::Inlines(&$($change)? citation.suffix))
                        }) && test($part::Inlines(text))
                    }
                    _ => match self.$children() {
                        Some(text) => test($part::Inlines(text)),
                        None => true,
                    },
                }
            }

            /// Returns the attributes of the inline, or `None` for an inline
            /// that has none.
            pub fn $attr(&$($change)? self) -> Option<&$($change)? Attr> {
                Some(match self {
                    Inline::Code(b) => &$($change)? b.0,
                    Inline::Link(b) | Inline::Image(b) => &$($change)? b.0,
                    Inline::Span(b) => &$($change)? b.0,
                    _ => return None,
                })
            }
        }
    };
    (@visits $node:ident, [$($change:tt)?], $part:ident, $all_parts:ident, $each_part:ident,
     $visit_parts:ident, $try_each_part:ident) => {
        impl $node {
            /// Gives each part to `visit`.
            #[inline(always)]
            pub fn $each_part<'a>(&'a $($change)? self, visit: &mut dyn FnMut($part<'a>)) {
                if !self.is_leaf() {
                    self.$visit_parts(visit);
                }
            }

            fn $visit_parts<'a>(&'a $($change)? self, visit: &mut dyn FnMut($part<'a>)) {
                self.$all_parts(&mut |part| {
                    visit(part);
                    true
                });
            }

            /// Gives each part to `visit` until one returns an error.
            pub fn $try_each_part<'a, E>(
                &'a $($change)? self,
                visit: &mut dyn FnMut($part<'a>) -> Result<(), E>,
            ) -> Result<(), E> {
                let mut result = Ok(());
                self.$all_parts(&mut |part| {
                    result = visit(part);
                    result.is_ok()
                });
                result
            }
        }
    };
    (@list) => { &[Inline] };
    (@list mut) => { &mut Vec<Inline> };
}

walks!(
    iter,
    rows,
    [],
    Part,
    children,
    attr,
    caption_parts,
    table_attrs,
    all_parts,
    each_part,
    visit_parts,
    try_each_part,
    each_attr
);
walks!(
    iter_mut, rows_mut, [mut], PartMut, children_mut, attr_mut, caption_parts_mut, table_attrs_mut,
    all_parts_mut, each_part_mut, visit_parts_mut, try_each_part_mut, each_attr_mut
);

#[cfg(test)]
mod tests {
    use super::{Part, PartMut};
    use crate::{
        Attr, Block, Caption, Cell, Citation, CitationMode, Inline, ListAttributes, Row, Table,
        TableBody, TableFoot, TableHead,
    };

    fn text(mark: &str) -> Vec<Inline> {
        vec![Inline::Str(mark.into())]
    }

    fn plain(mark: &str) -> Vec<Block> {
        vec![Block::Plain(text(mark))]
    }

    fn rows(mark: &str) -> Vec<Row> {
        let cell = Cell {
            content: plain(mark),
            ..Cell::default()
        };
        vec![Row {
            cells: vec![cell],
            ..Row::default()
        }]
    }

    fn caption(short: &str, long: &str) -> Caption {
        Caption {
            short: Some(text(short)),
            long: plain(long),
        }
    }

    /// One of each container. The marks count up in document order.
    fn document() -> Vec<Block> {
        let citation = Citation {
            id: "id".into(),
            prefix: text("a"),
            suffix: text("b"),
            mode: CitationMode::NormalCitation,
            note_num: 0,
            hash: 0,
        };
        let inlines = vec![
            Inline::Emph(text("9")),
            Inline::cite(vec![citation], text("c")),
            Inline::Note(plain("d")),
        ];
        vec![
            Block::header(1, Attr::default(), text("1")),
            Block::LineBlock(vec![text("2"), text("3")]),
            Block::BlockQuote(plain("4")),
            Block::BulletList(vec![plain("5"), plain("6")]),
            Block::ordered_list(ListAttributes::default(), vec![plain("7")]),
            Block::DefinitionList(vec![(text("8"), vec![vec![Block::Para(inlines)]])]),
            Block::figure(Attr::default(), caption("e", "f"), plain("g")),
            Block::HorizontalRule,
            Block::div(
                Attr::default(),
                vec![Block::Table(Box::new(Table {
                    caption: caption("h", "i"),
                    head: TableHead {
                        rows: rows("j"),
                        ..TableHead::default()
                    },
                    bodies: vec![TableBody {
                        head: rows("k"),
                        body: rows("l"),
                        ..TableBody::default()
                    }],
                    foot: TableFoot {
                        rows: rows("m"),
                        ..TableFoot::default()
                    },
                    ..Table::default()
                }))],
            ),
        ]
    }

    const ORDER: &str = "123456789abcdefghijklm";

    fn read(part: Part<'_>, out: &mut String) {
        match part {
            Part::Inlines(list) | Part::ShortCaption(list) => list.iter().for_each(|inline| {
                if let Inline::Str(mark) = inline {
                    out.push_str(mark);
                }
                inline.each_part(&mut |part| read(part, out));
            }),
            Part::Blocks(list) | Part::Caption(list) => list
                .iter()
                .for_each(|block| block.each_part(&mut |part| read(part, out))),
        }
    }

    fn take(part: PartMut<'_>, out: &mut String) {
        match part {
            PartMut::Inlines(list) | PartMut::ShortCaption(list) => {
                for mut inline in list.drain(..) {
                    if let Inline::Str(mark) = &inline {
                        out.push_str(mark);
                    }
                    inline.each_part_mut(&mut |part| take(part, out));
                }
            }
            PartMut::Blocks(list) | PartMut::Caption(list) => list
                .iter_mut()
                .for_each(|block| block.each_part_mut(&mut |part| take(part, out))),
        }
    }

    #[test]
    fn both_walks_give_the_parts_in_document_order() {
        let mut blocks = document();
        let mut out = String::new();
        read(Part::Blocks(&blocks), &mut out);
        assert_eq!(out, ORDER);
        out.clear();
        take(PartMut::Blocks(&mut blocks), &mut out);
        assert_eq!(out, ORDER);
        out.clear();
        read(Part::Blocks(&blocks), &mut out);
        assert_eq!(out, "");
    }

    #[test]
    fn a_walk_stops_at_the_first_failure() {
        let list = Block::BulletList(vec![plain("1"), plain("2"), plain("3")]);
        let mut visited = 0;
        let result = list.try_each_part(&mut |_| {
            visited += 1;
            if visited == 2 { Err("stop") } else { Ok(()) }
        });
        assert_eq!((visited, result), (2, Err("stop")));
    }

    #[test]
    fn a_table_gives_the_attributes_of_each_row_and_cell() {
        let mut count = 0;
        for block in &mut document() {
            if let Block::Div(div) = block {
                div.1[0].each_attr_mut(&mut |attr| {
                    count += 1;
                    attr.id = "x".into();
                });
                div.1[0].each_attr(&mut |attr| assert_eq!(attr.id.as_str(), "x"));
            }
        }
        assert_eq!(count, 4 + 4 + 4);
    }
}
