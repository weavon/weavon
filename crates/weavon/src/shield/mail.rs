//! Internet messages (RFC 5322) with MIME bodies (RFC 2045 and RFC 2046),
//! and mbox files that hold one message after each `From ` line.

use std::borrow::Cow;

use super::markup::{self, TextKind};
use super::rules;
use super::{DocumentKind, ShieldInput, Sink, Site, decode_lossy, detect, find, read, zip_span};

const SHOWN_HEADERS: [&str; 5] = ["from", "to", "cc", "subject", "date"];

const MESSAGE_HEADERS: [&str; 6] = [
    "from",
    "received",
    "return-path",
    "mime-version",
    "message-id",
    "delivered-to",
];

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
        let name = &line[..colon];
        if name.is_empty() || !name.iter().all(u8::is_ascii_graphic) {
            return false;
        }
        known |= MESSAGE_HEADERS
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known.as_bytes()));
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
        let line = &rest[..end];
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
                format!("message {number} part 1")
            },
            offset: offset.map(|base| base + start),
            hidden: false,
            depth: 0,
        };
        reader.entity(&bytes[start..end], &place, false)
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

    /// Returns the media type in lowercase, `text/plain` when the entity
    /// names none (RFC 2045, section 5.2).
    fn media_type(&self) -> String {
        let value = self.field("content-type");
        let kind = value.split(';').next().unwrap_or("").trim();
        if kind.contains('/') {
            kind.to_ascii_lowercase()
        } else {
            "text/plain".to_owned()
        }
    }

    fn decoded(&self) -> Option<Cow<'_, [u8]>> {
        let encoding = self.field("content-transfer-encoding").trim();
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
        ["", "7bit", "8bit", "binary"]
            .iter()
            .any(|item| encoding.eq_ignore_ascii_case(item))
            .then_some(Cow::Borrowed(self.body))
    }
}

fn parse(bytes: &[u8]) -> Entity<'_> {
    let mut fields: Vec<Field> = Vec::new();
    let mut body_at = bytes.len();
    for (at, line) in lines(bytes) {
        if line.is_empty() {
            body_at = at + find(&bytes[at..], b"\n").map_or(bytes.len() - at, |end| end + 1);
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
        body: &bytes[body_at..],
        body_at,
    }
}

/// Returns the value of the parameter `name` of a header field such as
/// `Content-Type` (RFC 2045, section 5.1).
fn parameter(value: &str, name: &str) -> Option<String> {
    value.split(';').skip(1).find_map(|item| {
        let (key, value) = item.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().trim_matches('"').to_owned())
    })
}

/// Decodes the RFC 2047 encoded words of a header field. The white space
/// between two encoded words is not text.
fn encoded_words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    let mut after_word = false;
    while let Some(start) = rest.find("=?") {
        let decoded = rest[start + 2..].splitn(4, '?').collect::<Vec<_>>();
        let [_, encoding, text, tail] = decoded.as_slice() else {
            break;
        };
        let Some(tail) = tail.strip_prefix('=') else {
            break;
        };
        let bytes = match encoding.to_ascii_lowercase().as_str() {
            "b" => super::intent::decode_base64(text),
            "q" => Some(quoted_printable(text.replace('_', " ").as_bytes())),
            _ => None,
        };
        let Some(bytes) = bytes else {
            break;
        };
        let gap = &rest[..start];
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
        let rest = &bytes[at..];
        let soft = rest
            .iter()
            .position(|&byte| byte != b' ' && byte != b'\t')
            .filter(|&gap| matches!(rest.get(gap), Some(b'\r' | b'\n')));
        if let Some(gap) = soft {
            at += gap + 1 + usize::from(rest[gap] == b'\r' && rest.get(gap + 1) == Some(&b'\n'));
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
            path: format!("{}.{number}", self.path),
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
            self.sink.incomplete(
                &site,
                "The message exceeds the limit for the number or depth of mail parts.".to_owned(),
            );
            return None;
        }
        let entity = parse(bytes);
        for field in &entity.fields {
            let field_site = Site::part(format!("{} {}", place.path, field.name));
            if !place.hidden
                && SHOWN_HEADERS
                    .iter()
                    .any(|name| field.name.eq_ignore_ascii_case(name))
            {
                self.sink.visible(&field_site, &field.value);
            } else {
                self.sink
                    .hidden(rules::MAIL_HEADER, &field_site, &field.value);
            }
        }
        let kind = entity.media_type();
        let offset = place.offset.map(|start| start + entity.body_at);
        let (main, sub) = kind.split_once('/').unwrap_or((&kind, ""));
        if main == "multipart" {
            let boundary = parameter(entity.field("content-type"), "boundary");
            if let Some(boundary) = boundary.filter(|value| !value.is_empty()) {
                return self.multipart(entity.body, offset, &boundary, sub, place, compare);
            }
            self.sink
                .incomplete(&site, "The multipart message has no boundary.".to_owned());
            return None;
        }
        if matches!(main, "image" | "audio" | "video" | "font") && kind != "image/svg+xml" {
            return None;
        }
        let size = entity.body.len() as u64;
        if size > self.sink.options.limits.max_resource_size || size > self.sink.decoded_left {
            self.sink
                .incomplete(&site, "The mail part exceeds the size limit.".to_owned());
            return None;
        }
        self.sink.decoded_left -= size;
        let Some(body) = entity.decoded() else {
            self.sink
                .incomplete(&site, "The scan could not decode the mail part.".to_owned());
            return None;
        };
        let offset = offset.filter(|_| matches!(body, Cow::Borrowed(_)));
        match main {
            "message" if matches!(sub, "rfc822" | "global") => {
                self.entity(&body, &place.child(1, offset, false), compare)
            }
            "text" | "image" => {
                let html = sub == TextKind::Html.name() || sub == "svg+xml";
                let text = decode_lossy(&body);
                let mut site = site;
                if text.as_bytes() == body.as_ref() {
                    site.span = offset.map(|start| (start, start + text.len()));
                }
                let kind = if html {
                    TextKind::Html
                } else {
                    TextKind::Plain
                };
                self.sink.mail_blocks = compare.then(Vec::new);
                markup::scan(self.sink, &text, kind, &site);
                self.sink.mail_blocks.take()
            }
            _ => {
                for kind in detect(&ShieldInput::new(&body), zip_span(&body).is_some()) {
                    if kind == DocumentKind::Mail {
                        self.entity(&body, &place.child(1, offset, false), false);
                    } else {
                        read(self.sink, &body, kind, &site, offset);
                    }
                }
                None
            }
        }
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
        let delimiter = format!("--{boundary}");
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
                    .hidden(rules::MAIL_PART, &site, &decode_lossy(&body[..at]));
            } else {
                let child = place.child(
                    number,
                    offset.map(|base| base + start),
                    subtype == "related" && number > 1,
                );
                if let Some(text) = self.entity(&body[start..at], &child, alternative || compare) {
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
            start = find(&body[line_end..], b"\n").map_or(body.len(), |end| line_end + end + 1);
            if rest == b"--" && number > 0 {
                self.sink
                    .hidden(rules::MAIL_PART, &site, &decode_lossy(&body[start..]));
                return previous.map(|(_, text)| text);
            }
            number += 1;
        }
        self.sink
            .incomplete(&site, "The message has no closing boundary.".to_owned());
        None
    }

    fn difference(&mut self, path: &str, text: &[String], other: &[String]) {
        let mut shown: Vec<String> = other.iter().map(|block| words(block)).collect();
        shown.sort_unstable();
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
