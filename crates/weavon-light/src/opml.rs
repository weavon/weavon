use std::cell::RefCell;

use crate::CrateResult as Result;
use weavon_archive::xml::{self, XmlBudget, XmlError, XmlNode, XmlOptions, XmlParseError, XmlPos};
use weavon_ast::SortCold as _;
use weavon_ast::slicing::CellExt as _;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Target};
use weavon_core::shared::blocks_into_inlines;
use weavon_core::shared::xml_scan::{Attributes, Kind, Scanner, split_name};
use weavon_core::shared::{meta_context, stringify_meta};
use weavon_core::{Context, Error, Reader, ReaderOptions, Sources, WriterOptions};
use weavon_layout::literal;
use weavon_templates::Val;

use crate::{check_depth, document_budget, expansion_budget, inline};

pub(crate) fn read(input: &str, options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let mut xml_budget = XmlBudget::for_document(context);
    let budget = expansion_budget(input.len(), context.limits.max_input_size);
    xml_budget.limits.max_entity_bytes = xml_budget.limits.max_entity_bytes.min(budget);
    xml_budget.limits.max_dom_bytes = xml_budget.limits.max_dom_bytes.min(budget);
    let fragment = xml_budget
        .parse_fragment(input, XmlOptions::default())
        .map_err(xml_error)?;
    if !has_plain_tags(input) {
        check_tags(input)?;
    }
    let mut meta = Meta::default();
    for (field, value) in [
        ("date", MetaValue::MetaInlines(Vec::new())),
        ("author", MetaValue::MetaList(Vec::new())),
        ("title", MetaValue::MetaInlines(Vec::new())),
    ] {
        meta.insert(field, value);
    }

    let Some(Reader::Text(markdown)) = weavon_markdown::reader("markdown") else {
        return Err(crate::BoxError::from(Error::UnknownReader(
            weavon_core::shared::text_from("markdown"),
        )));
    };
    let Some(Reader::Text(html)) = weavon_html_reader::reader("html") else {
        return Err(crate::BoxError::from(Error::UnknownReader(
            weavon_core::shared::text_from("html"),
        )));
    };
    let mut options = options.clone();
    options.standalone = false;
    let mut blocks = Vec::new();
    let mut remaining = budget;
    let mut stack: Vec<_> = fragment.nodes.iter().rev().map(|node| (node, 0)).collect();
    while let Some((node, mut depth)) = stack.pop() {
        context.check_deadline()?;
        let XmlNode::Element(element) = node else {
            continue;
        };
        let field = weavon_ast::match_name! { element.name.local.as_str(),
            "title" => Some("title"),
            "dateModified" => Some("date"),
            "ownerName" => Some("author"),
            _ => None,
        };
        if let Some(field) = field {
            let mut value = MetaValue::MetaInlines(metadata_text(&element.text()));
            if field == "author" {
                value = MetaValue::MetaList(vec![value]);
            }
            meta.insert(field, value);
            continue;
        }
        if element.name.local == "outline" {
            depth += 1;
            check_depth(depth, context.limits.max_nesting_depth)?;
            let text = element.attr_unqualified("text").unwrap_or("");
            let note = element.attr_unqualified("_note").unwrap_or("");
            remaining = remaining
                .checked_sub(text.len().saturating_add(note.len()))
                .ok_or_else(|| crate::app_err("The outline attributes are too large."))?;
            let mut xs = if is_plain_label(text) {
                inline::words(text)
            } else {
                let blocks = read_attribute(&*html, text, &options, depth, context)?;
                let mut xs = blocks_into_inlines(blocks, context.limits.max_nesting_depth)
                    .ok_or_else(|| crate::app_err("The outline label is nested too deeply."))?;
                if !text.ends_with(char::is_whitespace) {
                    drop_final_break(&mut xs);
                }
                xs
            };
            if element
                .attr_unqualified("type")
                .is_some_and(|kind| kind.eq_ignore_ascii_case("link"))
            {
                xs = vec![Inline::link(
                    Attr::default(),
                    xs,
                    Target::new(element.attr_unqualified("url").unwrap_or(""), ""),
                )];
            }
            blocks.push(Block::header(
                i64::try_from(depth).unwrap_or(i64::MAX),
                Attr::default(),
                xs,
            ));
            if !note.trim().is_empty() {
                blocks.extend(read_attribute(&*markdown, note, &options, depth, context)?);
            }
        }
        stack.extend(element.children.iter().rev().map(|child| (child, depth)));
    }
    Ok(Pandoc { meta, blocks })
}

fn xml_error(error: XmlParseError) -> Error {
    error.native_refusal("OPML").unwrap_or_else(|| Error::Xml {
        file: Default::default(),
        message: error.format_pandoc(),
    })
}

/// Whether each tag has only simple names and no `<` in a value, so that
/// [`check_tags`] refuses no tag. Other markup gives `false`.
fn has_plain_tags(input: &str) -> bool {
    let name_end = |text: &str| {
        text.bytes()
            .position(|byte| !(byte.is_ascii_alphanumeric() || b"_-.".contains(&byte)))
            .filter(|&end| end > 0)
    };
    let mut rest = input;
    while let Some((_, tag)) = rest.split_once('<') {
        rest = tag;
        if tag.starts_with('/') {
            continue;
        }
        if tag.starts_with('?') {
            let Some((_, after)) = tag.split_once("?>") else {
                return false;
            };
            rest = after;
            continue;
        }
        let Some(attributes) = name_end(tag).and_then(|end| tag.get(end..)) else {
            return false;
        };
        rest = attributes.trim_ascii_start();
        while !rest.starts_with(['>', '/']) {
            let Some(value) = name_end(rest)
                .and_then(|end| rest.get(end..))
                .and_then(|text| text.strip_prefix("=\""))
                .and_then(|text| text.split_once('"'))
                .filter(|(value, _)| !value.contains('<'))
            else {
                return false;
            };
            rest = value.1.trim_ascii_start();
        }
    }
    true
}

/// Refuses the tags that [`XmlBudget::parse_fragment`] accepts and Pandoc does
/// not accept.
fn check_tags(input: &str) -> Result<()> {
    let mut scanner = Scanner::new(input.as_bytes());
    let mut start = 0;
    while let Ok(token) = scanner.read()
        && token.kind != Kind::Eof
    {
        let end = scanner.position();
        if matches!(token.kind, Kind::Start | Kind::Empty)
            && let Some(detail) = tag_error(input.at(token.body))
        {
            let error = XmlError::Syntax {
                start: XmlPos::at(input, start),
                end: XmlPos::at(input, end),
                detail: detail.into(),
            };
            return Err(xml_error(error.into()).into());
        }
        start = end;
    }
    Ok(())
}

fn tag_error(tag: &str) -> Option<&'static str> {
    if tag.contains('<') {
        return Some("unescaped '<' in attribute");
    }
    let (mut name, _) = split_name(tag);
    let mut attributes = Attributes::new(tag, name.len());
    loop {
        if name.contains(['"', '\'', '#', '&', '/', ';', '=', '?', '[', ']'])
            || name.split(':').nth(2).is_some()
        {
            return Some("invalid name in tag");
        }
        name = attributes.read().ok()??.name;
    }
}

fn metadata_text(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for word in text
        .split(inline::markup_space)
        .filter(|word| !word.is_empty())
    {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(weavon_core::shared::text_from(word)));
    }
    if text.starts_with(inline::markup_space) {
        out.insert_at(0, Inline::Space);
    }
    if text.ends_with(inline::markup_space) && !matches!(out.last(), Some(Inline::Space)) {
        out.push(Inline::Space);
    }
    out
}

/// Reads one attribute of an outline at `depth` as a document.
fn read_attribute(
    reader: &dyn weavon_core::TextReader,
    text: &str,
    options: &ReaderOptions,
    depth: usize,
    context: &mut Context,
) -> Result<Vec<Block>> {
    let limits = context.limits;
    context.limits.max_nesting_depth = limits.max_nesting_depth.saturating_sub(depth);
    let parsed = reader.read(&Sources::from_text(text), options, context);
    context.limits = limits;
    Ok(parsed?.blocks)
}

/// Removes the break for the newline that the HTML reader adds to its input.
/// It is in the result only when the label does not close an element.
fn drop_final_break(mut xs: &mut Vec<Inline>) {
    while !matches!(xs.last(), Some(Inline::SoftBreak)) {
        let Some(inner) = xs.last_mut().and_then(inline::children) else {
            return;
        };
        xs = inner;
    }
    xs.pop();
}

/// Whether HTML gives only the words of `text`, with each reader extension.
fn is_plain_label(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b' '..=b'~') && !b"&<>\"'$\\".contains(&byte))
        && !text.contains("--")
        && !text.contains("...")
}

pub(crate) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<weavon_ast::Text> {
    let budget = document_budget(doc, context)?;
    let mut output = String::new();
    let mut stack = Vec::new();
    let mut blocks = doc.blocks.iter().collect::<Vec<_>>();
    let mut heading_divs = Vec::new();
    let mut scan = vec![(None, &doc.blocks[..])];
    let mut parents: Vec<(Option<usize>, usize, bool)> = Vec::new();
    while let Some((parent, children)) = scan.pop() {
        for block in children {
            match block {
                Block::Div(b) => {
                    let (_, contents) = &**b;
                    let id = parents.len();
                    parents.push((parent, std::ptr::from_ref(block) as usize, false));
                    scan.push((Some(id), contents));
                }
                Block::Header(..) => {
                    let mut current = parent;
                    while let Some(index) = current {
                        let (parent, ptr, seen) = parents.at_mut(index);
                        if *seen {
                            break;
                        }
                        *seen = true;
                        heading_divs.push(*ptr);
                        current = *parent;
                    }
                }
                _ => {}
            }
        }
    }
    heading_divs.sort_cold();
    blocks.reverse();
    let mut label_options = options.clone();
    label_options.template = None;
    label_options.wrap_text = weavon_core::WrapOption::WrapNone;
    let mut note_options = label_options.clone();
    note_options.wrap_text = options.wrap_text;
    note_options.extensions = weavon_core::default_extensions("markdown");
    note_options.table_of_contents = false;
    let options_of = [&label_options, &note_options];
    let mut heading = None;
    let mut note = Vec::new();
    while let Some(block) = blocks.pop() {
        match block {
            Block::Div(b)
                if heading_divs
                    .binary_search(&(std::ptr::from_ref(block) as usize))
                    .is_ok() =>
            {
                let (_, children) = &**b;
                blocks.extend(children.iter().rev())
            }
            Block::Header(b) => {
                let (level, _, xs) = &**b;
                if let Some(label) = heading.take() {
                    open_outline(
                        &mut output,
                        stack.len() - 1,
                        label,
                        std::mem::take(&mut note),
                        options_of,
                        context,
                    )?;
                }
                while stack.last().is_some_and(|previous| previous >= level) {
                    stack.pop();
                    close_outline(&mut output, stack.len());
                }
                check_depth(stack.len() + 1, context.limits.max_nesting_depth)?;
                stack.push(*level);
                heading = Some(xs);
            }
            _ if heading.is_some() => note.push(block),
            _ => {}
        }
        if output.len() > budget {
            return Err(crate::BoxError::from(crate::app_err(
                "The outline output is too large.",
            )));
        }
    }
    if let Some(label) = heading {
        open_outline(
            &mut output,
            stack.len() - 1,
            label,
            note,
            options_of,
            context,
        )?;
    }
    while stack.pop().is_some() {
        close_outline(&mut output, stack.len());
    }
    if output.len() > budget {
        return Err(crate::BoxError::from(crate::app_err(
            "The outline output is too large.",
        )));
    }
    output.pop();
    let Some(template) = &options.template else {
        return Ok(weavon_core::shared::text_owned(output));
    };
    let Some(markdown) = weavon_markdown_writer::writer("markdown") else {
        return Err(crate::BoxError::from(Error::UnknownWriter(
            weavon_core::shared::text_from("markdown"),
        )));
    };
    let max_depth = context.limits.max_nesting_depth;
    let shared = RefCell::new(&mut *context);
    let render_meta = |blocks: Vec<Block>| -> weavon_core::Result<weavon_layout::Doc> {
        let doc = Pandoc {
            meta: Meta::default(),
            blocks,
        };
        let bytes = markdown
            .write(&doc, &note_options, &mut shared.write_ref())?
            .into_bytes();
        let text = String::from_utf8(bytes)
            .map_err(|_| crate::app_err("The metadata is not valid UTF-8."))?;
        let trimmed = text.trim_end_matches('\n');
        let mut escaped = String::with_capacity(trimmed.len());
        xml::escape_xml_text_quot(trimmed, &mut escaped);
        Ok(literal(escaped))
    };
    let mut vars = meta_context::meta_to_context(
        &doc.meta,
        &options.variables,
        max_depth,
        &mut |blocks| render_meta(blocks.to_vec()),
        &mut |xs| render_meta(vec![Block::Plain(xs.to_vec())]),
    )?;
    if options.variables.get("date").is_none() {
        let date = doc
            .meta
            .get("date")
            .and_then(|date| meta_context::normalize_date(&stringify_meta(date)))
            .and_then(|date| opml_date(&date))
            .unwrap_or_default();
        vars.insert("date", Val::text(date));
    }
    crate::write::render_template(context, template, &mut vars, output, budget)?
        .map(weavon_ast::Text::from)
        .ok_or_else(|| crate::app_err("The outline output is too large.").into())
}

fn open_outline(
    output: &mut String,
    depth: usize,
    label: &[Inline],
    note: Vec<&Block>,
    [label_options, note_options]: [&WriterOptions; 2],
    context: &mut Context,
) -> Result<()> {
    indent(output, depth);
    output.push_str("<outline text=\"");
    if !push_plain_label(output, label) {
        let plain = Block::Plain(label.to_vec());
        let label = weavon_html::render_blocks(&[plain], label_options, context)?;
        push_attribute(output, label.trim());
    }
    output.push('"');
    if !note.is_empty() {
        let Some(markdown) = weavon_markdown_writer::writer("markdown") else {
            return Err(crate::BoxError::from(Error::UnknownWriter(
                weavon_core::shared::text_from("markdown"),
            )));
        };
        let doc = Pandoc {
            meta: Meta::default(),
            blocks: note.into_iter().cloned().collect(),
        };
        let note = String::from_utf8(markdown.write(&doc, note_options, context)?.into_bytes())
            .map_err(|_| crate::app_err("The note is not valid UTF-8."))?;
        if !note.trim().is_empty() {
            output.push_str(" _note=\"");
            push_attribute(output, note.trim_matches('\n'));
            output.push('"');
        }
    }
    output.push_str(">\n");
    Ok(())
}

/// Writes a label of words that HTML writes as they are. Returns `false` and
/// writes nothing for a label with other content.
fn push_plain_label(output: &mut String, label: &[Inline]) -> bool {
    let start = output.len();
    let plain = label.iter().all(|x| match x {
        Inline::Str(text) => {
            output.push_str(text);
            text.bytes()
                .all(|byte| matches!(byte, b'!'..=b'~') && !b"&<>\"'".contains(&byte))
        }
        Inline::Space => {
            if output.len() > start {
                output.push(' ');
            }
            true
        }
        _ => false,
    });
    let end = if plain {
        output.trim_ascii_end().len().max(start)
    } else {
        start
    };
    output.truncate_at(end);
    plain
}

fn push_attribute(output: &mut String, value: &str) {
    let mut rest = value;
    while let Some(at) = rest
        .bytes()
        .position(|byte| !matches!(byte, b' '..=b'~') || b"&<>\"".contains(&byte))
    {
        output.push_str(rest.at(..at));
        let end = at + rest.at(at..).chars().next().map_or(1, char::len_utf8);
        match rest.at(at..end) {
            "\n" => output.push_str("&#10;"),
            text => xml::escape_xml_attr(text, output),
        }
        rest = rest.at(end..);
    }
    output.push_str(rest);
}

fn indent(output: &mut String, depth: usize) {
    output.extend(std::iter::repeat_n(' ', depth.saturating_mul(2)));
}

fn close_outline(output: &mut String, depth: usize) {
    indent(output, depth);
    output.push_str("</outline>\n");
}

fn opml_date(date: &str) -> Option<String> {
    let mut parts = date.split('-');
    let year = weavon_data::parse_i64(parts.next()?)?;
    let month = weavon_data::parse_usize(parts.next()?)?;
    let day = weavon_data::parse_i64(parts.next()?)?;
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let offset = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let index = month.checked_sub(1)?;
    let adjusted = year - i64::from(month < 3);
    let weekday =
        (adjusted + adjusted / 4 - adjusted / 100 + adjusted / 400 + offset.get(index)? + day)
            .rem_euclid(7);
    let weekdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let day = zero_pad(day, 2);
    let year = zero_pad(year, 4);
    Some(weavon_data::concat_slices(&[
        weekdays.get(weekday as usize)?,
        ", ",
        &day,
        " ",
        months.get(index)?,
        " ",
        &year,
        " 00:00:00 UTC",
    ]))
}

fn zero_pad(value: i64, width: usize) -> String {
    let raw = weavon_data::i64_str(value);
    let pad = width.saturating_sub(raw.len());
    if pad == 0 {
        return raw;
    }
    if let Some(digits) = raw.strip_prefix('-') {
        weavon_data::concat3("-", &"0".repeat(pad), digits)
    } else {
        weavon_data::concat2(&"0".repeat(pad), &raw)
    }
}
