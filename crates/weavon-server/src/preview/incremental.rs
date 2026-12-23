//! The render of only the parts of a document that an edit changes.
//!
//! A part can depend on the rest of the document, for example through a link
//! definition, a macro, a footnote or a cross-reference. Two checks keep the
//! page equal to a full render:
//!
//! - The old text of the changed parts, rendered alone, must give the HTML
//!   that the page has. So nothing outside these parts has an effect on them.
//! - The old text and the new text must have the same names, definitions and
//!   delimiters. So the edit has no effect outside these parts.
//!
//! When a check fails, the caller renders the full document.

use std::ops::Range;

use weavon::SpanTable;
use weavon::ast::Pandoc;
use weavon::ast::json::JsonWriter;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::FormatId;

use super::annotate::{annotate, find_tag_end};
use super::page::{Page, Part, Rendered, split};

/// The largest changed text, in bytes, that renders alone.
const MAX_CHANGED: usize = 32 << 10;
/// The largest text before the first part. Each part renders after it.
const MAX_LEAD: usize = 16 << 10;
/// A paragraph around the changed parts, as text and as HTML. A block that
/// stays open takes the paragraph after it in.
const FENCE: (&str, &str) = ("weavon\n\n", "<p>weavon</p>");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Syntax {
    Markdown,
    Typst,
    Latex,
}

/// The text of a page that an edit can change in part.
pub(super) struct Source {
    text: String,
    syntax: Syntax,
}

/// A conversion result before the line attributes.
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

/// How a client gets the new page.
pub(super) enum Change {
    Reload,
    Patch(Patch),
}

/// The change of a page that a client applies to its elements.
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

/// Returns the parts of a page and, for a format that can render a part
/// alone, the text for the next edit.
pub(super) fn open(rendered: Rendered, text: String, from: &str) -> (Vec<Part>, Option<Source>) {
    let parts = Syntax::parse(from)
        .filter(|_| rendered.found.is_in_step)
        .and_then(|syntax| {
            let parts = split(&rendered, &text, |text, kind| syntax.can_start(text, kind))?;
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

/// Changes `page` to show `text`, with `convert` for the changed parts only.
/// Returns `None`, and leaves the page as it is, when the full document must
/// render again.
pub(super) fn edit(
    page: &mut Page,
    text: &str,
    convert: impl Fn(&str) -> Option<Converted>,
) -> Option<Change> {
    let source = page.source.as_ref()?;
    let (parts, old, new) = changed(&page.parts, source, text)?;
    let (old_text, new_text) = (source.text.get(old.clone())?, text.get(new.clone())?);
    let syntax = source.syntax;
    if old_text.len().max(new_text.len()) > MAX_CHANGED
        || syntax.fixed_words(old_text)? != syntax.fixed_words(new_text)?
    {
        return None;
    }
    let lead = page.parts.first().filter(|part| !part.is_section);
    let is_last = old.end == source.text.len();
    let alone = Alone {
        lead,
        lead_text: source.text.get(..lead.map_or(0, |lead| lead.bytes))?,
        is_last,
        syntax,
    };
    // The footnotes section follows the last part.
    if alone.lead_text.len() > MAX_LEAD || (is_last && parts.end != page.parts.len()) {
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
    if landmarks(&shown_html) != landmarks(&changed_html)
        || bracketed(&shown_html) != bracketed(&changed_html)
    {
        return None;
    }

    // The LaTeX reader gives one block alone the lines of the environment.
    let sections = page.parts.iter().filter(|part| part.is_section).count();
    if syntax == Syntax::Latex && sections - shown.len() + changed.len() < 2 {
        return None;
    }

    let lines = |parts: &[Part]| parts.iter().map(|part| i64::from(part.lines)).sum::<i64>();
    let delta = lines(&changed) - lines(shown);
    let until = (!is_last).then(|| page.lines_before(parts.end) + 1);
    // Raw HTML can leave an element open for the later parts.
    let has_raw_html =
        syntax == Syntax::Markdown && (old_text.contains('<') || new_text.contains('<'));
    let new_parts = parts.start..parts.start + changed.len();
    page.parts.splice(parts, changed);
    if let Some(source) = &mut page.source {
        source.text.replace_range(old, new_text);
    }
    if has_raw_html {
        return Some(Change::Reload);
    }
    Some(Change::Patch(Patch {
        from: page.lines_before(new_parts.start) + 1,
        until,
        delta,
        html: page.html(new_parts),
    }))
}

/// Finds the parts that differ, with their old bytes and their new bytes.
fn changed(
    parts: &[Part],
    source: &Source,
    new: &str,
) -> Option<(Range<usize>, Range<usize>, Range<usize>)> {
    let old = source.text.as_str();
    if old == new {
        return None;
    }
    let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
    let prefix = same(&mut old.bytes().zip(new.bytes()));
    let room = old.len().min(new.len()) - prefix;
    let suffix = same(&mut old.bytes().rev().zip(new.bytes().rev()).take(room));
    // An insertion has an empty old range, and belongs to the part at its place.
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
            return Some((*first_part..last_part + 1, old_bytes, new_bytes));
        }
    }
}

/// The surroundings of parts that render without the rest of the document.
struct Alone<'a> {
    lead: Option<&'a Part>,
    lead_text: &'a str,
    is_last: bool,
    syntax: Syntax,
}

impl Alone<'_> {
    fn full_text(&self, text: &str) -> String {
        let after = if self.is_last { "" } else { FENCE.0 };
        [self.lead_text, FENCE.0, text, after].concat()
    }

    /// Returns the HTML before the parts.
    fn html_before(&self) -> String {
        let lead = self.lead.map_or("", |lead| lead.html.as_str());
        [lead, FENCE.1, "\n"].concat()
    }

    /// Returns the parts of `text` from the conversion of its full text.
    /// `shift` is the number of code blocks that only the full document has
    /// before them.
    fn parts(&self, mut converted: Converted, text: &str, shift: u64) -> Option<Vec<Part>> {
        if shift > 0 {
            let before = self.html_before();
            let own = converted.html.strip_prefix(&before)?;
            converted.html = before + &shift_code_numbers(own, shift);
        }
        let text = self.full_text(text);
        let rendered = converted.annotate(&text);
        if !rendered.found.is_in_step || rendered.found.footnotes.is_some() {
            return None;
        }
        let can_start = |text: &str, kind| self.syntax.can_start(text, kind);
        let mut parts = split(&rendered, &text, can_start)?;
        let is_fence = |part: Part| part.bytes == FENCE.0.len() && part.html.trim_end() == FENCE.1;
        if !self.is_last && !is_fence(parts.pop()?) {
            return None;
        }
        let own = parts.iter().position(|part| part.is_section)? + 1;
        let mut before = parts.drain(..own);
        if before.len() != 1 + usize::from(self.lead.is_some())
            || !is_fence(before.next_back()?)
            || before.next().as_ref() != self.lead
        {
            return None;
        }
        drop(before);
        parts.iter().all(|part| part.is_section).then_some(parts)
    }
}

/// Finds the numbers in `id="cb7"`, `id="cb7-1"` and `href="#cb7-1"`. The HTML
/// writer numbers the code blocks of the document.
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

/// Returns the pieces of HTML that other parts can name or count.
fn landmarks(html: &str) -> Vec<&str> {
    const TITLES: [&str; 8] = ["h1", "h2", "h3", "h4", "h5", "h6", "caption", "figcaption"];
    const OBJECTS: [&str; 8] = [
        "figure", "img", "pre", "script", "section", "style", "svg", "table",
    ];
    html.match_indices('<')
        .filter_map(|(at, _)| {
            let rest = html.get(at..)?;
            let tag = rest.get(..=find_tag_end(rest)?)?;
            let name = tag.get(1..)?.split([' ', '>', '\n']).next()?;
            if TITLES.contains(&name) {
                return rest.get(..rest.find(&weavon_ast::join_text!("</", name, ">"))?);
            }
            let id = tag.split_once(" id=\"").map(|(_, id)| id);
            let is_code_line = id.is_some_and(|id| id.starts_with("cb") && id.contains('-'));
            (OBJECTS.contains(&name) || (id.is_some() && !is_code_line)).then_some(tag)
        })
        .collect()
}

/// Returns each text in square brackets. A link definition or a heading in
/// another part can make a link of it.
fn bracketed(html: &str) -> Vec<&str> {
    html.split('[')
        .skip(1)
        .map(|text| text.split(']').next().unwrap_or(text))
        .collect()
}

impl Syntax {
    fn parse(from: &str) -> Option<Self> {
        // Extensions such as `x_crossref` number things across the document.
        match FormatId::from_name(from)? {
            FormatId::Markdown | FormatId::Gfm | FormatId::Commonmark | FormatId::CommonmarkX => {
                Some(Self::Markdown)
            }
            FormatId::Typst => Some(Self::Typst),
            FormatId::Latex => Some(Self::Latex),
            _ => None,
        }
    }

    /// Whether a block at the start of `text` begins in the same way after
    /// any other complete block.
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

    /// Returns the words that can have an effect outside of `text`, in order.
    /// Returns `None` when any word of `text` can have one.
    fn fixed_words(self, text: &str) -> Option<Vec<&str>> {
        const DEFINITIONS: [&str; 26] = [
            "]:",
            "\"cb",
            "#cb",
            "#import",
            "#include",
            "#let",
            "#set",
            "#show",
            "\\DeclareMathOperator",
            "\\DeclarePairedDelimiter",
            "\\addtocounter",
            "\\bibliography",
            "\\catcode",
            "\\def",
            "\\edef",
            "\\gdef",
            "\\graphicspath",
            "\\include",
            "\\input",
            "\\let",
            "\\new",
            "\\provide",
            "\\refstepcounter",
            "\\renew",
            "\\setcounter",
            "\\xdef",
        ];
        if DEFINITIONS.iter().any(|name| text.contains(name)) {
            return None;
        }
        if self != Self::Markdown && !self.is_closed(text) {
            return None;
        }
        // A comment and raw HTML give a meaning to plain characters.
        let is_strict = match self {
            Self::Markdown => text.contains('<'),
            Self::Typst => text.contains("//") || text.contains("/*") || text.contains("*/"),
            Self::Latex => text.contains('%'),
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
        let command = |rest: &str| {
            let len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
            rest.at(..len).to_owned()
        };
        let commands = || word.split('\\').skip(1).map(command);
        match self {
            Self::Markdown => {
                ["<", "@", "```", "~~~", ":::", "$$", "[^", "^[", "{{", "{="]
                    .iter()
                    .any(|mark| word.contains(mark))
                    || commands().any(|name| !name.is_empty())
            }
            Self::Typst => ["<", "@", "#", "```", "\\"]
                .iter()
                .any(|mark| word.contains(mark)),
            Self::Latex => commands().any(|name| !LATEX_STYLES.contains(&name.as_str())),
        }
    }

    /// Whether each bracket and each math or code delimiter has its pair.
    fn is_closed(self, text: &str) -> bool {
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
