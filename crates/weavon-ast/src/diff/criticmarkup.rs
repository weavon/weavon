use super::{DELETION_CLASS, INSERTION_CLASS};
use crate::{Alignment, Attr, Block, Inline, Pandoc, QuoteType, Row, Table};

/// Writes a diff document as plain text with CriticMarkup marks.
///
/// An insertion is `{++text++}`, a deletion is `{--text--}`, and a deletion
/// directly before an insertion is `{~~old~>new~~}`. The text form of the
/// blocks is simple: `#` before a heading, `- ` or `1. ` before a list item,
/// `> ` before a quoted line, code in a fence and a pipe table (`| a | b |`
/// rows, with the separator row after the header).
/// Use the result to inspect or test a diff. It is not the output of a
/// Markdown writer.
pub fn render_criticmarkup_diff(diff: &Pandoc) -> String {
    blocks_text(&diff.blocks)
}

fn change_class(attr: &Attr) -> Option<bool> {
    if attr.has_class(INSERTION_CLASS) {
        Some(true)
    } else if attr.has_class(DELETION_CLASS) {
        Some(false)
    } else {
        None
    }
}

/// The text before and after an insertion or a deletion.
fn change_marks(added: bool) -> (&'static str, &'static str) {
    if added {
        ("{++", "++}")
    } else {
        ("{--", "--}")
    }
}

fn blocks_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    write_blocks(blocks, ("", ""), &mut out);
    out
}

/// Writes the blocks with an empty line between them, and each block between
/// the two marks.
fn write_blocks(blocks: &[Block], (open, close): (&str, &str), out: &mut String) {
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            out.push_str("\n\n");
        }
        out.push_str(open);
        write_block(block, out);
        out.push_str(close);
    }
}

/// Writes the blocks with `first` before the first line and `rest` before
/// each other line.
fn write_prefixed(blocks: &[Block], first: &str, rest: &str, out: &mut String) {
    for (index, line) in blocks_text(blocks).split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let prefix = if index == 0 { first } else { rest };
        out.push_str(if line.is_empty() {
            prefix.trim_end()
        } else {
            prefix
        });
        out.push_str(line);
    }
}

fn write_block(block: &Block, out: &mut String) {
    match block {
        Block::Plain(inlines) | Block::Para(inlines) => write_inlines(inlines, out),
        Block::Header(b) => {
            out.push_str(&"#".repeat(usize::try_from(b.0).unwrap_or(1).max(1)));
            out.push(' ');
            write_inlines(&b.2, out);
        }
        Block::LineBlock(lines) => {
            for (index, line) in lines.iter().enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                write_inlines(line, out);
            }
        }
        Block::CodeBlock(b) => {
            out.push_str("```\n");
            out.push_str(&b.1);
            out.push_str("\n```");
        }
        Block::RawBlock(b) => out.push_str(&b.1),
        Block::BlockQuote(blocks) => write_prefixed(blocks, "> ", "> ", out),
        Block::BulletList(items) => {
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                write_prefixed(item, "- ", "  ", out);
            }
        }
        Block::OrderedList(b) => {
            for (index, (item, number)) in b.1.iter().zip(b.0.start..).enumerate() {
                if index > 0 {
                    out.push('\n');
                }
                let first = crate::join_text!(number, ". ");
                write_prefixed(item, &first, &" ".repeat(first.len()), out);
            }
        }
        Block::DefinitionList(items) => {
            for (index, (term, definitions)) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str("\n\n");
                }
                write_inlines(term, out);
                for definition in definitions {
                    out.push('\n');
                    write_prefixed(definition, ": ", "  ", out);
                }
            }
        }
        Block::HorizontalRule => out.push_str("---"),
        Block::Table(table) => write_table(table, out),
        Block::Figure(b) => write_blocks(&b.2, ("", ""), out),
        Block::Div(b) => {
            let marks = change_class(&b.0).map_or(("", ""), change_marks);
            write_blocks(&b.1, marks, out);
        }
    }
}

fn write_row(row: &Row, out: &mut String) {
    out.push_str("| ");
    for (index, cell) in row.cells.iter().enumerate() {
        if index > 0 {
            out.push_str(" | ");
        }
        let text = blocks_text(&cell.content).replace("\n\n", " ");
        out.push_str(&text.replace('\n', " "));
    }
    out.push_str(" |");
}

fn write_table(table: &Table, out: &mut String) {
    let body_rows = table
        .bodies
        .iter()
        .flat_map(|body| body.head.iter().chain(&body.body))
        .chain(&table.foot.rows);
    let mut columns = table.col_specs.len().max(1);
    for row in table.head.rows.iter().chain(body_rows.clone()) {
        columns = columns.max(row.cells.len());
    }
    // A pipe table needs a header row and a separator row. A table without
    // a header gets an empty header row.
    if table.head.rows.is_empty() {
        out.push('|');
        out.push_str(&"   |".repeat(columns));
        out.push('\n');
    }
    for row in &table.head.rows {
        write_row(row, out);
        out.push('\n');
    }
    out.push('|');
    for index in 0..columns {
        out.push_str(match table.col_specs.get(index).map(|spec| &spec.align) {
            Some(Alignment::AlignLeft) => ":---|",
            Some(Alignment::AlignRight) => "---:|",
            Some(Alignment::AlignCenter) => ":---:|",
            _ => "---|",
        });
    }
    for row in body_rows {
        out.push('\n');
        write_row(row, out);
    }
    if !table.caption.long.is_empty() {
        out.push_str("\n\n: ");
        out.push_str(&blocks_text(&table.caption.long).replace('\n', " "));
    }
}

fn write_inlines(inlines: &[Inline], out: &mut String) {
    let mut inlines = inlines.iter().peekable();
    while let Some(inline) = inlines.next() {
        if let Inline::Span(b) = inline
            && change_class(&b.0) == Some(false)
            && let Some(Inline::Span(next)) = inlines.peek()
            && change_class(&next.0) == Some(true)
        {
            inlines.next();
            out.push_str("{~~");
            write_inlines(&b.1, out);
            out.push_str("~>");
            write_inlines(&next.1, out);
            out.push_str("~~}");
        } else {
            write_inline(inline, out);
        }
    }
}

fn write_inline(inline: &Inline, out: &mut String) {
    let (open, content, close): (&str, &[Inline], &str) = match inline {
        Inline::Str(text) => return out.push_str(text),
        Inline::Space | Inline::SoftBreak => return out.push(' '),
        Inline::LineBreak => return out.push('\n'),
        Inline::RawInline(b) => return out.push_str(&b.1),
        Inline::Code(b) => return write_joined(&["`", &b.1, "`"], out),
        Inline::Math(_, text) => return write_joined(&["$", text, "$"], out),
        Inline::Note(blocks) => {
            out.push_str("^[");
            write_blocks(blocks, ("", ""), out);
            return out.push(']');
        }
        Inline::Link(b) | Inline::Image(b) => {
            let image = matches!(inline, Inline::Image(_));
            out.push_str(if image { "![" } else { "[" });
            write_inlines(&b.1, out);
            return write_joined(&["](", &b.2.url, ")"], out);
        }
        Inline::Emph(content) => ("_", content, "_"),
        Inline::Strong(content) => ("**", content, "**"),
        Inline::Strikeout(content) => ("~~", content, "~~"),
        Inline::Superscript(content) => ("^", content, "^"),
        Inline::Subscript(content) => ("~", content, "~"),
        Inline::Underline(content) | Inline::SmallCaps(content) => ("", content, ""),
        Inline::Cite(b) => ("", &b.1, ""),
        Inline::Quoted(QuoteType::DoubleQuote, content) => ("\"", content, "\""),
        Inline::Quoted(QuoteType::SingleQuote, content) => ("'", content, "'"),
        Inline::Span(b) => {
            let (open, close) = change_class(&b.0).map_or(("", ""), change_marks);
            (open, &b.1, close)
        }
    };
    out.push_str(open);
    write_inlines(content, out);
    out.push_str(close);
}

fn write_joined(parts: &[&str], out: &mut String) {
    for part in parts {
        out.push_str(part);
    }
}
