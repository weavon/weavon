use weavon_ast::slicing::CellExt as _;
use weavon_ast::slicing::EditExt as _;

mod inlines;
mod tables;

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Inline, Pandoc, Row, Table, Text};
use weavon_core::shared::meta_context::meta_to_context;
use weavon_core::shared::stringify;
use weavon_core::{Context, Error, WriterOptions};
use weavon_layout::literal;
use weavon_templates::Val;

use crate::depth_error;
use tables::table_rows;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    XWiki,
    Zim,
}

pub(super) fn write(
    dialect: Dialect,
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<Text> {
    let limit = context.limits.max_nesting_depth;
    let mut writer = Renderer {
        dialect,
        options,
        limit,
        cells: context.limits.max_table_cells,
        table_depth: 0,
        output_limit: (context.limits.max_input_size.min(64 << 20)) as usize,
        out: Buffer::default(),
        outer: Vec::new(),
        held: Vec::new(),
    };
    let mut fields = if options.template.is_some() {
        let writer = RefCell::new(&mut writer);
        Some(meta_to_context(
            &doc.meta,
            &options.variables,
            limit,
            &mut |blocks| {
                (writer
                    .write_ref()
                    .render(Task::Blocks(blocks, 0))
                    .map(|(text, _)| literal(text)))
                .map_err(Into::into)
            },
            &mut |inlines| {
                (writer
                    .write_ref()
                    .render(Task::Inlines(inlines, 0))
                    .map(|(text, _)| literal(text)))
                .map_err(Into::into)
            },
        )?)
    } else {
        None
    };
    let (mut text, final_break) = writer.render(Task::Blocks(&doc.blocks, 0))?;
    if let (Some(template), Some(fields)) = (&options.template, fields.as_mut()) {
        fields.insert("body", Val::text(text));
        if options.table_of_contents {
            fields.insert("toc", Val::Bool(true));
        }
        let limit = writer
            .output_limit
            .min(usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX));
        let work_limit = limit.saturating_mul(4);
        let output = context.render_template_limited(template, fields, None, work_limit, limit)?;
        (output.map(Into::into).ok_or_else(output_error)).map_err(Into::into)
    } else {
        let final_break = if dialect == Dialect::XWiki {
            final_break.unwrap_or(1).max(usize::from(text.is_empty()))
        } else {
            final_break.unwrap_or(usize::from(!text.is_empty()))
        };
        writer.output_size(text.len().saturating_add(final_break))?;
        text.push_str(&"\n".repeat(final_break));
        Ok(text.into())
    }
}

struct Renderer<'a> {
    dialect: Dialect,
    options: &'a WriterOptions,
    limit: usize,
    cells: usize,
    table_depth: usize,
    output_limit: usize,
    out: Buffer,
    /// The buffers around a text that [`Task::Hold`] keeps apart.
    outer: Vec<Buffer>,
    /// The texts that were kept apart. A later task changes and writes them.
    held: Vec<String>,
}

#[derive(Default)]
struct Buffer {
    text: String,
    /// The start of an XWiki list item loses its white space.
    trim: bool,
}

/// The line breaks that Pandoc puts after a block. The text of the block
/// starts at `start`.
#[derive(Clone, Copy, Default)]
struct Piece {
    start: usize,
    after: usize,
    final_break: Option<usize>,
}

/// The tasks run in the order of the output. A task for blocks adds one
/// [`Piece`], and a task for inlines adds none.
enum Task<'a> {
    Blocks(&'a [Block], usize),
    Block(&'a Block, usize),
    Inlines(&'a [Inline], usize),
    Inline(&'a Inline, usize),
    Write(Cow<'a, str>),
    Open(usize),
    /// Writes the line breaks between the last piece and a block that needs
    /// this number of line breaks before it.
    Gap(usize),
    /// Makes one piece of the last two.
    Join,
    Pop,
    After(usize),
    Container,
    Hold,
    Release,
    Quote,
    ZimLink(&'a [Inline], &'a str),
    Image(&'a Attr, &'a str, &'a str),
    Figure,
    Table(Box<(&'a Table, Vec<(&'a Row, usize)>)>),
    EnterCell,
    ExitCell,
    List(List<'a>, usize),
    Item(Rc<str>, Option<usize>, bool),
    ItemEnd(bool, bool),
    DefinitionGap(usize, bool),
    DefinitionEnd(bool),
    Definitions(bool),
}

struct List<'a> {
    items: &'a [Vec<Block>],
    ordered: bool,
    /// The markers of the lists around this list.
    prefix: Rc<str>,
    after: usize,
}

impl<'a> List<'a> {
    fn new(block: &'a Block, prefix: &Rc<str>, after: usize) -> Option<Self> {
        let (items, ordered) = match block {
            Block::BulletList(items) => (items, false),
            Block::OrderedList(b) => (&b.1, true),
            _ => return None,
        };
        Some(Self {
            items,
            ordered,
            prefix: prefix.clone(),
            after,
        })
    }
}

impl Renderer<'_> {
    fn output_size(&self, bytes: usize) -> Result<()> {
        if bytes > self.output_limit {
            return Err(crate::BoxError::from(output_error()));
        }
        Ok(())
    }

    #[inline(never)]
    fn write(&mut self, mut text: &str) -> Result<()> {
        if self.out.trim {
            text = text.trim_start();
            self.out.trim = text.is_empty();
        }
        self.output_size(self.out.text.len().saturating_add(text.len()))?;
        self.out.text.push_str(text);
        Ok(())
    }

    fn depth(&self, depth: usize) -> Result<()> {
        if depth > self.limit {
            Err(crate::BoxError::from(depth_error()))
        } else {
            Ok(())
        }
    }

    fn piece(&self, after: usize) -> Piece {
        Piece {
            start: self.out.text.len(),
            after,
            final_break: None,
        }
    }

    /// Gives the text, and the number of line breaks that end it.
    fn render(&mut self, task: Task<'_>) -> Result<(String, Option<usize>)> {
        let mut tasks = vec![task];
        // The first piece is not in the output.
        let mut pieces = vec![Piece::default()];
        while let Some(task) = tasks.pop() {
            self.run(task, &mut tasks, &mut pieces)?;
        }
        let final_break = pieces.pop().unwrap_or_default().final_break;
        Ok((std::mem::take(&mut self.out).text, final_break))
    }

    fn run<'a>(
        &mut self,
        task: Task<'a>,
        tasks: &mut Vec<Task<'a>>,
        pieces: &mut Vec<Piece>,
    ) -> Result<()> {
        let x = self.dialect == Dialect::XWiki;
        let Some(last) = pieces.last_mut() else {
            return Ok(());
        };
        match task {
            Task::Blocks(blocks, depth) => {
                self.depth(depth)?;
                pieces.push(self.piece(0));
                self.push_blocks(blocks, depth, false, None, tasks);
            }
            Task::Block(block, depth) => self.block(block, depth, tasks, pieces)?,
            Task::Inlines(inlines, depth) => {
                self.depth(depth)?;
                tasks.extend((inlines.iter().rev()).map(|inline| Task::Inline(inline, depth)));
            }
            Task::Inline(inline, depth) => self.inline(inline, depth, tasks)?,
            Task::Write(text) => self.write(&text)?,
            Task::Open(after) => pieces.push(self.piece(after)),
            Task::Gap(before) => {
                let count = last.after.max(1) + before;
                self.write(&"\n".repeat(count))?;
            }
            Task::Join => {
                let last = *last;
                pieces.pop();
                if let Some(piece) = pieces.last_mut() {
                    piece.after = last.after;
                    piece.final_break = last.final_break;
                }
            }
            Task::Pop => {
                pieces.pop();
            }
            Task::After(after) => last.after = after,
            Task::Container => {
                let final_break = last.after.max(1);
                last.final_break = Some(final_break);
                last.after = final_break + 1;
            }
            Task::Hold => self.outer.push(std::mem::take(&mut self.out)),
            Task::Release => {
                let outer = self.outer.pop().unwrap_or_default();
                let held = std::mem::replace(&mut self.out, outer);
                self.held.push(held.text);
            }
            Task::Quote => {
                let body = self.held.pop().unwrap_or_default();
                let text = self.quote(&body, last.after)?;
                *last = self.piece(if x { 1 } else { 2 });
                self.write(&text)?;
            }
            Task::ZimLink(items, target) => {
                self.held.pop();
                let label = stringify(items);
                let target = target.strip_prefix('/').unwrap_or(target);
                self.write(&if self.table_depth > 0 {
                    weavon_data::concat3("[[", target, "]]")
                } else {
                    weavon_data::concat5("[[", target, "|", &label, "]]")
                })?;
            }
            Task::Image(attr, target, title) => {
                let label = self.held.pop().unwrap_or_default();
                let text = self.image(attr, label, target, title);
                self.write(&text)?;
            }
            Task::Figure => {
                let caption = self.held.pop().unwrap_or_default();
                let mut after = last.after;
                pieces.pop();
                let Some(body) = pieces.last_mut() else {
                    return Ok(());
                };
                if x {
                    self.write(if body.after > 1 { "\n\n)))" } else { "\n)))" })?;
                    *body = self.piece(1);
                } else {
                    if caption.is_empty() {
                        after = body.after;
                    } else {
                        self.write(&"\n".repeat(body.after.max(1)))?;
                        self.write(&caption)?;
                        after += 1;
                    }
                    body.final_break = Some(after);
                    body.after = after + 1;
                }
            }
            Task::EnterCell => self.table_depth += 1,
            Task::ExitCell => self.table_depth -= 1,
            Task::Table(b) => {
                let (table, rows) = *b;
                pieces.pop();
                let caption = self.held.pop().unwrap_or_default();
                let count = rows.iter().map(|(row, _)| row.cells.len()).sum::<usize>();
                let texts = (self.held).split_off(self.held.len().saturating_sub(count));
                let cells = pieces.split_off(pieces.len().saturating_sub(count));
                let mut cells = texts.into_iter().zip(cells.iter().map(|cell| cell.after));
                let text = self.table(table, rows, &mut cells, caption)?;
                pieces.push(self.piece(2));
                self.write(&text)?;
            }
            Task::List(list, depth) => {
                pieces.push(self.piece(0));
                self.list(&list, depth, tasks)?;
            }
            Task::Item(prefix, number, nested_first) => {
                self.write(&prefix)?;
                match number {
                    Some(number) => {
                        self.write(&weavon_data::wrap_u64("", number as u64, ". "))?;
                    }
                    None => self.write(if x { ". " } else { "* " })?,
                }
                if nested_first {
                    self.write("\n")?;
                }
                self.out.trim = x;
                pieces.push(self.piece(0));
            }
            Task::ItemEnd(one_para, complex_end) => {
                if x {
                    let text = self.out.text.get(last.start..).unwrap_or_default();
                    let end = last.start + text.trim_end().len();
                    self.out.text.truncate(end);
                    self.out.trim = false;
                }
                let breaks = if complex_end { 2 } else { 1 };
                last.final_break = Some(breaks);
                last.after = if complex_end {
                    breaks
                } else {
                    usize::from(one_para && x)
                };
            }
            Task::DefinitionGap(index, loose) => {
                self.write(match index {
                    1.. if x && last.after > 1 => "\n\n: ",
                    _ if x => "\n: ",
                    1.. if loose => "\n",
                    _ => "",
                })?;
            }
            Task::DefinitionEnd(loose) => {
                last.final_break = None;
                if !x {
                    last.after = last.after.max(if loose { 2 } else { 1 });
                }
            }
            Task::Definitions(loose) => {
                if x {
                    last.after += 1;
                } else {
                    last.after = last.after.max(if loose { 2 } else { 1 });
                    last.final_break = Some(usize::from(loose));
                }
            }
        }
        Ok(())
    }

    /// Adds the tasks that write `blocks` to the last piece. `lists` is the
    /// prefix of the lists in `blocks`, and the number of line breaks after
    /// them.
    fn push_blocks<'a>(
        &self,
        blocks: &'a [Block],
        depth: usize,
        tight: bool,
        lists: Option<(&Rc<str>, usize)>,
        tasks: &mut Vec<Task<'a>>,
    ) {
        for (index, block) in blocks.iter().enumerate().rev() {
            let before = match block {
                Block::HorizontalRule => 1,
                Block::CodeBlock(_) => usize::from(self.dialect == Dialect::XWiki),
                _ => 0,
            };
            let list = lists.and_then(|(prefix, after)| List::new(block, prefix, after));
            tasks.push(Task::Join);
            tasks.push(match list {
                Some(list) => Task::List(list, depth),
                None => Task::Block(block, depth),
            });
            if index > 0 && !tight {
                tasks.push(Task::Gap(before));
            } else if index > 0 || before > 0 {
                tasks.push(Task::Write("\n".into()));
            }
        }
    }

    fn block<'a>(
        &mut self,
        block: &'a Block,
        depth: usize,
        tasks: &mut Vec<Task<'a>>,
        pieces: &mut Vec<Piece>,
    ) -> Result<()> {
        let x = self.dialect == Dialect::XWiki;
        let next = depth + 1;
        let mut piece = self.piece(2);
        match block {
            Block::Plain(items) => {
                piece.after = 1;
                piece.final_break = (!x).then_some(0);
                tasks.push(Task::Inlines(items, depth));
            }
            Block::Para(items) => tasks.push(Task::Inlines(items, depth)),
            Block::LineBlock(lines) => {
                for (index, items) in lines.iter().enumerate().rev() {
                    tasks.push(Task::Inlines(items, depth));
                    if index > 0 {
                        tasks.push(Task::Write(if x { "\\\\" } else { "\n" }.into()));
                    }
                }
            }
            Block::Header(b) => {
                let (level, attr, items) = &**b;
                let count = if x {
                    *level
                } else {
                    7i64.saturating_sub(*level)
                };
                let count = usize::try_from(count.max(0)).map_err(|_| output_error())?;
                self.output_size(count.saturating_mul(2))?;
                let marker = "=".repeat(count);
                let id = if x { anchor(attr) } else { String::new() };
                self.write(&marker)?;
                self.write(" ")?;
                tasks.push(Task::Write(weavon_data::concat3(" ", &id, &marker).into()));
                tasks.push(Task::Inlines(items, depth));
            }
            Block::HorizontalRule => self.write("----")?,
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                let lang = attr
                    .classes
                    .iter()
                    .find(|class| !matches!(class.as_str(), "numberLines" | "number-lines"));
                let (start, end) = if x {
                    let language = lang.map_or_else(String::new, |lang| {
                        weavon_data::concat3(" language=\"", lang, "\"")
                    });
                    (
                        weavon_data::concat3("{{code", &language, "}}\n"),
                        "\n{{/code}}",
                    )
                } else if let Some(lang) = lang {
                    let lang = if lang == "bash" { "sh" } else { lang };
                    (
                        weavon_data::concat3("{{{code: lang=\"", lang, "\" linenumbers=\"True\"\n"),
                        "\n}}}",
                    )
                } else {
                    ("'''\n".to_owned(), "\n'''")
                };
                self.write(&start)?;
                self.write(code)?;
                self.write(end)?;
            }
            Block::BlockQuote(blocks) => {
                tasks.push(Task::Quote);
                tasks.push(Task::Release);
                tasks.push(Task::Blocks(blocks, next));
                tasks.push(Task::Hold);
                return Ok(());
            }
            Block::Div(b) => {
                let (attr, blocks) = &**b;
                if x {
                    self.write(&anchor(attr))?;
                } else {
                    tasks.push(Task::Container);
                }
                tasks.push(Task::Blocks(blocks, next));
                return Ok(());
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                if x {
                    self.write("(((\n")?;
                    self.write(&anchor(attr))?;
                }
                tasks.push(Task::Figure);
                tasks.push(Task::Release);
                tasks.push(Task::Blocks(&caption.long, next));
                tasks.push(Task::Hold);
                tasks.push(Task::Blocks(blocks, next));
                return Ok(());
            }
            Block::BulletList(_) | Block::OrderedList(_) => {
                tasks.extend(List::new(block, &"".into(), 2).map(|list| Task::List(list, depth)));
                return Ok(());
            }
            Block::DefinitionList(items) => {
                let loose = items.iter().any(|(_, defs)| {
                    defs.iter()
                        .flatten()
                        .any(|block| matches!(block, Block::Para(_)))
                });
                piece.after = 0;
                let prefix = ";".into();
                tasks.push(Task::Definitions(loose));
                for (index, (term, defs)) in items.iter().enumerate().rev() {
                    tasks.push(Task::Join);
                    tasks.push(Task::DefinitionEnd(loose));
                    for (index, blocks) in defs.iter().enumerate().rev() {
                        tasks.push(Task::Join);
                        self.push_blocks(blocks, next, false, x.then_some((&prefix, 1)), tasks);
                        tasks.push(Task::Open(0));
                        tasks.push(Task::DefinitionGap(index, loose));
                    }
                    if !x {
                        tasks.push(Task::Write("** ".into()));
                    }
                    tasks.push(Task::Inlines(term, next));
                    tasks.push(Task::Write(if x { "; " } else { "* **" }.into()));
                    tasks.push(Task::Open(1));
                    if index > 0 {
                        tasks.push(Task::Gap(0));
                    }
                }
            }
            Block::Table(table) => {
                let rows = table_rows(table);
                let start = tasks.len();
                tasks.push(Task::Release);
                tasks.push(Task::Blocks(&table.caption.long, next));
                tasks.push(Task::Hold);
                for (row, _) in rows.iter().rev() {
                    for cell in row.cells.iter().rev() {
                        if !x {
                            tasks.push(Task::ExitCell);
                        }
                        tasks.push(Task::Release);
                        tasks.push(Task::Blocks(&cell.content, next));
                        tasks.push(Task::Hold);
                        if !x {
                            tasks.push(Task::EnterCell);
                        }
                    }
                }
                tasks.insert_at(start, Task::Table(Box::new((table, rows))));
                return Ok(());
            }
            Block::RawBlock(b) => {
                let (format, text) = &**b;
                piece.after = 1;
                piece.final_break = (!x).then_some(0);
                if format.as_str() == if x { "xwiki" } else { "zimwiki" } {
                    self.write(text)?;
                    if x {
                        piece.final_break =
                            Some(usize::from(!text.is_empty() && !text.ends_with('\n')));
                    }
                }
            }
        }
        pieces.push(piece);
        Ok(())
    }

    fn list<'a>(&mut self, list: &List<'a>, depth: usize, tasks: &mut Vec<Task<'a>>) -> Result<()> {
        self.depth(depth)?;
        let x = self.dialect == Dialect::XWiki;
        let marker = match (x, list.ordered) {
            (true, true) => "1",
            (true, false) => "*",
            (false, _) => "\t",
        };
        let prefix: Rc<str> = weavon_data::concat2(&list.prefix, marker).into();
        tasks.push(Task::After(list.after));
        for (index, blocks) in list.items.iter().enumerate().rev() {
            let one_para = matches!(blocks.as_slice(), [Block::Para(_)]);
            let nested_first = matches!(
                blocks.first(),
                Some(Block::BulletList(_) | Block::OrderedList(..))
            );
            let complex_end =
                !x && matches!(blocks.last(), Some(Block::CodeBlock(..) | Block::Table(_)));
            tasks.push(Task::Join);
            tasks.push(Task::ItemEnd(one_para, complex_end));
            self.push_blocks(blocks, depth + 1, !x, Some((&prefix, 2)), tasks);
            tasks.push(Task::Item(
                if x { &prefix } else { &list.prefix }.clone(),
                (!x && list.ordered).then_some(index + 1),
                nested_first,
            ));
            if index > 0 {
                tasks.push(Task::Gap(0));
            }
        }
        Ok(())
    }
}

fn anchor(attr: &Attr) -> String {
    if attr.id.is_empty() {
        String::new()
    } else {
        weavon_data::concat3("{{id name=\"", &attr.id, "\" /}}")
    }
}

fn output_error() -> Error {
    crate::parse_err("Wiki output size limit exceeded")
}
