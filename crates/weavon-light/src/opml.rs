use std::cell::RefCell;

use crate::CrateResult as Result;
use weavon_archive::xml::{
    self, QName, XmlBudget, XmlElement, XmlError, XmlNode, XmlOptions, XmlParseError, XmlPos,
};
use weavon_ast::SortCold as _;
use weavon_ast::slicing::CellExt as _;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Target};
use weavon_core::shared::IntoText as _;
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
    let mut note_options = options.clone();
    note_options.standalone = false;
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
            let smart = options.extensions.contains(weavon_core::Extension::Smart);
            let max_depth = xml_budget.limits.max_depth.saturating_sub(depth);
            // XML refuses some characters that start with the byte 0xEF.
            let mut xs = if text
                .bytes()
                .any(|byte| byte < b' ' || matches!(byte, b'<' | b'>' | b'&' | 0xef))
            {
                let mut label_budget = xml_budget.clone();
                label_budget.limits.max_depth = max_depth;
                read_label(text, &label_budget, smart)?
            } else {
                let text = XmlNode::Text(weavon_core::shared::text_from(text));
                let mut xs = label_nodes(&[text], 0, max_depth, smart)?;
                trim_label(&mut xs);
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
                let original = context.limits;
                context.limits.max_nesting_depth = original.max_nesting_depth.saturating_sub(depth);
                let parsed = markdown.read(&Sources::from_text(note), &note_options, context);
                context.limits = original;
                blocks.extend(parsed?.blocks);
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

fn read_label(text: &str, budget: &XmlBudget, smart: bool) -> Result<Vec<Inline>> {
    let normalized = close_void_tags(text);
    let parsed = budget.parse_fragment(
        &normalized,
        XmlOptions {
            html_entities: true,
            ..Default::default()
        },
    );
    let mut xs = match parsed {
        Ok(fragment) => label_nodes(&fragment.nodes, 0, budget.limits.max_depth, smart)?,
        Err(XmlParseError::Xml(XmlError::Depth(_))) => {
            return Err(crate::BoxError::from(crate::app_err(
                "The outline label is nested too deeply.",
            )));
        }
        Err(
            XmlParseError::Xml(XmlError::Syntax { .. } | XmlError::UnknownEntity { .. })
            | XmlParseError::ExternalEntity { .. },
        ) => {
            let trimmed = text.trim();
            if let Some((tag, closing, token)) = label_tag(trimmed)
                && token == trimmed
                && !weavon_ast::is_name!(tag, "html" | "head" | "body")
                && (closing || !matches!(tag, "div" | "p"))
            {
                vec![Inline::raw_inline(
                    weavon_ast::Format::new("html"),
                    weavon_core::shared::text_from(token),
                )]
            } else {
                label_nodes(
                    &recover_label(text, budget)?,
                    0,
                    budget.limits.max_depth,
                    smart,
                )?
            }
        }
        Err(error) => return Err(crate::BoxError::from(Error::App(error.format_pandoc()))),
    };
    trim_label(&mut xs);
    for tag in ["meta", "link"] {
        let closing = weavon_data::concat3("</", tag, ">");
        let text = text.trim_end();
        let self_closing = text.ends_with("/>")
            && text
                .strip_prefix('<')
                .is_some_and(|text| text.starts_with(tag));
        if text.ends_with(&closing) || self_closing {
            xs.push(Inline::raw_inline(
                weavon_ast::Format::new("html"),
                weavon_core::shared::text_from(closing.as_str()),
            ));
        }
    }
    Ok(xs)
}

fn trim_label(xs: &mut Vec<Inline>) {
    let space = |x: &Inline| matches!(x, Inline::Space | Inline::LineBreak);
    while xs.last().is_some_and(space) {
        xs.pop();
    }
    let start = xs.iter().take_while(|x| space(x)).count();
    xs.drain(..start);
}

fn close_void_tags(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(weavon_core::shared::str_to(rest, start + 1));
        rest = weavon_core::shared::str_from(rest, start + 1);
        let name_end = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        if weavon_ast::is_name!(
            weavon_core::shared::str_to(rest, name_end)
                .to_ascii_lowercase()
                .as_str(),
            "meta" | "link" | "br" | "hr" | "img" | "input"
        ) && let Some(end) = rest.find(['<', '>'])
            && rest.as_bytes().get(end).copied().unwrap_or(0) == b'>'
        {
            let tag = weavon_core::shared::str_to(rest, end);
            out.push_str(tag);
            if !tag.trim_end().ends_with('/') {
                out.push('/');
            }
            out.push('>');
            rest = weavon_core::shared::str_from(rest, end + 1);
        }
    }
    out.push_str(rest);
    out
}

fn recover_label(mut text: &str, budget: &XmlBudget) -> Result<Vec<XmlNode>> {
    let options = XmlOptions {
        html_entities: true,
        ..Default::default()
    };
    let mut root = Vec::new();
    let mut open: Vec<XmlElement> = Vec::new();
    let mut nodes_left = budget.nodes_left();
    while !text.is_empty() {
        nodes_left = nodes_left
            .checked_sub(1)
            .ok_or_else(|| crate::app_err("The outline label has too many nodes."))?;
        if let Some((tag, closing, token)) = label_tag(text) {
            text = weavon_core::shared::str_from(text, token.len());
            let tag = tag.to_ascii_lowercase();
            if closing
                && let Some(index) = open
                    .iter()
                    .rposition(|node| node.name.local.eq_ignore_ascii_case(&tag))
            {
                while open.len() > index {
                    finish_label_tag(&mut open, &mut root);
                }
                continue;
            }
            let content = open
                .last_mut()
                .map_or(&mut root, |element| &mut element.children);
            let known =
                weavon_data::cold::contains_line(weavon_data::cold::OPML_HTML_TAGS, tag.as_str());
            if !closing && known {
                let element = XmlElement {
                    name: QName {
                        ns: None,
                        prefix: None,
                        local: weavon_core::shared::text_from(tag.as_str()),
                    },
                    attrs: Vec::new(),
                    ns_decls: Vec::new(),
                    children: Vec::new(),
                };
                let start = token.trim_end_matches('>').trim_end_matches('/');
                let element = budget
                    .parse_fragment(&weavon_data::concat2(start, "/>"), options)
                    .ok()
                    .and_then(|fragment| fragment.nodes.into_iter().next())
                    .and_then(|node| match node {
                        XmlNode::Element(node) => Some(node),
                        XmlNode::Text(_) => None,
                    })
                    .unwrap_or(element);
                if token.ends_with("/>") || weavon_ast::is_name!(tag.as_str(), "br" | "img" | "hr")
                {
                    content.push(XmlNode::Element(element));
                } else {
                    check_depth(open.len() + 1, budget.limits.max_depth)?;
                    open.push(element);
                }
            } else if !weavon_ast::is_name!(tag.as_str(), "html" | "head" | "body" | "div" | "p") {
                // An empty element name marks raw HTML for label_nodes.
                content.push(XmlNode::Element(XmlElement {
                    name: QName {
                        ns: None,
                        prefix: None,
                        local: Default::default(),
                    },
                    attrs: Vec::new(),
                    ns_decls: Vec::new(),
                    children: vec![XmlNode::Text(weavon_core::shared::text_from(token))],
                }));
            }
        } else if let Some(comment) = text.strip_prefix("<!--") {
            text = comment.split_once("-->").map_or("", |(_, rest)| rest);
        } else {
            let end = text
                .char_indices()
                .skip(1)
                .find_map(|(index, ch)| (ch == '<').then_some(index))
                .unwrap_or(text.len());
            let (plain, rest) = text.split_at(end);
            text = rest;
            let content = open
                .last_mut()
                .map_or(&mut root, |element| &mut element.children);
            let escaped = plain.replace('<', "&lt;");
            let decoded: weavon_ast::Text = budget.parse_fragment(&escaped, options).map_or_else(
                |_| weavon_core::shared::text_from(plain),
                |fragment| {
                    fragment
                        .nodes
                        .into_iter()
                        .filter_map(|node| match node {
                            XmlNode::Text(text) => Some(text),
                            XmlNode::Element(_) => None,
                        })
                        .collect()
                },
            );
            if let Some(XmlNode::Text(previous)) = content.last_mut() {
                previous.push_str(&decoded);
            } else {
                content.push(XmlNode::Text(decoded));
            }
        }
    }
    while !open.is_empty() {
        finish_label_tag(&mut open, &mut root);
    }
    Ok(root)
}

fn label_tag(text: &str) -> Option<(&str, bool, &str)> {
    let body = text.strip_prefix('<')?;
    let (body, closing) = body
        .strip_prefix('/')
        .map_or((body, false), |body| (body, true));
    if !body.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        return None;
    }
    let name_end = body.find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '-' | ':'))?;
    let mut quote = None;
    for (index, ch) in body.get(name_end..).unwrap_or_default().char_indices() {
        match ch {
            ch if quote == Some(ch) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            '<' if quote.is_none() => return None,
            '>' if quote.is_none() => {
                let length = 2 + usize::from(closing) + name_end + index;
                return Some((
                    body.get(..name_end).unwrap_or_default(),
                    closing,
                    weavon_core::shared::str_to(text, length),
                ));
            }
            _ => {}
        }
    }
    None
}

fn finish_label_tag(open: &mut Vec<XmlElement>, root: &mut Vec<XmlNode>) {
    if let Some(node) = open.pop() {
        open.last_mut()
            .map_or(root, |parent| &mut parent.children)
            .push(XmlNode::Element(node));
    }
}

fn smart_label(text: &str) -> String {
    text.replace("---", "—")
        .replace("--", "–")
        .replace("...", "…")
}

fn label_text(text: &str, smart: bool, limit: usize) -> Result<Vec<Inline>> {
    if !smart {
        return Ok(metadata_text(text));
    }
    let adjusted = smart_label(text);
    let mut options = ReaderOptions::default();
    options.extensions.enable(weavon_core::Extension::Smart);
    let mut xs = inline::Parser {
        format: crate::Format::Opml,
        options: &options,
        limit,
        anchor_depth: None,
        notes: Default::default(),
        links: Default::default(),
        active: Default::default(),
        budget: 0,
        decode_entities: false,
        t2t_macros: None,
        closed: None,
        scan: None,
    }
    .parse(&adjusted, 0)?;
    if text.starts_with(inline::markup_space) {
        xs.insert_at(0, Inline::Space);
    }
    if text.ends_with(inline::markup_space) && !matches!(xs.last(), Some(Inline::Space)) {
        xs.push(Inline::Space);
    }
    Ok(xs)
}

fn push_label(out: &mut Vec<Inline>, inline: Inline) {
    match (&inline, out.last_mut()) {
        (Inline::Str(text), Some(Inline::Str(previous))) => previous.push_str(text),
        (Inline::Space, Some(Inline::Space | Inline::LineBreak)) => {}
        (Inline::Space, Some(Inline::Str(text))) if text.ends_with('\u{a0}') => {}
        _ => out.push(inline),
    }
}

fn label_break(out: &mut Vec<Inline>) {
    if matches!(out.last(), Some(Inline::Space)) {
        out.pop();
    }
    if !matches!(out.last(), Some(Inline::LineBreak)) {
        out.push(Inline::LineBreak);
    }
}

fn label_nodes(nodes: &[XmlNode], depth: usize, limit: usize, smart: bool) -> Result<Vec<Inline>> {
    check_depth(depth, limit)?;
    let mut out = Vec::new();
    for node in nodes {
        match node {
            XmlNode::Text(text) => {
                for x in label_text(text, smart, limit.saturating_sub(depth))? {
                    push_label(&mut out, x);
                }
            }
            XmlNode::Element(element) => {
                let tag = element.name.local.to_ascii_lowercase();
                if tag.is_empty() {
                    out.push(Inline::raw_inline(
                        weavon_ast::Format::new("html"),
                        element.all_text(),
                    ));
                    continue;
                }
                let mut xs = if matches!(tag.as_str(), "ul" | "ol") {
                    let mut xs = Vec::new();
                    for node in &element.children {
                        if let XmlNode::Element(item) = node
                            && item.name.local.eq_ignore_ascii_case("li")
                        {
                            for inline in label_nodes(&item.children, depth + 2, limit, smart)? {
                                push_label(&mut xs, inline);
                            }
                        }
                    }
                    xs
                } else {
                    label_nodes(&element.children, depth + 1, limit, smart)?
                };
                match tag.as_str() {
                    "b" | "strong" => out.push(Inline::Strong(xs)),
                    "em" | "i" => out.push(Inline::Emph(xs)),
                    "u" => out.push(Inline::Underline(xs)),
                    "s" | "del" | "strike" => out.push(Inline::Strikeout(xs)),
                    "sup" => out.push(Inline::Superscript(xs)),
                    "sub" => out.push(Inline::Subscript(xs)),
                    "code" => out.push(Inline::code(Attr::default(), element.all_text())),
                    "br" => out.push(Inline::LineBreak),
                    "a" if element.attr_local("href").is_some() => out.push(Inline::link(
                        label_attributes(element, &["href", "title"]),
                        xs,
                        Target::new(
                            element.attr_local("href").unwrap_or(""),
                            element.attr_local("title").unwrap_or(""),
                        ),
                    )),
                    "img" => out.push(Inline::image(
                        label_attributes(element, &["src", "title", "alt"]),
                        inline::words(element.attr_local("alt").unwrap_or("")),
                        Target::new(
                            element.attr_local("src").unwrap_or(""),
                            element.attr_local("title").unwrap_or(""),
                        ),
                    )),
                    "span" | "a" => {
                        out.push(Inline::span(label_attributes(element, &[]), xs));
                    }
                    "p" | "div" | "body" | "blockquote" | "ul" | "ol" | "h1" | "h2" | "h3"
                    | "h4" | "h5" | "h6" => {
                        label_break(&mut out);
                        for inline in xs {
                            push_label(&mut out, inline);
                        }
                        label_break(&mut out);
                    }
                    "hr" => {
                        label_break(&mut out);
                        out.push(Inline::LineBreak);
                    }
                    "script" | "style" => {
                        let (start, end) = label_tags(element);
                        let content = element.all_text();
                        let end = end.unwrap_or_default();
                        out.push(Inline::raw_inline(
                            weavon_ast::Format::new("html"),
                            weavon_core::shared::text_owned(weavon_data::concat3(
                                &start, &content, &end,
                            )),
                        ));
                    }
                    "html" | "head" => out.append(&mut xs),
                    _ => {
                        if !tag.is_empty() {
                            let (opening, closing) = label_tags(element);
                            out.push(Inline::raw_inline(
                                weavon_ast::Format::new("html"),
                                weavon_core::shared::text_owned(opening),
                            ));
                            if matches!(tag.as_str(), "title" | "li") {
                                label_break(&mut out);
                            }
                            out.append(&mut xs);
                            if matches!(tag.as_str(), "title" | "li") {
                                label_break(&mut out);
                            }
                            if let Some(closing) = closing {
                                out.push(Inline::raw_inline(
                                    weavon_ast::Format::new("html"),
                                    weavon_core::shared::text_owned(closing),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(out)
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

fn label_tags(element: &XmlElement) -> (String, Option<String>) {
    let mut opening = weavon_data::concat2("<", &(element.name.local));
    for (name, value) in &element.attrs {
        opening.push(' ');
        opening.push_str(&name.local);
        opening.push_str("=\"");
        xml::escape_xml_attr(value, &mut opening);
        opening.push('"');
    }
    opening.push('>');
    let closing = (!weavon_ast::is_name!(
        element.name.local.as_str(),
        "meta" | "link" | "hr" | "input"
    ))
    .then(|| weavon_data::concat3("</", &(element.name.local), ">"));
    (opening, closing)
}

fn label_attributes(element: &XmlElement, consumed: &[&str]) -> Attr {
    let mut attr = Attr {
        id: element
            .attr_local("id")
            .or_else(|| element.attr_local("name"))
            .unwrap_or("")
            .into_text(),
        ..Attr::default()
    };
    for (name, value) in &element.attrs {
        match name.local.as_str() {
            "id" | "name" => {}
            "class" => attr
                .classes
                .extend(value.split_whitespace().map(weavon_ast::Text::new)),
            key if !consumed.contains(&key) => attr.attributes.push((
                weavon_core::shared::text_from(key.strip_prefix("data-").unwrap_or(key)),
                value.clone(),
            )),
            _ => {}
        }
    }
    attr
}
