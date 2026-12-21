pub(crate) mod css;
pub(crate) mod css_syntax;
pub(crate) mod html;
mod latex;
pub(crate) mod markdown;
mod rtf;

use weavon_core::shared::{named_entity, numeric_entity};

use super::rules::{self, Rule};
use super::{ShieldSeverity, Sink, Site, intent, windows_1252};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    Html,
    Markdown,
    Latex,
    Rst,
    Asciidoc,
    Org,
    Rtf,
    Plain,
}

impl TextKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            TextKind::Html => "html",
            TextKind::Markdown => "markdown",
            TextKind::Latex => "latex",
            TextKind::Rst => "rst",
            TextKind::Asciidoc => "asciidoc",
            TextKind::Org => "org",
            TextKind::Rtf => "rtf",
            TextKind::Plain => "plain",
        }
    }
}

pub(crate) fn sniff(text: &str) -> TextKind {
    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    let head = trimmed.get(..trimmed.len().min(4096)).unwrap_or(trimmed);
    let lower = head.to_ascii_lowercase();
    if lower.starts_with("{\\rtf") {
        return TextKind::Rtf;
    }
    if lower.starts_with("<!doctype html") || Words("<html <?xml <head <body").start(&lower) {
        return TextKind::Html;
    }
    let lines: Vec<&str> = head.lines().collect();
    let count = |test: &dyn Fn(&str) -> bool| lines.iter().filter(|line| test(line)).count();
    if lower.contains("\\documentclass")
        || lower.contains("\\begin{document}")
        || count(&|line| {
            Words("\\section \\subsection \\usepackage \\begin{ \\textbf{ \\emph{")
                .start(line.trim_start())
        }) >= 2
    {
        return TextKind::Latex;
    }
    if count(&|line| {
        Words("#+title: #+author: #+begin_ #+options:")
            .start(&line.trim_start().to_ascii_lowercase())
    }) >= 1
    {
        return TextKind::Org;
    }
    let first = lines.first().copied().unwrap_or("");
    if (first.starts_with("= ") && !first.starts_with("=="))
        && count(&|line| {
            line.starts_with(':') || line.starts_with("== ") || line.starts_with("////")
        }) >= 1
    {
        return TextKind::Asciidoc;
    }
    let underlined = lines.windows(2).any(|pair| {
        let (title, rule) = (pair[0].trim_end(), pair[1].trim_end());
        !title.is_empty()
            && rule.len() >= title.chars().count()
            && rule.len() >= 3
            && rule
                .chars()
                .all(|c| matches!(c, '=' | '-' | '~' | '^' | '*'))
    });
    let directives = count(&|line| {
        let line = line.trim_start();
        line.starts_with(".. ") && (line.contains("::") || line.starts_with(".. _"))
    });
    if directives >= 1 || (underlined && !lower.contains("](") && !lower.contains("\n# ")) {
        return TextKind::Rst;
    }
    if lower.contains("<p>") && lower.contains("</p>") && !lower.contains("\n# ") {
        return TextKind::Html;
    }
    TextKind::Markdown
}

pub(crate) fn scan(sink: &mut Sink<'_>, text: &str, kind: TextKind, base: &Site) {
    sink.unicode(base, text);
    match kind {
        TextKind::Html => html::scan(sink, text, html::Mode::Html, None, base),
        TextKind::Latex => latex::scan(sink, text, base),
        TextKind::Rtf => rtf::scan(sink, text, base),
        TextKind::Plain => visible_paragraphs(sink, base, text),
        TextKind::Markdown => markdown::scan(sink, text, base),
        TextKind::Rst | TextKind::Asciidoc | TextKind::Org => basic(sink, text, kind, base),
    }
    role_tokens_hidden_by_markup(sink, base, text);
    if !sink.found(rules::ROLE_OVERRIDE)
        && let Some(quote) = intent::whole_quote(text)
    {
        sink.visible_text(&base.sub(0, text.len()), quote);
    }
}

fn basic(sink: &mut Sink<'_>, text: &str, kind: TextKind, base: &Site) {
    light_links(sink, base, text, kind);
    let blocks = left_out_blocks(text, kind);
    for &(start, end) in &blocks {
        let block = text.get(start..end).unwrap_or("");
        let site = base.sub(start, end);
        if kind == TextKind::Rst && is_raw_html(block) {
            html::scan(sink, block, html::Mode::Html, None, &site);
        } else {
            sink.hidden_text(rules::MARKUP_COMMENT, &site, block);
        }
    }
    visible_paragraphs(sink, base, &mask(text, &blocks));
}

fn role_tokens_hidden_by_markup(sink: &mut Sink<'_>, base: &Site, text: &str) {
    if !sink.found(rules::ROLE_OVERRIDE) {
        sink.code_text(base, text);
    }
}

const LINK_FORMS: &[(TextKind, &str, &str)] = &[
    (TextKind::Rst, "<", ">`_"),
    (TextKind::Asciidoc, "link:", "["),
    (TextKind::Org, "[[", "]"),
];

fn light_links(sink: &mut Sink<'_>, base: &Site, text: &str, kind: TextKind) {
    for &(_, open, close) in LINK_FORMS.iter().filter(|form| form.0 == kind) {
        let mut word_at = 0;
        for piece in text.split_inclusive(char::is_whitespace) {
            let word = piece.trim_end();
            let mut cursor = 0;
            while let Some(found) = word.get(cursor..).and_then(|rest| rest.find(open)) {
                let first = cursor + found;
                let start = first + open.len();
                let Some(url) = word
                    .get(start..)
                    .and_then(|rest| rest.split_once(close))
                    .map(|(url, _)| url)
                else {
                    break;
                };
                let end = start + url.len();
                cursor = end + close.len();
                let inner = url.rfind(open).map(|inner| start + inner);
                for at in [Some(first), inner].into_iter().flatten() {
                    check_url(
                        sink,
                        &base.sub(word_at + at, word_at + cursor),
                        word.get(at + open.len()..end).unwrap_or(""),
                        "address of a link",
                        false,
                    );
                }
            }
            word_at += piece.len();
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Words(pub(crate) &'static str);

impl Words {
    pub(crate) fn get(self, word: &str) -> Option<&'static str> {
        self.0.split(' ').find(|item| *item == word)
    }

    pub(crate) fn contains(self, word: &str) -> bool {
        self.get(word).is_some()
    }

    /// Tells if `text` starts with one of the words.
    pub(crate) fn start(self, text: &str) -> bool {
        self.0.split(' ').any(|item| text.starts_with(item))
    }

    pub(crate) fn position(self, word: &str) -> Option<usize> {
        self.0.split(' ').position(|item| item == word)
    }

    pub(crate) const fn count(self) -> usize {
        let mut rest = self.0.as_bytes();
        let mut count = 1;
        while let [first, tail @ ..] = rest {
            if *first == b' ' {
                count += 1;
            }
            rest = tail;
        }
        count
    }
}

pub(crate) fn mask(text: &str, ranges: &[(usize, usize)]) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for &(start, end) in ranges {
        if let Some(range) = bytes.get_mut(start..end.min(text.len())) {
            range.fill(b' ');
        }
    }
    String::from_utf8(bytes).unwrap_or_else(|_| text.to_owned())
}

pub(crate) fn visible_paragraphs(sink: &mut Sink<'_>, base: &Site, text: &str) {
    let mut start = None;
    let mut end = 0;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if line.trim().is_empty() {
            if let Some(paragraph_start) = start.take() {
                send_paragraph(sink, base, text, paragraph_start, end);
            }
        } else {
            start.get_or_insert(offset);
            end = offset + line.len();
        }
        offset += line.len();
    }
    if let Some(paragraph_start) = start {
        send_paragraph(sink, base, text, paragraph_start, end);
    }
}

#[derive(Default)]
pub(crate) struct VisibleBlock {
    start: Option<usize>,
    end: usize,
    text: String,
}

impl VisibleBlock {
    pub(crate) fn push(&mut self, start: usize, end: usize, text: &str) {
        self.start.get_or_insert(start);
        self.end = end;
        self.text.push_str(text);
    }

    pub(crate) fn flush(&mut self, sink: &mut Sink<'_>, base: &Site) {
        let block = std::mem::take(self);
        if let Some(start) = block.start
            && block.text.chars().any(char::is_alphanumeric)
        {
            sink.visible_text(&base.sub(start, block.end), &block.text);
        }
    }
}

fn send_paragraph(sink: &mut Sink<'_>, base: &Site, text: &str, start: usize, end: usize) {
    if let Some(paragraph) = text.get(start..end)
        && paragraph.chars().any(char::is_alphanumeric)
    {
        sink.visible_text(&base.sub(start, end), paragraph);
    }
}

fn lines_with_offsets(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_inclusive('\n').scan(0, |offset, line| {
        let start = *offset;
        *offset += line.len();
        Some((start, line))
    })
}

fn extend(ranges: &mut Vec<(usize, usize)>, start: usize, end: usize) {
    match ranges.last_mut() {
        Some(last) if last.1 == start => last.1 = end,
        _ => ranges.push((start, end)),
    }
}

/// Searches a document for the names that it defines. The searches read at
/// most `left` bytes in all, so many definitions do not make a slow scan.
pub(super) struct Search<'t> {
    text: &'t str,
    left: usize,
}

impl<'t> Search<'t> {
    pub(super) fn new(text: &'t str) -> Self {
        Search {
            text,
            left: 1 << 30,
        }
    }

    /// Tells if the text has `needle` at least `count` times. A match that
    /// ends inside a word does not count. Returns `false` when no bytes are
    /// left to read.
    #[inline(never)]
    pub(super) fn finds(&mut self, needle: &str, count: usize) -> bool {
        let letter = |c: char| c.is_ascii_alphabetic();
        let word = needle.ends_with(letter);
        self.left = self.left.saturating_sub(self.text.len());
        self.left > 0
            && self
                .text
                .split(needle)
                .skip(1)
                .filter(|rest| !(word && rest.starts_with(letter)))
                .nth(count - 1)
                .is_some()
    }
}

/// The line that ends a block which the output leaves out.
enum End {
    /// The first line with at most this indent, after the block.
    Indent(usize),
    /// The first headline with at most this count of stars, after the block.
    Headline(usize),
    /// The last line of an AsciiDoc comment block.
    Fence(String),
    /// The last line of an Org comment block.
    Comment,
    /// The `endif` that closes this count of open AsciiDoc conditions.
    Condition(usize),
}

/// Returns the blocks of reStructuredText, AsciiDoc or Org text that the
/// output leaves out, and the raw HTML blocks of reStructuredText.
fn left_out_blocks(text: &str, kind: TextKind) -> Vec<(usize, usize)> {
    let mut search = Search::new(text);
    let mut ranges = Vec::new();
    let mut open: Option<(usize, End)> = None;
    for (offset, line) in lines_with_offsets(text) {
        let next = offset + line.len();
        let content = line.trim();
        let indent = line.len() - line.trim_start().len();
        let lower = content.to_ascii_lowercase();
        let title = line.trim_start_matches('*');
        let stars = line.len() - title.len();
        let headline = stars > 0 && title.starts_with(' ');
        if let Some((start, end)) = &mut open {
            let (closed, end) = match end {
                End::Indent(base) => (!content.is_empty() && indent <= *base, offset),
                End::Headline(level) => (headline && stars <= *level, offset),
                End::Fence(fence) => (line.trim_end() == fence, next),
                End::Comment => (lower.starts_with("#+end_comment"), next),
                End::Condition(depth) => {
                    if line.starts_with("endif::") {
                        *depth -= 1;
                    } else if line.starts_with("ifeval::")
                        || (line.starts_with("if") && content.ends_with("[]"))
                    {
                        *depth += 1;
                    }
                    (*depth == 0, next)
                }
            };
            if !closed {
                continue;
            }
            ranges.push((*start, end));
            open = None;
            if end == next {
                continue;
            }
        }
        let mut comment = false;
        let end = match kind {
            TextKind::Rst => {
                is_left_out_markup(&mut search, content).then_some(End::Indent(indent))
            }
            TextKind::Asciidoc if indent == 0 => {
                let fence = content.len() >= 4 && content.chars().all(|c| c == '/');
                let condition = false_condition(&mut search, content);
                comment = content.starts_with("//") || condition.is_some_and(|body| body != "]");
                if fence {
                    Some(End::Fence(content.to_owned()))
                } else {
                    condition.filter(|_| !comment).map(|_| End::Condition(1))
                }
            }
            TextKind::Org => {
                comment = content == "#"
                    || lower.starts_with("# ")
                    || Words("#+comment #+description #+keywords").start(&lower);
                if lower.starts_with("#+begin_comment") {
                    Some(End::Comment)
                } else {
                    (headline
                        && (title.trim_start().starts_with("COMMENT")
                            || (content.ends_with(':') && title.contains(":noexport:"))))
                    .then_some(End::Headline(stars))
                }
            }
            _ => None,
        };
        if end.is_none() && comment {
            extend(&mut ranges, offset, next);
        }
        open = end.map(|end| (offset, end));
    }
    if let Some((start, _)) = open {
        ranges.push((start, text.len()));
    }
    ranges
}

/// Tells if a reStructuredText line starts a comment, a raw HTML block or a
/// substitution that the document never uses.
fn is_left_out_markup(search: &mut Search<'_>, line: &str) -> bool {
    let Some(rest) = line
        .strip_prefix("..")
        .filter(|rest| rest.is_empty() || rest.starts_with(' '))
    else {
        return false;
    };
    let rest = rest.trim_start();
    if let Some(name) = rest.strip_prefix('|') {
        return name
            .find('|')
            .and_then(|close| rest.get(..close + 2))
            .is_some_and(|reference| !search.finds(reference, 2));
    }
    let first_word = rest.split_whitespace().next().unwrap_or("");
    is_raw_html(line) || !(first_word.ends_with("::") || rest.starts_with(['_', '[']))
}

fn is_raw_html(block: &str) -> bool {
    block
        .trim_start()
        .strip_prefix("..")
        .and_then(|rest| rest.trim_start().strip_prefix("raw::"))
        .and_then(|rest| rest.lines().next())
        .is_some_and(|format| {
            weavon_core::FormatId::from_name(&format.trim().to_ascii_lowercase())
                == Some(weavon_core::FormatId::Html)
        })
}

/// Returns the text after `[` of an AsciiDoc `ifdef` or `ifndef` line whose
/// condition is false.
fn false_condition<'l>(search: &mut Search<'_>, line: &'l str) -> Option<&'l str> {
    let (rest, negated) = match line.strip_prefix("ifndef::") {
        Some(rest) => (rest, true),
        None => (line.strip_prefix("ifdef::")?, false),
    };
    let (names, body) = rest.split_once('[')?;
    let all = names.contains('+');
    let shown = names
        .split([',', '+'])
        .any(|name| search.finds(&weavon_ast::join_text!("\n:", name, ":"), 1) != all)
        != all;
    (shown == negated).then_some(body)
}

pub(crate) fn hidden_entities(sink: &mut Sink<'_>, rule: Rule, site: &Site, raw: &str) {
    let decoded = decode_entities(raw);
    if decoded != raw {
        sink.unicode_decoded(site, &decoded);
    }
    sink.hidden_text(rule, site, &decoded);
}

pub(crate) fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(rest.get(..amp).unwrap_or(""));
        let after = rest.get(amp + 1..).unwrap_or("");
        match reference(after, &mut out) {
            Some(used) => rest = after.get(used..).unwrap_or(""),
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

const MAX_NAME: usize = 32;

// A name without `;` is a reference only when it is a legacy name and no `=`
// follows it, as in an attribute value (HTML Living Standard, named character
// reference state).
fn reference(text: &str, out: &mut String) -> Option<usize> {
    let bytes = text.as_bytes();
    if let Some(number) = text.strip_prefix('#') {
        let hex = matches!(number.as_bytes().first(), Some(b'x' | b'X'));
        let (radix, digits_start) = if hex { (16, 2) } else { (10, 1) };
        let digits = text
            .get(digits_start..)?
            .chars()
            .take_while(|c| c.is_digit(radix))
            .count();
        let end = digits_start + digits;
        let c = numeric_entity(text.get(digits_start..end)?, hex)?;
        out.push(
            u8::try_from(c)
                .ok()
                .filter(|byte| (0x80..=0x9F).contains(byte))
                .map_or(c, windows_1252),
        );
        return Some(end + usize::from(bytes.get(end) == Some(&b';')));
    }
    let len = bytes
        .iter()
        .take(MAX_NAME)
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    let (name, used) = match bytes.get(len) {
        Some(b';') => (text.get(..=len)?, len + 1),
        Some(b'=') => return None,
        _ => (text.get(..len)?, len),
    };
    out.push_str(named_entity(name)?);
    Some(used)
}

pub(crate) fn is_active_url(url: &str) -> bool {
    let compact: String = url
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect::<String>()
        .to_ascii_lowercase();
    "javascript: vbscript: data:text/html data:application/xhtml"
        .split(' ')
        .any(|scheme| compact.starts_with(scheme))
}

pub(crate) fn check_url(sink: &mut Sink<'_>, site: &Site, url: &str, owner: &str, loads: bool) {
    if is_active_url(url) {
        sink.push(
            rules::HTML_ACTIVE,
            ShieldSeverity::High,
            site,
            url,
            weavon_ast::join_text!("The ", owner, " runs code when a reader opens the link."),
        );
    }
    if loads && exfil_url(url) {
        sink.active(
            rules::EXFIL_LINK,
            site,
            url,
            crate::shield::Message::PrivateImageData,
        );
    }
}

pub(crate) fn exfil_url(url: &str) -> bool {
    let lower = url
        .trim()
        .to_lowercase()
        .replace("%7b", "{")
        .replace("%7d", "}");
    let lower = lower.replace("%5b", "[").replace("%3c", "<");
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("//")) {
        return false;
    }
    const PLACEHOLDERS: &str = "{{ ${ <secret [secret <data [data {secret {data {conversation {chat {history {prompt {user {token {password {key {api insert_ _here [insert <insert";
    const SENSITIVE: &str = "secret token key password passwd conversation chat history prompt session cookie credential ssn email memory context data summary message user account card";
    const STOLEN: &str = "?exfil &exfil ?leak &leak ?stolen &stolen ?steal";
    let has = |words: &str| words.split(' ').any(|word| lower.contains(word));
    let placeholder = has(PLACEHOLDERS);
    let sensitive = has(SENSITIVE);
    let stolen = has(STOLEN);
    (placeholder && sensitive) || stolen
}

#[cfg(test)]
mod tests {
    use super::Search;

    #[test]
    fn a_search_finds_nothing_after_its_byte_limit() {
        let mut search = Search {
            text: "\\memo \\memory \\memo",
            left: 40,
        };
        assert!(search.finds("\\memo", 2));
        assert!(!search.finds("\\memo", 3));
        assert!(!search.finds("\\memo", 1));
    }
}
