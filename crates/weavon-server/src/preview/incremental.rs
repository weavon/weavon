//! The render of only the parts of a document that an edit changes.
//!
//! These rules keep the page equal to a full render:
//!
//! - The old text of the changed parts, rendered alone, must give the HTML
//!   that the page has. So nothing outside these parts has an effect on them.
//! - The old text and the new text must have the same names, definitions and
//!   delimiters. So the edit has no effect outside these parts.
//! - A tag, a comment or a mark that stays open can close in a later part. When
//!   the page shows a Markdown tag or comment of this type, each edit gets a full
//!   render. When it shows a Typst mark, the edit must keep these marks.
//! - The render of the changed parts alone must have each earlier definition,
//!   because a definition gives a meaning to the new text. When a LaTeX command
//!   can hide a definition, the texts must have no command and the same marks.
//!   When an earlier Typst function can hide a rule, the edit gets a full render.
//! - The document must not set the line attributes itself, because the client
//!   shifts these attributes in the later parts.
//!
//! When a rule does not hold, the caller renders the full document.

use std::ops::Range;
use std::sync::Arc;

use weavon::SpanTable;
use weavon::ast::Pandoc;
use weavon::ast::json::JsonWriter;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::FormatId;

use super::annotate::{annotate, find_tag_end};
use super::page::{Effect, Page, Part, Rendered, split};
use super::typst;

const MAX_CHANGED: usize = 32 << 10;
const MAX_LEAD: usize = 16 << 10;
/// A block that stays open, such as a code fence, takes in the paragraph after
/// it.
const FENCE: (&str, &str) = ("weavon\n\n", "<p>weavon</p>");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Syntax {
    Markdown,
    Typst,
    Latex,
}

#[derive(Clone)]
pub(super) struct Source {
    text: String,
    syntax: Syntax,
}

pub(super) struct Converted {
    pub html: String,
    pub document: Pandoc,
    pub spans: SpanTable,
}

impl Converted {
    pub(super) fn annotate(self, text: &str) -> Rendered {
        let found = annotate(&self.html, &self.document, &self.spans, text);
        Rendered {
            html: self.html,
            found,
        }
    }
}

pub(super) enum Change {
    Reload,
    Patch(Patch),
}

pub(super) struct Patch {
    /// The source line of the first element to replace.
    from: u32,
    /// The source line of the first element to keep, before the edit.
    until: Option<u32>,
    /// The number of lines to add to each later line attribute.
    delta: i64,
    html: String,
}

impl Patch {
    pub(super) fn message(&self, version: u64) -> String {
        let mut writer = JsonWriter::new();
        writer.object(|w| {
            w.field_str("type", "patch")
                .field_u64("version", version)
                .field_u64("from", u64::from(self.from));
            if let Some(until) = self.until {
                w.field_u64("until", u64::from(until));
            }
            w.field_i64("delta", self.delta)
                .field_str("html", &self.html);
        });
        writer.into_string()
    }
}

pub(super) fn open(
    rendered: Rendered,
    text: String,
    from: &str,
) -> (Vec<Arc<Part>>, Option<Source>) {
    let parts = Syntax::parse(from)
        .filter(|_| rendered.found.all_matched && !has_line_attribute(&rendered.html))
        .and_then(|syntax| {
            let parts = syntax.split(&rendered, &text)?;
            let lead = parts.first().filter(|part| !part.is_section);
            let own_text = text.get(lead.map_or(0, |lead| lead.bytes)..)?;
            let is_plain = syntax != Syntax::Latex || !own_text.contains("\\begin{document}");
            is_plain.then_some((parts, syntax))
        });
    match parts {
        Some((parts, syntax)) => (parts, Some(Source { text, syntax })),
        None => (vec![Part::whole(rendered)], None),
    }
}

fn has_line_attribute(html: &str) -> bool {
    let html = html.to_ascii_lowercase();
    html.contains("data-source-line") || html.contains("data-wv-line")
}

pub(super) struct Edit {
    parts: Range<usize>,
    old: Range<usize>,
    new_text: String,
    changed: Vec<Arc<Part>>,
    until: Option<u32>,
    delta: i64,
    has_raw_html: bool,
}

impl Edit {
    pub(super) fn find(
        page: &Page,
        text: &str,
        convert: impl Fn(&str) -> Option<Converted>,
    ) -> Option<Self> {
        let source = page.source.as_ref()?;
        let Changed { parts, old, new } = Changed::find(&page.parts, source, text)?;
        let (old_text, new_text) = (source.text.get(old.clone())?, text.get(new)?);
        let syntax = source.syntax;
        let is_last = old.end == source.text.len();
        let alone = Alone::new(page, source, parts.start, is_last)?;
        if old_text.len().max(new_text.len()) > MAX_CHANGED
            || alone.fixed_words(old_text)? != alone.fixed_words(new_text)?
            || (is_last && parts.end != page.parts.len())
        {
            return None;
        }
        let shown = page.parts.get(parts.clone())?;
        let shown_html: String = shown.iter().map(|part| part.html.as_str()).collect();
        let converted = convert(&alone.full_text(old_text))?;
        let own_html = converted.html.strip_prefix(alone.html_before().as_str())?;
        let shift = match (
            code_numbers(&shown_html).next(),
            code_numbers(own_html).next(),
        ) {
            (Some((_, shown)), Some((_, alone))) => shown.checked_sub(alone)?,
            _ => 0,
        };
        if alone.parts(converted, old_text, shift)? != shown {
            return None;
        }
        let converted = convert(&alone.full_text(new_text))?;
        let changed = alone.parts(converted, new_text, shift)?;
        let changed_html: String = changed.iter().map(|part| part.html.as_str()).collect();
        let has_open_mark = || {
            let before = page.parts.iter().take(parts.start);
            let mut pages = before.map(|part| &part.html).chain([&changed_html]);
            pages.any(|html| visible(html).any(|text| has_open_mark(html.at(text))))
        };
        let mut all_parts = page.parts.iter().chain(&changed);
        if landmarks(&shown_html) != landmarks(&changed_html)
            || bracketed(&shown_html) != bracketed(&changed_html)
            || (syntax == Syntax::Typst
                && marked_words(old_text).ne(marked_words(new_text))
                && has_open_mark())
            || all_parts.any(|part| part.effect == Effect::OpenTag)
            || has_line_attribute(&changed_html)
        {
            return None;
        }

        // The LaTeX reader gives a block that is alone the lines of its
        // environment.
        let sections = page.parts.iter().filter(|part| part.is_section).count();
        if syntax == Syntax::Latex && sections - shown.len() + changed.len() < 2 {
            return None;
        }

        let lines =
            |parts: &[Arc<Part>]| parts.iter().map(|part| i64::from(part.lines)).sum::<i64>();
        Some(Self {
            until: (!is_last).then(|| page.lines_before(parts.end) + 1),
            delta: lines(&changed) - lines(shown),
            // Raw HTML can leave an element open for the later parts.
            has_raw_html: syntax == Syntax::Markdown
                && (old_text.contains('<') || new_text.contains('<')),
            new_text: new_text.to_owned(),
            parts,
            old,
            changed,
        })
    }

    pub(super) fn apply(self, page: &mut Page) -> Change {
        let new_parts = self.parts.start..self.parts.start + self.changed.len();
        page.parts.splice(self.parts, self.changed);
        if let Some(source) = &mut page.source {
            source.text.replace_range(self.old, &self.new_text);
        }
        if self.has_raw_html {
            return Change::Reload;
        }
        Change::Patch(Patch {
            from: page.lines_before(new_parts.start) + 1,
            until: self.until,
            delta: self.delta,
            html: page.html(new_parts),
        })
    }
}

/// The parts that an edit changes, with their bytes in the old text and in the
/// new text.
struct Changed {
    parts: Range<usize>,
    old: Range<usize>,
    new: Range<usize>,
}

impl Changed {
    fn find(parts: &[Arc<Part>], source: &Source, new: &str) -> Option<Self> {
        let old = source.text.as_str();
        if old == new {
            return None;
        }
        let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
        let prefix = same(&mut old.bytes().zip(new.bytes()));
        let room = old.len().min(new.len()) - prefix;
        let suffix = same(&mut old.bytes().rev().zip(new.bytes().rev()).take(room));
        let last_changed = (old.len() - suffix).max(prefix + 1) - 1;
        let sections: Vec<(usize, Range<usize>)> = parts
            .iter()
            .enumerate()
            .scan(0, |at, (index, part)| {
                let start = *at;
                *at += part.bytes;
                Some((part.is_section, index, start..*at))
            })
            .filter_map(|(is_section, index, bytes)| is_section.then_some((index, bytes)))
            .collect();
        let holds = |at: usize| {
            let found = sections.iter().position(|(_, bytes)| bytes.contains(&at));
            found.or((at >= old.len())
                .then(|| sections.len().checked_sub(1))
                .flatten())
        };
        let (mut first, mut last) = (holds(prefix)?, holds(last_changed)?);
        loop {
            let (first_part, first_bytes) = sections.get(first)?;
            let (last_part, last_bytes) = sections.get(last)?;
            let old_bytes = first_bytes.start..last_bytes.end;
            let new_bytes = old_bytes.start..(old_bytes.end + new.len()).checked_sub(old.len())?;
            let text = new.get(new_bytes.clone())?;
            if last + 1 < sections.len() && !text.ends_with("\n\n") {
                last += 1;
            } else if !source.syntax.can_start(text, "heading") {
                first = first.checked_sub(1)?;
            } else {
                return Some(Self {
                    parts: *first_part..last_part + 1,
                    old: old_bytes,
                    new: new_bytes,
                });
            }
        }
    }
}

struct Alone<'a> {
    /// The text before the first section, and each earlier section that has a
    /// definition.
    before: Vec<&'a Arc<Part>>,
    before_text: String,
    has_hidden_definition: bool,
    is_last: bool,
    syntax: Syntax,
}

impl<'a> Alone<'a> {
    fn new(page: &'a Page, source: &Source, changed: usize, is_last: bool) -> Option<Self> {
        let syntax = source.syntax;
        let mut alone = Alone {
            before: Vec::new(),
            before_text: String::new(),
            has_hidden_definition: false,
            is_last,
            syntax,
        };
        let mut from = 0;
        let (mut depth, mut counted) = (0, 0);
        for part in page.parts.get(..changed)? {
            let at = from;
            from += part.bytes;
            let text = source.text.get(at..from)?;
            if !part.is_section {
                alone.has_hidden_definition = syntax.has_defining_command(text);
            } else if part.effect == Effect::Definition {
                // A group that an earlier part opens can end before the edit.
                depth += syntax.depth(source.text.get(counted..at)?);
                counted = at;
                alone.has_hidden_definition |= depth != 0 || syntax.has_defining_command(text);
            } else {
                continue;
            }
            alone.before.push(part);
            alone.before_text.push_str(text);
            if alone.before_text.len() > MAX_LEAD {
                return None;
            }
        }
        Some(alone)
    }

    fn fixed_words<'t>(&self, text: &'t str) -> Option<Vec<&'t str>> {
        self.syntax.fixed_words(text, self.has_hidden_definition)
    }

    fn full_text(&self, text: &str) -> String {
        let after = if self.is_last { "" } else { FENCE.0 };
        [&self.before_text, FENCE.0, text, after].concat()
    }

    fn html_before(&self) -> String {
        let before = self.before.iter().map(|part| part.html.as_str());
        before.chain([FENCE.1, "\n"]).collect()
    }

    fn parts(&self, mut converted: Converted, text: &str, shift: u64) -> Option<Vec<Arc<Part>>> {
        if shift > 0 {
            let before = self.html_before();
            let own = converted.html.strip_prefix(&before)?;
            converted.html = before + &shift_code_numbers(own, shift);
        }
        let text = self.full_text(text);
        let rendered = converted.annotate(&text);
        if !rendered.found.all_matched || rendered.found.footnotes.is_some() {
            return None;
        }
        let mut parts = self.syntax.split(&rendered, &text)?;
        let is_fence =
            |part: Arc<Part>| part.bytes == FENCE.0.len() && part.html.trim_end() == FENCE.1;
        if !self.is_last && !is_fence(parts.pop()?) {
            return None;
        }
        let before = self.before.len() + 1;
        if parts.len() < before {
            return None;
        }
        let own = parts.split_off(before);
        if !is_fence(parts.pop()?) || !parts.iter().eq(self.before.iter().copied()) {
            return None;
        }
        own.iter().all(|part| part.is_section).then_some(own)
    }
}

fn code_numbers(html: &str) -> impl Iterator<Item = (Range<usize>, u64)> {
    html.match_indices("cb").filter_map(|(at, _)| {
        let before = html.get(..at)?;
        if !before.ends_with(" id=\"") && !before.ends_with(" href=\"#") {
            return None;
        }
        let digits = html.get(at + 2..)?;
        let len = digits.bytes().take_while(u8::is_ascii_digit).count();
        Some((at + 2..at + 2 + len, digits.get(..len)?.parse().ok()?))
    })
}

fn shift_code_numbers(html: &str, shift: u64) -> String {
    let mut out = String::with_capacity(html.len() + 64);
    let mut from = 0;
    for (digits, number) in code_numbers(html) {
        out.push_str(html.at(from..digits.start));
        out.push_str(&(number + shift).to_string());
        from = digits.end;
    }
    out.push_str(html.at(from..));
    out
}

fn tags(html: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut from = 0;
    std::iter::from_fn(move || {
        let at = from + html.get(from..)?.find('<')?;
        let rest = html.get(at..)?;
        let tag = rest.get(..=find_tag_end(rest)?)?;
        from = at + tag.len();
        Some((at, tag))
    })
}

fn tag_name(tag: &str) -> &str {
    let end = tag.find([' ', '>', '\n']).unwrap_or(tag.len());
    tag.get(1..end).unwrap_or_default()
}

fn landmarks(html: &str) -> Vec<&str> {
    const TITLES: [&str; 8] = ["h1", "h2", "h3", "h4", "h5", "h6", "caption", "figcaption"];
    const OBJECTS: [&str; 8] = [
        "figure", "img", "pre", "script", "section", "style", "svg", "table",
    ];
    tags(html)
        .filter_map(|(at, tag)| {
            let name = tag_name(tag);
            if TITLES.contains(&name) {
                let rest = html.get(at..)?;
                return rest.get(..rest.find(&weavon_ast::join_text!("</", name, ">"))?);
            }
            let has_name = [" id=\"", " href=\"#"].iter().any(|start| {
                let value = tag
                    .split_once(start)
                    .and_then(|(_, rest)| rest.split('"').next());
                value.is_some_and(|name| !(name.starts_with("cb") && name.contains('-')))
            });
            (OBJECTS.contains(&name) || has_name).then_some(tag)
        })
        .collect()
}

/// Returns the places of the text that a reader of the page sees, without code
/// and math.
fn visible(html: &str) -> impl Iterator<Item = Range<usize>> {
    let mut from = 0;
    let mut literal = "";
    let ends = tags(html).chain([(html.len(), "")]);
    ends.filter_map(move |(at, tag)| {
        let text = from..at;
        from = at + tag.len();
        if literal.is_empty() {
            literal = Some(tag_name(tag))
                .filter(|name| ["code", "math", "pre"].contains(name))
                .unwrap_or_default();
            return Some(text);
        }
        let closed = tag.strip_prefix("</").and_then(|end| end.strip_suffix('>'));
        if closed == Some(literal) {
            literal = "";
        }
        None
    })
}

/// In Markdown, a link definition or a heading in another part can make a link
/// of a text in square brackets.
fn bracketed(html: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut depth, mut start) = (0_usize, 0);
    for text in visible(html) {
        for (offset, bracket) in html.at(text.clone()).match_indices(['[', ']']) {
            let at = text.start + offset;
            if bracket == "[" {
                if depth == 0 {
                    start = at;
                }
                depth += 1;
            } else if depth > 0 {
                depth -= 1;
                if depth == 0 {
                    found.push(html.at(start..at));
                }
            }
        }
    }
    if depth > 0 {
        found.push(html.at(start..));
    }
    found
}

fn marked_words(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
        .filter(|word| word.contains(['*', '_']))
}

/// In Typst, a `*` or `_` that stays open can close in a later part. A mark
/// between two letters can close, but it does not open.
fn has_open_mark(text: &str) -> bool {
    text.match_indices(['*', '_']).any(|(at, _)| {
        let before = text.at(..at).chars().next_back();
        let after = text.at(at + 1..).chars().next();
        !(before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric))
    })
}

/// In Markdown, a tag or a comment that stays open is plain text. It can close
/// in a later part.
fn has_tag_start(text: &str, mark: &str) -> bool {
    text.match_indices(mark).any(|(at, _)| {
        let after = text.at(at + mark.len()..);
        !text.at(..at).ends_with('\\')
            && after.starts_with(|c: char| c.is_ascii_alphabetic() || "!/?".contains(c))
    })
}

fn latex_definitions(text: &str) -> impl Iterator<Item = usize> {
    const STARTS: [&str; 17] = [
        "Declare",
        "ExplSyntax",
        "New",
        "Provide",
        "Renew",
        "catcode",
        "csname",
        "def",
        "edef",
        "gdef",
        "global",
        "let",
        "makeat",
        "new",
        "provide",
        "renew",
        "xdef",
    ];
    text.match_indices('\\').filter_map(|(at, _)| {
        let name = command_name(text.get(at + 1..)?);
        let is_definition = STARTS.iter().any(|start| name.starts_with(start))
            && !["newline", "newpage"].contains(&name);
        is_definition.then_some(at)
    })
}

fn command_name(text: &str) -> &str {
    let len = text.bytes().take_while(u8::is_ascii_alphabetic).count();
    text.at(..len)
}

impl Syntax {
    fn parse(from: &str) -> Option<Self> {
        match FormatId::from_name(from)? {
            FormatId::Markdown | FormatId::Gfm | FormatId::Commonmark | FormatId::CommonmarkX => {
                Some(Self::Markdown)
            }
            FormatId::Typst => Some(Self::Typst),
            FormatId::Latex => Some(Self::Latex),
            _ => None,
        }
    }

    fn split(self, rendered: &Rendered, text: &str) -> Option<Vec<Arc<Part>>> {
        let can_start = |text: &str, kind| self.can_start(text, kind);
        split(rendered, text, can_start, |text, html| {
            let shows_tag = |at: Range<usize>| has_tag_start(html.at(at), "&lt;");
            match self {
                Self::Typst | Self::Latex if self.changes_meaning(text) => Effect::Definition,
                Self::Markdown if has_tag_start(text, "<") && visible(html).any(shows_tag) => {
                    Effect::OpenTag
                }
                _ => Effect::None,
            }
        })
    }

    fn can_start(self, text: &str, kind: &str) -> bool {
        let Some(first) = text.chars().next() else {
            return false;
        };
        let is_table_caption = || {
            text.get(..6)
                .is_some_and(|start| start.eq_ignore_ascii_case("table:"))
        };
        match (self, first) {
            (Self::Latex, '\\') | (Self::Typst, '=') => kind == "heading",
            (Self::Markdown, '#' | '*' | '_' | '[' | '(' | '"' | '\'' | '$')
            | (Self::Typst, '*' | '_' | '"' | '\'' | '$') => true,
            (Self::Markdown, '`') => !text.starts_with("```"),
            _ => first.is_alphanumeric() && !is_table_caption(),
        }
    }

    /// Returns whether the text can change the meaning of later text.
    fn changes_meaning(self, text: &str) -> bool {
        match self {
            Self::Typst => typst::changes_state(text),
            Self::Markdown | Self::Latex => latex_definitions(text).next().is_some(),
        }
    }

    /// Returns the number of groups that the text opens and does not close.
    fn depth(self, text: &str) -> i64 {
        let brackets = i64::from(self == Self::Typst);
        text.bytes()
            .map(|byte| match byte {
                b'{' => 1,
                b'}' => -1,
                b'[' => brackets,
                b']' => -brackets,
                _ => 0,
            })
            .sum()
    }

    /// Returns whether a definition in the text can get a different meaning
    /// with no later definition. A LaTeX command can have a definition or a
    /// condition in its body, or be a copy of a definition command.
    fn has_defining_command(self, text: &str) -> bool {
        let is_copied = |at: usize| {
            let before = text.at(..at).trim_end_matches([' ', '=']);
            before.rsplit_once('\\').is_some_and(|(_, name)| {
                !["global", "long", "outer", "protected"].contains(&name)
                    && !name.is_empty()
                    && command_name(name) == name
            })
        };
        let mut from = 0;
        let mut depth = 0;
        match self {
            Self::Markdown => false,
            Self::Typst => typst::has_rule_in_function(text),
            Self::Latex => latex_definitions(text).any(|at| {
                depth += self.depth(text.at(from..at));
                from = at;
                depth > 0 || text.contains("\\if") || is_copied(at)
            }),
        }
    }

    fn fixed_words(self, text: &str, has_hidden_definition: bool) -> Option<Vec<&str>> {
        const NAMES: [&str; 12] = [
            "]:",
            "\"cb",
            "'cb",
            "=cb",
            "#cb",
            "\\addtocounter",
            "\\bibliography",
            "\\graphicspath",
            "\\include",
            "\\input",
            "\\refstepcounter",
            "\\setcounter",
        ];
        if NAMES.iter().any(|name| text.contains(name)) || self.changes_meaning(text) {
            return None;
        }
        if self != Self::Markdown && !self.is_balanced(text) {
            return None;
        }
        if has_hidden_definition && (self == Self::Typst || text.contains('\\')) {
            return None;
        }
        // A comment, raw HTML and a definition give a meaning to plain
        // characters.
        let is_strict = match self {
            Self::Markdown => text.contains('<'),
            Self::Typst => text.contains("//") || text.contains("/*") || text.contains("*/"),
            Self::Latex => has_hidden_definition || text.contains('%'),
        };
        let is_prose = |c: char| c.is_alphanumeric() || ".,;:!?'\"()-".contains(c);
        let mut words = Vec::new();
        let mut lines = text.lines().map(str::trim).peekable();
        while let Some(line) = lines.next() {
            let is_rule = line.len() >= 3 && line.chars().all(|c| "-=:|+*_.~ ".contains(c));
            if is_rule {
                // Metadata can start with this line.
                if line == "---" && lines.peek().is_some_and(|next| !next.is_empty()) {
                    return None;
                }
                words.push(line);
                continue;
            }
            words.extend(
                line.split_whitespace().filter(|word| {
                    self.is_fixed(word) || (is_strict && !word.chars().all(is_prose))
                }),
            );
        }
        Some(words)
    }

    fn is_fixed(self, word: &str) -> bool {
        const LATEX_STYLES: [&str; 14] = [
            "",
            "dots",
            "emph",
            "href",
            "item",
            "ldots",
            "textbf",
            "textit",
            "textrm",
            "textsc",
            "textsf",
            "texttt",
            "underline",
            "url",
        ];
        let mut commands = word.split('\\').skip(1).map(command_name);
        match self {
            // An escape or an entity makes plain text of a mark.
            Self::Markdown => [
                "<", "@", "```", "~~~", ":::", "$$", "[^", "^[", "{{", "{=", "\\", "&",
            ]
            .iter()
            .any(|mark| word.contains(mark)),
            Self::Typst => ["<", "@", "#", "```", "\\"]
                .iter()
                .any(|mark| word.contains(mark)),
            Self::Latex => commands.any(|name| !LATEX_STYLES.contains(&name)),
        }
    }

    fn is_balanced(self, text: &str) -> bool {
        let mut open = Vec::new();
        let is_nested = text.chars().all(|c| match c {
            '{' | '[' => {
                open.push(c);
                true
            }
            '}' => open.pop() == Some('{'),
            ']' => open.pop() == Some('['),
            _ => true,
        });
        let is_even = |c| text.matches(c).count() % 2 == 0;
        is_nested && open.is_empty() && is_even('$') && (self == Self::Latex || is_even('`'))
    }
}

#[cfg(test)]
mod tests {
    use super::landmarks;

    #[test]
    fn a_hyphen_after_the_identifier_does_not_make_a_code_line() {
        let span = "<span id=\"cb1\" title=\"a-b\">";
        assert_eq!(landmarks(span), [span]);
        assert_eq!(landmarks("<span id=\"cb1-2\" title=\"a\">"), [""; 0]);
    }
}
