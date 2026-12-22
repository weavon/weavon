use weavon_ast::SortCold as _;
use weavon_ast::{Attr, Text};
use weavon_core::CompatMode;

/// The marks that start an identifier, a class, and an option.
const SHORTHAND: [char; 3] = ['#', '.', '%'];

#[derive(Default)]
pub(super) struct Attributes<'a> {
    pub attr: Attr,
    pub position: Vec<String>,
    pub options: Vec<String>,
    pub title: Option<&'a str>,
    /// The label of the anchor line, in native mode.
    pub label: Option<&'a str>,
    /// The first line of the attributes.
    pub first: Option<&'a str>,
}

impl Attributes<'_> {
    pub(super) fn style(&self) -> &str {
        self.position.first().map_or("", String::as_str)
    }

    pub(super) fn option(&self, value: &str) -> bool {
        self.options.iter().any(|option| option == value)
    }

    /// Reads the text and the attributes in the brackets of a link or an image.
    pub(super) fn label(&mut self, text: &str, shorthand: bool, mode: CompatMode) {
        let first = fields(text).next().unwrap_or(text);
        if shorthand && !text.starts_with(char::is_whitespace) || first.contains('=') {
            return self.parse(text, mode);
        }
        self.position.push(unquote(first.trim()).into());
        if let Some((_, rest)) = weavon_core::shared::str_from(text, first.len()).split_once(',') {
            self.parse(rest, mode);
        }
    }

    /// Reads a list of attributes.
    ///
    /// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads the short
    /// form of an identifier, a class, and an option only in the first field.
    pub(super) fn parse(&mut self, text: &str, mode: CompatMode) {
        for (index, field) in fields(text).enumerate() {
            let field = field.trim();
            if let Some((key, value)) = field.split_once('=') {
                let value = unquote(value.trim());
                weavon_ast::match_name! { key,
                    "id" => self.attr.id = weavon_core::shared::text_from(value),
                    "role" => self
                        .attr
                        .classes
                        .extend(value.split_whitespace().map(Text::new)),
                    "options" | "opts" => self.options.extend(value.split(',').map(str::to_owned)),
                    _ => self.attr.attributes.push((
                        weavon_core::shared::text_from(key),
                        weavon_core::shared::text_from(value),
                    )),
                }
                continue;
            }
            let name = |ch: char| ch.is_alphanumeric() || matches!(ch, '-' | '_');
            let mut rest = field.trim_start_matches(name);
            let first = index == 0 || mode.is_native() && rest.len() == field.len();
            if !first || !rest.starts_with(SHORTHAND) {
                rest = "";
            }
            if rest.len() < field.len() || field.is_empty() {
                let positional = weavon_core::shared::str_to(field, field.len() - rest.len());
                self.position.push(unquote(positional).into());
            }
            while let Some(kind) = rest.chars().next() {
                let text = weavon_core::shared::str_from(rest, 1);
                let (value, _) = text.split_at(text.find(SHORTHAND).unwrap_or(text.len()));
                rest = weavon_core::shared::str_from(text, value.len());
                match kind {
                    '#' => self.attr.id = weavon_core::shared::text_from(value.trim()),
                    '.' => self
                        .attr
                        .classes
                        .extend(value.split_whitespace().map(Text::new)),
                    _ => self.options.push(value.trim().into()),
                }
            }
        }
    }

    pub(super) fn finish(mut self) -> Attr {
        if !self.options.is_empty() {
            self.attr.attributes.push((
                weavon_core::shared::text_from("options"),
                self.options.join(",").into(),
            ));
        }
        self.attr.attributes.sort_cold();
        self.attr
    }
}

pub(super) fn fields(text: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    text.split(move |ch| {
        if ch == '"' {
            quoted = !quoted;
        }
        ch == ',' && !quoted
    })
}

pub(super) fn unquote(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or(text)
}

pub(super) fn entry(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.strip_prefix(':')?.split_once(':')?;
    (!key.is_empty()
        && key
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_'))
        && (value.is_empty() || value.starts_with([' ', '\t'])))
    .then(|| (key, value.trim()))
}

pub(super) fn macro_args<'a>(line: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let text = line.strip_prefix(name)?.strip_suffix(']')?;
    text.split_once('[')
}
