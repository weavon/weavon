//! Internet messages (RFC 5322) with MIME bodies (RFC 2045 and RFC 2046),
//! and mbox files that hold one message after each `From ` line.

use crate::shield::tables::Message;
use std::borrow::Cow;

use weavon_ast::{SortCold as _, join_text, slicing::SliceExt as _};

use super::markup::{self, TextKind};
use super::rules;
use super::{DocumentKind, ShieldInput, Sink, Site, decode_lossy, detect, find, read, zip_span};

const SHOWN_HEADERS: &str = "from to cc subject date";
const MESSAGE_HEADERS: &str = "from received return-path mime-version message-id delivered-to";

fn contains(names: &str, name: &[u8]) -> bool {
    names
        .split(' ')
        .any(|known| name.eq_ignore_ascii_case(known.as_bytes()))
}

pub(crate) fn sniff(bytes: &[u8]) -> bool {
    let mut lines = bytes.split(|&byte| byte == b'\n').peekable();
    lines.next_if(|line| line.starts_with(b"From "));
    let mut known = false;
    for line in lines.take(64) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            return known;
        }
        if line.starts_with(b" ") || line.starts_with(b"\t") {
            continue;
        }
        let Some(colon) = line.iter().position(|&byte| byte == b':') else {
            return false;
        };
        let name = line.at(..colon);
        if name.is_empty() || !name.iter().all(u8::is_ascii_graphic) {
            return false;
        }
        known |= contains(MESSAGE_HEADERS, name);
    }
    known
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = bytes.get(at..).filter(|rest| !rest.is_empty())?;
        let start = at;
        let end = find(rest, b"\n").map_or(rest.len(), |line| line + 1);
        at += end;
        let line = rest.at(..end);
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        Some((start, line.strip_suffix(b"\r").unwrap_or(line)))
    })
}

pub(crate) fn scan(sink: &mut Sink<'_>, bytes: &[u8], offset: Option<usize>) {
    let mut reader = Reader { sink, parts: 0 };
    let mut message = |number: usize, start: usize, end: usize| {
        let place = Place {
            path: if number == 0 {
                "part 1".to_owned()
            } else {
                join_text!("message ", number, " part 1")
            },
            offset: offset.map(|base| base + start),
            hidden: false,
            depth: 0,
        };
        reader.entity(bytes.at(start..end), &place, false)
    };
    if !bytes.starts_with(b"From ") {
        message(0, 0, bytes.len());
        return;
    }
    let mut start = 0;
    let mut number = 0usize;
    for (at, line) in lines(bytes) {
        if line.starts_with(b"From ") {
            if number > 0 {
                message(number, start, at);
            }
            number += 1;
            start = at + line.len();
            while matches!(bytes.get(start), Some(b'\n' | b'\r')) {
                start += 1;
            }
        }
    }
    message(number, start, bytes.len());
}

struct Field {
    name: String,
    value: String,
}

struct Entity<'a> {
    fields: Vec<Field>,
    body: &'a [u8],
    body_at: usize,
}

impl Entity<'_> {
    fn field(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|field| field.name.eq_ignore_ascii_case(name))
            .map_or("", |field| &field.value)
    }

    fn content_types(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .fields
            .iter()
            .filter(|field| field.name.eq_ignore_ascii_case("content-type"))
            .map(|field| strip_header_comments(&field.value))
            .collect();
        if out.is_empty() {
            out.push(String::new());
        }
        out
    }

    fn decoded(&self) -> Option<Cow<'_, [u8]>> {
        let encoding = strip_header_comments(self.field("content-transfer-encoding"));
        let encoding = encoding.trim();
        if encoding.eq_ignore_ascii_case("base64") {
            let digits: String = std::str::from_utf8(self.body)
                .ok()?
                .split_ascii_whitespace()
                .collect();
            let data = digits.trim_end_matches('=');
            if !digits.len().is_multiple_of(4)
                || digits.len() - data.len() > 2
                || data.contains('=')
            {
                return None;
            }
            return super::intent::decode_base64(data).map(Cow::Owned);
        }
        if encoding.eq_ignore_ascii_case("quoted-printable") {
            return Some(Cow::Owned(quoted_printable(self.body)));
        }
        (encoding.is_empty() || contains("7bit 8bit binary", encoding.as_bytes()))
            .then_some(Cow::Borrowed(self.body))
    }
}

fn parse(bytes: &[u8]) -> Entity<'_> {
    let mut fields: Vec<Field> = Vec::new();
    let mut body_at = bytes.len();
    for (at, line) in lines(bytes) {
        if line.is_empty() {
            body_at = at + find(bytes.at(at..), b"\n").map_or(bytes.len() - at, |end| end + 1);
            break;
        }
        let text = decode_lossy(line);
        match (line.first(), fields.last_mut(), text.split_once(':')) {
            (Some(b' ' | b'\t'), Some(field), _) => {
                field.value.push(' ');
                field.value.push_str(text.trim());
            }
            (_, _, Some((name, value))) => fields.push(Field {
                name: name.trim().to_owned(),
                value: value.trim().to_owned(),
            }),
            (_, _, None) => {
                body_at = at;
                break;
            }
        }
    }
    for field in &mut fields {
        field.value = encoded_words(&field.value);
    }
    Entity {
        fields,
        body: bytes.at(body_at..),
        body_at,
    }
}

/// Strips RFC 2045 / RFC 5322 parenthesized comments outside quoted strings.
fn strip_header_comments(value: &str) -> String {
    if !value.contains('(') {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len());
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for c in value.chars() {
        if escaped {
            escaped = false;
            if depth == 0 {
                out.push(c);
            }
            continue;
        }
        if c == '\\' {
            escaped = true;
            if depth == 0 {
                out.push(c);
            }
            continue;
        }
        if depth == 0 && c == '"' {
            in_quotes = !in_quotes;
            out.push(c);
            continue;
        }
        if !in_quotes {
            if c == '(' {
                depth += 1;
                continue;
            }
            if c == ')' && depth > 0 {
                depth -= 1;
                out.push(' ');
                continue;
            }
        }
        if depth == 0 {
            out.push(c);
        }
    }
    out
}

/// Returns the media type in lowercase, `text/plain` when the header names
/// none (RFC 2045, section 5.2).
fn media_type_of(cleaned: &str) -> String {
    let kind = cleaned.split(';').next().unwrap_or("").trim();
    if let Some((main, sub)) = kind.split_once('/') {
        let main = main.trim().to_ascii_lowercase();
        let sub = sub.trim().to_ascii_lowercase();
        if !main.is_empty() && !sub.is_empty() {
            return join_text!(main, "/", sub);
        }
    }
    "text/plain".to_owned()
}

fn decode_charset(bytes: &[u8], charset: Option<&str>) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return decode_lossy(bytes);
    }
    match charset.map(|c| c.trim().to_ascii_lowercase()).as_deref() {
        Some("utf-16le" | "utf16le" | "ucs-2le") => super::decode_utf16(bytes, u16::from_le_bytes),
        Some("utf-16be" | "utf16be" | "utf-16" | "ucs-2be") => {
            super::decode_utf16(bytes, u16::from_be_bytes)
        }
        _ => decode_lossy(bytes),
    }
}

/// Returns the value of the parameter `name` of a header field such as
/// `Content-Type` (RFC 2045, section 5.1).
fn parameter<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    value.split(';').skip(1).find_map(|item| {
        let (key, value) = item.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().trim_matches('"'))
    })
}

/// Decodes the RFC 2047 encoded words of a header field. The white space
/// between two encoded words is not text.
fn encoded_words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    let mut after_word = false;
    while let Some(start) = rest.find("=?") {
        let mut fields = rest.at(start + 2..).splitn(4, '?');
        let parsed = match (fields.next(), fields.next(), fields.next(), fields.next()) {
            (Some(charset), Some(encoding), Some(text), Some(tail))
                if !charset.is_empty()
                    && !charset.contains(char::is_whitespace)
                    && !encoding.contains(char::is_whitespace)
                    && !text.contains(char::is_whitespace) =>
            {
                tail.strip_prefix('=').and_then(|tail| {
                    let bytes = match encoding.to_ascii_lowercase().as_str() {
                        "b" => super::intent::decode_base64(text),
                        "q" => Some(quoted_printable(text.replace('_', " ").as_bytes())),
                        _ => None,
                    }?;
                    Some((bytes, tail))
                })
            }
            _ => None,
        };
        let Some((bytes, tail)) = parsed else {
            out.push_str(rest.at(..start + 2));
            rest = rest.at(start + 2..);
            after_word = false;
            continue;
        };
        let gap = rest.at(..start);
        if !(after_word && gap.trim().is_empty()) {
            out.push_str(gap);
        }
        out.push_str(&decode_lossy(&bytes));
        rest = tail;
        after_word = true;
    }
    out.push_str(rest);
    out
}

/// Decodes quoted-printable text (RFC 2045, section 6.7).
fn quoted_printable(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        if byte != b'=' {
            out.push(byte);
            continue;
        }
        let rest = bytes.at(at..);
        let soft = rest
            .iter()
            .position(|&byte| byte != b' ' && byte != b'\t')
            .filter(|&gap| matches!(rest.get(gap), Some(b'\r' | b'\n')));
        if let Some(gap) = soft {
            at += gap
                + 1
                + usize::from(rest.copy_at(gap) == b'\r' && rest.get(gap + 1) == Some(&b'\n'));
        } else if let Some(value) = rest
            .get(..2)
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok())
        {
            out.push(value);
            at += 2;
        } else {
            out.push(byte);
        }
    }
    out
}

struct Place {
    path: String,
    /// The offset of the entity in the input, when its bytes are there.
    offset: Option<usize>,
    hidden: bool,
    depth: usize,
}

impl Place {
    fn child(&self, number: usize, offset: Option<usize>, hidden: bool) -> Place {
        Place {
            path: join_text!(self.path.as_str(), ".", number),
            offset,
            hidden: self.hidden || hidden,
            depth: self.depth + 1,
        }
    }
}

struct Reader<'s, 'o> {
    sink: &'s mut Sink<'o>,
    parts: usize,
}

impl Reader<'_, '_> {
    fn entity(&mut self, bytes: &[u8], place: &Place, compare: bool) -> Option<Vec<String>> {
        let site = Site {
            hidden_part: place.hidden.then_some(rules::MAIL_PART),
            ..Site::part(place.path.as_str())
        };
        self.parts += 1;
        let limits = &self.sink.options.limits;
        if place.depth > limits.max_nesting_depth.min(64) || self.parts > limits.max_archive_entries
        {
            self.sink
                .incomplete(&site, Message::MailLimit.text().to_owned());
            return None;
        }
        let entity = parse(bytes);
        for field in &entity.fields {
            let field_site = Site::part(join_text!(place.path.as_str(), " ", field.name.as_str()));
            if !place.hidden && contains(SHOWN_HEADERS, field.name.as_bytes()) {
                self.sink.visible(&field_site, &field.value);
            } else {
                self.sink
                    .hidden(rules::MAIL_HEADER, &field_site, &field.value);
            }
        }
        let offset = place.offset.map(|start| start + entity.body_at);
        let mut variants: Vec<(String, String)> = Vec::new();
        for header in entity.content_types() {
            let kind = media_type_of(&header);
            if !variants.iter().any(|(_, existing)| existing == &kind) {
                variants.push((header, kind));
            }
        }
        if variants.len() > 4 {
            self.sink.incomplete(
                &site,
                "The mail entity declares more Content-Type headers than the limit.".to_owned(),
            );
            variants.truncate(4);
        }
        let mut decoded_body: Option<Cow<'_, [u8]>> = None;
        let mut first_blocks: Option<Vec<String>> = None;
        for (header, kind) in variants {
            let (main, sub) = kind.split_once('/').unwrap_or((&kind, ""));
            if main == "multipart" {
                let boundary = parameter(&header, "boundary");
                if let Some(boundary) = boundary.filter(|value| !value.is_empty()) {
                    let blocks = self.multipart(entity.body, offset, boundary, sub, place, compare);
                    if first_blocks.is_none() {
                        first_blocks = blocks;
                    }
                    continue;
                }
                self.sink
                    .incomplete(&site, Message::NoBoundary.text().to_owned());
                continue;
            }
            if matches!(main, "image" | "audio" | "video" | "font") && kind != "image/svg+xml" {
                continue;
            }
            if decoded_body.is_none() {
                let size = entity.body.len() as u64;
                if size > self.sink.options.limits.max_resource_size
                    || size > self.sink.decoded_left
                {
                    self.sink
                        .incomplete(&site, Message::MailSize.text().to_owned());
                    return first_blocks;
                }
                self.sink.decoded_left -= size;
                let Some(body) = entity.decoded() else {
                    self.sink
                        .incomplete(&site, Message::MailEncoding.text().to_owned());
                    return first_blocks;
                };
                decoded_body = Some(body);
            }
            let body = decoded_body.as_deref().unwrap_or(&[]);
            let body_offset = offset.filter(|_| matches!(decoded_body, Some(Cow::Borrowed(_))));
            let blocks = match main {
                "message" if matches!(sub, "rfc822" | "global") => {
                    self.entity(body, &place.child(1, body_offset, false), compare)
                }
                "text" | "image" => {
                    let html = sub == TextKind::Html.name() || sub == "svg+xml";
                    let charset = parameter(&header, "charset");
                    let text = decode_charset(body, charset);
                    let mut text_site = site.clone();
                    if text.as_bytes() == body {
                        text_site.span = body_offset.map(|start| (start, start + text.len()));
                    }
                    let text_kind = if html {
                        TextKind::Html
                    } else {
                        TextKind::Plain
                    };
                    self.sink.mail_blocks = compare.then(Vec::new);
                    markup::scan(self.sink, &text, text_kind, &text_site);
                    self.sink.mail_blocks.take()
                }
                _ => {
                    for detected in detect(&ShieldInput::new(body), zip_span(body).as_ref()) {
                        if detected == DocumentKind::Mail {
                            self.entity(body, &place.child(1, body_offset, false), false);
                        } else {
                            read(self.sink, body, detected, &site, body_offset);
                        }
                    }
                    None
                }
            };
            if first_blocks.is_none() {
                first_blocks = blocks;
            }
        }
        first_blocks
    }

    fn multipart(
        &mut self,
        body: &[u8],
        offset: Option<usize>,
        boundary: &str,
        subtype: &str,
        place: &Place,
        compare: bool,
    ) -> Option<Vec<String>> {
        let delimiter = join_text!("--", boundary);
        let site = Site::part(place.path.as_str());
        let alternative = subtype == "alternative";
        let mut previous: Option<(String, Vec<String>)> = None;
        let mut start = 0;
        let mut number = 0usize;
        for (at, line) in lines(body) {
            let Some(rest) = line.trim_ascii_end().strip_prefix(delimiter.as_bytes()) else {
                continue;
            };
            if !rest.is_empty() && rest != b"--" {
                continue;
            }
            if number == 0 {
                self.sink
                    .hidden(rules::MAIL_PART, &site, &decode_lossy(body.at(..at)));
            } else {
                let child = place.child(
                    number,
                    offset.map(|base| base + start),
                    subtype == "related" && number > 1,
                );
                if let Some(text) = self.entity(body.at(start..at), &child, alternative || compare)
                {
                    if alternative {
                        if let Some((path, other)) = &previous {
                            self.difference(path, other, &text);
                            self.difference(&child.path, &text, other);
                        }
                        previous = Some((child.path, text));
                    } else if previous.is_none() {
                        previous = Some((child.path, text));
                    }
                }
            }
            let line_end = at + line.len();
            start = find(body.at(line_end..), b"\n").map_or(body.len(), |end| line_end + end + 1);
            if rest == b"--" && number > 0 {
                self.sink
                    .hidden(rules::MAIL_PART, &site, &decode_lossy(body.at(start..)));
                return previous.map(|(_, text)| text);
            }
            number += 1;
        }
        self.sink
            .incomplete(&site, Message::NoClosingBoundary.text().to_owned());
        None
    }

    fn difference(&mut self, path: &str, text: &[String], other: &[String]) {
        let mut shown: Vec<String> = other.iter().map(|block| words(block)).collect();
        shown.sort_cold();
        let mut different = String::new();
        for block in text {
            if shown.binary_search(&words(block)).is_err() {
                different.push_str(block);
                different.push('\n');
            }
        }
        if !different.is_empty() {
            self.sink
                .hidden_text(rules::MAIL_PART, &Site::part(path), &different);
        }
    }
}

fn words(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
