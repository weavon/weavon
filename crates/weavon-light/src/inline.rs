use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Attr, Inline, QuoteType};
use weavon_core::ReaderOptions;
use weavon_core::shared::is_haskell_alphanum;

use crate::Format;
pub(crate) use weavon_core::shared::words_to_inlines as words;

mod atom;
mod delimiters;
mod haddock;
mod muse;
mod t2t;
mod textile;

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

/// The inlines in `x`, for an inline that holds a list of inlines.
pub(crate) fn children(x: &mut Inline) -> Option<&mut Vec<Inline>> {
    Some(match x {
        Inline::Emph(xs)
        | Inline::Strong(xs)
        | Inline::Underline(xs)
        | Inline::Strikeout(xs)
        | Inline::Superscript(xs)
        | Inline::Subscript(xs)
        | Inline::SmallCaps(xs)
        | Inline::Quoted(_, xs) => xs,
        Inline::Cite(b) => &mut b.1,
        Inline::Span(b) => &mut b.1,
        Inline::Link(b) | Inline::Image(b) => &mut b.1,
        _ => return None,
    })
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

#[derive(Clone, Copy)]
struct Cursor<'t> {
    text: &'t str,
    pos: usize,
    prefix: &'t str,
    rest: &'t str,
    ch: char,
    after_char: &'t str,
    prev: Option<char>,
    depth: usize,
    top_level: bool,
}

type Atom = Option<(usize, Inline)>;

/// The characters that [`Matches::next`] finds.
const MARKS: &[u8; 18] = b"<({[\n)}]>!@;'`\"#=~";

/// The strings that [`Matches::next_tag`] finds.
const TAGS: [&str; 8] = [
    MUSE_RAW_TAGS[0].1,
    MUSE_RAW_TAGS[1].1,
    MUSE_RAW_TAGS[2].1,
    "</literal>",
    "__",
    "==",
    "\\)",
    "\\]",
];
const LITERAL_CLOSE: usize = 3;
const UNDERSCORES: usize = 4;
const EQUALS: usize = 5;
const INLINE_MATH_CLOSE: usize = 6;
const DISPLAY_MATH_CLOSE: usize = 7;

/// Finds the next mark or tag of a text. Each slot keeps the last offset that
/// it found and only moves forward, so all searches for one mark read the text
/// one time. Each search starts after offset 0, so 0 marks a slot with no result.
struct Matches<'t> {
    text: &'t str,
    slots: [usize; MARKS.len() + TAGS.len()],
    /// For each txt2tags raw mark, the last close mark that was found and the
    /// end of the last run that was read.
    raw_closers: [(usize, usize); 3],
}

impl<'t> Matches<'t> {
    fn new(text: &'t str) -> Self {
        Self {
            text,
            slots: Default::default(),
            raw_closers: Default::default(),
        }
    }

    fn next(&mut self, ch: char, start: usize) -> Option<usize> {
        let slot = MARKS.iter().position(|&mark| char::from(mark) == ch)?;
        self.advance(slot, MARKS.get(slot..=slot)?, start)
    }

    fn next_tag(&mut self, tag: usize, start: usize) -> Option<usize> {
        self.advance(MARKS.len() + tag, TAGS.get(tag)?.as_bytes(), start)
    }

    fn advance(&mut self, slot: usize, needle: &[u8], start: usize) -> Option<usize> {
        let slot = self.slots.get_mut(slot)?;
        if *slot < start {
            *slot = find(self.text, needle, start).unwrap_or(usize::MAX);
        }
        (*slot != usize::MAX).then_some(*slot)
    }

    /// Returns the offset of the last two marks of the next run that can close
    /// txt2tags raw text.
    fn raw_close(&mut self, ch: char, start: usize) -> Option<usize> {
        let slot = b"`'\"".iter().position(|&mark| char::from(mark) == ch)?;
        let (close, end) = self.raw_closers.get_mut(slot)?;
        while *close < start {
            let Some(run) = find(self.text, &[ch as u8], *end) else {
                *close = usize::MAX;
                break;
            };
            let (before, marks) = self.text.split_at_checked(run)?;
            let length = marks.bytes().take_while(|&byte| byte == ch as u8).count();
            *end = run + length;
            if length > 2
                || length == 2 && before.chars().next_back().is_some_and(|c| !markup_space(c))
            {
                *close = *end - 2;
            }
        }
        (*close != usize::MAX).then_some(*close)
    }
}

fn find(text: &str, needle: &[u8], start: usize) -> Option<usize> {
    let mut rest = text.as_bytes().get(start..)?;
    loop {
        let at = rest.iter().position(|byte| needle.first() == Some(byte))?;
        rest = rest.get(at..)?;
        if rest.starts_with(needle) {
            return Some(text.len() - rest.len());
        }
        rest = rest.get(1..)?;
    }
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
                    && !rest
                        .starts_with(|ch: char| is_haskell_alphanum(ch) || matches!(ch, '_' | '('))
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
            .insert_at(index, (weavon_core::shared::text_from("style"), style));
    }
    (attr, text)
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

fn inline_attributes<'a>(text: &'a str, start: usize, look: &mut Matches<'_>) -> (Attr, &'a str) {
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
