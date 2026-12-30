use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use weavon_ast::slicing::SliceExt as _;

use crate::CrateResult as Result;
use weavon_ast::{
    Alignment, Attr, Block, Cell, ColSpec, Format, Inline, ListAttributes, ListNumberDelim,
    ListNumberStyle, Pandoc, Row, Table, TableBody, Target,
    walk::{VisitorMut, walk_mut},
};
use weavon_core::{Context, Extension, LogMessage, ReaderOptions, SourcePos, Sources};

use crate::{attrs, depth_error, heading_text, identifier, inlines, size_error};

mod lists;
mod references;
mod tables;
mod trace;

use lists::list_marker;
use tables::table_parts;

const EXPANSION_OVERHEAD: usize = 64;

fn charge(budget: &mut usize, size: usize) -> Result<()> {
    *budget = budget.checked_sub(size).ok_or_else(size_error)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct Line<'a> {
    text: &'a str,
    number: usize,
    column: usize,
    newline: bool,
    quote_end: Option<(usize, usize)>,
}

impl<'a> Line<'a> {
    fn tail(self, bytes: usize) -> Self {
        Self {
            text: weavon_core::shared::str_from(self.text, bytes),
            column: self.column
                + weavon_core::shared::str_to(self.text, bytes)
                    .chars()
                    .count(),
            ..self
        }
    }

    fn trim(self) -> Self {
        if matches!(self.text.as_bytes().first(), Some(b'!'..=b'~')) {
            return self;
        }
        self.tail(self.text.len() - self.text.trim_start().len())
    }
}

struct State<'a, 's> {
    context: &'a mut Context,
    sourcepos: bool,
    exact: bool,
    east_asian: bool,
    ids: HashSet<String>,
    suffixes: HashMap<String, usize>,
    headings: HashMap<String, String>,
    references: Definitions<(Attr, String)>,
    notes: Definitions<Vec<Line<'s>>>,
    budget: usize,
    table_cells: usize,
    div_fence: Option<usize>,
}

struct Definitions<T> {
    index: HashMap<String, usize>,
    items: Vec<T>,
}

#[inline(never)]
fn index_insert(index: &mut HashMap<String, usize>, key: &str, slot: usize) {
    index.insert(key.into(), slot);
}

#[inline(never)]
fn index_get(index: &HashMap<String, usize>, key: &str) -> Option<usize> {
    index.get(key).copied()
}

impl<T> Definitions<T> {
    fn new() -> Self {
        Self {
            index: HashMap::new(),
            items: Vec::new(),
        }
    }

    fn insert(&mut self, key: &str, item: T) {
        index_insert(&mut self.index, key, self.items.len());
        self.items.push(item);
    }

    fn get(&self, key: &str) -> Option<&T> {
        self.items.get(index_get(&self.index, key)?)
    }
}

pub(crate) fn read(
    sources: &Sources,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let size = sources.0.iter().fold(0u64, |size, source| {
        size.saturating_add(source.text.len() as u64)
    });
    if size > context.limits.max_input_size {
        return Err(size_error());
    }
    let source = sources.as_cow();
    let mut expanded = Cow::Borrowed(&*source);
    if source.as_bytes().contains(&b'\t') {
        let mut text = String::with_capacity(source.len());
        expand_tabs(&source, options.tab_stop, &mut |_, _, c| text.push(c));
        expanded = Cow::Owned(text);
    }
    let doc = parse(&expanded, options, context, size, false)?;
    if context.track_source_spans() {
        let positioned = parse(&expanded, options, context, size, true)?;
        let spans = context.span_table_mut();
        trace::record(
            &source,
            options.tab_stop,
            &doc.blocks,
            &positioned.blocks,
            spans,
        );
        crate::check_deadline(context)?;
    }
    Ok(doc)
}

fn parse(
    source: &str,
    options: &ReaderOptions,
    context: &mut Context,
    size: u64,
    exact: bool,
) -> Result<Pandoc> {
    let lines = source
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, text)| {
            let body = text.strip_suffix('\n').unwrap_or(text);
            Line {
                text: body.strip_suffix('\r').unwrap_or(body),
                number: index + 1,
                column: 1,
                newline: text.ends_with('\n'),
                quote_end: None,
            }
        })
        .collect::<Vec<_>>();
    let mut state = State {
        sourcepos: exact || options.extensions.contains(Extension::Sourcepos),
        exact,
        east_asian: options.extensions.contains(Extension::EastAsianLineBreaks),
        budget: usize::try_from(
            context
                .limits
                .max_input_size
                .min(context.limits.max_archive_size)
                .min(size.max(1024).saturating_mul(64)),
        )
        .unwrap_or(usize::MAX),
        table_cells: context.limits.max_table_cells,
        context,
        ids: HashSet::new(),
        suffixes: HashMap::new(),
        headings: HashMap::new(),
        references: Definitions::new(),
        notes: Definitions::new(),
        div_fence: None,
    };
    let mut blocks = state.blocks(&lines, 0)?;
    state.resolve(&mut blocks, 0)?;
    Ok(Pandoc {
        blocks,
        ..Pandoc::default()
    })
}

struct Positioned {
    block: Block,
    first: (usize, usize),
    last: (usize, usize),
    heading: Option<Attr>,
}

struct Section {
    level: i64,
    attr: Attr,
    title: String,
    first: (usize, usize),
    last: (usize, usize),
    blocks: Vec<Block>,
}

#[derive(Default)]
struct Frame {
    div: Option<(usize, Attr, (usize, usize))>,
    depth: usize,
    blocks: Vec<Block>,
    sections: Vec<Section>,
    pending: Attr,
    pending_separated: bool,
}

impl Frame {
    fn append(&mut self, block: Block, last: (usize, usize)) {
        if let Some(section) = self.sections.last_mut() {
            section.last = last;
            section.blocks.push(block);
        } else {
            self.blocks.push(block);
        }
    }
}

impl<'s> State<'_, 's> {
    fn check_depth(&self, depth: usize) -> Result<()> {
        crate::check_deadline(self.context)?;
        if depth > self.context.limits.max_nesting_depth {
            return Err(depth_error());
        }
        Ok(())
    }

    fn blocks(&mut self, lines: &[Line<'s>], depth: usize) -> Result<Vec<Block>> {
        self.check_depth(depth)?;
        let outer_div = self.div_fence;
        let mut frames = vec![Frame {
            depth,
            ..Frame::default()
        }];
        let mut cursor = 0;
        while let Some(line) = lines.get(cursor).copied() {
            let Some(frame) = frames.last_mut() else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.text.is_empty() {
                frame.pending_separated = true;
                cursor += 1;
                continue;
            }
            if let Some((attr, used)) = self.block_attrs(lines, cursor) {
                attrs::merge(&mut frame.pending, attr);
                frame.pending_separated = false;
                cursor += used;
                continue;
            }
            if frame.pending_separated {
                frame.pending = Attr::default();
                frame.pending_separated = false;
            }
            let level_depth = frame.depth + frame.sections.len();
            self.check_depth(level_depth)?;
            if let Some((width, name)) = fence(trimmed.text, ':') {
                if name.is_empty()
                    && frame
                        .div
                        .as_ref()
                        .is_some_and(|(open, _, _)| width >= *open)
                {
                    self.close_div(&mut frames, end(line))?;
                } else {
                    let mut attr = std::mem::take(&mut frame.pending);
                    if !name.is_empty() {
                        attr.classes.insert(0, weavon_core::shared::text_from(name));
                    }
                    self.check_depth(level_depth + 1)?;
                    frames.push(Frame {
                        depth: level_depth + 1,
                        div: Some((width, attr, (trimmed.number, trimmed.column))),
                        ..Frame::default()
                    });
                }
                cursor += 1;
                continue;
            }
            if let Some((key, body, skip)) = definition(trimmed.text) {
                cursor += 1;
                if let Some(key) = key.strip_prefix('^') {
                    let mut note = vec![trimmed.tail(skip)];
                    let mut paragraph = !body.is_empty();
                    while let Some(next) = lines.get(cursor).copied() {
                        if next.text.trim().is_empty() {
                            paragraph = false;
                            note.push(next);
                        } else if next.text.starts_with(char::is_whitespace) {
                            note.push(next.trim());
                            paragraph = true;
                        } else if paragraph && !block_start(next.trim().text) {
                            note.push(next);
                        } else {
                            break;
                        }
                        cursor += 1;
                    }
                    while note.last().is_some_and(|line| line.text.trim().is_empty()) {
                        note.pop();
                    }
                    self.notes.insert(key, note);
                } else {
                    let mut url = body.split_whitespace().collect::<String>();
                    while let Some(next) = lines.get(cursor).filter(|line| {
                        !line.text.trim().is_empty() && line.text.starts_with(char::is_whitespace)
                    }) {
                        url.push_str(next.text.trim());
                        cursor += 1;
                    }
                    let attr = std::mem::take(&mut frame.pending);
                    self.references.insert(key, (attr, url));
                }
                continue;
            }
            self.div_fence = frame.div.as_ref().map(|(width, ..)| *width);
            let (node, next) = self.one(
                lines,
                cursor,
                level_depth,
                std::mem::take(&mut frame.pending),
            )?;
            cursor = next;
            if let (Block::Header(b), Some(attr)) = (&node.block, node.heading) {
                let (level, _, title) = &**b;
                let level = *level;
                let text = heading_text(title);
                self.close_sections(frame, level)?;
                self.check_depth(frame.depth + frame.sections.len() + 1)?;
                frame.sections.push(Section {
                    level,
                    attr,
                    title: text.into_string(),
                    first: node.first,
                    last: node.last,
                    blocks: vec![node.block],
                });
            } else {
                frame.append(node.block, node.last);
            }
        }
        while frames.len() > 1 {
            let last = lines.last().copied().map_or((1, 0), end);
            self.close_div(&mut frames, last)?;
        }
        let Some(mut root) = frames.pop() else {
            return Ok(Vec::new());
        };
        self.close_sections(&mut root, 0)?;
        self.div_fence = outer_div;
        Ok(root.blocks)
    }

    fn close_div(&mut self, frames: &mut Vec<Frame>, last: (usize, usize)) -> Result<()> {
        if let Some(mut frame) = frames.pop()
            && let Some((_, mut attr, first)) = frame.div.take()
            && let Some(parent) = frames.last_mut()
        {
            self.close_sections(&mut frame, 0)?;
            self.set_pos(&mut attr, first, last);
            parent.append(Block::div(attr, frame.blocks), last);
        }
        Ok(())
    }

    fn close_sections(&mut self, frame: &mut Frame, level: i64) -> Result<()> {
        while let Some(mut section) = frame.sections.pop_if(|section| section.level >= level) {
            if section.attr.id.is_empty() {
                let id = identifier(&section.title);
                section.attr.id = if self.ids.insert(id.clone()) {
                    weavon_core::shared::text_owned(id)
                } else {
                    let next = self.suffixes.entry(id.clone()).or_insert(1);
                    loop {
                        let unique = weavon_data::concat3(&id, "-", &weavon_data::usize_str(*next));
                        *next += 1;
                        if self.ids.insert(unique.clone()) {
                            break weavon_core::shared::text_owned(unique);
                        }
                    }
                };
            } else {
                self.ids.insert(section.attr.id.to_string());
            }
            if !section.attr.has_class("section") {
                section
                    .attr
                    .classes
                    .push(weavon_core::shared::text_from("section"));
            }
            charge(
                &mut self.budget,
                section.title.len().saturating_add(section.attr.id.len()),
            )?;
            self.headings
                .insert(section.title, section.attr.id.to_string());
            self.set_pos(&mut section.attr, section.first, section.last);
            frame.append(Block::div(section.attr, section.blocks), section.last);
        }
        Ok(())
    }

    fn one(
        &mut self,
        lines: &[Line<'s>],
        start: usize,
        depth: usize,
        mut attr: Attr,
    ) -> Result<(Positioned, usize)> {
        let line = lines[start].trim();
        let mut cursor = start + 1;
        let mut heading = None;
        let block = if let Some((width, info)) = fence(line.text, '`') {
            let mut payload = String::new();
            while let Some(body) = lines.get(cursor).copied() {
                if fence(body.trim().text, '`')
                    .is_some_and(|(n, name)| n >= width && name.is_empty())
                {
                    cursor += 1;
                    break;
                }
                payload.push_str(
                    remove_indent(body, line.column.saturating_sub(lines[start].column)).text,
                );
                if body.newline {
                    payload.push('\n');
                }
                cursor += 1;
            }
            if let Some(format) = info.strip_prefix('=') {
                Block::raw_block(
                    Format(weavon_core::shared::text_from(format)),
                    weavon_core::shared::text_owned(payload),
                )
            } else {
                let classes = if info.is_empty() {
                    vec![]
                } else {
                    vec![weavon_core::shared::text_from(info)]
                };
                Block::code_block(
                    Attr::new("", classes, vec![]),
                    weavon_core::shared::text_owned(payload),
                )
            }
        } else if let Some((level, text)) = headline(line.text) {
            let mut parts = vec![line.tail(line.text.len() - text.len())];
            parts.retain(|line| !line.text.is_empty());
            while let Some(next) = lines.get(cursor).copied() {
                let next = next.trim();
                if next.text.is_empty() || self.closes_div(next.text) {
                    break;
                }
                parts.push(
                    next.tail(
                        headline(next.text).map_or(0, |(_, text)| next.text.len() - text.len()),
                    ),
                );
                cursor += 1;
            }
            heading = Some(std::mem::take(&mut attr));
            Block::header(level, Attr::default(), self.inline_lines(&parts, depth)?)
        } else if horizontal(line.text) {
            Block::HorizontalRule
        } else if let Some(offset) = quote(line.text) {
            let mut quotes = vec![quote_line(line, offset)];
            let mut lazy =
                !quotes[0].text.trim().is_empty() && !block_start(quotes.at(0).text.trim());
            while let Some(next) = lines.get(cursor).copied() {
                let next = next.trim();
                if let Some(offset) = quote(next.text) {
                    if let Some(previous) = quotes.last_mut() {
                        previous.quote_end = Some((next.number, next.column));
                    }
                    let inside = quote_line(next, offset);
                    lazy = !inside.text.trim().is_empty() && !block_start(inside.text.trim());
                    quotes.push(inside);
                } else if lazy && !next.text.is_empty() && !block_start(next.text) {
                    if let Some(previous) = quotes.last_mut() {
                        previous.quote_end = Some((next.number, 0));
                    }
                    quotes.push(Line {
                        quote_end: Some(end(next)),
                        ..next
                    });
                } else {
                    break;
                }
                cursor += 1;
            }
            let mut chain = Vec::new();
            while !quotes.is_empty() && quotes.iter().all(|line| quote(line.trim().text).is_some())
            {
                self.check_depth(depth + 2 + chain.len())?;
                let first = quotes.at(0).trim();
                let last = quotes.copy_at(quotes.len() - 1);
                chain.push(self.position((first.number, first.column), end(last)));
                for index in 0..quotes.len() {
                    let trimmed = quotes.at(index).trim();
                    if let Some(offset) = quote(trimmed.text) {
                        let mut inside = quote_line(trimmed, offset);
                        if let Some(next) = quotes.get(index + 1) {
                            inside.quote_end = Some((next.number, next.trim().column));
                        }
                        *quotes.at_mut(index) = inside;
                    }
                }
            }
            let mut children = self.blocks(&quotes, depth + 1 + chain.len())?;
            for attr in chain.into_iter().rev() {
                children = vec![attrs::block(attr, Block::BlockQuote(children), self.exact)];
            }
            Block::BlockQuote(children)
        } else if let Some(marker) = list_marker(line.text) {
            let (list, end) = self.list(lines, start, marker, depth)?;
            cursor = end;
            list
        } else if table_parts(line.text).is_some() {
            let (table, end) = self.table(lines, start, depth)?;
            cursor = end;
            Block::Table(Box::new(table))
        } else {
            cursor = self.brace_para_end(lines, start, true);
            let parts: Vec<Line<'s>> = lines
                .get(start..cursor)
                .unwrap_or_default()
                .iter()
                .map(|line| line.trim())
                .collect();
            Block::Para(self.inline_lines(&parts, depth)?)
        };
        let last_line = lines.get(cursor.saturating_sub(1)).copied().unwrap_or(line);
        let positioned_end = if matches!(
            block,
            Block::Header(..)
                | Block::Para(..)
                | Block::BulletList(_)
                | Block::OrderedList(..)
                | Block::DefinitionList(_)
                | Block::Table(_)
        ) {
            self.line_boundary(last_line)
        } else {
            end(last_line)
        };
        self.set_pos(&mut attr, (line.number, line.column), positioned_end);
        let block = attrs::block(attr, block, self.exact);
        Ok((
            Positioned {
                block,
                first: (line.number, line.column),
                last: positioned_end,
                heading,
            },
            cursor,
        ))
    }

    fn closes_div(&self, text: &str) -> bool {
        self.div_fence.is_some_and(|open| {
            fence(text, ':').is_some_and(|(width, name)| width >= open && name.is_empty())
        })
    }

    fn block_attrs(&self, lines: &[Line<'s>], cursor: usize) -> Option<(Attr, usize)> {
        let first = lines.get(cursor)?.trim();
        let after_brace = first.text.strip_prefix('{')?;
        let mut scanner = AttrBraceScanner::default();
        if scanner.scan_line(after_brace) {
            let (attr, rest) = attrs::parse(first.text)?;
            return rest.trim().is_empty().then_some((attr, 1));
        }
        let compat = self.context.compat_mode().is_compat();
        let mut used = 1;
        while let Some(next) = lines.get(cursor + used).copied() {
            let next = next.trim();
            if next.text.is_empty()
                || (compat && next.column <= first.column)
                || self.closes_div(next.text)
            {
                break;
            }
            used += 1;
            if scanner.scan_line(next.text) {
                let joined = join_trimmed_lines(&lines[cursor..cursor + used]);
                let (attr, rest) = attrs::parse(&joined)?;
                return rest.trim().is_empty().then_some((attr, used));
            }
        }
        None
    }

    pub(super) fn brace_para_end(
        &self,
        lines: &[Line<'s>],
        start: usize,
        check_div: bool,
    ) -> usize {
        let first = lines[start].trim();
        let mut stop = start + 1;
        let brace_compat = first.text.starts_with('{') && self.context.compat_mode().is_compat();
        let mut scanner = AttrBraceScanner::default();
        let mut attr_resolved = !brace_compat;
        if let Some(after_brace) = brace_compat.then(|| first.text.strip_prefix('{')).flatten()
            && scanner.scan_line(after_brace)
        {
            if attrs::parse(first.text).is_some() {
                return stop;
            }
            attr_resolved = true;
        }
        while let Some(next) = lines.get(stop).copied() {
            let next = next.trim();
            if next.text.is_empty()
                || (brace_compat && next.column <= first.column)
                || (check_div && self.closes_div(next.text))
            {
                break;
            }
            stop += 1;
            if !attr_resolved && scanner.scan_line(next.text) {
                attr_resolved = true;
                let joined = join_trimmed_lines(&lines[start..stop]);
                if attrs::parse(&joined).is_some() {
                    break;
                }
            }
        }
        stop
    }

    fn line_boundary(&self, line: Line<'_>) -> (usize, usize) {
        if self.exact {
            end(line)
        } else if let Some(end) = line.quote_end {
            end
        } else if line.newline {
            (line.number + 1, 0)
        } else {
            end(line)
        }
    }

    fn position(&self, first: (usize, usize), last: (usize, usize)) -> Attr {
        let mut attr = Attr::default();
        self.set_pos(&mut attr, first, last);
        attr
    }

    fn set_pos(&self, attr: &mut Attr, first: (usize, usize), last: (usize, usize)) {
        if self.sourcepos {
            attr.attributes.push((
                weavon_core::shared::text_from(inlines::position_key(self.exact)),
                weavon_core::shared::text_owned(inlines::position_text(first, last)),
            ));
        }
    }

    fn inline_lines(&self, lines: &[Line<'_>], depth: usize) -> Result<Vec<Inline>> {
        self.inline_content(lines, depth, false)
    }

    fn inline_content(&self, lines: &[Line<'_>], depth: usize, table: bool) -> Result<Vec<Inline>> {
        let mut source = String::new();
        for (left, line) in (0..lines.len()).rev().zip(lines) {
            if left > 0 {
                source.push_str(line.text);
                source.push('\n');
            } else if table && self.sourcepos {
                source.push_str(line.text);
            } else {
                source.push_str(line.text.trim_end());
            }
        }
        let positions = self.sourcepos.then(|| {
            inlines::Positions::new(
                &source,
                lines
                    .iter()
                    .map(|line| (line.number, line.column, line.quote_end.is_some())),
                self.exact,
            )
        });
        let mut nodes = inlines::parse(
            &source,
            self.context.limits.max_nesting_depth.saturating_sub(depth),
            positions.as_ref(),
        )?;
        if table && matches!(nodes.last().map(unposition), Some(Inline::Space)) {
            nodes.pop();
        }
        if self.east_asian {
            let mut kept = 0;
            for index in 0..nodes.len() {
                let join = kept > 0
                    && matches!(unposition(&nodes[index]), Inline::SoftBreak)
                    && matches!(unposition(&nodes[kept - 1]), Inline::Str(s) if s.chars().next_back().is_some_and(east_asian))
                    && matches!(nodes.get(index + 1).map(unposition), Some(Inline::Str(s)) if s.chars().next().is_some_and(east_asian));
                if !join {
                    nodes.swap(kept, index);
                    kept += 1;
                }
            }
            nodes.truncate(kept);
        }
        Ok(nodes)
    }
}

#[derive(Default)]
struct AttrBraceScanner {
    in_quote: bool,
    in_comment: bool,
    escaped: bool,
}

impl AttrBraceScanner {
    fn scan_line(&mut self, text: &str) -> bool {
        for c in text.chars() {
            if self.in_comment {
                if c == '%' {
                    self.in_comment = false;
                } else if c == '}' {
                    return true;
                }
                continue;
            }
            if self.in_quote {
                if self.escaped {
                    self.escaped = false;
                } else if c == '\\' {
                    self.escaped = true;
                } else if c == '"' {
                    self.in_quote = false;
                }
                continue;
            }
            match c {
                '%' => self.in_comment = true,
                '"' => self.in_quote = true,
                '}' => return true,
                _ => {}
            }
        }
        if self.in_quote && self.escaped {
            self.escaped = false;
        }
        false
    }
}

fn join_trimmed_lines(lines: &[Line<'_>]) -> String {
    let cap: usize = lines.iter().map(|line| line.trim().text.len() + 1).sum();
    let mut joined = String::with_capacity(cap);
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            joined.push('\n');
        }
        joined.push_str(line.trim().text);
    }
    joined
}

fn end(line: Line<'_>) -> (usize, usize) {
    (
        line.number,
        line.column + line.text.chars().count().saturating_sub(1),
    )
}

fn quote_line(line: Line<'_>, offset: usize) -> Line<'_> {
    Line {
        quote_end: Some(end(line)),
        ..line.tail(offset)
    }
}

fn headline(text: &str) -> Option<(i64, &str)> {
    let count = text.bytes().take_while(|b| *b == b'#').count();
    let rest = weavon_core::shared::str_from(text, count);
    if count > 0 && (rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        Some((
            count as i64,
            weavon_core::shared::str_from(text, count).trim_start(),
        ))
    } else {
        None
    }
}

fn fence(text: &str, marker: char) -> Option<(usize, &str)> {
    let count = text.bytes().take_while(|b| *b == marker as u8).count();
    (count >= 3).then(|| (count, weavon_core::shared::str_from(text, count).trim()))
}

fn horizontal(text: &str) -> bool {
    let mut count = 0;
    for c in text.chars() {
        if matches!(c, '*' | '-') {
            count += 1;
        } else if !c.is_whitespace() {
            return false;
        }
    }
    count >= 3
}

fn quote(text: &str) -> Option<usize> {
    let rest = text.strip_prefix('>')?;
    if rest.is_empty() {
        Some(1)
    } else if rest.starts_with([' ', '\t']) {
        Some(2)
    } else {
        None
    }
}

fn definition(text: &str) -> Option<(&str, &str, usize)> {
    let (key, body) = text.strip_prefix('[')?.split_once("]:")?;
    if key.is_empty() || key.as_bytes().contains(&b'[') {
        return None;
    }
    let body = body.trim_start();
    Some((key, body, text.len() - body.len()))
}

fn block_start(text: &str) -> bool {
    headline(text).is_some()
        || fence(text, '`').is_some()
        || fence(text, ':').is_some()
        || quote(text).is_some()
        || list_marker(text).is_some()
        || horizontal(text)
        || definition(text).is_some()
        || table_parts(text).is_some()
        || attrs::parse(text).is_some_and(|(_, rest)| rest.trim().is_empty())
}

fn remove_indent(line: Line<'_>, width: usize) -> Line<'_> {
    let bytes = line
        .text
        .bytes()
        .take(width)
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    line.tail(bytes)
}

fn make_plain(blocks: &mut [Block]) {
    for block in blocks {
        if let Block::Para(nodes) = block {
            *block = Block::Plain(std::mem::take(nodes));
        }
    }
}

fn unposition(node: &Inline) -> &Inline {
    let Inline::Span(b) = node else { return node };
    let (attr, [inner]) = (&b.0, b.1.as_slice()) else {
        return node;
    };
    let exact = attr.get(inlines::wrapper_key(true)).is_some()
        && attr.id.is_empty()
        && attr.classes.is_empty()
        && attr.attributes.len() == 2;
    if exact || attr.get("wrapper") == Some("1") && attr.get("data-pos").is_some() {
        inner
    } else {
        node
    }
}

fn east_asian(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

fn expand_tabs(source: &str, tab_stop: i64, emit: &mut dyn FnMut(usize, usize, char)) {
    let stop = usize::try_from(tab_stop)
        .ok()
        .filter(|width| (1..=16).contains(width))
        .unwrap_or(4);
    let mut column = 0;
    for (offset, c) in source.char_indices() {
        let (width, c) = if c == '\t' {
            (stop - column % stop, ' ')
        } else {
            (1, c)
        };
        for _ in 0..width {
            emit(offset, column, c);
            column += 1;
        }
        if c == '\n' {
            column = 0;
        }
    }
}
