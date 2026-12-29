use weavon_core::shared::IntoText as _;
use weavon_core::shared::PushCold as _;

mod destinations;

use std::collections::HashMap;

use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::source::NodeKind;
use weavon_ast::{
    Attr, Block, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Pandoc, Target,
};
use weavon_core::{Context, LogMessage, MediaItem, ReaderOptions, SourceSpan, Sources};

use crate::blocks::{Budget, Flow, ListItem, Trace, Traced};
use crate::lexer::{self, CodePage, Token, Word};

#[derive(Clone, Copy)]
struct State {
    style: u8,
    hidden: bool,
    uppercase: bool,
    html_rtf: bool,
    cell_note: bool,
    font: i64,
    code_page: CodePage,
    fallback: usize,
    para: Paragraph,
}

impl Default for State {
    fn default() -> Self {
        Self {
            style: 0,
            hidden: false,
            uppercase: false,
            html_rtf: false,
            cell_note: false,
            font: 0,
            code_page: CodePage::default(),
            fallback: 1,
            para: Paragraph::default(),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Paragraph {
    level: Option<i64>,
    rtl: bool,
    table: usize,
    list: Option<i64>,
    list_level: usize,
}

const BOLD: u8 = 1;
const ITALIC: u8 = 2;
const UNDERLINE: u8 = 4;
const STRIKE: u8 = 8;
const SUPER: u8 = 16;
const SUB: u8 = 32;
const CAPS: u8 = 64;
const MONO: u8 = 128;

#[derive(Default)]
struct Runs {
    parts: Vec<(u8, SourceSpan, Vec<Inline>)>,
    text: String,
    span: SourceSpan,
    at: SourceSpan,
    traced: Traced,
    style: u8,
    /// Pandoc puts the bookmark around each run.
    anchor: Option<String>,
    first: Option<(Option<i64>, u8)>,
    /// Pandoc drops bold and italic from a heading when all its runs have them.
    plain: u8,
}

impl Runs {
    fn flush(&mut self, link: Option<&str>) {
        if self.text.is_empty() {
            return;
        }
        let items = if self.style & MONO != 0 {
            let text = std::mem::take(&mut self.text);
            vec![Inline::code(Attr::default(), text.into_text())]
        } else {
            words(&self.text)
        };
        self.text.clear();
        self.push(items, self.style, self.span, link);
    }

    fn note_run(&mut self, level: Option<i64>, style: u8) {
        self.first.get_or_insert((level, style)).1 &= style;
    }

    fn push(&mut self, mut items: Vec<Inline>, style: u8, span: SourceSpan, link: Option<&str>) {
        if let Some(id) = &self.anchor {
            items = vec![Inline::span(Attr::new(id, vec![], vec![]), items)];
        }
        if let Some(url) = link {
            items = vec![Inline::link(Attr::default(), items, Target::new(url, ""))];
        }
        self.parts.push((style, span, items));
    }

    fn set_style(&mut self, style: u8, link: Option<&str>) {
        if self.style != style {
            self.flush(link);
            self.style = style;
        }
    }

    fn inline(&mut self, inline: Inline, style: u8, link: Option<&str>) {
        self.flush(link);
        if matches!(inline, Inline::LineBreak | Inline::Note(_)) {
            self.parts.push((0, self.at, vec![inline]));
        } else {
            self.push(vec![inline], style, self.at, link);
        }
    }

    fn take(&mut self, link: Option<&str>) -> Vec<Inline> {
        self.flush(link);
        let mut inlines = Vec::new();
        let mut outer = 0;
        for (style, span, mut items) in self.parts.drain(..) {
            let active = style & !self.plain;
            for flag in [UNDERLINE, CAPS, SUPER, SUB, STRIKE, ITALIC, BOLD] {
                if active & flag != 0 {
                    items = vec![wrap_mark(flag, items)];
                }
            }
            let traced = &mut self.traced;
            traced.span = if traced.span.is_empty() {
                span
            } else {
                traced.span.cover(span)
            };
            let records = if span.is_empty() {
                Vec::new()
            } else {
                nested_kinds(&items)
            };
            let joined = append(&mut inlines, items);
            if joined {
                if let Some((_, whole)) = traced.inlines.get_mut(outer) {
                    *whole = whole.cover(span);
                }
            } else {
                outer = traced.inlines.len();
            }
            let records = records.into_iter().skip(usize::from(joined));
            traced.inlines.extend(records.map(|kind| (kind, span)));
        }
        inlines
    }
}

fn nested_kinds(items: &[Inline]) -> Vec<NodeKind> {
    let mut kinds = Vec::new();
    let mut items = items;
    while let [item] = items
        && !matches!(item, Inline::Str(_) | Inline::Space | Inline::LineBreak)
    {
        kinds.push(NodeKind::of_inline(item));
        items = match item {
            Inline::Strong(inner)
            | Inline::Emph(inner)
            | Inline::Strikeout(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner)
            | Inline::SmallCaps(inner)
            | Inline::Underline(inner) => inner,
            Inline::Link(link) => &link.1,
            Inline::Span(span) => &span.1,
            _ => &[],
        };
    }
    kinds
}

/// Pandoc nests the marks of a run from the innermost mark to the outermost.
fn wrap_mark(flag: u8, items: Vec<Inline>) -> Inline {
    match flag {
        UNDERLINE => Inline::Underline(items),
        CAPS => Inline::SmallCaps(items),
        SUPER => Inline::Superscript(items),
        SUB => Inline::Subscript(items),
        STRIKE => Inline::Strikeout(items),
        ITALIC => Inline::Emph(items),
        _ => Inline::Strong(items),
    }
}

fn extend(items: &mut Vec<Inline>, mut run: Vec<Inline>) {
    if items.is_empty() {
        *items = run;
    } else {
        items.append(&mut run);
    }
}

fn append(items: &mut Vec<Inline>, mut run: Vec<Inline>) -> bool {
    if let (Some(last), [first]) = (items.last_mut(), &mut run[..])
        && std::mem::discriminant(last) == std::mem::discriminant(first)
        && let (
            Inline::Strong(before)
            | Inline::Emph(before)
            | Inline::Strikeout(before)
            | Inline::Superscript(before)
            | Inline::Subscript(before)
            | Inline::Underline(before),
            Inline::Strong(after)
            | Inline::Emph(after)
            | Inline::Strikeout(after)
            | Inline::Superscript(after)
            | Inline::Subscript(after)
            | Inline::Underline(after),
        ) = (last, first)
    {
        before.append(after);
        true
    } else {
        extend(items, run);
        false
    }
}

fn words(mut text: &str) -> Vec<Inline> {
    let spaces = text.bytes().filter(|byte| matches!(byte, b' ' | b'\t'));
    let mut inlines = Vec::with_capacity(2 * spaces.count() + 1);
    loop {
        let bytes = text.bytes();
        let end = bytes
            .take_while(|byte| !matches!(byte, b' ' | b'\t'))
            .count();
        if end > 0 {
            let word = weavon_core::shared::str_to(text, end);
            inlines.push(Inline::Str(weavon_core::shared::text_from(word)));
        }
        if end == text.len() {
            return inlines;
        }
        if !matches!(inlines.last(), Some(Inline::Space)) {
            inlines.push(Inline::Space);
        }
        text = weavon_core::shared::str_from(text, end + 1);
    }
}

fn code_text(items: &[Inline]) -> Option<weavon_ast::Text> {
    let mut text = String::new();
    for item in items {
        match item {
            Inline::Code(code) => text.push_str(&code.1),
            Inline::LineBreak => text.push('\n'),
            _ => return None,
        }
    }
    Some(text.into_text())
}

fn trim(items: &mut Vec<Inline>) {
    items.dedup_by(|current, prior| match (&mut *current, &mut *prior) {
        (Inline::Space, Inline::Space | Inline::LineBreak) => true,
        (Inline::LineBreak, Inline::Space) => {
            std::mem::swap(current, prior);
            true
        }
        (Inline::Str(after), Inline::Str(before)) => {
            before.push_str_cold(after);
            true
        }
        _ => false,
    });
    if items.first() == Some(&Inline::Space) {
        items.remove(0);
    }
    if matches!(items.last(), Some(Inline::Space | Inline::LineBreak)) {
        items.pop();
    }
}

#[derive(Default)]
struct Output {
    runs: Runs,
    inlines: Vec<Inline>,
    bookmark: Option<String>,
    marker: Option<SourceSpan>,
    high_surrogate: Option<u16>,
    prose: bool,
    para: Paragraph,
    flow: Flow,
    inline_depth: usize,
}

impl Output {
    fn bookmark_part(&mut self, link: Option<&str>) {
        let items = self.runs.take(link);
        if let Some(id) = &self.bookmark
            && !items.is_empty()
        {
            self.inlines
                .push(Inline::span(Attr::new(id, vec![], vec![]), items));
        } else {
            extend(&mut self.inlines, items);
        }
    }

    fn inlines(&mut self, link: Option<&str>) -> (Vec<Inline>, bool) {
        self.bookmark_part(link);
        let mut items = std::mem::take(&mut self.inlines);
        let content = !items.is_empty();
        trim(&mut items);
        (items, content)
    }
}

#[derive(Clone, Copy)]
struct Level {
    kind: i64,
    start: i64,
}

impl Level {
    fn attributes(self) -> Option<ListAttributes> {
        let style = match self.kind {
            0 => ListNumberStyle::Decimal,
            1 => ListNumberStyle::UpperRoman,
            2 => ListNumberStyle::LowerRoman,
            3 => ListNumberStyle::UpperAlpha,
            4 => ListNumberStyle::LowerAlpha,
            23 | 255 => return None,
            _ => ListNumberStyle::DefaultStyle,
        };
        Some(ListAttributes {
            start: self.start,
            style,
            delim: ListNumberDelim::Period,
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Style {
    base: Option<i64>,
    outline: Option<i64>,
    table: Option<i64>,
    font: Option<i64>,
    list: Option<i64>,
    list_level: Option<i64>,
    uppercase: Option<bool>,
    hidden: Option<bool>,
    mask: u8,
    flags: u8,
    prefix: Option<(usize, usize)>,
}

const fn format_flag(name: Word) -> u8 {
    match name {
        Word::B => BOLD,
        Word::I => ITALIC,
        Word::Ul | Word::Ulnone => UNDERLINE,
        Word::Strike => STRIKE,
        Word::Super => SUPER,
        Word::Sub => SUB,
        Word::Scaps => CAPS,
        Word::Nosupersub => SUPER | SUB,
        _ => 0,
    }
}

const fn format_enabled(name: Word, value: i64) -> bool {
    !matches!(name, Word::Ulnone | Word::Nosupersub) && value != 0
}

#[derive(Default)]
struct Definitions {
    fonts: Table<()>,
    font_pages: Table<CodePage>,
    styles: Table<Style>,
    resolved: Table<Style>,
    lists: Table<Vec<Level>>,
    overrides: Table<(i64, Option<i64>)>,
    /// The levels of the numbering groups that come before a paragraph.
    legacy: Table<Vec<(usize, Level)>>,
}

struct Table<V> {
    index: HashMap<u64, usize>,
    values: Vec<V>,
}

impl<V> Default for Table<V> {
    fn default() -> Self {
        Self {
            index: HashMap::new(),
            values: Vec::new(),
        }
    }
}

#[inline(never)]
fn lookup_id(index: &HashMap<u64, usize>, id: i64) -> Option<usize> {
    index.get(&id.cast_unsigned()).copied()
}

#[inline(never)]
fn set_id(index: &mut HashMap<u64, usize>, id: i64, slot: usize) {
    index.insert(id.cast_unsigned(), slot);
}

#[inline(never)]
fn remove_id(index: &mut HashMap<u64, usize>, id: i64) {
    index.remove(&id.cast_unsigned());
}

impl<V> Table<V> {
    fn set(&mut self, id: i64, value: V) {
        set_id(&mut self.index, id, self.values.len());
        self.values.push(value);
    }

    fn get(&self, id: i64) -> Option<&V> {
        self.values.get(lookup_id(&self.index, id)?)
    }

    fn remove(&mut self, id: i64) {
        remove_id(&mut self.index, id);
    }

    fn entry_or_default(&mut self, id: i64) -> &mut V
    where
        V: Default,
    {
        if let Some(slot) = lookup_id(&self.index, id) {
            return &mut self.values[slot];
        }
        let slot = self.values.len();
        set_id(&mut self.index, id, slot);
        self.values.push(V::default());
        &mut self.values[slot]
    }
}

impl Definitions {
    fn style(&mut self, mut id: i64) -> Style {
        let mut path = Vec::new();
        let mut result = loop {
            if let Some(style) = self.resolved.get(id) {
                break *style;
            }
            self.resolved.set(id, Style::default());
            let Some(style) = self.styles.get(id) else {
                break Style::default();
            };
            path.push((id, *style));
            match style.base {
                Some(base) => id = base,
                None => break Style::default(),
            }
        };
        for (id, style) in path.into_iter().rev() {
            result.flags = (result.flags & !style.mask) | style.flags;
            result.mask |= style.mask;
            result.outline = style.outline.or(result.outline);
            result.table = style.table.or(result.table);
            result.font = style.font.or(result.font);
            result.list = style.list.or(result.list);
            result.list_level = style.list_level.or(result.list_level);
            result.uppercase = style.uppercase.or(result.uppercase);
            result.hidden = style.hidden.or(result.hidden);
            result.prefix = style.prefix.or(result.prefix);
            self.resolved.set(id, result);
        }
        result
    }

    /// Returns the properties of a list level. Pandoc uses the last definition,
    /// which can be a numbering group. Word prefers the list table.
    fn list(&self, id: i64, level: usize, native: bool) -> Option<Level> {
        let legacy = self.legacy.get(id);
        let group = |level| {
            legacy
                .and_then(|levels| levels.iter().find(|(k, _)| *k == level))
                .map(|&(_, props)| props)
        };
        let table = self.overrides.get(id).map(|&(list, start)| {
            let mut properties = *self.lists.get(list)?.get(level)?;
            if native && level == 0 {
                properties.start = start.unwrap_or(properties.start);
            }
            Some(properties)
        });
        if native {
            table.unwrap_or_else(|| group(0))
        } else {
            group(level).or(table.flatten())
        }
    }
}

struct Parser<'a> {
    context: &'a mut Context,
    budget: Budget,
    definitions: Definitions,
    meta: weavon_ast::Meta,
    media: Vec<(String, MediaItem)>,
    default_font: i64,
}

pub(crate) fn read(sources: &Sources, _: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let size = sources.0.iter().try_fold(0u64, |sum, source| {
        sum.checked_add(source.text.len() as u64)
    });
    if size.is_none_or(|size| size > context.limits.max_input_size) {
        return Err(crate::app_err("The RTF input size limit was exceeded.").into());
    }
    let input = sources.as_cow();
    let mut trace = Trace {
        recorder: context.span_recorder(),
        ..Trace::default()
    };
    let ranges = trace.recorder.is_some().then_some(&mut trace.tokens);
    crate::check_deadline(context)?;
    let tokens = lexer::tokenize(&input, context.limits.max_nesting_depth, ranges)?;
    let mut parser = Parser {
        budget: Budget {
            depth: context.limits.max_nesting_depth,
            cells_left: context.limits.max_table_cells,
            trace,
        },
        context,
        definitions: Definitions::default(),
        meta: Default::default(),
        media: Vec::new(),
        default_font: 0,
    };
    let (blocks, _) = parser.blocks(&tokens, 0, tokens.len(), State::default(), true)?;
    let recorder = parser.budget.trace.recorder.take();
    parser.context.store_spans(recorder, &blocks);
    crate::check_deadline(parser.context)?;
    for (path, item) in parser.media {
        parser.context.media.insert(path, item);
    }
    Ok(Pandoc {
        meta: parser.meta,
        blocks,
    })
}

impl Parser<'_> {
    fn blocks(
        &mut self,
        tokens: &[Token<'_>],
        start: usize,
        end: usize,
        state: State,
        root: bool,
    ) -> Result<(Vec<Block>, usize)> {
        let mut output = Box::<Output>::default();
        output.flow.native_note = !root && self.context.compat_mode().is_native();
        self.walk(tokens, start, end, state, &mut output, None, root)?;
        self.paragraph(&mut output, None)?;
        output.flow.finish(&mut self.budget)
    }

    fn paragraph(&mut self, output: &mut Output, link: Option<&str>) -> Result<()> {
        let depth = std::mem::take(&mut output.inline_depth);
        let compat = self.context.compat_mode().is_compat();
        let (outline, marks) = output.runs.first.take().unwrap_or_default();
        let outline = outline.filter(|_| !compat || output.para.list.is_none());
        output.runs.plain = outline.map_or(0, |_| marks & (BOLD | ITALIC));
        let (items, content) = output.inlines(link);
        let mut traced = std::mem::take(&mut output.runs.traced);
        let shown = compat && content && (outline.is_some() || output.para.list.is_some());
        if items.is_empty() && !shown {
            return Ok(());
        }
        let prose = std::mem::take(&mut output.prose);
        let block = if let Some(level) = outline {
            Block::header(level.saturating_add(1), Attr::default(), items)
        } else if let Some(code) = (!prose).then(|| code_text(&items)).flatten() {
            Block::code_block(Attr::default(), code)
        } else {
            Block::Para(items)
        };
        let block = if output.para.rtl && self.context.compat_mode().is_native() {
            Block::div(
                Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
                vec![block],
            )
        } else {
            block
        };
        let level = output.para.list_level;
        let marker = output.marker.take();
        traced.item = marker.map_or(traced.span, |marker| marker.cover(traced.span));
        let list = output.para.list.and_then(|id| {
            let props = self.definitions.list(id, level, !compat);
            (compat || props.is_some()).then(|| ListItem {
                id,
                level,
                separate: compat,
                marker: marker.is_some() || self.definitions.legacy.get(id).is_some(),
                ordered: props.and_then(Level::attributes),
            })
        });
        output.flow.paragraph(
            block,
            output.para.table,
            list,
            depth,
            &traced,
            &mut self.budget,
        )
    }

    fn style(&self, state: State) -> u8 {
        state.style
            | if self.definitions.fonts.get(state.font).is_some() {
                MONO
            } else {
                0
            }
    }

    fn text(&self, output: &mut Output, state: State, text: &str, link: Option<&str>) {
        self.add_text(output, state, text, link);
        self.end_text(output, None, link);
    }

    fn add_text(&self, output: &mut Output, state: State, text: &str, link: Option<&str>) {
        if !text.is_empty() {
            output.high_surrogate = None;
        }
        if state.hidden {
            return;
        }
        let style = self.style(state);
        output.prose |= state.fallback != 1 || style & MONO == 0;
        if !text.is_empty() {
            output.para = state.para;
            output.runs.note_run(state.para.level, style);
            output.runs.set_style(style, link);
            let at = self.budget.trace.at;
            output.runs.span = if output.runs.text.is_empty() {
                at
            } else {
                output.runs.span.cover(at)
            };
            if state.uppercase {
                output
                    .runs
                    .text
                    .extend(text.chars().flat_map(char::to_uppercase));
            } else {
                output.runs.text.push_str(text);
            }
        }
    }

    /// Ends the run of a text token. A line break in the source divides a text
    /// into two tokens, but it does not end the run.
    fn end_text(&self, output: &mut Output, next: Option<&Token<'_>>, link: Option<&str>) {
        if self.context.compat_mode().is_compat() && !matches!(next, Some(Token::Text(_))) {
            output.runs.flush(link);
        }
    }

    fn inline(&self, output: &mut Output, state: State, inline: Inline, link: Option<&str>) {
        output.high_surrogate = None;
        if !state.hidden {
            let style = self.style(state);
            output.prose |= style & MONO == 0;
            output.para = state.para;
            output.runs.note_run(state.para.level, style);
            output.runs.at = self.budget.trace.at;
            output.runs.inline(inline, style, link);
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the recursive walk passes the token range, the state, the output and the link to each group level"
    )]
    fn walk(
        &mut self,
        tokens: &[Token<'_>],
        start: usize,
        end: usize,
        mut state: State,
        output: &mut Output,
        link: Option<&str>,
        root: bool,
    ) -> Result<()> {
        let mut index = start;
        let mut stack = Vec::new();
        let mut skip = 0;
        while index < end {
            if index.is_multiple_of(64) {
                crate::check_deadline(self.context)?;
            }
            let token = tokens.copy_at(index);
            self.budget.trace.at = self.token_span(index);
            index += 1;
            if skip > 0 {
                match token {
                    Token::Text(text) => {
                        let mut rest = text.chars();
                        let count = skip.min(text.len());
                        for _ in 0..count {
                            if rest.as_str().starts_with('\t') {
                                skip = 0;
                                break;
                            }
                            if rest.next().is_none() {
                                break;
                            }
                            skip -= 1;
                        }
                        self.add_text(output, state, rest.as_str(), link);
                        self.end_text(output, tokens.get(index), link);
                        continue;
                    }
                    Token::Hex(_) => {
                        skip -= 1;
                        self.text(output, state, "", link);
                        // Pandoc makes a run of the skipped character.
                        if self.style(state) & MONO != 0
                            && !state.hidden
                            && self.context.compat_mode().is_compat()
                        {
                            let empty = Inline::code(Attr::default(), "".into());
                            output.runs.inline(empty, self.style(state), link);
                        }
                        continue;
                    }
                    _ => skip = 0,
                }
            }
            match token {
                Token::Open(close) => {
                    let (name, content, starred) = destination(tokens, index, close);
                    self.budget.trace.at = self.budget.trace.at.cover(self.token_span(close));
                    // Pandoc reads a note only when its group has no star.
                    let ignored =
                        starred && name == Word::Footnote && self.context.compat_mode().is_compat();
                    if ignored
                        || self.group(tokens, name, content, close, state, output, link)?
                        || starred
                    {
                        index = close + 1;
                    } else {
                        stack.push(state);
                        state.cell_note =
                            state.cell_note && !destinations::has_cells(tokens, index, close);
                    }
                }
                Token::Close => {
                    if let Some(saved) = stack.pop() {
                        if self.style(saved) != self.style(state) {
                            output.runs.flush(link);
                        }
                        state = saved;
                    }
                }
                Token::Text(text) => {
                    self.add_text(output, state, text, link);
                    self.end_text(output, tokens.get(index), link);
                }
                Token::Hex(byte) => {
                    let page = self
                        .definitions
                        .font_pages
                        .get(state.font)
                        .copied()
                        .unwrap_or(state.code_page);
                    self.text(
                        output,
                        state,
                        page.decode(byte).encode_utf8(&mut [0; 4]),
                        link,
                    );
                }
                Token::Symbol(symbol) => {
                    let character = match symbol {
                        '\\' | '{' | '}' => symbol,
                        '~' => '\u{a0}',
                        '-' => '\u{ad}',
                        '_' => '\u{2011}',
                        '\n' | '\r' => {
                            self.inline(output, state, Inline::LineBreak, link);
                            continue;
                        }
                        _ => continue,
                    };
                    self.text(output, state, character.encode_utf8(&mut [0; 4]), link);
                }
                Token::Binary(_) => {}
                Token::Word(Word::U, Some(unit)) => {
                    skip = state.fallback;
                    let unit = unit as u16;
                    let high = output.high_surrogate.take();
                    let value = match unit {
                        0xd800..=0xdbff => {
                            output.high_surrogate = Some(unit);
                            None
                        }
                        0xdc00..=0xdfff => high.map(|high| {
                            0x10000 + ((u32::from(high) - 0xd800) << 10) + u32::from(unit) - 0xdc00
                        }),
                        unit => Some(u32::from(unit)),
                    };
                    if let Some(character) = value.and_then(char::from_u32) {
                        self.text(output, state, character.encode_utf8(&mut [0; 4]), link);
                    }
                }
                Token::Word(Word::S, Some(id)) => {
                    self.apply_style(tokens, id, &mut state, output, link)?;
                }
                Token::Word(name, number) => {
                    self.control(
                        name,
                        number,
                        &mut state,
                        output,
                        link,
                        !root || !stack.is_empty(),
                    )?;
                    if name == Word::Pard {
                        self.apply_style(tokens, 0, &mut state, output, link)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn token_span(&self, index: usize) -> SourceSpan {
        let spans = &self.budget.trace.tokens;
        spans.get(index).copied().unwrap_or_default()
    }

    fn apply_style(
        &mut self,
        tokens: &[Token<'_>],
        id: i64,
        state: &mut State,
        output: &mut Output,
        link: Option<&str>,
    ) -> Result<()> {
        let style = self.definitions.style(id);
        state.para.level = style.outline;
        state.para.list = style.list.or(state.para.list);
        if let Some(level) = style.list_level {
            state.para.list_level = self.depth(level)?;
        }
        if let Some(depth) = style.table
            && !state.cell_note
        {
            self.paragraph(output, link)?;
            state.para.table = self.depth(depth)?;
            output
                .flow
                .leave_completed(state.para.table, &mut self.budget)?;
        }
        state.style = (state.style & !style.mask) | style.flags;
        state.font = style.font.unwrap_or(state.font);
        state.uppercase = style.uppercase.unwrap_or(state.uppercase);
        state.hidden = style.hidden.unwrap_or(state.hidden);
        if let Some((start, end)) = style.prefix {
            self.walk(tokens, start, end, *state, output, link, false)?;
        }
        Ok(())
    }

    fn control(
        &mut self,
        name: Word,
        number: Option<i64>,
        state: &mut State,
        output: &mut Output,
        link: Option<&str>,
        scoped: bool,
    ) -> Result<()> {
        let value = number.unwrap_or(1);
        let flag = format_flag(name);
        if flag != 0 && scoped {
            if format_enabled(name, value) {
                state.style |= flag;
            } else {
                state.style &= !flag;
            }
            return Ok(());
        }
        match name {
            Word::Ansi => state.code_page = CodePage::Ansi,
            Word::Mac => state.code_page = CodePage::Mac,
            Word::Pc => state.code_page = CodePage::Pc,
            Word::Pca => state.code_page = CodePage::Pca,
            Word::Ansicpg => {
                if !self.context.compat_mode().is_compat()
                    && let Some(page) = CodePage::windows(value)
                {
                    state.code_page = page;
                } else if value != 1252 {
                    self.context.report(LogMessage::UnsupportedCodePage(value));
                }
            }
            Word::Uc => {
                if number.is_some() {
                    state.fallback = usize::try_from(value).unwrap_or_default();
                }
            }
            Word::Deff => {
                self.default_font = value;
                state.font = value;
            }
            Word::F => {
                if scoped {
                    state.font = value;
                }
            }
            Word::V => state.hidden = value != 0,
            Word::Caps => state.uppercase = value != 0,
            Word::Htmlrtf => state.html_rtf = value != 0,
            Word::Plain => {
                state.style = 0;
                state.font = self.default_font;
                state.hidden = false;
                state.uppercase = false;
            }
            Word::Outlinelevel => state.para.level = number,
            Word::Rtlpar => state.para.rtl = true,
            Word::Ltrpar => state.para.rtl = false,
            Word::Ls => state.para.list = Some(value),
            Word::Ilvl => state.para.list_level = self.depth(value)?,
            Word::Trowd if output.flow.native_note => {
                self.paragraph(output, link)?;
                output.flow.start_row(&mut self.budget)?;
                state.cell_note = false;
            }
            Word::Intbl | Word::Itap if state.cell_note => {}
            Word::Intbl | Word::Itap => {
                self.paragraph(output, link)?;
                state.para.table = if name == Word::Intbl {
                    state.para.table.max(1)
                } else {
                    self.depth(value)?
                };
                if name == Word::Itap {
                    output
                        .flow
                        .leave_completed(state.para.table, &mut self.budget)?;
                }
            }
            Word::Par | Word::Pard => {
                self.paragraph(output, link)?;
                if name == Word::Pard {
                    state.para = Paragraph::default();
                    state.style = 0;
                    state.hidden = false;
                    state.uppercase = false;
                    state.font = self.default_font;
                }
            }
            Word::Line => self.inline(output, *state, Inline::LineBreak, link),
            Word::Cell | Word::Nestcell | Word::Row | Word::Nestrow => {
                let cell = matches!(name, Word::Cell | Word::Nestcell);
                if cell || state.para.table > 0 {
                    self.paragraph(output, link)?;
                }
                let depth = if matches!(name, Word::Nestcell | Word::Nestrow) {
                    state.para.table.max(2)
                } else {
                    1
                };
                if depth > self.budget.depth {
                    return Err(crate::app_err("RTF tables are nested too deeply.").into());
                }
                if cell {
                    output.flow.cell(depth, &mut self.budget)?;
                } else {
                    output.flow.row(depth, &mut self.budget)?;
                }
            }
            Word::Tab => self.text(output, *state, "\t", link),
            _ => {
                let text = match name {
                    Word::Zwnj => "\u{200c}",
                    Word::Zwj => "\u{200d}",
                    Word::Ltrmark => "\u{200e}",
                    Word::Rtlmark => "\u{200f}",
                    Word::Emdash => "—",
                    Word::Endash => "–",
                    Word::WideSpace => " ",
                    Word::Lquote => "‘",
                    Word::Rquote => "’",
                    Word::Ldblquote => "“",
                    Word::Rdblquote => "”",
                    Word::Bullet => "•",
                    _ => return Ok(()),
                };
                // Pandoc loses the joiners and the direction marks.
                let lost = text.starts_with(|ch| ('\u{200c}'..='\u{200f}').contains(&ch));
                if !lost || self.context.compat_mode().is_native() {
                    self.text(output, *state, text, link);
                }
            }
        }
        Ok(())
    }

    fn depth(&self, value: i64) -> Result<usize> {
        let depth = usize::try_from(value).unwrap_or_default();
        if depth > self.budget.depth {
            return Err(crate::app_err("The RTF nesting limit was exceeded.").into());
        }
        Ok(depth)
    }
}

fn destination(tokens: &[Token<'_>], start: usize, end: usize) -> (Word, usize, bool) {
    let starred = matches!(tokens.get(start), Some(Token::Symbol('*')));
    let cursor = start + usize::from(starred);
    match tokens.get(cursor).filter(|_| cursor < end) {
        Some(&Token::Word(name, _)) => (name, cursor + 1, starred),
        _ => (Word::Other, cursor, starred),
    }
}
