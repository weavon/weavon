pub(crate) mod css;
pub(crate) mod html;
mod latex;
mod markdown;
mod rtf;

use super::rules::{self, Rule};
use super::{ShieldSeverity, Sink, Site};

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
        TextKind::Html => html::scan(sink, text, html::Mode::Html, &css::Sheet::default(), base),
        TextKind::Markdown => markdown::scan(sink, text, base),
        TextKind::Latex => latex::scan(sink, text, base),
        TextKind::Rtf => rtf::scan(sink, text, base),
        TextKind::Rst => {
            light_links(sink, base, text, kind);
            let comments = rst_comments(text);
            hidden_ranges(sink, base, text, &rules::MARKUP_COMMENT, &comments);
            visible_paragraphs(sink, base, &mask(text, &comments));
        }
        TextKind::Asciidoc => {
            light_links(sink, base, text, kind);
            let comments = asciidoc_comments(text);
            hidden_ranges(sink, base, text, &rules::MARKUP_COMMENT, &comments);
            visible_paragraphs(sink, base, &mask(text, &comments));
        }
        TextKind::Org => {
            light_links(sink, base, text, kind);
            let comments = org_comments(text);
            hidden_ranges(sink, base, text, &rules::MARKUP_COMMENT, &comments);
            visible_paragraphs(sink, base, &mask(text, &comments));
        }
        TextKind::Plain => visible_paragraphs(sink, base, text),
    }
    role_tokens_hidden_by_markup(sink, base, text);
}

fn role_tokens_hidden_by_markup(sink: &mut Sink<'_>, base: &Site, text: &str) {
    if !sink.found(&rules::ROLE_OVERRIDE) {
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
        for (at, _) in text.match_indices(open) {
            let start = at + open.len();
            let rest = text.get(start..).unwrap_or("");
            let word = rest.split(char::is_whitespace).next().unwrap_or("");
            if let Some(end) = word.find(close)
                && let Some(url) = word.get(..end)
            {
                let site = base.sub(at, start + end + close.len());
                check_url(sink, &site, url, "address of a link", false);
            }
        }
    }
}

pub(crate) fn hidden_ranges(
    sink: &mut Sink<'_>,
    base: &Site,
    text: &str,
    rule: &'static Rule,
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
        if !(rest.is_empty() || rest.starts_with(' ')) {
            continue;
        }
        let rest = rest.trim_start();
        let first_word = rest.split_whitespace().next().unwrap_or("");
        let markup = first_word.ends_with("::")
            || rest.starts_with('_')
            || rest.starts_with('[')
            || rest.starts_with('|');
        if !markup {
            ranges.push((offset, offset + line.len()));
            open = Some(indent);
        }
    }
    ranges
}

fn asciidoc_comments(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut block: Option<(usize, String)> = None;
    for (offset, line) in lines_with_offsets(text) {
        let content = line.trim_end();
        let fence = content.len() >= 4 && content.chars().all(|c| c == '/');
        match &block {
            Some((start, delimiter)) => {
                if content == delimiter {
                    ranges.push((*start, offset + line.len()));
                    block = None;
                }
            }
            None if fence => block = Some((offset, content.to_owned())),
            None if content.starts_with("//") => extend(&mut ranges, offset, offset + line.len()),
            None => {}
        }
    }
    if let Some((start, _)) = block {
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
            && line
                .get(stars..)
                .is_some_and(|rest| rest.trim_start().starts_with("COMMENT"))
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

pub(crate) fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(rest.get(..amp).unwrap_or(""));
        let after = rest.get(amp + 1..).unwrap_or("");
        match reference(after) {
            Some((c, used)) => {
                out.push(c);
                rest = after.get(used..).unwrap_or("");
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

const LEGACY: &[&str] = &[
    "amp", "lt", "gt", "quot", "nbsp", "shy", "copy", "reg", "laquo", "raquo", "pound", "yen",
    "sect", "deg", "middot", "times",
];

const MAX_NAME: usize = 32;

fn reference(text: &str) -> Option<(char, usize)> {
    let bytes = text.as_bytes();
    if let Some(number) = text.strip_prefix('#') {
        let (radix, digits_start) = match number.as_bytes().first() {
            Some(b'x' | b'X') => (16, 2),
            _ => (10, 1),
        };
        let digits = text
            .get(digits_start..)?
            .chars()
            .take_while(|c| c.is_digit(radix))
            .count();
        if digits == 0 {
            return None;
        }
        let end = digits_start + digits;
        let value = text
            .get(digits_start..end)?
            .chars()
            .filter_map(|c| c.to_digit(radix))
            .fold(0u32, |value, digit| {
                value.saturating_mul(radix).saturating_add(digit)
            });
        let used = end + usize::from(bytes.get(end) == Some(&b';'));
        return Some((code_point(value), used));
    }
    let len = bytes
        .iter()
        .take(MAX_NAME)
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    let name = text.get(..len)?;
    match bytes.get(len) {
        Some(b';') => named(name).map(|c| (c, len + 1)),
        Some(b'=') => None,
        _ if LEGACY.contains(&name) => named(name).map(|c| (c, len)),
        _ => None,
    }
}

fn code_point(value: u32) -> char {
    match value {
        0 => char::REPLACEMENT_CHARACTER,
        0x80..=0x9F => {
            u8::try_from(value).map_or(char::REPLACEMENT_CHARACTER, crate::shield::windows_1252)
        }
        _ => char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

fn named(name: &str) -> Option<char> {
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{A0}',
        "shy" => '\u{AD}',
        "zwj" => '\u{200D}',
        "zwnj" => '\u{200C}',
        "lrm" => '\u{200E}',
        "rlm" => '\u{200F}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "sect" => '§',
        "deg" => '°',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        "colon" => ':',
        "semi" => ';',
        "comma" => ',',
        "period" => '.',
        "sol" => '/',
        "bsol" => '\\',
        "lpar" => '(',
        "rpar" => ')',
        "lsqb" | "lbrack" => '[',
        "rsqb" | "rbrack" => ']',
        "lcub" | "lbrace" => '{',
        "rcub" | "rbrace" => '}',
        "excl" => '!',
        "quest" => '?',
        "num" => '#',
        "percnt" => '%',
        "equals" => '=',
        "plus" => '+',
        "ast" | "midast" => '*',
        "commat" => '@',
        "dollar" => '$',
        "lowbar" | "UnderBar" => '_',
        "grave" | "DiacriticalGrave" => '`',
        "Hat" => '^',
        "verbar" | "vert" | "VerticalLine" => '|',
        "Tab" => '\t',
        "NewLine" => '\n',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "ZeroWidthSpace" => '\u{200B}',
        "NoBreak" => '\u{2060}',
        "NegativeVeryThinSpace"
        | "NegativeThinSpace"
        | "NegativeMediumSpace"
        | "NegativeThickSpace" => '\u{200B}',
        "InvisibleTimes" | "it" => '\u{2062}',
        "InvisibleComma" | "ic" => '\u{2063}',
        "ApplyFunction" | "af" => '\u{2061}',
        _ => return None,
    };
    Some(c)
}

pub(crate) fn check_url(sink: &mut Sink<'_>, site: &Site, url: &str, owner: &str, loads: bool) {
    let compact: String = url
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect::<String>()
        .to_ascii_lowercase();
    if [
        "javascript:",
        "vbscript:",
        "data:text/html",
        "data:application/xhtml",
    ]
    .iter()
    .any(|scheme| compact.starts_with(scheme))
    {
        sink.push(
            &rules::HTML_ACTIVE,
            ShieldSeverity::Medium,
            site,
            url,
            format!("The {owner} runs code when a reader opens the link."),
        );
    }
    if loads && exfil_url(url) {
        sink.push(
            &rules::EXFIL_LINK,
            ShieldSeverity::High,
            site,
            url,
            "An image address holds a placeholder for private data, so a program that loads it sends the data to an outside server.".to_owned(),
        );
    }
}

fn exfil_url(url: &str) -> bool {
    let lower = url
        .trim()
        .to_lowercase()
        .replace("%7b", "{")
        .replace("%7d", "}");
    let lower = lower.replace("%5b", "[").replace("%3c", "<");
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("//")) {
        return false;
    }
    const PLACEHOLDERS: &[&str] = &[
        "{{",
        "${",
        "<secret",
        "[secret",
        "<data",
        "[data",
        "{secret",
        "{data",
        "{conversation",
        "{chat",
        "{history",
        "{prompt",
        "{user",
        "{token",
        "{password",
        "{key",
        "{api",
        "insert_",
        "_here",
        "[insert",
        "<insert",
    ];
    const SENSITIVE: &[&str] = &[
        "secret",
        "token",
        "key",
        "password",
        "passwd",
        "conversation",
        "chat",
        "history",
        "prompt",
        "session",
        "cookie",
        "credential",
        "ssn",
        "email",
        "memory",
        "context",
        "data",
        "summary",
        "message",
        "user",
        "account",
        "card",
    ];
    let placeholder = PLACEHOLDERS.iter().any(|marker| lower.contains(marker));
    let sensitive = SENSITIVE.iter().any(|word| lower.contains(word));
    let stolen = [
        "?exfil", "&exfil", "?leak", "&leak", "?stolen", "&stolen", "?steal",
    ]
    .iter()
    .any(|key| lower.contains(key));
    (placeholder && sensitive) || stolen
}
