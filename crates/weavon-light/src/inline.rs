use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Format as RawFormat, Inline, MathType, QuoteType, Target};
use weavon_core::{Extension, ReaderOptions, shared};

use crate::{Format, check_depth};
pub(crate) use weavon_core::shared::words_to_inlines as words;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Strong,
    Emph,
    Underline,
    Strike,
    Sup,
    Sub,
    Cite,
    Span,
    Single,
    Double,
    SmallCaps,
    Verbatim,
    StrongEmph,
}

impl Mark {
    fn wrap(self, attr: Attr, xs: Vec<Inline>) -> Inline {
        let xs = if !attr.is_empty() && !matches!(self, Self::Span | Self::Verbatim) {
            vec![Inline::span(attr.clone(), xs)]
        } else {
            xs
        };
        match self {
            Self::Strong => Inline::Strong(xs),
            Self::Emph => Inline::Emph(xs),
            Self::Underline => Inline::Underline(xs),
            Self::Strike => Inline::Strikeout(xs),
            Self::Sup => Inline::Superscript(xs),
            Self::Sub => Inline::Subscript(xs),
            Self::Cite => Inline::cite(Vec::new(), xs),
            Self::Span => Inline::span(attr, xs),
            Self::Single => Inline::Quoted(QuoteType::SingleQuote, xs),
            Self::Double => Inline::Quoted(QuoteType::DoubleQuote, xs),
            Self::SmallCaps => Inline::SmallCaps(xs),
            Self::Verbatim => Inline::span(attr, xs),
            Self::StrongEmph => Inline::Strong(vec![Inline::Emph(xs)]),
        }
    }
}

const KIND_COUNT: usize = 32;

enum Token<'a> {
    Text(&'a str),
    Marker(&'a str),
    Node(Inline),
    Open {
        mark: Mark,
        attr: Box<Attr>,
        end: usize,
    },
    Close,
}

struct Opener {
    kind: usize,
    index: usize,
    previous: Option<usize>,
    at: usize,
    start: usize,
    attr: Attr,
}

#[derive(Default)]
struct Matches {
    positions: [(Vec<usize>, usize); 18],
    equals: (Vec<usize>, usize),
    underscores: (Vec<usize>, usize),
    math_closers: [(Vec<usize>, usize); 2],
    raw_closers: [(Vec<usize>, usize); 3],
    muse_literal_closers: (Vec<usize>, usize),
    /// The offsets of the close tags of [`MUSE_RAW_TAGS`].
    muse_raw_closers: [(Vec<usize>, usize); 3],
}

fn pos_slot(ch: char) -> Option<usize> {
    const CHARS: &[u8; 18] = b"<({[\n)}]>!@;'`\"#=\x7e";
    if ch.is_ascii() {
        let b = ch as u8;
        CHARS.iter().position(|&c| c == b)
    } else {
        None
    }
}

fn raw_closer_slot(ch: char) -> Option<usize> {
    match ch {
        '`' => Some(0),
        '\'' => Some(1),
        '"' => Some(2),
        _ => None,
    }
}

impl Matches {
    fn new(input: &str, format: Format) -> Self {
        let mut matches = Self::default();
        let mut chars = input.char_indices();
        let mut previous = None;
        while let Some((offset, ch)) = chars.next() {
            let tail = chars.as_str();
            if ch == '=' && tail.starts_with('=') {
                matches.equals.0.push(offset);
            }
            if ch == '_' && tail.starts_with('_') {
                matches.underscores.0.push(offset);
            }
            if let Some(slot) = pos_slot(ch) {
                matches.positions[slot].0.push(offset);
            }
            if format == Format::Muse && ch == '<' && tail.starts_with("/literal>") {
                matches.muse_literal_closers.0.push(offset);
            }
            if format == Format::Muse && ch == '<' {
                for (index, (_, close)) in MUSE_RAW_TAGS.iter().enumerate() {
                    if close.get(1..).is_some_and(|close| tail.starts_with(close)) {
                        matches.muse_raw_closers[index].0.push(offset);
                    }
                }
            }
            if format == Format::Haddock && ch == '\\' {
                match input.as_bytes().get(offset + 1) {
                    Some(b')') => matches.math_closers[0].0.push(offset),
                    Some(b']') => matches.math_closers[1].0.push(offset),
                    _ => {}
                }
            }
            if format == Format::T2t
                && let Some(slot) = raw_closer_slot(ch)
                && previous != Some(ch)
            {
                let length = 1 + tail.bytes().take_while(|&byte| byte == ch as u8).count();
                if length > 2 || length == 2 && previous.is_some_and(|c| !markup_space(c)) {
                    matches.raw_closers[slot].0.push(offset + length - 2);
                }
            }
            previous = Some(ch);
        }
        matches
    }

    fn next(&mut self, ch: char, start: usize) -> Option<usize> {
        let (positions, cursor) = &mut self.positions[pos_slot(ch)?];
        advance(positions, cursor, start)
    }

    fn next_underscores(&mut self, start: usize) -> Option<usize> {
        advance(&self.underscores.0, &mut self.underscores.1, start)
    }

    fn next_equals(&mut self, start: usize) -> Option<usize> {
        advance(&self.equals.0, &mut self.equals.1, start)
    }

    fn raw_close(&mut self, ch: char, start: usize) -> Option<usize> {
        let (positions, cursor) = &mut self.raw_closers[raw_closer_slot(ch)?];
        advance(positions, cursor, start)
    }
}

fn advance(positions: &[usize], cursor: &mut usize, start: usize) -> Option<usize> {
    while positions.get(*cursor).is_some_and(|&offset| offset < start) {
        *cursor += 1;
    }
    positions.get(*cursor).copied()
}

#[derive(Default)]
pub(crate) struct StrMap<'a>(Vec<(&'a str, &'a str)>);

impl<'a> StrMap<'a> {
    pub(crate) fn insert(&mut self, key: &'a str, value: &'a str) {
        if let Some((_, existing)) = self.0.iter_mut().find(|(k, _)| *k == key) {
            *existing = value;
        } else {
            self.0.push((key, value));
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&&'a str> {
        self.0.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    pub(crate) fn get_key_value(&self, key: &str) -> Option<(&&'a str, &&'a str)> {
        self.0.iter().find(|(k, _)| *k == key).map(|(k, v)| (k, v))
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.0.iter().any(|(k, _)| *k == key)
    }
}

pub(crate) struct Parser<'a> {
    pub(crate) format: Format,
    pub(crate) options: &'a ReaderOptions,
    pub(crate) limit: usize,
    pub(crate) notes: StrMap<'a>,
    pub(crate) links: StrMap<'a>,
    pub(crate) active: Vec<&'a str>,
    pub(crate) budget: usize,
    pub(crate) decode_entities: bool,
    pub(crate) t2t_macros: Option<&'a T2tMacros>,
    /// The depth of the Muse text whose line starts are the first column of
    /// a source line. Only there can a line start with an anchor.
    pub(crate) anchor_depth: Option<usize>,
    /// The byte ranges of closed inline markup at the top level of the text
    /// that [`Parser::closed_ranges`] reads.
    pub(crate) closed: Option<Vec<(usize, usize)>>,
    /// The Muse elements that [`muse_scan`] reports, at the top level of the
    /// text that it reads.
    pub(crate) scan: Option<MuseScan>,
}

/// The Muse elements of one text that can run past the end of a line.
#[derive(Debug, Default)]
pub(crate) struct MuseScan {
    /// Each `<verbatim>`, `<code>` or `<math>` tag that has no close tag in
    /// the text: its byte offset and its index in [`MUSE_RAW_TAGS`].
    pub(crate) raw: Vec<(usize, usize)>,
    /// The first `<class>` tag that has no close tag in the text.
    pub(crate) class: Option<usize>,
    /// The start of each closed `<class>`, `<verbatim>`, `<code>` or
    /// `<math>` element and the end of its close tag.
    pub(crate) pairs: Vec<(usize, usize)>,
}

/// The Muse tags whose text is not markup, with their close tags. Each runs
/// to its close tag across blank lines and blocks.
pub(crate) const MUSE_RAW_TAGS: [(&str, &str); 3] = [
    ("<verbatim>", "</verbatim>"),
    ("<code>", "</code>"),
    ("<math>", "</math>"),
];

/// Returns the Muse elements of `text` that can run past the end of a line.
pub(crate) fn muse_scan(text: &str, options: &ReaderOptions) -> MuseScan {
    let mut parser = Parser::muse(options, text.len());
    parser.scan = Some(MuseScan::default());
    let parsed = parser.parse_unresolved(text, 0, true);
    match (parsed, parser.scan) {
        (Ok(_), Some(scan)) => scan,
        _ => MuseScan::default(),
    }
}

/// Returns the byte ranges of `line` that closed Muse inline markup covers,
/// such as `<verbatim>a | b</verbatim>` or `[[a | b]]`.
pub(crate) fn muse_closed_ranges(line: &str) -> Vec<(usize, usize)> {
    Parser::muse(&ReaderOptions::default(), line.len()).closed_ranges(line, 0)
}

impl<'a> Parser<'a> {
    /// Returns a Muse parser with the default limits for a text of `size`
    /// bytes.
    fn muse(options: &'a ReaderOptions, size: usize) -> Self {
        let limits = weavon_core::Limits::default();
        Self {
            format: Format::Muse,
            options,
            limit: limits.max_nesting_depth,
            notes: Default::default(),
            links: Default::default(),
            active: Default::default(),
            budget: crate::expansion_budget(size, limits.max_input_size),
            decode_entities: true,
            t2t_macros: None,
            anchor_depth: None,
            closed: None,
            scan: None,
        }
    }
}

/// Values for the txt2tags macros.
pub(crate) struct T2tMacros {
    pub(crate) input: String,
    pub(crate) output: String,
    pub(crate) date: String,
    pub(crate) mtime: String,
}

/// Returns the spelling and length of a txt2tags macro.
pub(crate) fn t2t_macro(text: &str) -> Option<(&str, usize)> {
    let body = text.strip_prefix("%%")?;
    for name in ["infile", "outfile", "date", "mtime"] {
        if let Some((spelling, tail)) = body.split_at_checked(name.len())
            && spelling.eq_ignore_ascii_case(name)
        {
            let rest = if let Some(format) = tail.strip_prefix('(') {
                let end = format.find(['(', ')', '\n'])?;
                if end == 0 {
                    return None;
                }
                format.get(end..)?.strip_prefix(')')?
            } else {
                tail
            };
            let path = matches!(name, "infile" | "outfile");
            if rest.is_empty()
                || rest.starts_with(markup_space)
                || rest.starts_with("%%")
                || path
                    && !rest.starts_with(|ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '('))
            {
                return Some((spelling, text.len() - rest.len()));
            }
        }
    }
    None
}

fn push(xs: &mut Vec<Inline>, x: Inline) {
    if let Inline::Str(text) = x {
        if let Some(Inline::Str(previous)) = xs.last_mut() {
            previous.push_str(&text);
        } else {
            xs.push(Inline::Str(text));
        }
    } else {
        if matches!(x, Inline::LineBreak) && matches!(xs.last(), Some(Inline::Space)) {
            xs.pop();
        }
        if !matches!(x, Inline::Space) || !matches!(xs.last(), Some(Inline::LineBreak)) {
            xs.push(x);
        }
    }
}

fn trim(xs: &mut Vec<Inline>, format: Format) {
    let boundary_space = |x: &Inline| {
        matches!(x, Inline::Space | Inline::SoftBreak)
            || matches!(x, Inline::LineBreak) && format != Format::Muse
    };
    while xs.last().is_some_and(boundary_space) {
        xs.pop();
    }
    let start = xs.iter().take_while(|x| boundary_space(x)).count();
    xs.drain(..start);
}

pub(crate) fn attributes(mut text: &str) -> (Attr, &str) {
    let mut attr = Attr::default();
    while let Some(ch) = text.chars().next() {
        let end = match ch {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            '=' | '>' | '<' => {
                let (align, width) = if text.starts_with("<>") {
                    ("justify", 2)
                } else {
                    (
                        match ch {
                            '=' => "center",
                            '>' => "right",
                            _ => "left",
                        },
                        1,
                    )
                };
                attr.attributes.push((
                    weavon_core::shared::text_from("style"),
                    weavon_core::shared::text_owned(weavon_data::concat3(
                        "text-align:",
                        align,
                        ";",
                    )),
                ));
                text = weavon_core::shared::str_from(text, width);
                continue;
            }
            _ => break,
        };
        let Some((value, rest)) = weavon_core::shared::str_from(text, 1).split_once(end) else {
            break;
        };
        match ch {
            '(' => {
                for word in value.split_whitespace() {
                    if let Some(id) = word.strip_prefix('#') {
                        attr.id = weavon_core::shared::text_from(id);
                    } else {
                        attr.classes.push(weavon_core::shared::text_from(word));
                    }
                }
            }
            '[' => attr.attributes.push((
                weavon_core::shared::text_from("lang"),
                weavon_core::shared::text_from(value),
            )),
            '{' => attr.attributes.push((
                weavon_core::shared::text_from("style"),
                weavon_core::shared::text_owned(weavon_data::concat2(
                    value.trim_end_matches(';'),
                    ";",
                )),
            )),
            _ => {}
        }
        text = rest;
    }
    attr.classes.reverse();
    attr.attributes.reverse();
    let style_index = attr.attributes.iter().position(|(name, _)| name == "style");
    let mut style = weavon_ast::Text::default();
    attr.attributes.retain(|(name, value)| {
        if name == "style" {
            style.push_str(value);
            false
        } else {
            true
        }
    });
    if let Some(index) = style_index {
        attr.attributes
            .insert(index, (weavon_core::shared::text_from("style"), style));
    }
    (attr, text)
}

impl Parser<'_> {
    pub(crate) fn parse(&mut self, text: &str, depth: usize) -> Result<Vec<Inline>> {
        let mut xs = self.parse_unresolved(text, depth, true)?;
        self.resolve_notes(&mut xs, depth)?;
        Ok(xs)
    }

    fn parse_unresolved(
        &mut self,
        text: &str,
        depth: usize,
        autolinks: bool,
    ) -> Result<Vec<Inline>> {
        check_depth(depth, self.limit)?;
        let mut closed = self.closed.take();
        let textile = self.format == Format::Textile;
        let t2t = self.format == Format::T2t;
        // These characters cannot start inline markup in these formats.
        if (textile || t2t)
            && text.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b' ' | b'\r' | b'\n')
                    || textile && matches!(byte, b'|' | b'\t')
                    || t2t && (byte.is_ascii_uppercase() || matches!(byte, b'(' | b')'))
            })
        {
            let mut out = Vec::new();
            let mut end = 0;
            let mut offset = 0;
            for token in text.split_inclusive(|ch: char| ch.is_ascii_whitespace()) {
                let start = offset;
                offset += token.len();
                let word = token.trim_ascii_end();
                if word.is_empty() {
                    continue;
                }
                if end > 0 {
                    out.push(
                        if !weavon_core::shared::str_range(text, end, start).contains('\n') {
                            Inline::Space
                        } else if textile {
                            Inline::LineBreak
                        } else {
                            Inline::SoftBreak
                        },
                    );
                }
                out.push(Inline::Str(weavon_core::shared::text_from(word)));
                end = start + word.len();
            }
            return Ok(out);
        }
        let mut look = Matches::new(text, self.format);
        let mut tokens = Vec::new();
        let mut stack: Vec<Opener> = Vec::new();
        // Each marker indexes its most recent opener. A close removes openers above it once.
        let mut bottom = [None; KIND_COUNT];
        let mut pos = 0;
        let mut prev = None;
        while let Some((prefix, rest)) = text.split_at_checked(pos)
            && let Some(ch) = rest.chars().next()
        {
            if self.format == Format::T2t
                && let Some((name, len)) = t2t_macro(rest)
                && name.bytes().any(|byte| byte.is_ascii_uppercase())
            {
                pos += len;
                continue;
            }
            let width = ch.len_utf8();
            let boundary = if self.format == Format::T2t
                && ch == '['
                && matches!(
                    tokens.last(),
                    Some(Token::Node(Inline::Link(..) | Inline::Image(..)))
                ) {
                None
            } else {
                prev
            };
            match self.atom(
                text,
                pos,
                boundary,
                &mut look,
                depth,
                autolinks && stack.is_empty(),
            )? {
                Some((end, x)) => {
                    if let Some(closed) = closed.as_mut() {
                        closed.push((pos, end));
                    }
                    if self.format == Format::T2t
                        && ch == '"'
                        && let Inline::Str(raw) = x
                    {
                        tokens.extend(words(&raw).into_iter().map(Token::Node));
                    } else if self.format == Format::Muse
                        && rest.starts_with("<verbatim>")
                        && let Inline::Str(raw) = x
                    {
                        let next = text.get(end..).and_then(|tail| tail.chars().next());
                        self.verbatim_words(&raw, next, &mut tokens);
                    } else {
                        tokens.push(Token::Node(x));
                    }
                    pos = end;
                }
                None => {
                    let bracket = self.format == Format::Textile && rest.starts_with('[');
                    let inner = rest
                        .strip_prefix('[')
                        .filter(|_| bracket)
                        .map_or(rest, |tail| tail.trim_start_matches([' ', '\t']));
                    let bracket_size = rest.len() - inner.len();
                    if let Some((mark, kind, size)) = self.marker(inner)
                        && let Some(after) = inner.get(size..)
                    {
                        let bracket_close =
                            self.format == Format::Textile && after.starts_with(']');
                        let next = after.chars().next();
                        let html_close = inner.starts_with("</");
                        let extra = if self.format == Format::T2t {
                            after.bytes().take_while(|&c| c == ch as u8).count()
                        } else {
                            0
                        };
                        let can_close = (html_close
                            || extra > 0
                            || !inner.starts_with('<') && prev.is_some_and(|c| !self.space(c)))
                            && (self.format != Format::Textile
                                || if matches!(mark, Mark::Span) {
                                    bracket_close || next.is_none_or(char::is_whitespace)
                                } else {
                                    !next.is_some_and(char::is_alphanumeric)
                                });
                        let bracket_kind = kind + KIND_COUNT / 2;
                        let close_kind = if bracket_close && bottom[bracket_kind].is_some() {
                            bracket_kind
                        } else {
                            kind
                        };
                        let opener = if !bracket && can_close {
                            bottom[close_kind].filter(|&index: &usize| stack[index].start < pos)
                        } else {
                            None
                        };
                        if let Some(index) = opener {
                            let opening = stack[index].index;
                            if let Some(closed) = closed.as_mut() {
                                closed.push((stack[index].start, pos));
                            }
                            if let Some(scan) = self.scan.as_mut().filter(|_| depth == 0)
                                && self.format == Format::Muse
                                && stack[index].kind == MUSE_CLASS
                            {
                                scan.pairs.push((stack[index].at, pos + size));
                            }
                            let mut attr = Attr::default();
                            while stack.len() > index {
                                if let Some(item) = stack.pop() {
                                    bottom[item.kind] = item.previous;
                                    attr = item.attr;
                                }
                            }
                            if extra > 0 {
                                tokens.push(Token::Text(weavon_core::shared::str_range(
                                    text,
                                    pos,
                                    pos + extra,
                                )));
                            }
                            let end = tokens.len();
                            tokens[opening] = Token::Open {
                                mark,
                                attr: Box::new(attr),
                                end,
                            };
                            tokens.push(Token::Close);
                            pos += size + extra + usize::from(close_kind == bracket_kind);
                        } else {
                            let start = pos + size + bracket_size;
                            let (attr, body) = if self.format == Format::Textile {
                                let (attr, body) = inline_attributes(text, start, &mut look);
                                if body.starts_with(char::is_whitespace) {
                                    (Attr::default(), after)
                                } else {
                                    (attr, body)
                                }
                            } else if let Some((attr, _)) =
                                muse_class_open(inner).filter(|_| self.format == Format::Muse)
                            {
                                (attr, after)
                            } else {
                                (Attr::default(), after)
                            };
                            let muse_word = self.format == Format::Muse
                                && inner.starts_with('*')
                                && (prev.is_some_and(char::is_alphanumeric)
                                    || next.is_some_and(|c| ")]}>".contains(c)));
                            let allowed = !html_close
                                && !muse_word
                                && (self.format != Format::T2t || bottom[kind].is_none())
                                && (self.format != Format::Opml || prev.is_none_or(markup_space))
                                && (bracket
                                    || self.format != Format::Textile
                                    || !prev.is_some_and(char::is_alphanumeric))
                                && body
                                    .chars()
                                    .next()
                                    .is_some_and(|c| !c.is_whitespace() || bracket);
                            let kind = if bracket { bracket_kind } else { kind };
                            let end = if allowed
                                && (attr.is_empty() || !body.starts_with(char::is_whitespace))
                            {
                                start + after.len() - body.len()
                            } else {
                                start
                            };
                            if allowed {
                                let previous = bottom[kind];
                                bottom[kind] = Some(stack.len());
                                stack.push(Opener {
                                    kind,
                                    index: tokens.len(),
                                    previous,
                                    at: pos,
                                    start: end,
                                    attr,
                                });
                            }
                            if allowed && bracket_size > 1 {
                                tokens.push(Token::Node(Inline::Space));
                                if let Some(opener) = stack.last_mut() {
                                    opener.index += 1;
                                }
                            }
                            if self.smart()
                                && matches!(mark, Mark::Single | Mark::Double)
                                && !allowed
                            {
                                tokens.push(Token::Node(Inline::Str(
                                    if ch == '\'' {
                                        "’"
                                    } else if self.format == Format::Opml {
                                        if matches!(prev, Some('.' | '-' | '/')) {
                                            "“"
                                        } else {
                                            "”"
                                        }
                                    } else {
                                        "\""
                                    }
                                    .into(),
                                )));
                            } else {
                                tokens.push(Token::Marker(weavon_core::shared::str_range(
                                    text, pos, end,
                                )));
                            }
                            pos = end;
                        }
                    } else if self.space(ch)
                        && (!matches!(self.format, Format::T2t)
                            || ch != '\t'
                            || prev.is_some_and(|c| "|-+:*".contains(c)))
                    {
                        let end = rest.find(|c: char| !self.space(c)).unwrap_or(rest.len());
                        let x = if rest.get(..end).is_some_and(|spaces| spaces.contains('\n')) {
                            if self.format == Format::Textile {
                                Inline::LineBreak
                            } else {
                                Inline::SoftBreak
                            }
                        } else {
                            Inline::Space
                        };
                        let x = if self.smart() && matches!(x, Inline::Space) && prev == Some('.') {
                            let word = prefix
                                .rsplit_once(char::is_whitespace)
                                .map_or(prefix, |(_, word)| word);
                            if word.ends_with('.')
                                && super::read::is_abbreviation(word, self.options)
                            {
                                Inline::Str(weavon_core::shared::text_from("\u{a0}"))
                            } else {
                                x
                            }
                        } else {
                            x
                        };
                        tokens.push(Token::Node(x));
                        pos += end;
                    } else {
                        if let Some(Token::Text(previous)) = tokens.last_mut() {
                            let start = pos - previous.len();
                            *previous = weavon_core::shared::str_range(text, start, pos + width);
                        } else {
                            tokens.push(Token::Text(weavon_core::shared::str_to(rest, width)));
                        }
                        pos += width;
                    }
                }
            }
            prev = text
                .get(..pos)
                .and_then(|prefix| prefix.chars().next_back());
        }
        if let Some(scan) = self.scan.as_mut().filter(|_| depth == 0)
            && self.format == Format::Muse
        {
            scan.class = stack
                .iter()
                .find(|opener| opener.kind == MUSE_CLASS)
                .map(|opener| opener.at);
        }
        let mut frames: Vec<(Mark, Attr, usize, Vec<Inline>)> = Vec::new();
        let mut out = Vec::new();
        for (index, token) in tokens.into_iter().enumerate() {
            let xs = frames.last_mut().map_or(&mut out, |frame| &mut frame.3);
            match token {
                Token::Text(s) | Token::Marker(s) => push(
                    xs,
                    Inline::Str(if self.smart() && s == "'" {
                        weavon_core::shared::text_from("’")
                    } else if self.smart() && self.format == Format::Opml && s == "\"" {
                        weavon_core::shared::text_from("“")
                    } else {
                        weavon_core::shared::text_from(s)
                    }),
                ),
                Token::Node(x) => push(xs, x),
                Token::Open { mark, attr, end } => {
                    check_depth(depth.saturating_add(frames.len() + 1), self.limit)?;
                    frames.push((mark, *attr, end, Vec::new()));
                }
                Token::Close => {
                    if let Some((mark, attr, end, mut children)) = frames.pop() {
                        debug_assert_eq!(index, end);
                        trim(&mut children, self.format);
                        let xs = frames.last_mut().map_or(&mut out, |frame| &mut frame.3);
                        push(xs, mark.wrap(attr, children));
                    }
                }
            }
        }
        trim(&mut out, self.format);
        self.closed = closed;
        Ok(out)
    }

    /// Returns the byte ranges of `text` that closed inline markup covers at
    /// the top level, as [`Parser::parse`] reads the text.
    pub(crate) fn closed_ranges(&mut self, text: &str, depth: usize) -> Vec<(usize, usize)> {
        self.closed = Some(Vec::new());
        let parsed = self.parse_unresolved(text, depth, true);
        let closed = self.closed.take().unwrap_or_default();
        if parsed.is_ok() { closed } else { Vec::new() }
    }

    fn resolve_notes(&mut self, xs: &mut [Inline], depth: usize) -> Result<()> {
        // Note references contain a temporary raw block with the definition key.
        enum Work<'a, 'n> {
            Inline(&'a mut Inline, usize),
            Leave(&'n str),
        }
        let mut work = xs
            .iter_mut()
            .rev()
            .map(|x| Work::Inline(x, depth))
            .collect::<Vec<_>>();
        while let Some(event) = work.pop() {
            let (x, depth) = match event {
                Work::Leave(id) => {
                    if let Some(pos) = self.active.iter().position(|&item| item == id) {
                        self.active.swap_remove(pos);
                    }
                    continue;
                }
                Work::Inline(x, depth) => (x, depth),
            };
            check_depth(depth, self.limit)?;
            let note = if let Inline::Note(blocks) = &*x
                && let [Block::RawBlock(b)] = blocks.as_slice()
            {
                let (_, id) = &**b;
                self.notes
                    .get_key_value(id.as_str())
                    .map(|(&id, &body)| (id, body))
            } else {
                None
            };
            if let Some((id, body)) = note {
                if self.active.contains(&id) {
                    *x = Inline::Str(if self.format == Format::Muse {
                        weavon_core::shared::text_from(id)
                    } else {
                        weavon_core::shared::text_owned(weavon_data::concat3("[", id, "]"))
                    });
                    continue;
                }
                self.active.push(id);
                let next = depth + 1;
                check_depth(next, self.limit)?;
                self.budget = self
                    .budget
                    .checked_sub(body.len().max(1))
                    .ok_or_else(|| crate::app_err("Expanded notes are too large."))?;
                let mut paragraphs = Vec::new();
                if self.format == Format::Muse {
                    let outer = self.anchor_depth.replace(next);
                    let mut start = 0;
                    let mut offset = 0;
                    for line in body.split_inclusive('\n').chain(std::iter::once("")) {
                        if line.trim().is_empty() {
                            let text = body.get(start..offset).unwrap_or_default().trim_end();
                            if !text.is_empty() {
                                paragraphs
                                    .push(Block::Para(self.parse_unresolved(text, next, true)?));
                            }
                            start = offset + line.len();
                        }
                        offset += line.len();
                    }
                    self.anchor_depth = outer;
                } else {
                    paragraphs.push(Block::Para(self.parse_unresolved(body, next, true)?));
                }
                *x = Inline::Note(paragraphs);
                work.push(Work::Leave(id));
            }
            let xs = match x {
                Inline::Note(blocks) => {
                    for block in blocks.iter_mut().rev() {
                        if let Block::Para(xs) = block {
                            work.extend(xs.iter_mut().rev().map(|x| Work::Inline(x, depth + 1)));
                        }
                    }
                    continue;
                }
                Inline::Emph(xs)
                | Inline::Strong(xs)
                | Inline::Underline(xs)
                | Inline::Strikeout(xs)
                | Inline::Superscript(xs)
                | Inline::Subscript(xs)
                | Inline::SmallCaps(xs)
                | Inline::Quoted(_, xs) => xs,
                Inline::Cite(b) => {
                    let (_, xs) = &mut **b;
                    xs
                }
                Inline::Span(b) => {
                    let (_, xs) = &mut **b;
                    xs
                }
                Inline::Link(b) | Inline::Image(b) => {
                    let (_, xs, _) = &mut **b;
                    xs
                }
                _ => continue,
            };
            work.extend(xs.iter_mut().rev().map(|x| Work::Inline(x, depth + 1)));
        }
        Ok(())
    }

    fn smart(&self) -> bool {
        matches!(self.format, Format::Textile | Format::Opml)
            && self.options.extensions.contains(Extension::Smart)
    }

    fn marker(&self, rest: &str) -> Option<(Mark, usize, usize)> {
        use Mark::*;
        if self.format == Format::Muse
            && let Some((_, size)) = muse_class_open(rest)
        {
            return Some((Span, MUSE_CLASS, size));
        }
        let markers: &[(&str, Mark)] = match self.format {
            Format::Textile => &[
                ("**", Strong),
                ("__", Emph),
                ("??", Cite),
                ("*", Strong),
                ("_", Emph),
                ("+", Underline),
                ("-", Strike),
                ("^", Sup),
                ("~", Sub),
                ("%", Span),
                ("'", Single),
                ("\"", Double),
            ],
            Format::Muse => &[
                ("***", StrongEmph),
                ("**", Strong),
                ("*", Emph),
                ("<strong>", Strong),
                ("<em>", Emph),
                ("<del>", Strike),
                ("<sup>", Sup),
                ("<sub>", Sub),
                ("<sc>", SmallCaps),
                ("<verbatim>", Verbatim),
                ("<class>", Span),
            ],
            Format::T2t => &[
                ("**", Strong),
                ("//", Emph),
                ("__", Underline),
                ("--", Strike),
            ],
            Format::Haddock => &[("__", Strong), ("/", Emph)],
            Format::Opml => &[("'", Single), ("\"", Double)],
            _ => &[],
        };
        markers
            .iter()
            .enumerate()
            .find_map(|(index, (prefix, mark))| {
                if matches!(mark, Single | Double) && !self.smart() {
                    return None;
                }
                if rest.starts_with(prefix) {
                    Some((*mark, index, prefix.len()))
                } else if let Some(tail) = prefix.strip_prefix('<')
                    && rest
                        .strip_prefix("</")
                        .is_some_and(|rest| rest.starts_with(tail))
                {
                    Some((*mark, index, prefix.len() + 1))
                } else {
                    None
                }
            })
    }
}

impl Parser<'_> {
    /// Adds the text of a Muse `<verbatim>` tag as words. A run of white
    /// space is one space, or a soft break when it has a line break, and it
    /// joins the white space next to the tag.
    fn verbatim_words(&self, raw: &str, next: Option<char>, tokens: &mut Vec<Token<'_>>) {
        let spaced = |token: Option<&Token>| {
            matches!(token, Some(Token::Node(Inline::Space | Inline::SoftBreak)))
        };
        let next_space = next.is_some_and(|ch| self.space(ch));
        let mut words = Vec::new();
        let mut rest = raw;
        while let Some(ch) = rest.chars().next() {
            let end = if self.space(ch) {
                rest.find(|c: char| !self.space(c)).unwrap_or(rest.len())
            } else {
                rest.find(|c: char| self.space(c)).unwrap_or(rest.len())
            };
            let (run, tail) = rest.split_at(end);
            words.push(Token::Node(if !self.space(ch) {
                Inline::Str(weavon_core::shared::text_from(run))
            } else if run.contains('\n') {
                Inline::SoftBreak
            } else {
                Inline::Space
            }));
            rest = tail;
        }
        if words.is_empty() && next_space && spaced(tokens.last()) {
            tokens.pop();
        }
        if spaced(words.first()) && (spaced(tokens.last()) || tokens.is_empty()) {
            words.remove(0);
        }
        if spaced(words.last()) && next_space {
            words.pop();
        }
        tokens.extend(words);
    }

    /// Muse white space is a space, a tab or a line break.
    fn space(&self, ch: char) -> bool {
        if self.format == Format::Muse {
            matches!(ch, ' ' | '\t' | '\n' | '\r')
        } else {
            markup_space(ch)
        }
    }

    fn atom(
        &mut self,
        text: &str,
        pos: usize,
        prev: Option<char>,
        look: &mut Matches,
        depth: usize,
        top_level: bool,
    ) -> Result<Option<(usize, Inline)>> {
        let Some((prefix, rest)) = text.split_at_checked(pos) else {
            return Ok(None);
        };
        let Some(ch) = rest.chars().next() else {
            return Ok(None);
        };
        let Some(after_char) = rest.get(ch.len_utf8()..) else {
            return Ok(None);
        };
        let textile = self.format == Format::Textile;
        let haddock = self.format == Format::Haddock;
        let muse = self.format == Format::Muse;
        let t2t = self.format == Format::T2t;
        if muse && self.anchor_depth == Some(depth) && ch == '#' && (pos == 0 || prev == Some('\n'))
        {
            let end = after_char
                .find(char::is_whitespace)
                .unwrap_or(after_char.len());
            if let Some((id, tail)) = after_char.split_at_checked(end)
                && !id.is_empty()
            {
                let tail = tail.trim_start_matches([' ', '\t']);
                return Ok(Some((
                    pos + rest.len() - tail.len(),
                    Inline::span(Attr::new(id, vec![], vec![]), vec![]),
                )));
            }
        }
        if self.format == Format::Opml && self.smart() && rest.starts_with("\"\"") {
            return Ok(Some((
                pos + 2,
                Inline::Quoted(QuoteType::DoubleQuote, Vec::new()),
            )));
        }
        if self.format == Format::Opml
            && self.smart()
            && ch == '\''
            && prev.is_some_and(char::is_alphanumeric)
            && after_char.starts_with(char::is_alphanumeric)
        {
            return Ok(Some((
                pos + 1,
                Inline::Str(weavon_core::shared::text_from("’")),
            )));
        }
        if muse && rest.starts_with("~~") {
            return Ok(Some((
                pos + 2,
                Inline::Str(weavon_core::shared::text_from("\u{a0}")),
            )));
        }
        if muse && let Some(after) = rest.strip_prefix("<br>") {
            let end = pos + 4;
            let after = after.trim_start_matches([' ', '\t', '\r']);
            let end = after
                .strip_prefix('\n')
                .map_or(end, |tail| text.len() - tail.len());
            return Ok(Some((end, Inline::LineBreak)));
        }
        if haddock && ch == '\\' {
            let math = match rest.as_bytes().get(1) {
                Some(b'(') => Some((0, MathType::InlineMath)),
                Some(b'[') => Some((1, MathType::DisplayMath)),
                _ => None,
            };
            if let Some((kind, math)) = math {
                let (positions, cursor) = &mut look.math_closers[kind];
                if let Some(end) = advance(positions, cursor, pos + 2)
                    && end > pos + 2
                    && look.next('\n', pos + 2).is_none_or(|line| line > end)
                {
                    return Ok(Some((
                        end + 2,
                        Inline::Math(
                            math,
                            weavon_core::shared::text_from(weavon_core::shared::str_range(
                                text,
                                pos + 2,
                                end,
                            )),
                        ),
                    )));
                }
            }
            return Ok(after_char.chars().next().map(|next| {
                let mut buf = [0u8; 4];
                (
                    pos + 1 + next.len_utf8(),
                    Inline::Str(weavon_core::shared::text_from(next.encode_utf8(&mut buf))),
                )
            }));
        }
        if self.decode_entities
            && ch == '&'
            && !t2t
            && let Some(end) = look.next(';', pos + 1)
            && end - pos <= 40
        {
            let name = weavon_core::shared::str_range(text, pos + 1, end);
            let entity = if let Some(number) = name.strip_prefix('#') {
                number
                    .strip_prefix(['x', 'X'])
                    .map_or_else(
                        || shared::numeric_entity(number, false),
                        |hex| shared::numeric_entity(hex, true),
                    )
                    .map(|c| {
                        let mut buf = [0u8; 4];
                        weavon_core::shared::text_from(c.encode_utf8(&mut buf))
                    })
            } else if haddock {
                None
            } else {
                shared::named_entity(name).map(weavon_ast::Text::new)
            };
            if let Some(entity) = entity {
                return Ok(Some((end + 1, Inline::Str(entity))));
            }
        }
        if textile {
            if rest.starts_with("__*") && look.next_underscores(pos + 2).is_none() {
                return Ok(Some((pos + 2, Inline::Emph(Vec::new()))));
            }
            for (pattern, symbol) in [("(tm)", "™"), ("(r)", "®"), ("(c)", "©")] {
                if rest
                    .get(..pattern.len())
                    .is_some_and(|s| s.eq_ignore_ascii_case(pattern))
                {
                    return Ok(Some((
                        pos + pattern.len(),
                        Inline::Str(weavon_core::shared::text_from(symbol)),
                    )));
                }
            }
            if ch.is_ascii_uppercase() && !prev.is_some_and(char::is_alphanumeric) {
                let len = rest.bytes().take_while(u8::is_ascii_uppercase).count();
                if len >= 2
                    && weavon_core::shared::str_from(rest, len).starts_with('(')
                    && let Some(end) = look.next(')', pos + len + 1)
                    && !weavon_core::shared::str_range(text, pos + len + 1, end)
                        .contains(['(', '\n'])
                {
                    return Ok(Some((
                        end + 1,
                        Inline::Str(weavon_core::shared::text_owned(weavon_data::concat3(
                            weavon_core::shared::str_to(rest, len),
                            " ",
                            &text[pos + len..=end],
                        ))),
                    )));
                }
            }
            if self.smart() {
                if ch == '-'
                    && prefix.ends_with('.')
                    && weavon_core::shared::str_from(rest, 1)
                        .starts_with(|c: char| c.is_ascii_digit())
                {
                    return Ok(Some((
                        pos + 1,
                        Inline::Str(weavon_core::shared::text_from("–")),
                    )));
                }
                if rest.starts_with("...") {
                    return Ok(Some((
                        pos + 3,
                        Inline::Str(weavon_core::shared::text_from("…")),
                    )));
                }
                if rest.starts_with("--") {
                    let (len, dash) = if self.options.extensions.contains(Extension::OldDashes) {
                        (2, "—")
                    } else if rest.starts_with("---") {
                        (3, "—")
                    } else {
                        (2, "–")
                    };
                    return Ok(Some((
                        pos + len,
                        Inline::Str(weavon_core::shared::text_from(dash)),
                    )));
                }
                if ch == '\''
                    && (prev.is_some_and(char::is_alphanumeric)
                        && after_char.starts_with(char::is_alphanumeric)
                        || rest.starts_with("'("))
                {
                    return Ok(Some((
                        pos + 1,
                        Inline::Str(weavon_core::shared::text_from("’")),
                    )));
                }
            }
            if rest.starts_with("==")
                && let Some(end) = look.next_equals(pos + 2)
            {
                return Ok(Some((
                    end + 2,
                    Inline::Str(weavon_core::shared::text_from(
                        weavon_core::shared::str_range(text, pos + 2, end),
                    )),
                )));
            }
        }
        // Find the first closer for each atomic delimiter with a forward cursor.
        if (textile && ch == '@' || muse && ch == '=')
            && let Some(end) = look.next(ch, pos + 1)
            && end > pos + 1
            && look.next('\n', pos + 1).is_none_or(|line| line > end)
        {
            return Ok(Some((
                end + 1,
                Inline::code(
                    Attr::default(),
                    weavon_core::shared::text_from(weavon_core::shared::str_range(
                        text,
                        pos + 1,
                        end,
                    )),
                ),
            )));
        }
        if haddock
            && matches!(ch, '@' | '"' | '\'' | '`' | '#')
            && (matches!(ch, '@' | '#') || !prev.is_some_and(char::is_alphanumeric))
            && let Some(end) = look.next(ch, pos + 1)
            && let Some(body) = text.get(pos + 1..end)
            && !body.is_empty()
        {
            let attr = match ch {
                '#' => {
                    return Ok(Some((
                        end + 1,
                        Inline::span(
                            Attr::new(body, vec![weavon_core::shared::text_from("anchor")], vec![]),
                            vec![],
                        ),
                    )));
                }
                '"' if haddock_module(body) => Attr::new(
                    "",
                    vec![
                        weavon_core::shared::text_from("haskell"),
                        weavon_core::shared::text_from("module"),
                    ],
                    vec![],
                ),
                '\'' | '`' if !body.contains(char::is_whitespace) => Attr::new(
                    "",
                    vec![
                        weavon_core::shared::text_from("haskell"),
                        weavon_core::shared::text_from("identifier"),
                    ],
                    vec![],
                ),
                '@' => Attr::default(),
                _ => return Ok(None),
            };
            return Ok(Some((
                end + 1,
                Inline::code(
                    attr,
                    weavon_core::shared::text_from(body.trim_matches('\n')),
                ),
            )));
        }
        if t2t && matches!(ch, '*' | '/' | '_' | '-') && !prev.is_some_and(|c| c == ch) {
            let run = rest.bytes().take_while(|&c| c == ch as u8).count();
            if run >= 5 {
                let mark = match ch {
                    '*' => Mark::Strong,
                    '/' => Mark::Emph,
                    '_' => Mark::Underline,
                    _ => Mark::Strike,
                };
                let next = weavon_core::shared::str_from(rest, run).trim_start_matches([' ', '\t']);
                let second = if next.len() < rest.len() - run {
                    next.bytes().take_while(|&c| c == ch as u8).count()
                } else {
                    0
                };
                let punctuation = next
                    .chars()
                    .next()
                    .filter(|c| !c.is_alphanumeric() && !c.is_whitespace() && *c != ch);
                let attached = punctuation.map_or(0, |p| {
                    weavon_core::shared::str_from(next, p.len_utf8())
                        .bytes()
                        .take_while(|&c| c == ch as u8)
                        .count()
                });
                let (end, xs) = if second >= 3 {
                    let end = rest.len() - next.len() + second;
                    (
                        end,
                        vec![
                            Inline::Str(weavon_core::shared::text_from(
                                weavon_core::shared::str_range(rest, 2, run),
                            )),
                            Inline::Space,
                            Inline::Str(weavon_core::shared::text_from(
                                weavon_core::shared::str_to(next, second - 2),
                            )),
                        ],
                    )
                } else if attached >= 3 && next.len() == rest.len() - run {
                    let end = run + punctuation.map_or(0, char::len_utf8) + attached;
                    (
                        end,
                        vec![Inline::Str(weavon_core::shared::text_from(
                            weavon_core::shared::str_range(rest, 2, end - 2),
                        ))],
                    )
                } else {
                    (
                        run,
                        vec![Inline::Str(weavon_core::shared::text_from(
                            weavon_core::shared::str_range(rest, 2, run - 2),
                        ))],
                    )
                };
                return Ok(Some((pos + end, mark.wrap(Attr::default(), xs))));
            }
        }
        if let Some(values) = self.t2t_macros
            && let Some((name, len)) = t2t_macro(rest)
        {
            let value = match name {
                "infile" => &values.input,
                "outfile" => &values.output,
                "date" => &values.date,
                "mtime" => &values.mtime,
                _ => return Ok(None),
            };
            self.budget = self
                .budget
                .checked_sub(value.len())
                .ok_or_else(|| crate::app_err("The input expands to too much text."))?;
            return Ok(Some((
                pos + len,
                Inline::Str(weavon_core::shared::text_from(value)),
            )));
        }
        if t2t
            && prev.is_none_or(markup_space)
            && (rest.starts_with("``") || rest.starts_with("\"\"") || rest.starts_with("''"))
            && let Some(end) = look.raw_close(ch, pos + 3)
            && look.next('\n', pos + 2).is_none_or(|line| line > end)
            && !weavon_core::shared::str_range(text, pos + 2, end).starts_with(char::is_whitespace)
            && !weavon_core::shared::str_range(text, pos + 2, end).ends_with(char::is_whitespace)
        {
            let body = weavon_core::shared::str_range(text, pos + 2, end);
            let node = match ch {
                '`' => Inline::code(Attr::default(), weavon_core::shared::text_from(body)),
                '\'' => {
                    Inline::raw_inline(RawFormat::new("html"), weavon_core::shared::text_from(body))
                }
                _ => Inline::Str(weavon_core::shared::text_from(body)),
            };
            return Ok(Some((end + 2, node)));
        }
        if (ch == '[' && (textile || muse) || ch == '{' && muse)
            && let Some(end) = look.next(if ch == '[' { ']' } else { '}' }, pos + 1)
        {
            let name = weavon_core::shared::str_range(text, pos + 1, end);
            let key = if muse { &text[pos..=end] } else { name };
            if !name.is_empty()
                && name.bytes().all(|c| c.is_ascii_digit())
                && self.notes.contains_key(key)
            {
                return Ok(Some((
                    end + 1,
                    Inline::Note(vec![Block::raw_block(
                        RawFormat::new(""),
                        weavon_core::shared::text_from(key),
                    )]),
                )));
            }
        }
        let bracket_link = textile && rest.starts_with("[\"");
        if textile
            && (ch == '"' || bracket_link)
            && let Some(start) = pos.checked_add(1 + usize::from(bracket_link))
            && let Some(end) = look.next('"', start)
            && let Some(url) = weavon_core::shared::str_from(text, end + 1).strip_prefix(':')
            && url.starts_with(|c: char| !c.is_whitespace())
        {
            let len = url.find(char::is_whitespace).unwrap_or(url.len());
            let len = if bracket_link {
                look.next(']', end + 2)
                    .map_or(len, |close| (close - end - 2).min(len))
            } else {
                len
            };
            let target = weavon_core::shared::str_to(url, len)
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
            if !target.is_empty() {
                let url = self.links.get(target).copied().unwrap_or(target);
                let label = weavon_core::shared::str_range(text, start, end);
                let xs = if label == "$" {
                    vec![Inline::Str(weavon_core::shared::text_from(url))]
                } else {
                    self.parse_unresolved(label, depth + 1, true)?
                };
                return Ok(Some((
                    end + 2
                        + target.len()
                        + usize::from(
                            bracket_link
                                && target.len() == len
                                && weavon_core::shared::str_from(text, end + 2 + len)
                                    .starts_with(']'),
                        ),
                    Inline::link(Attr::default(), xs, Target::new(url, "")),
                )));
            }
        }
        if textile
            && ch == '!'
            && let Some(end) = look.next('!', pos + 1)
            && let Some(body) = text.get(pos + 1..end)
        {
            let (_, body) = attributes(body);
            let (url, alt) = body
                .split_once('(')
                .map_or((body, ""), |(url, alt)| (url, alt.trim_end_matches(')')));
            if !url.is_empty() && !url.contains(char::is_whitespace) {
                let mut result = Inline::image(
                    Attr::default(),
                    vec![Inline::Str(weavon_core::shared::text_from(alt))],
                    Target::new(url, alt),
                );
                let mut end = end + 1;
                if let Some(url) = weavon_core::shared::str_from(text, end).strip_prefix(':') {
                    let url = url.split_whitespace().next().unwrap_or("");
                    let link = url.trim_end_matches(['.', ',', ';']);
                    if !link.is_empty() {
                        result = Inline::link(Attr::default(), vec![result], Target::new(link, ""));
                        end += link.len() + 1;
                    }
                }
                return Ok(Some((end, result)));
            }
        }
        if muse
            && rest.starts_with("[[")
            && let Some(end) = look.next(']', pos + 2)
        {
            let source = weavon_core::shared::str_range(text, pos + 2, end);
            let (url, force_link) = source
                .strip_prefix("URL:")
                .map_or((source, false), |url| (url, true));
            let tail = weavon_core::shared::str_from(text, end + 1);
            let mut label = None;
            let mut finish = end + 1;
            if tail.starts_with('[')
                && let Some(close) = look.next(']', end + 2)
            {
                label = Some(weavon_core::shared::str_range(text, end + 2, close));
                finish = close + 1;
            }
            if weavon_core::shared::str_from(text, finish).starts_with(']') {
                let target = Target::new(url, "");
                let x = if !force_link && is_image(url) {
                    let label = self.parse_unresolved(label.unwrap_or(""), depth + 1, true)?;
                    Inline::image(Attr::default(), label, target)
                } else {
                    let label = match label {
                        Some(label) => self.parse_unresolved(label, depth + 1, true)?,
                        None => vec![Inline::Str(weavon_core::shared::text_from(url))],
                    };
                    Inline::link(Attr::default(), label, target)
                };
                return Ok(Some((finish + 1, x)));
            }
        }
        if t2t
            && prev.is_none_or(markup_space)
            && rest.starts_with("[[")
            && let Some(end) = look.next(']', pos + 2)
            && let Some(path) = text.get(pos + 2..end).filter(|path| is_image(path))
            && let Some(url) = weavon_core::shared::str_from(text, end + 1).strip_prefix(' ')
            && let Some(close) = look.next(']', end + 2)
            && let Some(url) = url
                .get(..close - end - 2)
                .filter(|url| !url.is_empty() && !url.contains(char::is_whitespace))
        {
            let image = Inline::image(Attr::default(), vec![], Target::new(path, ""));
            return Ok(Some((
                close + 1,
                Inline::link(Attr::default(), vec![image], Target::new(url, "")),
            )));
        }
        if t2t
            && prev.is_none_or(markup_space)
            && ch == '['
            && let Some(end) = look.next(']', pos + 1)
            && look.next('[', pos + 1).is_none_or(|next| next > end)
        {
            let body = weavon_core::shared::str_range(text, pos + 1, end);
            if let Some((label, url)) = body.rsplit_once(' ').filter(|(label, url)| {
                !label.is_empty()
                    && !label.starts_with(char::is_whitespace)
                    && url.starts_with(|c: char| c.is_ascii_alphabetic() || "/#.".contains(c))
                    && !label.contains(['[', '\n'])
            }) {
                let mut xs = self.parse_unresolved(label, depth + 1, false)?;
                if label.ends_with(char::is_whitespace) {
                    xs.push(Inline::Space);
                }
                return Ok(Some((
                    end + 1,
                    Inline::link(Attr::default(), xs, Target::new(url, "")),
                )));
            }
            if !body.contains(char::is_whitespace) && is_image(body) {
                return Ok(Some((
                    end + 1,
                    Inline::image(Attr::default(), vec![], Target::new(body, "")),
                )));
            }
        }
        if t2t
            && top_level
            && prev.is_none_or(char::is_whitespace)
            && (rest.starts_with("https://")
                || rest.starts_with("http://")
                || rest.starts_with("ftp://")
                || ch.is_ascii_alphanumeric())
        {
            let word = rest
                .split(|c: char| c.is_whitespace() || c == ']')
                .next()
                .unwrap_or("");
            let url = word.trim_end_matches([')', ']']);
            if url.starts_with("https://")
                || url.starts_with("http://")
                || url.starts_with("ftp://")
            {
                let url = if let Some((base, fragment)) = url.rsplit_once('#') {
                    let prefix = fragment
                        .bytes()
                        .take_while(|byte| byte.is_ascii_alphanumeric() || b"_.,".contains(byte))
                        .count();
                    weavon_core::shared::str_to(url, base.len() + 1 + prefix)
                } else {
                    url
                };
                return Ok(Some((
                    pos + url.len(),
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str(weavon_core::shared::text_from(url))],
                        Target::new(url, ""),
                    ),
                )));
            }
            let host = url.get(..3);
            let web_host = host.is_some_and(|host| host.eq_ignore_ascii_case("www"))
                && weavon_core::shared::str_from(url, 3)
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .starts_with('.');
            let ftp_host = host.is_some_and(|host| host.eq_ignore_ascii_case("ftp"))
                && weavon_core::shared::str_from(url, 3).starts_with('.');
            if (web_host || ftp_host) && url.len() > 4 {
                return Ok(Some((
                    pos + url.len(),
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str(weavon_core::shared::text_from(url))],
                        Target::new(url, ""),
                    ),
                )));
            }
            let url = url.trim_end_matches(['.', ',', ';']);
            if let Some((user, host)) = url.split_once('@')
                && !user.is_empty()
                && host.contains('.')
                && !host.starts_with('.')
            {
                return Ok(Some((
                    pos + url.len(),
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str(weavon_core::shared::text_owned(
                            weavon_data::concat2("mailto:", url),
                        ))],
                        Target::new(url, ""),
                    ),
                )));
            }
        }
        if textile
            && let Some(value) = rest.strip_prefix("<tt>")
            && let Some(end) = look.next('<', pos + "<tt>".len())
            && weavon_core::shared::str_from(text, end).starts_with("</tt>")
        {
            let value = weavon_core::shared::str_to(value, end - pos - "<tt>".len());
            return Ok(Some((
                end + "</tt>".len(),
                Inline::code(Attr::default(), weavon_core::shared::text_from(value)),
            )));
        }
        if muse
            && ch == '<'
            && let Some((index, (open, close))) = MUSE_RAW_TAGS
                .iter()
                .enumerate()
                .find(|(_, (open, _))| rest.starts_with(open))
        {
            let (positions, cursor) = &mut look.muse_raw_closers[index];
            let start = pos + open.len();
            let Some(end) = advance(positions, cursor, start) else {
                if let Some(scan) = self.scan.as_mut().filter(|_| depth == 0) {
                    scan.raw.push((pos, index));
                }
                return Ok(None);
            };
            if let Some(scan) = self.scan.as_mut().filter(|_| depth == 0) {
                scan.pairs.push((pos, end + close.len()));
            }
            let value =
                weavon_core::shared::text_from(weavon_core::shared::str_range(text, start, end));
            let x = match *open {
                "<code>" => Inline::code(Attr::default(), value),
                "<math>" => Inline::Math(MathType::InlineMath, value),
                _ => Inline::Str(value),
            };
            return Ok(Some((end + close.len(), x)));
        }
        if muse
            && rest.starts_with("<literal")
            && let Some(end) = look.next('>', pos + 8)
            && look.next('<', pos + 8).is_none_or(|next| next > end)
            && let Some((format, _)) = muse_literal_open(&text[pos..=end])
        {
            let (positions, cursor) = &mut look.muse_literal_closers;
            if let Some(close) = advance(positions, cursor, end + 1) {
                return Ok(Some((
                    close + "</literal>".len(),
                    Inline::raw_inline(
                        RawFormat::new(format),
                        weavon_core::shared::text_from(weavon_core::shared::str_range(
                            text,
                            end + 1,
                            close,
                        )),
                    ),
                )));
            }
        }
        if ch == '<'
            && let Some(end) = look.next('>', pos + 1)
        {
            let body = weavon_core::shared::str_range(text, pos + 1, end);
            if haddock
                && !body.is_empty()
                && !body.starts_with("<<<")
                && look.next('\n', pos + 1).is_none_or(|line| line > end)
            {
                let image = body.starts_with('<')
                    && weavon_core::shared::str_from(text, end + 1).starts_with('>');
                let body = if image {
                    body.get(1..).unwrap_or_default()
                } else {
                    body
                };
                if look
                    .next('<', pos + 1 + usize::from(image))
                    .is_some_and(|next| next < end)
                {
                    return Ok(None);
                }
                let (url, label) = body.split_once(char::is_whitespace).unwrap_or((body, body));
                if !url.is_empty() && !url.contains('<') {
                    let label = if image && label == url {
                        ""
                    } else {
                        label.trim()
                    };
                    let xs = if !image && label == url {
                        vec![Inline::Str(weavon_core::shared::text_from(url))]
                    } else {
                        self.parse_unresolved(label, depth + 1, true)?
                    };
                    let node = if image {
                        Inline::image(
                            Attr::default(),
                            xs,
                            Target::new(url, if label.is_empty() { url } else { label }),
                        )
                    } else {
                        Inline::link(Attr::default(), xs, Target::new(url, url))
                    };
                    return Ok(Some((end + 1 + usize::from(image), node)));
                }
            }
            if textile
                && body
                    .trim_start_matches('/')
                    .starts_with(|c: char| c.is_ascii_alphabetic() || c == '!')
                && look.next('<', pos + 1).is_none_or(|next| next > end)
            {
                return Ok(Some((
                    end + 1,
                    Inline::raw_inline(
                        RawFormat::new("html"),
                        weavon_core::shared::text_from(&text[pos..=end]),
                    ),
                )));
            }
        }
        Ok(None)
    }
}

fn haddock_module(body: &str) -> bool {
    let (module, anchor) = body.split_once('#').unwrap_or((body, ""));
    module.starts_with(char::is_uppercase)
        && module
            .chars()
            .all(|c| c.is_alphanumeric() || "._'".contains(c))
        && !anchor.contains(char::is_whitespace)
}

fn is_image(url: &str) -> bool {
    url.rsplit_once('.').is_some_and(|(_, suffix)| {
        ["png", "jpg", "jpeg", "gif", "svg", "bmp", "webp"]
            .iter()
            .any(|ext| suffix.eq_ignore_ascii_case(ext))
    })
}

pub(crate) fn markup_space(ch: char) -> bool {
    ch.is_whitespace() && ch != '\u{a0}'
}

fn inline_attributes<'a>(text: &'a str, start: usize, look: &mut Matches) -> (Attr, &'a str) {
    let mut end = start;
    while let Some(ch) = weavon_core::shared::str_from(text, end).chars().next() {
        let closer = match ch {
            '(' => ')',
            '[' => ']',
            '{' => '}',
            _ => break,
        };
        let Some(close) = look.next(closer, end + 1) else {
            break;
        };
        if look.next(ch, end + 1).is_some_and(|next| next < close)
            || look.next('\n', end + 1).is_some_and(|line| line < close)
        {
            break;
        }
        end = close + 1;
    }
    let (attr, remaining) = attributes(weavon_core::shared::str_range(text, start, end));
    (
        attr,
        weavon_core::shared::str_from(text, end - remaining.len()),
    )
}

/// The marker index of the Muse `<class>` tag.
const MUSE_CLASS: usize = 10;

/// Reads a Muse `<class>` opening tag. Each attribute is one space, a name,
/// and a value in double quotes. The words of the `name` attribute are the
/// classes. Returns the attributes and the length of the tag.
fn muse_class_open(text: &str) -> Option<(Attr, usize)> {
    let mut rest = text.strip_prefix("<class")?;
    let mut classes = Vec::new();
    while let Some(attribute) = rest.strip_prefix(' ') {
        let (key, value) = attribute.split_once("=\"")?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            return None;
        }
        let (value, tail) = value.split_once('"')?;
        if key == "name" {
            classes = value
                .split_whitespace()
                .map(weavon_core::shared::text_from)
                .collect();
        }
        rest = tail;
    }
    rest.strip_prefix('>')?;
    Some((Attr::new("", classes, vec![]), text.len() - rest.len() + 1))
}

/// Reads a Muse literal tag and returns its format and remaining text.
pub(crate) fn muse_literal_open(text: &str) -> Option<(&str, &str)> {
    let (attributes, rest) = text.strip_prefix("<literal")?.split_once('>')?;
    if attributes.is_empty() {
        return Some(("html", rest));
    }
    let style = attributes.strip_prefix(char::is_whitespace)?.trim_start();
    let style = style.strip_prefix("style=\"")?.strip_suffix('"')?;
    Some((style, rest))
}
