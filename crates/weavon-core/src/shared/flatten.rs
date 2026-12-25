//! The inlines of a list of blocks, as Pandoc builds them where a format
//! has room only for inline text, such as the caption of a pipe table.

use crate::shared::IntoText;
use weavon_ast::{Block, Cell, Inline, Row, Table, TableHead};

/// Converts `blocks` to inlines.
///
/// Blocks are joined with [`Inline::LineBreak`]. The items of a list, the
/// definitions of a term and the cells of a table row are joined with
/// nothing, and the rows of a table with a line break. A definition list
/// gives each term followed by `: `. A code block or a raw block becomes the
/// matching inline, a horizontal rule gives nothing, and a figure gives its
/// body without its caption. At each join, two adjacent inlines merge as
/// the `Inlines` monoid of `pandoc-types` merges them: spaces and breaks
/// collapse, adjacent strings join, and adjacent emphasis of the same kind
/// combines.
///
/// Returns `None` when the blocks nest deeper than `max_depth`.
pub fn blocks_to_inlines(blocks: &[Block], max_depth: usize) -> Option<Vec<Inline>> {
    blocks_into_inlines(copy_to_depth(blocks, max_depth)?, max_depth)
}

/// Converts `blocks` as [`blocks_to_inlines`] does, without a copy of the
/// inlines.
#[doc(hidden)]
pub fn blocks_into_inlines(blocks: Vec<Block>, max_depth: usize) -> Option<Vec<Inline>> {
    let mut out = Vec::new();
    join_blocks(&mut out, blocks, max_depth)?;
    Some(out)
}

fn copy_items(items: &[Vec<Block>], depth: usize) -> Option<Vec<Vec<Block>>> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(copy_to_depth(item, depth)?);
    }
    Some(out)
}

fn copy_to_depth(blocks: &[Block], depth: usize) -> Option<Vec<Block>> {
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let depth = depth.checked_sub(1)?;
        let copied = match block {
            Block::BlockQuote(inner) => Block::BlockQuote(copy_to_depth(inner, depth)?),
            Block::Div(b) => Block::BlockQuote(copy_to_depth(&b.1, depth)?),
            Block::Figure(b) => Block::BlockQuote(copy_to_depth(&b.2, depth)?),
            Block::BulletList(list) => Block::BulletList(copy_items(list, depth)?),
            Block::OrderedList(b) => Block::BulletList(copy_items(&b.1, depth)?),
            Block::DefinitionList(list) => {
                let mut defs = Vec::with_capacity(list.len());
                for (term, definitions) in list {
                    defs.push((term.clone(), copy_items(definitions, depth)?));
                }
                Block::DefinitionList(defs)
            }
            Block::Table(table) => {
                let mut rows = Vec::new();
                for row in table
                    .head
                    .rows
                    .iter()
                    .chain(
                        table
                            .bodies
                            .iter()
                            .flat_map(|body| body.head.iter().chain(&body.body)),
                    )
                    .chain(&table.foot.rows)
                {
                    let mut cells = Vec::with_capacity(row.cells.len());
                    for cell in &row.cells {
                        cells.push(Cell {
                            content: copy_to_depth(&cell.content, depth)?,
                            ..Cell::default()
                        });
                    }
                    rows.push(Row {
                        cells,
                        ..Row::default()
                    });
                }
                Block::Table(Box::new(Table {
                    head: TableHead {
                        rows,
                        ..TableHead::default()
                    },
                    ..Table::default()
                }))
            }
            Block::Plain(_)
            | Block::Para(_)
            | Block::Header(_)
            | Block::LineBlock(_)
            | Block::CodeBlock(_)
            | Block::RawBlock(_)
            | Block::HorizontalRule => block.clone(),
        };
        out.push(copied);
    }
    Some(out)
}

fn join_blocks(out: &mut Vec<Inline>, blocks: Vec<Block>, depth: usize) -> Option<()> {
    for (index, block) in blocks.into_iter().enumerate() {
        if index > 0 {
            append(out, vec![Inline::LineBreak]);
        }
        block_inlines(out, block, depth)?;
    }
    Some(())
}

fn block_inlines(out: &mut Vec<Inline>, block: Block, depth: usize) -> Option<()> {
    let depth = depth.checked_sub(1)?;
    match block {
        Block::Plain(inlines) | Block::Para(inlines) => append(out, inlines),
        Block::Header(b) => append(out, b.2),
        Block::LineBlock(lines) => {
            let mut joined = Vec::new();
            for (index, line) in lines.into_iter().enumerate() {
                if index > 0 {
                    joined.push(Inline::LineBreak);
                }
                joined.extend(line);
            }
            append(out, joined);
        }
        Block::CodeBlock(b) => {
            let (attr, text) = *b;
            append(out, vec![Inline::code(attr, text)]);
        }
        Block::RawBlock(b) => {
            let (format, text) = *b;
            append(out, vec![Inline::raw_inline(format, text)]);
        }
        Block::BlockQuote(blocks) => join_blocks(out, blocks, depth)?,
        Block::Div(b) => join_blocks(out, b.1, depth)?,
        Block::Figure(b) => join_blocks(out, b.2, depth)?,
        Block::BulletList(items) => {
            for item in items {
                append_part(out, item, depth)?;
            }
        }
        Block::OrderedList(b) => {
            for item in b.1 {
                append_part(out, item, depth)?;
            }
        }
        Block::DefinitionList(items) => {
            for (term, definitions) in items {
                append(out, term);
                append(out, vec![Inline::Str(":".into_text()), Inline::Space]);
                for definition in definitions {
                    append_part(out, definition, depth)?;
                }
            }
        }
        Block::HorizontalRule => {}
        Block::Table(table) => {
            let Table {
                head, bodies, foot, ..
            } = *table;
            let bodies = bodies
                .into_iter()
                .flat_map(|body| body.head.into_iter().chain(body.body));
            let rows = head.rows.into_iter().chain(bodies).chain(foot.rows);
            for (index, row) in rows.enumerate() {
                if index > 0 {
                    append(out, vec![Inline::LineBreak]);
                }
                for cell in row.cells {
                    append_part(out, cell.content, depth)?;
                }
            }
        }
    }
    Some(())
}

/// Appends a group of blocks as one unit, so that merges happen only at its
/// edges.
fn append_part(out: &mut Vec<Inline>, blocks: Vec<Block>, depth: usize) -> Option<()> {
    let mut part = Vec::new();
    join_blocks(&mut part, blocks, depth)?;
    append(out, part);
    Some(())
}

fn append(out: &mut Vec<Inline>, items: Vec<Inline>) {
    let mut items = items.into_iter();
    let Some(first) = items.next() else {
        return;
    };
    match out.pop() {
        Some(last) => merge(out, last, first),
        None => out.push(first),
    }
    out.extend(items);
}

fn merge(out: &mut Vec<Inline>, left: Inline, right: Inline) {
    use Inline::*;
    let merged = match (left, right) {
        (Space, Space) => Space,
        (Space | SoftBreak, SoftBreak) | (SoftBreak, Space) => SoftBreak,
        (Space | SoftBreak, LineBreak) | (LineBreak, Space | SoftBreak) => LineBreak,
        (Str(a), Str(b)) => Str(a + &b),
        (Emph(a), Emph(b)) => Emph(concat(a, b)),
        (Underline(a), Underline(b)) => Underline(concat(a, b)),
        (Strong(a), Strong(b)) => Strong(concat(a, b)),
        (Strikeout(a), Strikeout(b)) => Strikeout(concat(a, b)),
        (Superscript(a), Superscript(b)) => Superscript(concat(a, b)),
        (Subscript(a), Subscript(b)) => Subscript(concat(a, b)),
        (left, right) => {
            out.push(left);
            right
        }
    };
    out.push(merged);
}

fn concat(mut first: Vec<Inline>, second: Vec<Inline>) -> Vec<Inline> {
    first.extend(second);
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Attr, Caption, ListAttributes, TableBody, TableFoot};

    fn s(text: &str) -> Inline {
        Inline::Str(text.into())
    }

    #[test]
    fn joins_blocks_with_breaks_and_items_with_nothing() {
        let blocks = [
            Block::Plain(vec![s("a"), Inline::Space]),
            Block::BulletList(vec![
                vec![Block::Plain(vec![s("b")])],
                vec![],
                vec![Block::Plain(vec![s("c")])],
            ]),
            Block::HorizontalRule,
        ];
        assert_eq!(
            blocks_to_inlines(&blocks, 10).unwrap(),
            vec![s("a"), Inline::LineBreak, s("bc"), Inline::LineBreak]
        );
        assert_eq!(
            blocks_to_inlines(&[Block::BulletList(vec![vec![]])], 10).unwrap(),
            vec![]
        );
    }

    #[test]
    fn stops_at_the_depth_limit() {
        let mut block = Block::Plain(vec![s("a")]);
        for _ in 0..5 {
            block = Block::BlockQuote(vec![block]);
        }
        assert!(blocks_to_inlines(std::slice::from_ref(&block), 5).is_none());
        assert!(blocks_to_inlines(std::slice::from_ref(&block), 6).is_some());
    }

    #[test]
    fn stops_at_the_depth_limit_of_a_small_stack() {
        let thread = std::thread::Builder::new().stack_size(2 << 20);
        let inlines = thread.spawn(|| {
            let mut blocks = vec![Block::Plain(vec![s("a")])];
            for _ in 0..5_000 {
                blocks = vec![Block::BlockQuote(blocks)];
            }
            let inlines = blocks_to_inlines(&blocks, 10);
            weavon_ast::drop_deep(blocks);
            inlines
        });
        assert_eq!(inlines.unwrap().join().unwrap(), None);
    }

    #[test]
    fn borrowed_and_owned_blocks_give_the_same_inlines() {
        let plain = |text: &str| vec![Block::Plain(vec![s(text)])];
        let row = |text: &str| Row {
            cells: vec![Cell {
                content: plain(text),
                ..Cell::default()
            }],
            ..Row::default()
        };
        let table = Table {
            head: TableHead {
                rows: vec![row("head")],
                ..TableHead::default()
            },
            bodies: vec![TableBody {
                head: vec![row("middle")],
                body: vec![row("body")],
                ..TableBody::default()
            }],
            foot: TableFoot {
                rows: vec![row("foot")],
                ..TableFoot::default()
            },
            ..Table::default()
        };
        let blocks = vec![
            Block::BlockQuote(plain("quote")),
            Block::div(Attr::default(), plain("div")),
            Block::Figure(Box::new((
                Attr::default(),
                Caption {
                    long: plain("caption"),
                    ..Caption::default()
                },
                plain("figure"),
            ))),
            Block::OrderedList(Box::new((
                ListAttributes::default(),
                vec![plain("1"), plain("2")],
            ))),
            Block::DefinitionList(vec![(vec![s("term")], vec![plain("a"), plain("b")])]),
            Block::Table(Box::new(table)),
        ];
        let lines = [
            "quote", "div", "figure", "12", "term:", "ab", "head", "middle", "body", "foot",
        ];
        let inlines = blocks_to_inlines(&blocks, 2).unwrap();
        let words: Vec<_> = inlines
            .iter()
            .filter(|inline| matches!(inline, Inline::Str(_)))
            .collect();
        assert_eq!(words, lines.map(s).iter().collect::<Vec<_>>());
        assert_eq!(blocks_into_inlines(blocks, 2), Some(inlines));
    }

    #[test]
    fn line_block_joins_lines_without_merging_boundaries() {
        let blocks = [Block::LineBlock(vec![
            vec![s("a"), Inline::SoftBreak],
            vec![Inline::Space, s("b")],
        ])];
        assert_eq!(
            blocks_to_inlines(&blocks, 10).unwrap(),
            vec![
                s("a"),
                Inline::SoftBreak,
                Inline::LineBreak,
                Inline::Space,
                s("b"),
            ]
        );
    }
}
