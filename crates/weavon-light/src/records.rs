//! The content lines that iCalendar (RFC 5545) and vCard (RFC 6350) share,
//! and the document form of one record.

use std::borrow::Cow;

use weavon_ast::SortColdFn as _;
use weavon_ast::{Attr, Block, Inline, Pandoc, Target};
use weavon_core::shared::{IdentifierSet, auto_identifier, text_from, words_to_inlines};
use weavon_core::{Context, Extensions, Result, Source, Sources};

use crate::lines::Lines;

/// Declares the properties of a record in their output order. Each row gives
/// the name of a property, its label and the kind of its value.
macro_rules! record_fields {
    ($($name:literal $label:literal $kind:ident),+ $(,)?) => {
        const FIELD_NAMES: &str = concat!($($name, "\0", $label, "\0"),+);
        const FIELD_KINDS: &[Kind] = &[$(Kind::$kind),+];
    };
}
pub(crate) use record_fields;

/// Returns the position, the label and the kind of the property `name`.
pub(crate) fn field_of<K: Copy>(
    names: &'static str,
    kinds: &[K],
    name: &str,
) -> Option<(usize, &'static str, K)> {
    let mut parts = names.split('\0');
    kinds.iter().enumerate().find_map(|(order, &kind)| {
        let (known, label) = (parts.next()?, parts.next()?);
        known
            .eq_ignore_ascii_case(name)
            .then_some((order, label, kind))
    })
}

/// Reads the records of each source into one document.
pub(crate) fn read_all(
    sources: &Sources,
    context: &mut Context,
    read: fn(&Source, &mut Context, &mut IdentifierSet, &mut Pandoc) -> Result<()>,
) -> Result<Pandoc> {
    let mut doc = Pandoc::default();
    let mut ids = IdentifierSet::new();
    for source in &sources.0 {
        read(source, context, &mut ids, &mut doc)?;
    }
    Ok(doc)
}

/// Returns the next content line. A line that starts with a space or a tab
/// continues the line before it. In a quoted-printable value of vCard 2.1, a
/// `=` at the end of a line continues the value with the whole next line.
pub(crate) fn unfolded<'a>(
    lines: &mut Lines<'a>,
    context: &Context,
) -> Result<Option<Cow<'a, str>>> {
    context.check_deadline()?;
    let Some(first) = lines.next() else {
        return Ok(None);
    };
    let mut line = Cow::Borrowed(first);
    let mut part = first;
    let mut is_colon = unquoted(':');
    let mut is_quoted_printable = None;
    loop {
        if is_quoted_printable.is_none() && part.contains(&mut is_colon) {
            let parsed = ContentLine::parse(&line);
            is_quoted_printable = Some(parsed.is_some_and(|line| line.is_quoted_printable()));
        }
        let kept = part.trim_end_matches([' ', '\t']).strip_suffix('=');
        if is_quoted_printable == Some(true)
            && let Some(kept) = kept
            && let Some(more) = lines.next()
        {
            let length = line.len() - (part.len() - kept.len());
            line.to_mut().truncate(length);
            part = more;
        } else if let Some(more) = (lines.peek()).and_then(|next| next.strip_prefix([' ', '\t'])) {
            lines.next();
            part = more;
        } else {
            return Ok(Some(line));
        }
        context.check_deadline()?;
        line.to_mut().push_str(part);
    }
}

/// One `NAME;PARAMETER=VALUE:VALUE` line.
pub(crate) struct ContentLine<'a> {
    pub(crate) name: &'a str,
    parameters: &'a str,
    pub(crate) value: &'a str,
}

impl<'a> ContentLine<'a> {
    pub(crate) fn parse(line: &'a str) -> Option<Self> {
        let (head, value) = line.split_once(unquoted(':'))?;
        let (name, parameters) = head.split_once(';').unwrap_or((head, ""));
        // A vCard property can have a group, as in `item1.EMAIL`.
        let name = name.rsplit_once('.').map_or(name, |(_, name)| name);
        let is_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
        (!name.is_empty() && name.bytes().all(is_name)).then_some(ContentLine {
            name,
            parameters,
            value,
        })
    }

    pub(crate) fn is(&self, name: &str, value: &str) -> bool {
        self.name.eq_ignore_ascii_case(name) && self.value.trim().eq_ignore_ascii_case(value)
    }

    /// Returns each parameter with its value. A vCard 2.1 parameter can have
    /// no name, as in `TEL;HOME`.
    pub(crate) fn parameters(&self) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
        let mut rest = self.parameters;
        std::iter::from_fn(move || {
            if rest.is_empty() {
                return None;
            }
            let (parameter, after) = rest.split_once(unquoted(';')).unwrap_or((rest, ""));
            rest = after;
            Some(parameter.split_once('=').unwrap_or(("", parameter)))
        })
    }

    pub(crate) fn is_quoted_printable(&self) -> bool {
        self.parameters()
            .any(|(_, value)| value.eq_ignore_ascii_case("QUOTED-PRINTABLE"))
    }

    /// Returns the value of a parameter with the escapes of RFC 6868 decoded.
    pub(crate) fn parameter(&self, name: &str) -> Option<String> {
        let (_, value) = self
            .parameters()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))?;
        let value = value.replace('"', "");
        let mut out = String::with_capacity(value.len());
        let mut chars = value.chars();
        while let Some(c) = chars.next() {
            match (c, chars.as_str().chars().next()) {
                ('^', Some(escape @ ('n' | '^' | '\''))) => {
                    out.push(match escape {
                        'n' => '\n',
                        '\'' => '"',
                        _ => '^',
                    });
                    chars.next();
                }
                _ => out.push(c),
            }
        }
        Some(out)
    }
}

fn unquoted(separator: char) -> impl FnMut(char) -> bool {
    let mut is_quoted = false;
    move |c| {
        is_quoted ^= c == '"';
        !is_quoted && c == separator
    }
}

pub(crate) fn components(value: &str, separator: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut part = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == separator {
            out.push(std::mem::take(&mut part));
        } else if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => part.push('\n'),
                Some(escaped) => part.push(escaped),
                None => part.push('\\'),
            }
        } else {
            part.push(c);
        }
    }
    out.push(part);
    out
}

pub(crate) fn joined(value: &str, separator: char) -> String {
    let parts = components(value, separator);
    let parts: Vec<&str> = parts.iter().map(|part| part.trim()).collect();
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(", ")
}

pub(crate) fn unescape(value: &str) -> String {
    components(value, '\0').concat()
}

pub(crate) fn lines_to_inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if !out.is_empty() {
            out.push(Inline::LineBreak);
        }
        out.extend(words_to_inlines(line));
    }
    out
}

pub(crate) fn link(url: &str) -> Vec<Inline> {
    let url = url.trim();
    let is_web = url.split_once("://").is_some_and(|(scheme, _)| {
        matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
    });
    if !is_web || url.contains(char::is_whitespace) {
        return lines_to_inlines(url);
    }
    vec![Inline::link(
        Attr::default(),
        vec![Inline::Str(text_from(url))],
        Target::new(text_from(url), ""),
    )]
}

pub(crate) fn email_link(address: &str, name: &str) -> Vec<Inline> {
    let address = address.trim();
    let address = match address.split_at_checked(7) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("mailto:") => rest,
        _ => address,
    };
    let name = if name.trim().is_empty() {
        address
    } else {
        name
    };
    let text = words_to_inlines(name);
    if !address.contains('@') || address.contains(char::is_whitespace) {
        return text;
    }
    let url = weavon_data::concat2("mailto:", address);
    vec![Inline::link(Attr::default(), text, Target::new(url, ""))]
}

pub(crate) fn plain_words(text: &str) -> String {
    text.trim().to_lowercase().replace('-', " ")
}

#[derive(Default)]
pub(crate) struct Record {
    pub(crate) class: &'static str,
    pub(crate) fallback: &'static str,
    pub(crate) name: String,
    pub(crate) fields: Vec<Field>,
    pub(crate) text: String,
}

pub(crate) struct Field {
    pub(crate) order: usize,
    pub(crate) label: String,
    pub(crate) value: Vec<Inline>,
}

impl Record {
    pub(crate) fn into_blocks(mut self, ids: &mut IdentifierSet, out: &mut Vec<Block>) {
        let mut heading = lines_to_inlines(&self.name);
        if heading.is_empty() {
            heading = words_to_inlines(self.fallback);
        }
        let id = ids.unique(&auto_identifier(&heading, Extensions::default()));
        let attr = Attr::new(id, vec![self.class.into()], vec![]);
        out.push(Block::header(1, attr, heading));

        self.fields.retain(|field| !field.value.is_empty());
        self.fields.sort_cold_fn(|a, b| a.order.cmp(&b.order));
        let mut items: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = Vec::new();
        let mut last: Option<(usize, String)> = None;
        for Field {
            order,
            label,
            value,
        } in self.fields
        {
            let definition = vec![Block::Plain(value)];
            match items.last_mut() {
                Some((_, definitions))
                    if last
                        .as_ref()
                        .is_some_and(|last| last.0 == order && last.1 == label) =>
                {
                    definitions.push(definition);
                }
                _ => items.push((words_to_inlines(&label), vec![definition])),
            }
            last = Some((order, label));
        }
        if !items.is_empty() {
            out.push(Block::DefinitionList(items));
        }
        let mut paragraph = String::new();
        for line in self.text.lines().chain([""]) {
            if !line.trim().is_empty() {
                weavon_data::push2(&mut paragraph, line, "\n");
            } else if !paragraph.is_empty() {
                out.push(Block::Para(lines_to_inlines(&paragraph)));
                paragraph.clear();
            }
        }
    }
}
