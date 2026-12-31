use weavon_ast::{Attr, Inline, ListAttributes, Target};

use super::*;

#[derive(Clone, Copy)]
pub(super) enum Bullet {
    None,
    Unordered,
    Ordered(ListAttributes, bool),
}

#[derive(Clone, Copy)]
pub(super) struct Paragraph<'a> {
    pub(super) code: Option<(&'a Attr, &'a str)>,
    pub(super) inlines: &'a [Inline],
    pub(super) depth: usize,
    pub(super) indent: usize,
    pub(super) bullet: Bullet,
    pub(super) animate: bool,
    pub(super) quote: bool,
    pub(super) heading: bool,
}

impl<'a> Paragraph<'a> {
    pub(super) fn new(inlines: &'a [Inline], depth: usize) -> Self {
        Self {
            code: None,
            inlines,
            depth,
            indent: 0,
            bullet: Bullet::None,
            animate: false,
            quote: false,
            heading: false,
        }
    }
}

pub(super) type Notes<'a> = Vec<(&'a [Block], usize)>;

pub(super) enum Item<'a> {
    Paragraph(Paragraph<'a>),
    Table(&'a Table, usize),
    Picture(
        &'a Attr,
        &'a [Inline],
        &'a Target,
        Option<&'a Caption>,
        usize,
    ),
    Columns(&'a [Block], usize, bool),
    Raw(&'a str),
}

#[derive(Clone, Copy)]
struct BlockStyle {
    depth: usize,
    indent: usize,
    bullet: Bullet,
    incremental: bool,
    quote: bool,
}

impl BlockStyle {
    fn paragraph(self, inlines: &[Inline]) -> Paragraph<'_> {
        Paragraph {
            indent: self.indent.saturating_sub(1),
            bullet: self.bullet,
            animate: self.incremental && !matches!(self.bullet, Bullet::None),
            quote: self.quote,
            ..Paragraph::new(inlines, self.depth)
        }
    }

    fn text_item(self, inlines: &[Inline], heading: bool) -> Item<'_> {
        if let [Inline::Image(b)] = inlines {
            let (attr, alt, target) = &**b;
            return Item::Picture(attr, alt, target, None, self.depth);
        }
        Item::Paragraph(Paragraph {
            heading,
            ..self.paragraph(inlines)
        })
    }

    fn children(self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self
        }
    }
}

enum Work<'a> {
    Block(&'a Block, BlockStyle),
    Term(&'a [Inline], BlockStyle),
}

fn queue<'a>(work: &mut Vec<Work<'a>>, blocks: &'a [Block], style: BlockStyle) {
    work.extend(blocks.iter().rev().map(|block| Work::Block(block, style)));
}

/// Queues the items of a list. Only the first block of an item has a bullet.
#[cold]
#[inline(never)]
fn queue_items<'a>(
    work: &mut Vec<Work<'a>>,
    items: &'a [Vec<Block>],
    numbers: Option<ListAttributes>,
    style: BlockStyle,
) {
    for (index, blocks) in items.iter().enumerate().rev() {
        let mut style = BlockStyle {
            indent: style.indent + 1,
            bullet: Bullet::None,
            ..style.children()
        };
        let Some((first, rest)) = blocks.split_first() else {
            continue;
        };
        queue(work, rest, style);
        style.bullet = match numbers {
            Some(numbers) => Bullet::Ordered(numbers, index == 0),
            None => Bullet::Unordered,
        };
        work.push(Work::Block(first, style));
    }
}

pub(super) fn flatten<'a>(
    blocks: impl DoubleEndedIterator<Item = &'a Block>,
    incremental: bool,
    max_depth: usize,
    notes: &mut Notes<'a>,
) -> Result<Vec<Item<'a>>> {
    flatten_from(blocks, 1, incremental, max_depth, notes)
}

#[cold]
#[inline(never)]
pub(super) fn flatten_from<'a>(
    blocks: impl DoubleEndedIterator<Item = &'a Block>,
    depth: usize,
    incremental: bool,
    max_depth: usize,
    notes: &mut Notes<'a>,
) -> Result<Vec<Item<'a>>> {
    let base = BlockStyle {
        depth,
        indent: 0,
        bullet: Bullet::None,
        incremental,
        quote: false,
    };
    let work: Vec<_> = blocks.rev().map(|block| Work::Block(block, base)).gather();
    flatten_work(work, max_depth, notes)
}

#[inline(never)]
fn flatten_work<'a>(
    mut work: Vec<Work<'a>>,
    max_depth: usize,
    notes: &mut Notes<'a>,
) -> Result<Vec<Item<'a>>> {
    let mut output = Vec::new();
    while let Some(task) = work.pop() {
        let (block, style) = match task {
            Work::Term(inlines, style) => {
                output.push(Item::Paragraph(style.paragraph(inlines)));
                continue;
            }
            Work::Block(block, style) => (block, style),
        };
        check_depth(style.depth, max_depth)?;
        let child = style.children();
        match block {
            Block::Para(inlines) | Block::Plain(inlines) => {
                output.push(style.text_item(inlines, false));
            }
            Block::Header(b) => output.push(style.text_item(&b.2, true)),
            Block::LineBlock(lines) => {
                for line in lines {
                    output.push(Item::Paragraph(style.paragraph(line)));
                }
            }
            Block::CodeBlock(b) => {
                let (attr, text) = &**b;
                output.push(Item::Paragraph(Paragraph {
                    code: Some((attr, text)),
                    ..style.paragraph(&[])
                }));
            }
            Block::Div(b) if b.0.has_class("notes") => notes.push((&b.1, child.depth)),
            Block::Div(b) if b.0.has_class("columns") && style.depth == 1 => {
                output.push(Item::Columns(&b.1, child.depth, style.incremental));
            }
            Block::Div(b) => {
                let (attr, children) = &**b;
                let incremental = if attr.has_class("incremental") {
                    true
                } else if attr.has_class("nonincremental") {
                    false
                } else {
                    child.incremental
                };
                let child = BlockStyle {
                    incremental,
                    ..child
                };
                queue(&mut work, children, child);
            }
            Block::BlockQuote(children) => {
                let child = BlockStyle {
                    quote: true,
                    ..child
                };
                queue(&mut work, children, child);
            }
            Block::Figure(b) => {
                let (_, caption, children) = &**b;
                if let [Block::Para(inlines) | Block::Plain(inlines)] = children.as_slice()
                    && let [Inline::Image(b)] = inlines.as_slice()
                {
                    let (attr, alt, target) = &**b;
                    output.push(Item::Picture(
                        attr,
                        alt,
                        target,
                        Some(caption),
                        style.depth + 1,
                    ));
                } else {
                    queue(&mut work, children, child);
                }
            }
            Block::BulletList(items) => queue_items(&mut work, items, None, style),
            Block::OrderedList(b) => queue_items(&mut work, &b.1, Some(b.0), style),
            Block::DefinitionList(items) => {
                for (term, definitions) in items.iter().rev() {
                    for blocks in definitions.iter().rev() {
                        queue(&mut work, blocks, child);
                    }
                    work.push(Work::Term(term, child));
                }
            }
            Block::Table(table) => output.push(Item::Table(table, child.depth)),
            Block::RawBlock(b) if b.0.0 == "openxml" => output.push(Item::Raw(&b.1)),
            Block::RawBlock(..) | Block::HorizontalRule => {}
        }
    }
    Ok(output)
}
