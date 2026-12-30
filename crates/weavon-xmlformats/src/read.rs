mod blocks;
pub(crate) mod docbook;
mod fb2;
mod inlines;
mod metadata;
mod trace;

use blocks::code_block;
use inlines::{is_inline_element, is_math, jats_nested_block};

use weavon_ast::{SortCold as _, slicing::SliceExt as _};
use weavon_core::shared::PushCold as _;

use crate::CrateResult as Result;
use weavon_archive::{
    mathml::mathml_to_tex,
    xml::{XmlBudget, XmlElement as Element, XmlError, XmlNode as Node, XmlOptions},
};
use weavon_ast::*;
use weavon_core::{Context, ReaderOptions, Sources, TextReader};

use crate::{Dialect, entities::docbook_entity, limit_error, xml_error};

pub(crate) struct XmlReader(pub(crate) Dialect);

impl TextReader for XmlReader {
    fn read(
        &self,
        sources: &Sources,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> weavon_core::Result<Pandoc> {
        crate::unboxed(read_xml_inner(self.0, sources, options, context))
    }
}

fn read_xml_inner(
    dialect: Dialect,
    sources: &Sources,
    _: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let max_input = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
    let size = sources.0.iter().map(|source| source.text.len());
    if size.sum::<usize>() > max_input {
        return Err(limit_error("XML input size", max_input));
    }
    let source = sources.as_cow();
    let recorder = context.span_recorder();
    let input = source.strip_prefix('\u{feff}').unwrap_or(&source);
    let budget = XmlBudget::for_document(context);
    let mut raw_table_widths: Vec<(usize, f64)> = Vec::new();
    crate::check_deadline(context)?;
    let parsed = if dialect == Dialect::Fb2 {
        budget
            .parse(input, XmlOptions::default())
            .map(|doc| vec![Node::Element(doc.root)])
    } else {
        let options = XmlOptions {
            html_entities: dialect.docbook(),
            extra_entities: dialect.docbook().then_some(docbook_entity),
        };
        if dialect.docbook() {
            budget
                .parse_fragment_with_pi(input, options, |parent, target, content| {
                    if let Some(parent) = parent
                        && target == "dbfo"
                        && let Some(width) = docbook::parse_table_width(content)
                    {
                        raw_table_widths.push((parent, width));
                    }
                })
                .map(|fragment| fragment.nodes)
        } else {
            budget
                .parse_fragment(input, options)
                .map(|fragment| fragment.nodes)
        }
    };
    let nodes = parsed.map_err(|error| match error.native_refusal(dialect.name()) {
        Some(refusal) => refusal.into(),
        None => format_xml_error(dialect, error.into(), input),
    })?;
    let trace = recorder.and_then(|recorder| trace::Trace::new(recorder, &source, &nodes));
    let mut state = Read {
        dialect,
        trace,
        ids: Vec::new(),
        active: Vec::new(),
        quote_depth: 0,
        section_base: 0,
        call_depth: 0,
        work_left: MAX_WORK,
        work_limit: MAX_WORK,
        literal_layout: false,
        in_link: false,
        expansions_left: MAX_EXPANSION_BYTES,
        table_cells_left: context.limits.max_table_cells,
        table_widths: Vec::new(),
        reference_lists: 0,
        depth: budget.limits.max_depth,
        context,
        meta: Meta::default(),
    };
    raw_table_widths.sort_cold_by_key(|width| width.0);
    raw_table_widths.dedup_by_key(|width| width.0);
    state.index(&nodes, &raw_table_widths);
    let blocks = state.blocks(&nodes, 1, 0)?;
    if dialect == Dialect::Fb2 {
        state.media(&nodes)?;
    }
    let meta = state.meta;
    let recorder = state.trace.take().map(|trace| trace.recorder);
    state.context.store_spans(recorder, &blocks);
    crate::check_deadline(state.context)?;
    Ok(Pandoc { blocks, meta })
}

struct Named<'a> {
    key: &'a str,
    el: &'a Element,
    title: Option<String>,
    text: Option<String>,
    note_cost: Option<usize>,
}

pub(crate) struct Read<'a, 'c> {
    pub(crate) dialect: Dialect,
    trace: Option<trace::Trace>,
    ids: Vec<Named<'a>>,
    active: Vec<&'a str>,
    quote_depth: usize,
    section_base: i64,
    call_depth: usize,
    work_left: usize,
    work_limit: usize,
    literal_layout: bool,
    in_link: bool,
    expansions_left: usize,
    pub(crate) table_cells_left: usize,
    pub(crate) table_widths: Vec<(*const Element, f64)>,
    reference_lists: usize,
    depth: usize,
    pub(crate) context: &'c mut Context,
    meta: Meta,
}

fn format_xml_error(dialect: Dialect, error: XmlError, input: &str) -> crate::BoxError {
    if let XmlError::Syntax {
        start, ref detail, ..
    } = error
        && let Some(found) = detail.strip_prefix("Unexpected close tag ")
    {
        let line = weavon_data::usize_str(start.line);
        let col = weavon_data::usize_str(start.column.saturating_add(2));
        let end = input.char_indices().nth(start.offset);
        let prefix = end.map_or(input, |(end, _)| weavon_core::shared::str_to(input, end));
        let (expected, seen_root) = open_tag_at(prefix);
        let message = if let Some(expected) = expected {
            weavon_data::concat_slices(&[
                &line,
                ":",
                &col,
                ": mismatched end tag: expected </",
                expected,
                ">, found </",
                found,
                ">",
            ])
        } else if dialect != Dialect::Fb2 && seen_root {
            weavon_data::concat_slices(&[
                &line,
                ":",
                &col,
                ": mismatched end tag: expected </w>, found </",
                found,
                ">",
            ])
        } else if !seen_root {
            weavon_data::concat_slices(&[&line, ":", &col, ": expected the root element"])
        } else {
            let start_col = weavon_data::usize_str(start.column);
            weavon_data::concat_slices(&[
                &line,
                ":",
                &start_col,
                ": unexpected content after the root element",
            ])
        };
        return weavon_core::Error::Xml {
            file: weavon_ast::Text::default(),
            message: weavon_core::shared::text_owned(message),
        }
        .into();
    }
    if dialect == Dialect::Fb2 {
        return fb2_xml_error(error, input);
    }
    xml_error(error)
}

fn open_tag_at(prefix: &str) -> (Option<&str>, bool) {
    use weavon_core::shared::xml_scan::{Kind, Scanner};
    let mut scanner = Scanner::new(prefix.as_bytes());
    let mut stack: Vec<&str> = Vec::new();
    let mut seen_root = false;
    while let Ok(token) = scanner.read() {
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                seen_root = true;
                if let Some(body) = prefix.get(token.body) {
                    let name = body.split([' ', '\t', '\r', '\n']).next().unwrap_or("");
                    stack.push(name);
                }
            }
            Kind::Empty => {
                seen_root = true;
            }
            Kind::End => {
                stack.pop();
            }
            _ => {}
        }
    }
    (stack.pop(), seen_root)
}

fn fb2_xml_error(error: XmlError, input: &str) -> crate::BoxError {
    let legacy = match &error {
        XmlError::Syntax { detail, .. } if detail == "missing root element" => {
            Some("XML document has no root element")
        }
        XmlError::Syntax { detail, .. } if detail == "multiple root elements" => {
            Some("unexpected content after the root XML element")
        }
        XmlError::Syntax { detail, start, .. }
            if detail == "character data outside root element" =>
        {
            let prefix: String = input.chars().take(start.offset).collect();
            if prefix
                .as_bytes()
                .windows(2)
                .any(|w| w == b"</" || w == b"/>")
            {
                Some("unexpected content after the root XML element")
            } else {
                Some("XML document has no root element")
            }
        }
        _ => None,
    };
    let mut error = xml_error(error);
    if let (Some(legacy), weavon_core::Error::Xml { message, .. }) = (legacy, &mut *error.0) {
        *message = weavon_core::shared::text_from(legacy);
    }
    error
}

const MAX_WORK: usize = 1_000_000;
const MAX_EXPANSION_BYTES: usize = 64 << 20;

fn find_named<'s, 'a>(ids: &'s mut [Named<'a>], key: &str) -> Option<&'s mut Named<'a>> {
    let place = ids.binary_search_by_key(&key, |named| named.key);
    ids.get_mut(place.ok()?)
}

fn consume_expansion(remaining: &mut usize, cost: usize) -> Result<()> {
    *remaining = remaining
        .checked_sub(cost)
        .ok_or_else(|| limit_error("XML reference expansion", MAX_EXPANSION_BYTES))?;
    Ok(())
}

fn subtree_cost(nodes: &[Node]) -> usize {
    let mut cost = 0usize;
    let mut pending = vec![nodes.iter()];
    while let Some(children) = pending.last_mut() {
        match children.next() {
            Some(Node::Text(text)) => cost = cost.saturating_add(text.len()),
            Some(Node::Element(el)) => {
                cost = cost.saturating_add(1 + el.name.local.len());
                for (key, value) in &el.attrs {
                    cost = cost
                        .saturating_add(key.local.len())
                        .saturating_add(value.len());
                }
                pending.push(el.children.iter());
            }
            None => {
                pending.pop();
            }
        }
    }
    cost
}

pub(crate) fn name(el: &Element) -> &str {
    &el.name.local
}

#[inline(never)]
pub(crate) fn attr<'a>(el: &'a Element, name: &str) -> &'a str {
    el.attr_local(name).unwrap_or_default()
}

#[inline(never)]
pub(crate) fn id(el: &Element) -> Attr {
    Attr::new(attr(el, "id"), Vec::new(), Vec::new())
}

#[inline(never)]
pub(crate) fn class(name: &str) -> Attr {
    let mut attr = Attr::default();
    add_class(&mut attr, name);
    attr
}

#[inline(never)]
fn add_class(attr: &mut Attr, name: &str) {
    attr.classes.push(weavon_core::shared::text_from(name));
}

pub(crate) fn add_classes(attr: &mut Attr, names: &str) {
    for name in names.split_whitespace() {
        add_class(attr, name);
    }
}

#[inline(never)]
pub(crate) fn set(attr: &mut Attr, key: &str, value: &str) {
    attr.attributes.push((
        weavon_core::shared::text_from(key),
        weavon_core::shared::text_from(value),
    ));
}

#[inline(never)]
fn str(value: &str) -> Inline {
    Inline::Str(weavon_core::shared::text_from(value))
}

fn heading_attr(el: &Element, docbook: bool) -> Attr {
    let mut result = id(el);
    if docbook {
        if let Some(role) = el.attr_local("role") {
            set(&mut result, "role", role);
        }
        if name(el) == "simplesect" {
            add_class(&mut result, "unnumbered");
        }
        if let Some(abbrev) = el.child_local("titleabbrev") {
            set(&mut result, "titleabbrev", abbrev.all_text().trim());
        }
    }
    result
}

fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn trim(items: &mut Vec<Inline>) {
    let is_space = |i: &Inline| matches!(i, Inline::Space | Inline::SoftBreak);
    while items.last().is_some_and(is_space) {
        items.pop();
    }
    let first = items
        .iter()
        .position(|i| !is_space(i))
        .unwrap_or(items.len());
    items.drain(..first);
}

#[inline(never)]
fn push_inline(items: &mut Vec<Inline>, item: Inline) {
    use Inline::*;
    match (items.last_mut(), item) {
        (Some(Str(left)), Str(right)) => left.push_str_cold(&right),
        (Some(previous @ Space), SoftBreak) => *previous = SoftBreak,
        (Some(previous @ (Space | SoftBreak)), LineBreak) => *previous = LineBreak,
        (Some(Space | SoftBreak | LineBreak), Space | SoftBreak) => {}
        (Some(Emph(left)), Emph(right))
        | (Some(Strong(left)), Strong(right))
        | (Some(Underline(left)), Underline(right))
        | (Some(Strikeout(left)), Strikeout(right))
        | (Some(Superscript(left)), Superscript(right))
        | (Some(Subscript(left)), Subscript(right)) => left.extend(right),
        (_, item) => items.push(item),
    }
}

#[inline(never)]
fn extend_inlines(items: &mut Vec<Inline>, part: Vec<Inline>) {
    for item in part {
        push_inline(items, item);
    }
}

fn text(items: &mut Vec<Inline>, value: &str) {
    items.reserve(2 * value.bytes().filter(|&byte| byte == b' ').count());
    let mut start = 0;
    while let Some(&first) = value.as_bytes().get(start) {
        let whitespace = space(char::from(first));
        let mut line = false;
        let mut end = start;
        while let Some(&byte) = value.as_bytes().get(end)
            && space(char::from(byte)) == whitespace
        {
            line |= matches!(byte, b'\n' | b'\r');
            end += 1;
        }
        let item = if !whitespace {
            str(value.at(start..end))
        } else if line {
            Inline::SoftBreak
        } else {
            Inline::Space
        };
        // Words and spaces take turns, so only the first run can join the text before it.
        if start == 0 {
            push_inline(items, item);
        } else {
            items.push(item);
        }
        start = end;
    }
}

fn words(value: &str) -> Vec<Inline> {
    let mut result = Vec::new();
    text(&mut result, value);
    trim(&mut result);
    for item in &mut result {
        if *item == Inline::SoftBreak {
            *item = Inline::Space;
        }
    }
    result
}

fn style(value: &str) -> ListNumberStyle {
    use ListNumberStyle::*;
    weavon_ast::match_name! { value,
        "arabic" | "order" => Decimal,
        "lowerroman" | "roman-lower" => LowerRoman,
        "upperroman" | "roman-upper" => UpperRoman,
        "loweralpha" | "alpha-lower" => LowerAlpha,
        "upperalpha" | "alpha-upper" => UpperAlpha,
        _ => DefaultStyle,
    }
}

fn docbook_code(tag: &str) -> bool {
    weavon_data::cold::contains_line(weavon_data::cold::XMLF_DOCBOOK_CODE, tag)
}

impl<'a> Read<'a, '_> {
    fn index(&mut self, nodes: &'a [Node], mut raw_table_widths: &[(usize, f64)]) {
        let mut elem_index = 0usize;
        let mut raw_ids: Vec<(&'a str, usize, &'a Element)> = Vec::new();
        let mut pending = vec![nodes.iter()];
        while let Some(children) = pending.last_mut() {
            match children.next() {
                Some(Node::Element(el)) => {
                    if name(el) == "ref-list" {
                        self.reference_lists += 1;
                    }
                    if let Some(((_, width), rest)) = raw_table_widths
                        .split_first()
                        .filter(|(width, _)| width.0 == elem_index)
                    {
                        self.table_widths.push((std::ptr::from_ref(el), *width));
                        raw_table_widths = rest;
                    }
                    if let Some(key) = el.attr_local("id") {
                        raw_ids.push((key, elem_index, el));
                    }
                    elem_index += 1;
                    pending.push(el.children.iter());
                }
                Some(Node::Text(_)) => {}
                None => {
                    pending.pop();
                }
            }
        }
        raw_ids.sort_cold_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
        raw_ids.dedup_by(|a, b| a.0 == b.0);
        self.table_widths.sort_cold_by_key(|width| width.0);
        let named = |(key, _, el)| Named {
            key,
            el,
            title: None,
            text: None,
            note_cost: None,
        };
        self.ids = raw_ids.into_iter().map(named).collect();
    }

    fn check(&mut self, depth: usize) -> Result<()> {
        crate::check_deadline(self.context)?;
        if depth > self.depth {
            return Err(limit_error("XML conversion depth", self.depth));
        }
        self.work_left = self
            .work_left
            .checked_sub(1)
            .ok_or_else(|| limit_error("XML conversion work", self.work_limit))?;
        Ok(())
    }
}

pub(crate) fn plain_caption(title: Vec<Inline>) -> Vec<Block> {
    let mut blocks = Vec::new();
    if !title.is_empty() {
        blocks.push(Block::Plain(title));
    }
    blocks
}

fn flush_plain(inlines: &mut Vec<Inline>, blocks: &mut Vec<Block>) -> bool {
    trim(inlines);
    let content = !inlines.is_empty();
    if content {
        blocks.push(Block::Plain(std::mem::take(inlines)));
    }
    content
}

fn descendant<'a>(el: &'a Element, tag: &str) -> Option<&'a Element> {
    let mut pending = vec![el.elements()];
    while let Some(children) = pending.last_mut() {
        if let Some(child) = children.next() {
            if name(child) == tag {
                return Some(child);
            }
            pending.push(child.elements());
        } else {
            pending.pop();
        }
    }
    None
}
