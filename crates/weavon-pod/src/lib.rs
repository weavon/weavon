//! Perl Plain Old Documentation (POD) reader.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

use weavon_ast::slicing::EditExt as _;
use weavon_core::shared::IntoText as _;
use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};

mod inlines;
#[cfg(test)]
mod tests;
mod trace;

use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;

use weavon_ast::source::NodeKind;
use weavon_ast::walk::{query_blocks, walk_inlines_mut};
use weavon_ast::{Attr, Block, Format, Inline, ListAttributes, Pandoc};
use weavon_core::shared::{
    IdentifierSet, auto_identifier, show_char as quoted_character, stringify,
};
use weavon_core::{Context, Error, Extensions, FormatId, Reader, ReaderOptions, Sources, Writer};

use trace::{Place, Trace};

const HORIZONTAL_SPACE: [char; 2] = [' ', '\t'];
const POD_SPACE: [char; 3] = [' ', '\t', '\n'];

/// Returns the reader for a supported format.
pub fn reader(format: &str) -> Option<Reader> {
    (format == FormatId::Pod).then(|| {
        Reader::Text(Arc::new(
            |sources: &Sources, options: &ReaderOptions, context: &mut Context| {
                unboxed(read(sources, options, context))
            },
        ))
    })
}

/// Returns the writer for a supported format.
pub fn writer(_format: &str) -> Option<Writer> {
    None
}

pub(crate) use weavon_core::error::BoxError;

pub(crate) type CrateResult<T> = std::result::Result<T, BoxError>;

fn unboxed<T>(result: CrateResult<T>) -> weavon_core::Result<T> {
    result.map_err(Into::into)
}

#[inline(never)]
fn check_deadline(context: &weavon_core::Context) -> CrateResult<()> {
    Ok(context.check_deadline()?)
}

use CrateResult as Result;

fn read(sources: &Sources, options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let mut remaining = context.limits.max_input_size;
    let total_len: usize = sources.0.iter().map(|s| s.text.len() + 2).sum();
    let mut input = String::with_capacity(total_len);
    let mut names = Vec::with_capacity(sources.0.len());
    let mut trace = context.span_recorder().map(Trace::new);
    for source in &sources.0 {
        let open = !source.text.is_empty() && !source.text.ends_with('\n');
        let size = source.text.len() as u64 + u64::from(open) + 1;
        remaining = remaining.checked_sub(size).ok_or_else(|| {
            weavon_core::error::app_err("the POD document exceeds the input size limit")
        })?;
        names.push((input.len(), source.name.as_str()));
        if !source.text.contains('\r') && !source.text.starts_with('\u{feff}') {
            input.push_str(&source.text);
        } else {
            for (index, ch) in source.text.char_indices() {
                if ch == '\r' || (index == 0 && ch == '\u{feff}') {
                    if let Some(trace) = &mut trace {
                        trace.removed(input.len(), ch.len_utf8());
                    }
                } else {
                    input.push(ch);
                }
            }
        }
        if open {
            input.push('\n');
        }
        input.push('\n');
    }
    let parser = Parser {
        input: &input,
        names,
        lines: input.lines().collect(),
        pos: 0,
        active: false,
        frames: vec![Frame::new(Region::Document, 0)],
        context,
        extensions: options.extensions,
        heading_ids: context.compat_mode().is_native().then(IdentifierSet::new),
        trace,
    };
    let (mut blocks, trace) = parser.parse()?;
    resolve_section_links(&mut blocks, context.compat_mode().is_native());
    context.store_spans(trace.map(|trace| trace.recorder), &blocks);
    crate::check_deadline(context)?;
    Ok(Pandoc {
        blocks,
        ..Pandoc::default()
    })
}

fn resolve_section_links(blocks: &mut Vec<Block>, native: bool) {
    let mut ids: Vec<(weavon_ast::Text, weavon_ast::Text)> = Vec::new();
    if native {
        query_blocks(blocks, |block| {
            if let Block::Header(header) = block {
                let key = stringify(&header.2);
                if !ids.iter().any(|(existing, _)| *existing == key) {
                    ids.push((key, header.1.id.clone()));
                }
            }
        });
    }
    walk_inlines_mut(blocks, |inline| {
        if let Inline::Link(link) = inline
            && link.2.url.starts_with('#')
            && let Some(index) = link
                .0
                .attributes
                .iter()
                .position(|(key, _)| key == "section")
        {
            let (_, section) = link.0.attributes.remove_at(index);
            if let Some((_, id)) = ids.iter().find(|(key, _)| *key == section) {
                link.2.url = weavon_data::concat2("#", id).into_text();
            }
        }
    });
}

fn class(name: &str) -> Attr {
    Attr::new("", vec![weavon_core::shared::text_from(name)], Vec::new())
}

fn depth_error() -> BoxError {
    Error::App(weavon_core::shared::text_from(
        "the POD document is nested too deeply",
    ))
    .into()
}

#[derive(PartialEq)]
enum Region<'a> {
    Document,
    List,
    Div(&'a str),
}

struct Item {
    term: Vec<Inline>,
    marker: Marker,
    blocks: Vec<Block>,
    place: Place,
    term_place: Place,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Empty,
    Bullet,
    Number,
    One,
    Term,
}

struct Frame<'a> {
    region: Region<'a>,
    start: usize,
    blocks: Vec<Block>,
    items: Vec<Item>,
}

impl<'a> Frame<'a> {
    fn new(region: Region<'a>, start: usize) -> Self {
        Self {
            region,
            start,
            blocks: Vec::new(),
            items: Vec::new(),
        }
    }

    fn blocks(&mut self) -> &mut Vec<Block> {
        self.items
            .last_mut()
            .map_or(&mut self.blocks, |item| &mut item.blocks)
    }

    fn into_block(self) -> Block {
        match self.region {
            Region::Div(format) => Block::div(
                class(format.strip_prefix(':').unwrap_or(format)),
                self.blocks,
            ),
            Region::List if !self.items.is_empty() => list(self.items),
            _ => Block::BlockQuote(self.blocks),
        }
    }
}

fn list(items: Vec<Item>) -> Block {
    if items
        .iter()
        .all(|item| matches!(item.marker, Marker::Empty | Marker::Bullet))
    {
        return Block::BulletList(items.into_iter().map(|item| item.blocks).collect());
    }
    if items.first().is_some_and(|item| item.marker == Marker::One)
        && items
            .iter()
            .all(|item| matches!(item.marker, Marker::One | Marker::Number))
    {
        return Block::ordered_list(
            ListAttributes::default(),
            items.into_iter().map(|item| item.blocks).collect(),
        );
    }
    Block::DefinitionList(
        items
            .into_iter()
            .map(|mut item| {
                if item.marker == Marker::Empty
                    && matches!(item.blocks.first(), Some(Block::Para(_)))
                    && let Block::Para(parts) = item.blocks.remove(0)
                {
                    item.term = parts;
                }
                (
                    vec![Inline::span(Attr::default(), item.term)],
                    vec![item.blocks],
                )
            })
            .collect(),
    )
}

struct Parser<'a> {
    input: &'a str,
    names: Vec<(usize, &'a str)>,
    lines: Vec<&'a str>,
    pos: usize,
    active: bool,
    frames: Vec<Frame<'a>>,
    context: &'a Context,
    extensions: Extensions,
    heading_ids: Option<IdentifierSet>,
    trace: Option<Trace>,
}

impl<'a> Parser<'a> {
    fn parse(mut self) -> Result<(Vec<Block>, Option<Trace>)> {
        while let Some(&line) = self.lines.get(self.pos) {
            crate::check_deadline(self.context)?;
            let initial = line.strip_prefix('=').and_then(|tail| tail.chars().next());
            if initial.is_some_and(|ch| ch.is_ascii_alphabetic()) {
                self.active = true;
                self.command(line)?;
            } else if initial.is_some_and(is_haskell_alpha) {
                return Err(self.unexpected(self.pos, 1, Some("Pod command")));
            } else if !self.active || blank(line) {
                self.pos += 1;
            } else if line.starts_with([' ', '\t']) {
                let start = self.start(self.pos);
                let (block, end) = self.verbatim();
                self.block(block, (start, end));
            } else {
                let start = self.pos;
                let text = self.paragraph();
                let text = text.trim_end_matches(POD_SPACE);
                let place = self.place(start, text.len());
                let mut parts = self.inline(text, false, start, 0)?;
                if matches!(parts.last(), Some(Inline::Space)) {
                    parts.pop();
                }
                if matches!(parts.first(), Some(Inline::Space)) {
                    parts.remove(0);
                }
                self.block(Block::Para(parts), place);
            }
        }
        if self.frames.len() > 1 {
            return Err(self.diagnostic(self.pos, 0, "end of input", Some("Pod paragraph")));
        }
        let blocks = self
            .frames
            .pop()
            .map_or_else(Vec::new, |frame| frame.blocks);
        Ok((blocks, self.trace))
    }

    fn block(&mut self, block: Block, place: Place) {
        if let Some(trace) = &mut self.trace {
            trace.record(NodeKind::of_block(&block), place);
        }
        self.push(block, place);
    }

    fn push(&mut self, block: Block, place: Place) {
        if let Some(frame) = self.frames.last_mut() {
            if let Some(item) = frame.items.last_mut() {
                item.place.1 = place.1;
                if item.marker == Marker::Empty && item.blocks.is_empty() {
                    item.term_place = item.place;
                }
            }
            frame.blocks().push(block);
        }
    }

    fn start(&self, row: usize) -> usize {
        self.lines.get(row).map_or(self.input.len(), |line| {
            line.as_ptr().addr() - self.input.as_ptr().addr()
        })
    }

    fn place(&self, row: usize, length: usize) -> Place {
        let start = self.start(row);
        (start, start + length)
    }

    fn enter(&mut self, region: Region<'a>, start: usize) -> Result<()> {
        if self.frames.len() > self.context.limits.max_nesting_depth {
            return Err(depth_error());
        }
        self.frames.push(Frame::new(region, start));
        Ok(())
    }

    fn leave(&mut self, row: usize, line: &str) {
        if let Some(frame) = self.frames.pop() {
            let place = (
                frame.start,
                self.start(row) + line.trim_end_matches(POD_SPACE).len(),
            );
            let items: Vec<_> = frame
                .items
                .iter()
                .map(|item| (item.place, item.term_place))
                .collect();
            let block = frame.into_block();
            if let Some(trace) = &mut self.trace {
                trace.record_list(&block, place, &items);
            }
            self.push(block, place);
        }
    }

    fn paragraph(&mut self) -> String {
        let start = self.pos;
        while self.lines.get(self.pos).is_some_and(|line| !blank(line)) {
            self.pos += 1;
        }
        self.lines
            .get(start..self.pos)
            .unwrap_or_default()
            .join("\n")
    }

    fn verbatim(&mut self) -> (Block, usize) {
        let mut text = String::new();
        let end = loop {
            while let Some(&line) = self.lines.get(self.pos).filter(|line| !blank(line)) {
                text.push_str(line);
                text.push('\n');
                self.pos += 1;
            }
            let start = self.pos;
            let end = self.start(start) - 1;
            self.skip_blank();
            if !self
                .lines
                .get(self.pos)
                .is_some_and(|line| line.starts_with([' ', '\t']))
            {
                break end;
            }
            for _ in start..self.pos {
                text.push('\n');
            }
        };
        let block = Block::code_block(Attr::default(), weavon_core::shared::text_owned(text));
        (block, end)
    }

    fn skip_blank(&mut self) {
        while self.lines.get(self.pos).is_some_and(|line| blank(line)) {
            self.pos += 1;
        }
    }

    fn command(&mut self, line: &'a str) -> Result<()> {
        let (command, tail) = weavon_core::shared::str_from(line, 1)
            .split_once(HORIZONTAL_SPACE)
            .unwrap_or((weavon_core::shared::str_from(line, 1), ""));
        weavon_ast::match_name! { command,
            "pod" | "encoding" | "cut" => {
                self.active = command != "cut";
                self.paragraph();
            },
            "head1" | "head2" | "head3" | "head4" | "head5" | "head6" => {
                let first = self.pos;
                let level = i64::from(command.as_bytes().get(4).copied().unwrap_or(0) - b'0');
                let tail = tail.trim_start_matches(HORIZONTAL_SPACE);
                let (text, row, offset, leading_space) = if tail.is_empty() {
                    self.pos += 1;
                    let blank_line = self.lines.get(self.pos).is_some_and(|line| blank(line));
                    if blank_line {
                        self.pos += 1;
                    }
                    let row = self.pos;
                    (self.paragraph(), row, 0, blank_line)
                } else {
                    let row = self.pos;
                    let offset = line.len() - tail.len();
                    let paragraph = self.paragraph();
                    (
                        weavon_core::shared::str_from(&paragraph, offset).into(),
                        row,
                        offset,
                        false,
                    )
                };
                let text = text.trim_end_matches('\n');
                let place = if text.is_empty() {
                    self.place(first, line.trim_end_matches(POD_SPACE).len())
                } else {
                    let end = self.start(row) + offset + text.trim_end_matches(POD_SPACE).len();
                    (self.start(first), end)
                };
                let mut parts = self.inline(text, false, row, offset)?;
                if (leading_space || text.is_empty())
                    && !matches!(parts.first(), Some(Inline::Space))
                {
                    parts.insert(0, Inline::Space);
                }
                let mut attr = Attr::default();
                if let Some(ids) = &mut self.heading_ids {
                    let id = auto_identifier(&parts, self.extensions);
                    if !id.is_empty() {
                        attr.id = ids.unique(&id);
                    }
                }
                self.block(Block::header(level, attr, parts), place);
            },
            "over" => {
                let start = self.start(self.pos);
                self.end_command_line()?;
                self.enter(Region::List, start)?;
            },
            "item" => self.item(line, tail)?,
            "back" => {
                if !matches!(
                    self.frames.last().map(|frame| &frame.region),
                    Some(Region::List)
                ) {
                    return Err(self.diagnostic(self.pos, 5, "\"back\"", Some("Pod paragraph")));
                }
                let row = self.pos;
                self.end_command_line()?;
                self.leave(row, line);
            },
            "begin" => self.begin(line, tail)?,
            "for" => self.for_block(line, tail)?,
            "end" => {
                if let Some(Frame {
                    region: Region::Div(format),
                    ..
                }) = self.frames.last()
                {
                    self.check_end_format(line, tail, format)?;
                    let row = self.pos;
                    self.end_command_line()?;
                    self.leave(row, line);
                } else {
                    return Err(self.diagnostic(self.pos, 4, "\"end\"", Some("Pod paragraph")));
                }
            },
            _ => return Err(self.unknown_command(command)),
        }
        Ok(())
    }

    fn end_command_line(&mut self) -> Result<()> {
        self.pos += 1;
        if self.lines.get(self.pos).is_some_and(|line| !blank(line)) {
            return Err(self.unexpected(self.pos, 0, None));
        }
        Ok(())
    }

    fn item(&mut self, line: &str, tail: &str) -> Result<()> {
        let start = self.pos;
        let Some(frame) = self.frames.last() else {
            return Err(depth_error());
        };
        if frame.region != Region::List {
            return Err(self.diagnostic(start, 5, "\"item\"", Some("Pod paragraph")));
        }
        if !frame.blocks.is_empty() {
            return Err(self.unexpected(start, 1, None));
        }
        let paragraph = self.paragraph();
        let rest = weavon_core::shared::str_from(&paragraph, command_length(line, tail));
        let raw = rest.trim_start_matches(POD_SPACE);
        let offset = paragraph.len() - raw.len();
        let raw = raw.trim_end_matches(POD_SPACE);
        let digits = raw.strip_suffix('.').unwrap_or(raw);
        let marker = match raw {
            "" => Marker::Empty,
            "*" => Marker::Bullet,
            "1" | "1." => Marker::One,
            _ if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) => {
                Marker::Number
            }
            _ => Marker::Term,
        };
        let term = self.inline(raw, true, start, offset)?;
        let place = self.place(start, offset + raw.len());
        if let Some(frame) = self.frames.last_mut() {
            frame.items.push(Item {
                term,
                marker,
                blocks: Vec::new(),
                place,
                term_place: (place.0 + offset, place.1),
            });
        }
        Ok(())
    }

    fn begin(&mut self, line: &str, tail: &'a str) -> Result<()> {
        let format = self.read_format(line, tail)?;
        let first = self.start(self.pos);
        self.end_command_line()?;
        self.skip_blank();
        if format.starts_with(':') {
            return self.enter(Region::Div(format), first);
        }
        let start = self.pos;
        while let Some(&line) = self.lines.get(self.pos) {
            if let Some(tail) = line.strip_prefix("=end") {
                let tail = tail
                    .strip_prefix(HORIZONTAL_SPACE)
                    .ok_or_else(|| self.unexpected(self.pos, "=end".len(), None))?;
                self.check_end_format(line, tail, format)?;
                let mut raw = self
                    .lines
                    .get(start..self.pos)
                    .unwrap_or_default()
                    .join("\n");
                if start < self.pos {
                    raw.push('\n');
                }
                let end = self.start(self.pos) + line.trim_end_matches(POD_SPACE).len();
                self.end_command_line()?;
                let raw = weavon_core::shared::text_owned(raw);
                self.block(Block::raw_block(Format::new(format), raw), (first, end));
                return Ok(());
            }
            self.pos += 1;
        }
        Err(self.diagnostic(self.pos, 0, "end of input", None))
    }

    fn for_block(&mut self, line: &str, tail: &str) -> Result<()> {
        let start = self.pos;
        let format = self.read_format(line, tail)?;
        let column = line.len() - tail.trim_start_matches(HORIZONTAL_SPACE).len() + format.len();
        let paragraph = self.paragraph();
        let raw = weavon_core::shared::str_from(&paragraph, column);
        let place = self.place(start, paragraph.trim_end_matches(POD_SPACE).len());
        if let Some(name) = format.strip_prefix(':') {
            let text = raw.trim_start_matches(POD_SPACE);
            let offset = paragraph.len() - text.len();
            let text = text.trim_end_matches(POD_SPACE);
            if text.is_empty() {
                return Err(self.unexpected(start, column, None));
            }
            if self.frames.len() > self.context.limits.max_nesting_depth {
                return Err(depth_error());
            }
            let parts = self.inline(text, true, start, offset)?;
            if let Some(trace) = &mut self.trace {
                trace.record(NodeKind::Para, (place.0 + offset, place.1));
            }
            self.block(Block::div(class(name), vec![Block::Para(parts)]), place);
        } else {
            let raw = weavon_core::shared::text_owned(weavon_ast::join_text!(raw, "\n"));
            self.block(Block::raw_block(Format::new(format), raw), place);
        }
        Ok(())
    }

    fn read_format<'b>(&self, line: &str, tail: &'b str) -> Result<&'b str> {
        let tail = tail.trim_start_matches(HORIZONTAL_SPACE);
        let name = tail.strip_prefix(':').unwrap_or(tail);
        let length = name
            .find(|ch: char| !(is_haskell_alphanum(ch) || matches!(ch, '-' | '_')))
            .unwrap_or(name.len());
        if length == 0 {
            return Err(self.unexpected(self.pos, line.len() - name.len(), None));
        }
        Ok(weavon_core::shared::str_to(
            tail,
            tail.len() - name.len() + length,
        ))
    }

    fn check_end_format(&self, line: &str, tail: &str, format: &str) -> Result<()> {
        if let Some(rest) = tail.strip_prefix(format) {
            let rest = rest.trim_start_matches(HORIZONTAL_SPACE);
            if rest.is_empty() {
                return Ok(());
            }
            return Err(self.unexpected(self.pos, line.len() - rest.len(), None));
        }
        let common = common_prefix_length(tail, format);
        Err(self.unexpected(self.pos, line.len() - tail.len() + common, None))
    }

    fn inline(
        &mut self,
        text: &str,
        extra_depth: bool,
        row: usize,
        offset: usize,
    ) -> Result<Vec<Inline>> {
        let limit = self
            .context
            .limits
            .max_nesting_depth
            .saturating_sub(self.frames.len() - 1 + usize::from(extra_depth));
        let start = self.start(row) + offset;
        let trace = self.trace.as_mut().map(|trace| trace.inlines(start));
        inlines::parse(text, limit, self.extensions, trace).map_err(|error| match error {
            inlines::InlineError::Unclosed => {
                self.diagnostic(self.pos + 1, 0, "'\\n'", Some("Pod paragraph"))
            }
            inlines::InlineError::UrlSpace(pos) => {
                let before = weavon_core::shared::str_to(text, pos);
                let (line, column) =
                    before
                        .rsplit_once('\n')
                        .map_or((row, offset + pos), |(pre, tail)| {
                            (
                                row + pre.bytes().filter(|&byte| byte == b'\n').count() + 1,
                                tail.len(),
                            )
                        });
                self.unexpected(
                    line,
                    column,
                    (offset == 0 || line != row).then_some("Pod paragraph"),
                )
            }
            inlines::InlineError::Parse(error) => error,
        })
    }

    fn unknown_command(&self, command: &str) -> BoxError {
        const COMMANDS: &str =
            "pod encoding cut head1 head2 head3 head4 head5 head6 over item back begin for end";
        let longest = COMMANDS
            .split(' ')
            .map(|known| common_prefix_length(known, command))
            .max()
            .unwrap_or(0);
        self.unexpected(
            self.pos,
            1 + longest,
            (longest == 0).then_some("Pod command"),
        )
    }

    fn unexpected(&self, line: usize, offset: usize, expected: Option<&str>) -> BoxError {
        let text = self.lines.get(line).copied().unwrap_or("");
        let character = weavon_core::shared::str_from(text, floor_char_boundary(text, offset))
            .chars()
            .next()
            .unwrap_or('\n');
        self.diagnostic(line, offset, &quoted_character(character), expected)
    }

    fn diagnostic(
        &self,
        line: usize,
        offset: usize,
        unexpected: &str,
        expected: Option<&str>,
    ) -> BoxError {
        let text = self.lines.get(line).copied().unwrap_or("");
        let offset = floor_char_boundary(text, offset);
        let column = weavon_core::shared::str_to(text, offset).chars().count() + 1;
        let start = self
            .lines
            .iter()
            .take(line)
            .map(|line| line.len() + 1)
            .sum::<usize>()
            .min(self.input.len());
        let source = self
            .names
            .partition_point(|(position, _)| *position <= start);
        let (source_start, name) = source
            .checked_sub(1)
            .map_or((0, ""), |i| self.names.copy_at(i));
        let row = line + 1
            - weavon_core::shared::str_to(self.input, source_start)
                .bytes()
                .filter(|&byte| byte == b'\n')
                .count();
        let mut message = String::from("Error at ");
        if !name.is_empty() {
            weavon_data::push_debug_str(&mut message, name);
            message.push(' ');
        }
        message.push_str("(line ");
        weavon_data::push_usize(&mut message, row);
        message.push_str(", column ");
        weavon_data::push_usize(&mut message, column);
        weavon_data::push2(&mut message, "):\nunexpected ", unexpected);
        if let Some(expected) = expected {
            weavon_data::push2(&mut message, "\nexpecting ", expected);
        }
        weavon_data::push2(&mut message, "\n", text);
        message.push('\n');
        for _ in 1..column {
            message.push(' ');
        }
        message.push('^');
        Error::Parse(weavon_core::shared::text_owned(message)).into()
    }
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn command_length(line: &str, tail: &str) -> usize {
    line.len() - tail.len()
}

fn common_prefix_length(left: &str, right: &str) -> usize {
    left.bytes()
        .zip(right.bytes())
        .take_while(|(a, b)| a == b)
        .count()
}

fn blank(line: &str) -> bool {
    line.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}
