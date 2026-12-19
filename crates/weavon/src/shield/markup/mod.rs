pub(crate) mod css;
mod css_syntax;
pub(crate) mod html;
mod latex;
pub(crate) mod markdown;
mod rtf;

use crate::shield::tables::Message;
use weavon_core::shared::{named_entity, numeric_entity};

use super::rules::{self, Rule};
use super::{ShieldSeverity, Sink, Site, windows_1252};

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
    if ["<!doctype html", "<html", "<?xml", "<head", "<body"]
        .iter()
        .any(|start| lower.starts_with(start))
    {
        return TextKind::Html;
    }
    let lines: Vec<&str> = head.lines().collect();
    let count = |test: &dyn Fn(&str) -> bool| lines.iter().filter(|line| test(line)).count();
    if lower.contains("\\documentclass")
        || lower.contains("\\begin{document}")
        || count(&|line| {
            let line = line.trim_start();
            [
                "\\section",
                "\\subsection",
                "\\usepackage",
                "\\begin{",
                "\\textbf{",
                "\\emph{",
            ]
            .iter()
            .any(|start| line.starts_with(start))
        }) >= 2
    {
        return TextKind::Latex;
    }
    if count(&|line| {
        let line = line.trim_start().to_ascii_lowercase();
        line.starts_with("#+title:")
            || line.starts_with("#+author:")
            || line.starts_with("#+begin_")
            || line.starts_with("#+options:")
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
}

fn basic(sink: &mut Sink<'_>, text: &str, kind: TextKind, base: &Site) {
    let comments = match kind {
        TextKind::Rst => rst_comments,
        TextKind::Asciidoc => asciidoc_comments,
        TextKind::Org => org_comments,
        TextKind::Markdown | TextKind::Plain | TextKind::Html | TextKind::Latex | TextKind::Rtf => {
            return visible_paragraphs(sink, base, text);
        }
    };
    light_links(sink, base, text, kind);
    let mut covered = comments(text);
    hidden_ranges(sink, base, text, rules::MARKUP_COMMENT, &covered);
    if kind == TextKind::Rst {
        for (start, end) in rst_raw_html(text) {
            let block = text.get(start..end).unwrap_or("");
            html::scan(sink, block, html::Mode::Html, None, &base.sub(start, end));
            covered.push((start, end));
        }
    }
    visible_paragraphs(sink, base, &mask(text, &covered));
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
        while word_at < text.len() {
            let tail = text.get(word_at..).unwrap_or("");
            let lead = tail
                .find(|c: char| !c.is_whitespace())
                .unwrap_or(tail.len());
            word_at += lead;
            if word_at >= text.len() {
                break;
            }
            let rest = text.get(word_at..).unwrap_or("");
            let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let word = rest.get(..len).unwrap_or("");
            let mut cursor = 0;
            while let Some(rel_open) = word.get(cursor..).and_then(|s| s.find(open)) {
                let open_pos = cursor + rel_open;
                let start = open_pos + open.len();
                let Some(rel_close) = word.get(start..).and_then(|s| s.find(close)) else {
                    break;
                };
                let end = start + rel_close;
                if let Some(url) = word.get(start..end) {
                    let close_end = word_at + end + close.len();
                    let site = base.sub(word_at + open_pos, close_end);
                    check_url(sink, &site, url, "address of a link", false);
                    if let Some(inner) = url.rfind(open) {
                        let inner_open = start + inner;
                        let inner_start = inner_open + open.len();
                        if let Some(inner_url) = word.get(inner_start..end) {
                            let site = base.sub(word_at + inner_open, close_end);
                            check_url(sink, &site, inner_url, "address of a link", false);
                        }
                    }
                }
                cursor = end + close.len();
            }
            word_at += len;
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

pub(crate) fn hidden_ranges(
    sink: &mut Sink<'_>,
    base: &Site,
    text: &str,
    rule: Rule,
    ranges: &[(usize, usize)],
) {
    for &(start, end) in ranges {
        if let Some(hidden) = text.get(start..end) {
            sink.hidden_text(rule, &base.sub(start, end), hidden);
        }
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

fn rst_comments(text: &str) -> Vec<(usize, usize)> {
    rst_blocks(text, |rest| {
        let first_word = rest.split_whitespace().next().unwrap_or("");
        let unused = rest
            .get(1..)
            .and_then(|name| name.find('|'))
            .and_then(|close| rest.get(..close + 2))
            .is_some_and(|reference| text.matches(reference).nth(1).is_none());
        let markup = first_word.ends_with("::")
            || rest.starts_with('_')
            || rest.starts_with('[')
            || rest.starts_with('|');
        !markup || (rest.starts_with('|') && unused)
    })
}

fn rst_raw_html(text: &str) -> Vec<(usize, usize)> {
    rst_blocks(text, |rest| {
        rest.strip_prefix("raw::").is_some_and(|format| {
            weavon_core::FormatId::from_name(&format.trim().to_ascii_lowercase())
                == Some(weavon_core::FormatId::Html)
        })
    })
}

/// Returns each explicit markup block, a line that starts with `..` and the
/// lines indented below it, whose text after `..` passes `selects`.
fn rst_blocks(text: &str, selects: impl Fn(&str) -> bool) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut open: Option<usize> = None;
    for (offset, line) in lines_with_offsets(text) {
        let indent = line.len() - line.trim_start().len();
        let content = line.trim();
        if let Some(base_indent) = open {
            if content.is_empty() || indent > base_indent {
                extend(&mut ranges, offset, offset + line.len());
                continue;
            }
            open = None;
        }
        let Some(rest) = content.strip_prefix("..") else {
            continue;
        };
        if (rest.is_empty() || rest.starts_with(' ')) && selects(rest.trim_start()) {
            ranges.push((offset, offset + line.len()));
            open = Some(indent);
        }
    }
    ranges
}

fn asciidoc_comments(text: &str) -> Vec<(usize, usize)> {
    let defined = |name: &str| {
        lines_with_offsets(text).any(|(_, line)| {
            line.strip_prefix(':')
                .and_then(|rest| rest.strip_prefix(name.trim()))
                .is_some_and(|rest| rest.starts_with(':'))
        })
    };
    let mut ranges = Vec::new();
    let mut block: Option<(usize, String)> = None;
    let mut skipped: Option<(usize, usize)> = None;
    for (offset, line) in lines_with_offsets(text) {
        let content = line.trim_end();
        let fence = content.len() >= 4 && content.chars().all(|c| c == '/');
        let condition = ["ifdef::", "ifndef::", "ifeval::"]
            .iter()
            .find_map(|&keyword| Some((keyword, content.strip_prefix(keyword)?)));
        if let Some((start, depth)) = &mut skipped {
            if condition.is_some_and(|(_, rest)| rest.ends_with("[]")) {
                *depth += 1;
            } else if content.starts_with("endif::") {
                *depth -= 1;
                if *depth == 0 {
                    ranges.push((*start, offset + line.len()));
                    skipped = None;
                }
            }
            continue;
        }
        match &block {
            Some((start, delimiter)) => {
                if content == delimiter {
                    ranges.push((*start, offset + line.len()));
                    block = None;
                }
            }
            None if fence => block = Some((offset, content.to_owned())),
            None if content.starts_with("//") => extend(&mut ranges, offset, offset + line.len()),
            None => {
                let Some((keyword, rest)) = condition else {
                    continue;
                };
                let Some((names, body)) = rest.split_once('[') else {
                    continue;
                };
                let shown = if names.contains('+') {
                    names.split('+').all(defined)
                } else {
                    names.split(',').any(defined)
                };
                if keyword == "ifeval::" || shown == (keyword == "ifdef::") {
                    continue;
                }
                if body == "]" {
                    skipped = Some((offset, 1));
                } else {
                    ranges.push((offset, offset + line.len()));
                }
            }
        }
    }
    if let Some(start) = block
        .map(|(start, _)| start)
        .or(skipped.map(|(start, _)| start))
    {
        ranges.push((start, text.len()));
    }
    ranges
}

fn org_comments(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut block_start: Option<usize> = None;
    let mut subtree: Option<(usize, usize)> = None;
    for (offset, line) in lines_with_offsets(text) {
        let content = line.trim();
        let lower = content.to_ascii_lowercase();
        let stars = line.chars().take_while(|&c| c == '*').count();
        let headline = stars > 0 && line.get(stars..).is_some_and(|rest| rest.starts_with(' '));
        if let Some((level, start)) = subtree {
            if headline && stars <= level {
                ranges.push((start, offset));
                subtree = None;
            } else {
                continue;
            }
        }
        if let Some(start) = block_start {
            if lower.starts_with("#+end_comment") {
                ranges.push((start, offset + line.len()));
                block_start = None;
            }
            continue;
        }
        if lower.starts_with("#+begin_comment") {
            block_start = Some(offset);
        } else if headline
            && line.get(stars..).is_some_and(|rest| {
                rest.trim_start().starts_with("COMMENT")
                    || rest
                        .split_whitespace()
                        .last()
                        .is_some_and(|tags| tags.starts_with(':') && tags.contains(":noexport:"))
            })
        {
            subtree = Some((stars, offset));
        } else if content == "#"
            || content.starts_with("# ")
            || ["#+comment", "#+description", "#+keywords"]
                .iter()
                .any(|keyword| lower.starts_with(keyword))
        {
            extend(&mut ranges, offset, offset + line.len());
        }
    }
    if let Some(start) = block_start {
        ranges.push((start, text.len()));
    }
    if let Some((_, start)) = subtree {
        ranges.push((start, text.len()));
    }
    ranges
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
        sink.push(
            rules::EXFIL_LINK,
            ShieldSeverity::High,
            site,
            url,
            Message::PrivateImageData.text().to_owned(),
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
