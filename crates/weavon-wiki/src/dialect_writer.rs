use weavon_ast::slicing::CellExt as _;

mod inlines;
mod tables;

use std::cell::RefCell;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Inline, Pandoc, Text};
use weavon_core::shared::meta_context::meta_to_context;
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
        output_limit: crate::output_limit(context) as usize,
        out: Buffer::default(),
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
                    .capture_blocks(blocks, 0)
                    .map(|(text, _)| literal(text)))
                .map_err(Into::into)
            },
            &mut |inlines| {
                (writer.write_ref().capture_inlines(inlines, 0).map(literal)).map_err(Into::into)
            },
        )?)
    } else {
        None
    };
    let (mut text, piece) = writer.capture_blocks(&doc.blocks, 0)?;
    if let (Some(template), Some(fields)) = (&options.template, fields.as_mut()) {
        fields.insert("body", Val::text(text));
        if options.table_of_contents {
            fields.insert("toc", Val::Bool(true));
        }
        let limit = writer.output_limit;
        let work_limit = limit.saturating_mul(4);
        let output = context.render_template_limited(template, fields, None, work_limit, limit)?;
        (output.map(Into::into).ok_or_else(output_error)).map_err(Into::into)
    } else {
        let final_break = if dialect == Dialect::XWiki {
            piece
                .final_break
                .unwrap_or(1)
                .max(usize::from(text.is_empty()))
        } else {
            piece.final_break.unwrap_or(usize::from(!text.is_empty()))
        };
        writer.output_size(text.len().saturating_add(final_break))?;
        text.extend(std::iter::repeat_n('\n', final_break));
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
}

#[derive(Default)]
struct Buffer {
    text: String,
    trim_start: bool,
}

#[derive(Clone, Copy, Default)]
struct Piece {
    after: usize,
    final_break: Option<usize>,
}

fn list_parts(block: &Block) -> Option<(&[Vec<Block>], bool)> {
    match block {
        Block::BulletList(items) => Some((items, false)),
        Block::OrderedList(b) => Some((&b.1, true)),
        _ => None,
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
        if self.out.trim_start {
            text = text.trim_start();
            self.out.trim_start = text.is_empty();
        }
        self.output_size(self.out.text.len().saturating_add(text.len()))?;
        self.out.text.push_str(text);
        Ok(())
    }

    #[inline(never)]
    fn write_parts(&mut self, parts: &[&str]) -> Result<()> {
        for part in parts {
            self.write(part)?;
        }
        Ok(())
    }

    fn write_newlines(&mut self, count: usize) -> Result<()> {
        if self.out.trim_start {
            return Ok(());
        }
        self.output_size(self.out.text.len().saturating_add(count))?;
        self.out.text.extend(std::iter::repeat_n('\n', count));
        Ok(())
    }

    fn depth(&self, depth: usize) -> Result<()> {
        if depth > self.limit {
            Err(crate::BoxError::from(depth_error()))
        } else {
            Ok(())
        }
    }

    fn capture_blocks(&mut self, blocks: &[Block], depth: usize) -> Result<(String, Piece)> {
        let outer = std::mem::take(&mut self.out);
        let res = self.blocks(blocks, depth);
        let text = std::mem::replace(&mut self.out, outer).text;
        Ok((text, res?))
    }

    fn capture_inlines(&mut self, inlines: &[Inline], depth: usize) -> Result<String> {
        let outer = std::mem::take(&mut self.out);
        let res = self.inlines(inlines, depth);
        let text = std::mem::replace(&mut self.out, outer).text;
        res?;
        Ok(text)
    }

    fn blocks(&mut self, blocks: &[Block], depth: usize) -> Result<Piece> {
        self.depth(depth)?;
        let mut piece = Piece::default();
        self.blocks_seq(blocks, depth, false, None, &mut piece)?;
        Ok(piece)
    }

    fn blocks_seq(
        &mut self,
        blocks: &[Block],
        depth: usize,
        tight: bool,
        lists: Option<(&str, usize)>,
        piece: &mut Piece,
    ) -> Result<()> {
        for (index, block) in blocks.iter().enumerate() {
            let before = match block {
                Block::HorizontalRule => 1,
                Block::CodeBlock(_) => usize::from(self.dialect == Dialect::XWiki),
                _ => 0,
            };
            if index > 0 && !tight {
                self.write_newlines(piece.after.max(1) + before)?;
            } else if index > 0 || before > 0 {
                self.write("\n")?;
            }
            let child = if let Some((prefix, after)) = lists
                && let Some((items, ordered)) = list_parts(block)
            {
                self.list(items, ordered, prefix, after, depth)?
            } else {
                self.block(block, depth)?
            };
            piece.after = child.after;
            piece.final_break = child.final_break;
        }
        Ok(())
    }

    #[inline(never)]
    fn block(&mut self, block: &Block, depth: usize) -> Result<Piece> {
        let x = self.dialect == Dialect::XWiki;
        let next = depth + 1;
        let mut piece = Piece {
            after: 2,
            final_break: None,
        };
        match block {
            Block::Plain(items) => {
                piece.after = 1;
                piece.final_break = (!x).then_some(0);
                self.inlines(items, depth)?;
            }
            Block::Para(items) => self.inlines(items, depth)?,
            Block::LineBlock(lines) => {
                for (index, items) in lines.iter().enumerate() {
                    if index > 0 {
                        self.write(if x { "\\\\" } else { "\n" })?;
                    }
                    self.inlines(items, depth)?;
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
                self.write_parts(&[&marker, " "])?;
                self.inlines(items, depth)?;
                self.write_parts(&[" ", &id, &marker])?;
            }
            Block::HorizontalRule => self.write("----")?,
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                let lang = attr
                    .classes
                    .iter()
                    .find(|class| !matches!(class.as_str(), "numberLines" | "number-lines"));
                if x {
                    self.write("{{code")?;
                    if let Some(lang) = lang {
                        self.write_parts(&[" language=\"", lang, "\""])?;
                    }
                    self.write_parts(&["}}\n", code, "\n{{/code}}"])?;
                } else if let Some(lang) = lang {
                    let lang = if lang == "bash" { "sh" } else { lang };
                    self.write_parts(&[
                        "{{{code: lang=\"",
                        lang,
                        "\" linenumbers=\"True\"\n",
                        code,
                        "\n}}}",
                    ])?;
                } else {
                    self.write_parts(&["'''\n", code, "\n'''"])?;
                }
            }
            Block::BlockQuote(blocks) => {
                let (body, inner) = self.capture_blocks(blocks, next)?;
                let text = self.quote(&body, inner.after)?;
                self.write(&text)?;
                return Ok(Piece {
                    after: if x { 1 } else { 2 },
                    final_break: None,
                });
            }
            Block::Div(b) => {
                let (attr, blocks) = &**b;
                if x {
                    self.write(&anchor(attr))?;
                    return self.blocks(blocks, next);
                }
                let mut inner = self.blocks(blocks, next)?;
                let final_break = inner.after.max(1);
                inner.final_break = Some(final_break);
                inner.after = final_break + 1;
                return Ok(inner);
            }
            Block::Figure(b) => {
                let (attr, caption, blocks) = &**b;
                if x {
                    self.write("(((\n")?;
                    self.write(&anchor(attr))?;
                }
                let mut body = self.blocks(blocks, next)?;
                let (caption, cap_piece) = self.capture_blocks(&caption.long, next)?;
                if x {
                    self.write(if body.after > 1 { "\n\n)))" } else { "\n)))" })?;
                    return Ok(Piece {
                        after: 1,
                        final_break: None,
                    });
                }
                let mut after = cap_piece.after;
                if caption.is_empty() {
                    after = body.after;
                } else {
                    self.write_newlines(body.after.max(1))?;
                    self.write(&caption)?;
                    after += 1;
                }
                body.final_break = Some(after);
                body.after = after + 1;
                return Ok(body);
            }
            Block::BulletList(items) => return self.list(items, false, "", 2, depth),
            Block::OrderedList(b) => return self.list(&b.1, true, "", 2, depth),
            Block::DefinitionList(items) => {
                let loose = items.iter().any(|(_, defs)| {
                    defs.iter()
                        .flatten()
                        .any(|block| matches!(block, Block::Para(_)))
                });
                piece.after = 0;
                for (index, (term, defs)) in items.iter().enumerate() {
                    if index > 0 {
                        self.write_newlines(piece.after.max(1))?;
                    }
                    let mut term_piece = Piece {
                        after: 1,
                        final_break: None,
                    };
                    self.write(if x { "; " } else { "* **" })?;
                    self.inlines(term, next)?;
                    if !x {
                        self.write("** ")?;
                    }
                    for (def_index, blocks) in defs.iter().enumerate() {
                        self.write(match def_index {
                            1.. if x && term_piece.after > 1 => "\n\n: ",
                            _ if x => "\n: ",
                            1.. if loose => "\n",
                            _ => "",
                        })?;
                        let mut def_piece = Piece::default();
                        self.blocks_seq(
                            blocks,
                            next,
                            false,
                            x.then_some((";", 1)),
                            &mut def_piece,
                        )?;
                        term_piece.after = def_piece.after;
                        term_piece.final_break = def_piece.final_break;
                    }
                    term_piece.final_break = None;
                    if !x {
                        term_piece.after = term_piece.after.max(if loose { 2 } else { 1 });
                    }
                    piece.after = term_piece.after;
                    piece.final_break = term_piece.final_break;
                }
                if x {
                    piece.after += 1;
                } else {
                    piece.after = piece.after.max(if loose { 2 } else { 1 });
                    piece.final_break = Some(usize::from(loose));
                }
            }
            Block::Table(table) => {
                let rows = table_rows(table);
                let mut cells = Vec::new();
                for (row, _) in &rows {
                    for cell in &row.cells {
                        if !x {
                            self.table_depth += 1;
                        }
                        let res = self.capture_blocks(&cell.content, next);
                        if !x {
                            self.table_depth -= 1;
                        }
                        let (text, cell_piece) = res?;
                        cells.push((text, cell_piece.after));
                    }
                }
                let (caption, _) = self.capture_blocks(&table.caption.long, next)?;
                let text = self.table(table, rows, &mut cells.into_iter(), caption)?;
                self.write(&text)?;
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
        Ok(piece)
    }

    fn list(
        &mut self,
        items: &[Vec<Block>],
        ordered: bool,
        prefix: &str,
        after: usize,
        depth: usize,
    ) -> Result<Piece> {
        self.depth(depth)?;
        let x = self.dialect == Dialect::XWiki;
        let marker = match (x, ordered) {
            (true, true) => "1",
            (true, false) => "*",
            (false, _) => "\t",
        };
        let next_prefix = weavon_data::concat2(prefix, marker);
        let mut piece = Piece::default();
        for (index, blocks) in items.iter().enumerate() {
            if index > 0 {
                self.write_newlines(piece.after.max(1))?;
            }
            let one_para = matches!(blocks.as_slice(), [Block::Para(_)]);
            let nested_first = matches!(
                blocks.first(),
                Some(Block::BulletList(_) | Block::OrderedList(..))
            );
            let complex_end =
                !x && matches!(blocks.last(), Some(Block::CodeBlock(..) | Block::Table(_)));
            self.write(if x { &next_prefix } else { prefix })?;
            if !x && ordered {
                self.write(&weavon_data::wrap_u64("", (index + 1) as u64, ". "))?;
            } else {
                self.write(if x { ". " } else { "* " })?;
            }
            if nested_first {
                self.write("\n")?;
            }
            self.out.trim_start = x;
            let start = self.out.text.len();
            let mut item_piece = Piece::default();
            self.blocks_seq(
                blocks,
                depth + 1,
                !x,
                Some((&next_prefix, 2)),
                &mut item_piece,
            )?;
            if x {
                let text = self.out.text.get(start..).unwrap_or_default();
                let end = start + text.trim_end().len();
                self.out.text.truncate(end);
                self.out.trim_start = false;
            }
            let breaks = if complex_end { 2 } else { 1 };
            piece.final_break = Some(breaks);
            piece.after = if complex_end {
                breaks
            } else {
                usize::from(one_para && x)
            };
        }
        piece.after = after;
        Ok(piece)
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
