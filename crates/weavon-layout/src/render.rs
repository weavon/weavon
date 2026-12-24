// Ported from `doclayout` 0.6 (BSD-3-Clause), Copyright John MacFarlane.
// See third_party/licences/doclayout.txt.
//! The layout engine: it flattens a [`Doc`] into a list of items and lays
//! the items out into lines.

use std::borrow::Cow;

use weavon_layout_core::Stop;

use crate::style::Font;
use crate::width::{char_width, chars_length, is_space, str_length};
use crate::{Doc, Node};

mod flatten;
#[cfg(test)]
mod tests;

use flatten::{Flat, dispose, flatten, join_breaks, normalize, trim_list_end};

/// A run of output text with one font and one link target.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Attr {
    pub(crate) link: Option<String>,
    pub(crate) font: Font,
    pub(crate) text: String,
}

/// The style of the output text from `start` to the next run.
struct Run {
    start: usize,
    font: Font,
    link: Option<String>,
}

/// The text of a layout with its styles, within a byte limit.
pub(crate) struct Output {
    text: String,
    runs: Vec<Run>,
    remaining_bytes: Option<usize>,
    limit_exceeded: bool,
}

impl Output {
    fn new(remaining_bytes: Option<usize>) -> Output {
        Output {
            text: String::new(),
            runs: Vec::new(),
            remaining_bytes,
            limit_exceeded: false,
        }
    }

    fn fits(&mut self, bytes: usize) -> bool {
        if self.remaining_bytes.is_some_and(|limit| bytes > limit) {
            self.limit_exceeded = true;
        }
        !self.limit_exceeded
    }

    fn push(&mut self, text: &str, font: Font, link: Option<&str>) {
        if text.is_empty() || !self.fits(text.len()) {
            return;
        }
        if let Some(remaining) = &mut self.remaining_bytes {
            *remaining -= text.len();
        }
        if self
            .runs
            .last()
            .is_none_or(|run| run.font != font || run.link.as_deref() != link)
        {
            self.runs.push(Run {
                start: self.text.len(),
                font,
                link: link.map(str::to_owned),
            });
        }
        self.text.push_str(text);
    }

    fn push_plain(&mut self, text: &str) {
        self.push(text, Font::default(), None);
    }

    /// The runs with their text.
    fn pieces(&self) -> impl Iterator<Item = (&Run, &str)> {
        let ends = self.runs.iter().skip(1).map(|run| run.start);
        self.runs
            .iter()
            .zip(ends.chain([self.text.len()]))
            .map(|(run, end)| (run, self.text.get(run.start..end).unwrap_or_default()))
    }

    /// The text without its styles.
    pub(crate) fn into_text(self) -> String {
        self.text
    }
}

/// One output line of a block.
pub(crate) type Line = Vec<Attr>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BlockLine {
    pub(crate) spaces: isize,
    pub(crate) line: Line,
}

pub(crate) fn line_length(line: &[Attr]) -> isize {
    match line {
        [attr] => str_length(&attr.text),
        _ => chars_length(line.iter().flat_map(|attr| attr.text.chars())),
    }
}

/// The length of a block line with the spaces before it.
fn indented_length(BlockLine { spaces, line }: &BlockLine) -> isize {
    if *spaces > 0 {
        // A combining character has no width after a space.
        let chars = line.iter().flat_map(|attr| attr.text.chars());
        chars_length(std::iter::once(' ').chain(chars)).wrapping_add(spaces - 1)
    } else {
        line_length(line)
    }
}

fn line_starts_blank(line: &[Attr]) -> bool {
    line.iter()
        .flat_map(|attr| attr.text.chars())
        .next()
        .is_some_and(is_space)
}

fn text_starts_blank(text: &str) -> bool {
    text.chars().next().is_some_and(is_space)
}

struct Prefix<'a> {
    text: Cow<'a, str>,
    trimmed_len: usize,
    length: isize,
}

impl<'a> Prefix<'a> {
    fn new(text: impl Into<Cow<'a, str>>) -> Self {
        let text = text.into();
        let length = if text.as_bytes().iter().all(|&byte| byte == b' ') {
            to_isize(text.len())
        } else {
            str_length(&text)
        };
        let trimmed_len = text.trim_end_matches(is_space).len();
        Self {
            text,
            trimmed_len,
            length,
        }
    }

    fn owned_bytes(&self) -> usize {
        match &self.text {
            Cow::Owned(text) => text.len(),
            Cow::Borrowed(_) => 0,
        }
    }
}

struct State<'a> {
    output: Output,
    prefix: Prefix<'a>,
    prefix_bytes: usize,
    use_prefix: bool,
    line_length: Option<isize>,
    column: isize,
    newlines: usize,
    fonts: Vec<Font>,
    link: Option<&'a str>,
    /// The open links in `link`. They have no effect.
    inner_links: usize,
}

impl<'a> State<'a> {
    fn font(&self) -> Font {
        self.fonts.last().copied().unwrap_or_default()
    }

    fn newline(&mut self) {
        if self.column == 0 && self.use_prefix {
            self.output
                .push_plain(&self.prefix.text[..self.prefix.trimmed_len]);
        }
        self.output.push_plain("\n");
        self.column = 0;
        self.newlines += 1;
    }

    /// Writes the prefix at the start of a line.
    fn start_line(&mut self, font: Font) {
        if self.column != 0 {
            return;
        }
        if self.use_prefix {
            self.output.push_plain(&self.prefix.text);
        }
        // Text with a style starts after the prefix, also when `flush` leaves the prefix out.
        if self.use_prefix && !self.prefix.text.is_empty() || font != Font::default() {
            self.column = self.prefix.length;
        }
    }

    fn out_text(&mut self, width: isize, text: &str) {
        let font = self.font();
        self.start_line(font);
        self.output.push(text, font, self.link);
        self.column = self.column.wrapping_add(width);
        self.newlines = 0;
    }

    /// Lays out the items. Each nested list is a frame on an explicit
    /// stack, so the nesting depth does not use the call stack.
    fn render_list(&mut self, items: Vec<Flat<'a>>, stop: &mut Option<Stop>) {
        let mut frames = vec![Frame {
            items,
            next: 0,
            restore: Restore::Nothing,
        }];
        while let Some(frame) = frames.last_mut() {
            if self.output.limit_exceeded || stopped(stop) {
                self.output.limit_exceeded = true;
                break;
            }
            if frame.next >= frame.items.len() {
                if let Some(done) = frames.pop() {
                    match done.restore {
                        Restore::Nothing => {}
                        Restore::Prefix(prefix) => {
                            self.prefix_bytes -= self.prefix.owned_bytes();
                            self.prefix = prefix;
                        }
                        Restore::UsePrefix(use_prefix) => self.use_prefix = use_prefix,
                    }
                }
                continue;
            }
            if let Some(child) = self.step(frame, stop) {
                frames.push(child);
            }
        }
        for frame in frames {
            dispose(frame.items);
        }
    }

    /// Lays out the next item of `frame`. Returns a frame for the content of
    /// the item when the item has content to lay out.
    fn step(&mut self, frame: &mut Frame<'a>, stop: &mut Option<Stop>) -> Option<Frame<'a>> {
        let i = frame.next;
        frame.next = i + 1;
        let items = &mut frame.items;
        let item = items.get_mut(i)?;
        match item {
            Flat::Text(width, text) => {
                let (width, text) = (*width, *text);
                self.out_text(width, text);
            }
            Flat::StyleOpen(style) => {
                let font = self.font().with(*style);
                self.fonts.push(font);
            }
            Flat::StyleClose => {
                self.fonts.pop();
            }
            Flat::LinkOpen(target) => {
                if self.link.is_none() {
                    self.link = Some(*target);
                } else {
                    self.inner_links += 1;
                }
            }
            Flat::LinkClose => {
                if !self.close_inner_link(item) {
                    self.link = None;
                }
            }
            Flat::Prefixed(prefixed) => {
                let (prefix, inner) = &mut **prefixed;
                let combined = if self.prefix.text.is_empty() {
                    Cow::Borrowed(*prefix)
                } else {
                    let len = self.prefix.text.len().saturating_add(prefix.len());
                    if !self.output.fits(self.prefix_bytes.saturating_add(len)) {
                        return None;
                    }
                    Cow::Owned(format!("{}{prefix}", self.prefix.text))
                };
                let prefix = Prefix::new(combined);
                self.prefix_bytes += prefix.owned_bytes();
                let saved = std::mem::replace(&mut self.prefix, prefix);
                return Some(Frame::new(
                    normalize(std::mem::take(inner)),
                    Restore::Prefix(saved),
                ));
            }
            Flat::Flush(inner) => {
                let inner = std::mem::take(inner);
                let saved = self.use_prefix;
                self.use_prefix = false;
                return Some(Frame::new(normalize(inner), Restore::UsePrefix(saved)));
            }
            Flat::BeforeNonBlank(inner) => {
                let inner = std::mem::take(inner);
                let next = items.iter().skip(i + 1).find(|x| x.is_printable());
                if next.is_some_and(|x| !x.starts_blank()) {
                    return Some(Frame::new(normalize(inner), Restore::Nothing));
                }
                dispose(inner);
            }
            Flat::BlankLines(num) => {
                let num = to_isize(*num);
                let newlines = to_isize(self.newlines);
                if newlines <= num {
                    let count = 1isize.wrapping_add(num).wrapping_sub(newlines);
                    let trimmed = if self.use_prefix {
                        self.prefix.trimmed_len
                    } else {
                        0
                    };
                    let lines = usize::try_from(count).unwrap_or(0);
                    let prefixed = lines.saturating_sub(usize::from(self.column != 0));
                    let bytes = lines.saturating_add(trimmed.saturating_mul(prefixed));
                    if !self.output.fits(bytes) {
                        return None;
                    }
                    for _ in 0..count {
                        self.newline();
                    }
                }
            }
            Flat::CarriageReturn => {
                if self.newlines == 0 {
                    self.newline();
                }
            }
            Flat::NewLine => self.newline(),
            Flat::BreakingSpace => {
                let j = self.run_end(items, i, |x| matches!(x, Flat::BreakingSpace));
                let wraps = self.line_length.is_some_and(|limit| {
                    let word = items.iter().skip(j).take_while(|x| !x.is_breakable());
                    let end = word.fold(self.column.wrapping_add(1), |end, x| {
                        end.wrapping_add(x.offset())
                    });
                    end > limit
                });
                if wraps {
                    self.newline();
                } else if self.column > 0 {
                    self.out_text(1, " ");
                }
                frame.next = j;
            }
            Flat::AfterBreak(inner) => {
                let inner = std::mem::take(inner);
                if self.newlines > 0 {
                    return Some(Frame::new(inner, Restore::Nothing));
                }
            }
            Flat::Block(..) | Flat::VFill(..) => {
                let j = self.run_end(items, i, Flat::is_block);
                crate::steps::count(j - i);
                frame.next = j;
                self.render_blocks(items.get(i..j).unwrap_or_default(), stop);
            }
        }
        None
    }

    /// Returns the end of the run of items of one kind that starts at `start`.
    /// The end of a link in a link does not end the run.
    fn run_end(&mut self, items: &[Flat<'a>], start: usize, same: fn(&Flat<'a>) -> bool) -> usize {
        let mut end = start + 1;
        while items
            .get(end)
            .is_some_and(|x| same(x) || self.close_inner_link(x))
        {
            end += 1;
        }
        end
    }

    /// Ends a link in a link when `item` is its end.
    fn close_inner_link(&mut self, item: &Flat<'a>) -> bool {
        let closes = self.inner_links > 0 && matches!(item, Flat::LinkClose);
        self.inner_links -= usize::from(closes);
        closes
    }

    /// Writes adjacent blocks line by line. Each line starts at the current
    /// column, and a line without text is left out.
    fn render_blocks(&mut self, blocks: &[Flat<'a>], stop: &mut Option<Stop>) {
        let mut outer = None;
        let indent = self.column.wrapping_sub(self.prefix.length);
        if indent > 0 {
            let indent = indent.unsigned_abs();
            let len = self.prefix.text.len().saturating_add(indent);
            if !self.output.fits(self.prefix_bytes.saturating_add(len)) {
                return;
            }
            let mut text = String::with_capacity(len);
            text.push_str(&self.prefix.text);
            text.extend(std::iter::repeat_n(' ', indent));
            let prefix = Prefix {
                text: Cow::Owned(text),
                trimmed_len: self.prefix.trimmed_len,
                length: self.column,
            };
            outer = Some(std::mem::replace(&mut self.prefix, prefix));
        }
        let height = blocks.iter().map(Flat::height).max().unwrap_or(0);
        let mut line = BlockRow::default();
        for row in 0..height {
            if self.output.limit_exceeded || stopped(stop) {
                self.output.limit_exceeded = true;
                break;
            }
            self.render_row(blocks, row, &mut line);
        }
        if let Some(outer) = outer {
            self.prefix = outer;
        }
    }

    fn render_row(&mut self, blocks: &[Flat<'a>], row: usize, line: &mut BlockRow) {
        let mut gap = 0;
        for block in blocks.iter().filter(|item| item.is_block()) {
            self.row_spaces(line, gap);
            let length = match block {
                Flat::Block(_, lines) => lines.get(row).map_or(0, |block_line| {
                    self.row_spaces(line, block_line.spaces);
                    for attr in &block_line.line {
                        self.row_text(line, &attr.text, attr.font, attr.link.as_deref());
                    }
                    indented_length(block_line)
                }),
                Flat::VFill(_, text) => {
                    self.row_text(line, text, self.font(), self.link);
                    str_length(text)
                }
                _ => 0,
            };
            gap = block.offset().wrapping_sub(length);
        }
        if let Some(start) = line.start.take() {
            let text = self.output.text.get(start..).unwrap_or_default();
            self.column = self.column.wrapping_add(str_length(text));
            self.newlines = 0;
            line.is_below = true;
        }
    }

    fn row_spaces(&mut self, line: &mut BlockRow, count: isize) {
        let count = usize::try_from(count).unwrap_or(0);
        if let Some(spaces) = SPACES.get(..count) {
            self.row_text(line, spaces, Font::default(), None);
        } else if self.output.fits(count) {
            self.row_text(line, &" ".repeat(count), Font::default(), None);
        }
    }

    /// Writes a part of a block line. The first part with text starts the line.
    fn row_text(&mut self, line: &mut BlockRow, text: &str, font: Font, link: Option<&str>) {
        if text.is_empty() {
            return;
        }
        if line.start.is_none() {
            if line.is_below {
                self.newline();
            }
            self.start_line(Font::default());
            line.start = Some(self.output.text.len());
        }
        self.output.push(text, font, link);
    }
}

const SPACES: &str = "                                                                ";

/// The state of the lines that adjacent blocks write.
#[derive(Default)]
struct BlockRow {
    /// Where the text of the current line starts in the output.
    start: Option<usize>,
    /// Whether a line with text is above.
    is_below: bool,
}

/// What to reset when a frame ends.
enum Restore<'a> {
    Nothing,
    Prefix(Prefix<'a>),
    UsePrefix(bool),
}

/// A list of items that the layout engine works through.
struct Frame<'a> {
    items: Vec<Flat<'a>>,
    next: usize,
    restore: Restore<'a>,
}

impl<'a> Frame<'a> {
    fn new(items: Vec<Flat<'a>>, restore: Restore<'a>) -> Frame<'a> {
        Frame {
            items,
            next: 0,
            restore,
        }
    }
}

fn to_isize(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}

fn owned_break(item: &Flat<'_>) -> Option<Flat<'static>> {
    Some(match item {
        Flat::BreakingSpace => Flat::BreakingSpace,
        Flat::CarriageReturn => Flat::CarriageReturn,
        Flat::NewLine => Flat::NewLine,
        Flat::BlankLines(n) => Flat::BlankLines(*n),
        _ => return None,
    })
}

pub(crate) struct Stream {
    output: Output,
    line_length: Option<isize>,
    stop: Option<Stop>,
    column: isize,
    newlines: usize,
    carry: Vec<Flat<'static>>,
    pending: Doc,
    chomp: bool,
}

impl Stream {
    pub(crate) fn new(
        line_length: Option<isize>,
        remaining_bytes: Option<usize>,
        stop: Option<Stop>,
    ) -> Stream {
        Stream {
            output: Output::new(remaining_bytes),
            line_length,
            stop,
            column: 0,
            newlines: 2,
            carry: Vec::new(),
            pending: Doc::default(),
            chomp: false,
        }
    }

    pub(crate) fn chomp_end(&mut self) {
        self.chomp = true;
    }

    pub(crate) fn set_stop(&mut self, stop: Option<Stop>) {
        self.stop = stop;
    }

    pub(crate) fn push(&mut self, doc: Doc) {
        if self.output.limit_exceeded {
            return;
        }
        if is_safe_split(&self.pending, &doc) {
            let part = std::mem::take(&mut self.pending);
            self.lay_out(&part, false);
        }
        self.pending += doc;
    }

    fn lay_out(&mut self, doc: &Doc, last: bool) {
        let carry = std::mem::take(&mut self.carry);
        let already_joined = carry.len();
        let Some(list) = flatten(carry, doc, &mut self.stop) else {
            self.output.limit_exceeded = true;
            return;
        };
        let mut list = join_breaks(list, already_joined);
        if last {
            list = trim_list_end(list);
        } else {
            let head = list
                .iter()
                .rposition(|item| owned_break(item).is_none())
                .map_or(0, |index| index + 1);
            self.carry = list[head..].iter().filter_map(owned_break).collect();
            list.truncate(head);
        }
        let mut state = State {
            output: std::mem::replace(&mut self.output, Output::new(None)),
            prefix: Prefix::new(""),
            prefix_bytes: 0,
            use_prefix: true,
            line_length: self.line_length,
            column: self.column,
            newlines: self.newlines,
            fonts: Vec::new(),
            link: None,
            inner_links: 0,
        };
        let start = state.output.text.len();
        state.render_list(list, &mut self.stop);
        self.output = state.output;
        crate::spend_kept(self.output.text.len() - start);
        self.column = state.column;
        self.newlines = state.newlines;
    }

    pub(crate) fn finish(mut self) -> Option<Output> {
        if !self.output.limit_exceeded {
            let mut part = std::mem::take(&mut self.pending);
            if self.chomp {
                part = crate::chomp(part);
            }
            self.lay_out(&part, true);
        }
        (!self.output.limit_exceeded).then_some(self.output)
    }
}

fn is_safe_split(pending: &Doc, next: &Doc) -> bool {
    crate::item_count(pending) >= crate::PART_ITEMS
        && !only_breaks(next)
        && (edge_is_break(next, <[Doc]>::first) || edge_is_break(pending, <[Doc]>::last))
}

fn only_breaks(doc: &Doc) -> bool {
    let is_break = |node: &Node| {
        matches!(
            node,
            Node::Empty
                | Node::BreakingSpace
                | Node::CarriageReturn
                | Node::NewLine
                | Node::BlankLines(_)
        )
    };
    let Node::Concat(items, _) = &doc.0 else {
        return is_break(&doc.0);
    };
    if items
        .iter()
        .any(|item| !is_break(&item.0) && !matches!(item.0, Node::Concat(..)))
    {
        return false;
    }
    let mut nodes: Vec<&Node> = items.iter().map(|item| &item.0).collect();
    while let Some(node) = nodes.pop() {
        match node {
            Node::Concat(items, _) => nodes.extend(items.iter().map(|item| &item.0)),
            node if is_break(node) => {}
            _ => return false,
        }
    }
    true
}

fn edge_is_break(doc: &Doc, edge: fn(&[Doc]) -> Option<&Doc>) -> bool {
    let mut node = &doc.0;
    loop {
        match node {
            Node::Concat(items, _) => match edge(items) {
                Some(item) => node = &item.0,
                None => return false,
            },
            Node::BreakingSpace | Node::CarriageReturn | Node::NewLine | Node::BlankLines(_) => {
                return true;
            }
            _ => return false,
        }
    }
}

fn stopped(stop: &mut Option<Stop>) -> bool {
    stop.as_mut().is_some_and(Stop::step)
}

/// Lays out a document, or returns `None` when the text passes the byte limit
/// or a stop ends the layout.
pub(crate) fn layout(
    doc: &Doc,
    line_length: Option<isize>,
    max_bytes: Option<usize>,
    stop: Option<Stop>,
) -> Option<Output> {
    let mut stream = Stream::new(line_length, max_bytes, stop);
    stream.lay_out(doc, true);
    (!stream.output.limit_exceeded).then_some(stream.output)
}

pub(crate) fn encode_ansi(output: &Output, max_bytes: usize) -> Option<String> {
    const OSC8_BYTES: usize = "\x1b]8;;\x1b\\".len();
    const RESET_BYTES: usize = "\x1b[0m".len() + OSC8_BYTES;
    let budget = max_bytes.checked_sub(RESET_BYTES)?;
    let mut out = String::with_capacity(output.text.len());
    let mut sgr = String::new();
    let mut link: Option<&str> = None;
    let mut font = Font::default();
    for (run, text) in output.pieces() {
        sgr.clear();
        if run.font != font {
            font = run.font;
            font.write_sgr(&mut sgr);
        }
        let run_link = run.link.as_deref();
        let link_bytes = if run_link != link {
            OSC8_BYTES.saturating_add(run_link.map_or(0, str::len))
        } else {
            0
        };
        if text
            .len()
            .saturating_add(sgr.len())
            .saturating_add(link_bytes)
            > budget.saturating_sub(out.len())
        {
            return None;
        }
        out.push_str(&sgr);
        if run_link != link {
            link = run_link;
            crate::style::write_osc8(link, &mut out);
        }
        out.push_str(text);
    }
    Font::default().write_sgr(&mut out);
    crate::style::write_osc8(None, &mut out);
    Some(out)
}

/// Splits the text into lines at each newline.
fn split_lines(mut output: Output, max_lines: usize) -> Option<Vec<Line>> {
    if let [_] = output.runs.as_slice()
        && !output.text.contains('\n')
    {
        let run = output.runs.pop()?;
        return Some(vec![vec![Attr {
            link: run.link,
            font: run.font,
            text: output.text,
        }]]);
    }
    let mut lines = Vec::new();
    let mut current = Vec::new();
    for (run, text) in output.pieces() {
        for (index, piece) in text.split('\n').enumerate() {
            if index > 0 {
                if lines.len() == max_lines {
                    return None;
                }
                lines.push(std::mem::take(&mut current));
            }
            if !piece.is_empty() {
                current.push(Attr {
                    link: run.link.clone(),
                    font: run.font,
                    text: piece.to_owned(),
                });
            }
        }
    }
    lines.push(current);
    Some(lines)
}

/// Splits each line that is wider than `width` into lines of at most
/// `width` columns. A character of width 0 never starts a new line.
pub(crate) fn chop(width: isize, output: Output, max_lines: usize) -> Option<Vec<Line>> {
    let mut lines = split_lines(output, max_lines)?;
    if lines.last().is_some_and(|line| line_length(line) == 0) {
        lines.pop();
    }
    if lines.iter().all(|line| line_length(line) <= width) {
        return (lines.len() <= max_lines).then_some(lines);
    }
    let mut out = Vec::new();
    for line in lines {
        if out.len() == max_lines {
            return None;
        }
        if line_length(&line) <= width {
            out.push(line);
            continue;
        }
        let mut used = 0;
        let mut current: Line = Vec::new();
        for attr in line {
            let mut pending = String::new();
            for c in attr.text.chars() {
                let cw = isize::try_from(char_width(c)).unwrap_or(0);
                if used + cw > width && used > 0 {
                    if !pending.is_empty() {
                        current.push(Attr {
                            link: attr.link.clone(),
                            font: attr.font,
                            text: std::mem::take(&mut pending),
                        });
                    }
                    out.push(std::mem::take(&mut current));
                    if out.len() == max_lines {
                        return None;
                    }
                    used = cw;
                } else {
                    used += cw;
                }
                pending.push(c);
            }
            if !pending.is_empty() {
                current.push(Attr {
                    link: attr.link,
                    font: attr.font,
                    text: pending,
                });
            }
        }
        out.push(current);
    }
    Some(out)
}
