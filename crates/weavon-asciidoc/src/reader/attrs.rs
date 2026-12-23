use weavon_ast::Attr;
use weavon_ast::SortCold as _;
use weavon_core::CompatMode;

const SHORTHAND: [char; 3] = ['#', '.', '%'];

#[derive(Default)]
pub(super) struct Attributes<'a> {
    pub attr: Attr,
    pub position: Vec<String>,
    pub options: Vec<String>,
    pub title: Option<&'a str>,
    pub label: Option<&'a str>,
    pub first: Option<&'a str>,
}

impl Attributes<'_> {
    pub(super) fn style(&self) -> &str {
        self.position.first().map_or("", String::as_str)
    }

    pub(super) fn option(&self, value: &str) -> bool {
        self.options.iter().any(|option| option == value)
    }

    pub(super) fn label(&mut self, text: &str, shorthand: bool, mode: CompatMode) {
        let first = fields(text).first().copied().unwrap_or(text);
        if shorthand && !text.starts_with(char::is_whitespace) || first.contains('=') {
            return self.parse(text, mode);
        }
        self.position.push(unquote(first.trim()).into());
        if let Some((_, rest)) = weavon_core::shared::str_from(text, first.len()).split_once(',') {
            self.parse(rest, mode);
        }
    }

    /// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> reads the short
    /// form of an identifier, a class, and an option only in the first field.
    pub(super) fn parse(&mut self, text: &str, mode: CompatMode) {
        for (index, field) in fields(text).into_iter().enumerate() {
            let field = field.trim();
            if let Some((key, value)) = field.split_once('=') {
                let value = unquote(value.trim());
                weavon_ast::match_name! { key,
                    "id" => self.attr.id = weavon_core::shared::text_from(value),
                    "role" => self.add_classes(value),
                    "options" | "opts" => self.options.extend(value.split(',').map(str::to_owned)),
                    _ => set(&mut self.attr, key, value),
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
                    '.' => self.add_classes(value),
                    _ => self.options.push(value.trim().into()),
                }
            }
        }
    }

    pub(super) fn add_classes(&mut self, names: &str) {
        for name in names.split_whitespace() {
            self.attr.classes.push(weavon_core::shared::text_from(name));
        }
    }

    /// Takes the attributes with the options as one value.
    pub(super) fn finish(&mut self) -> Attr {
        let mut attr = std::mem::take(&mut self.attr);
        if !self.options.is_empty() {
            set(&mut attr, "options", &self.options.join(","));
            self.options.clear();
        }
        attr.attributes.sort_cold();
        attr
    }
}

pub(super) fn set(attr: &mut Attr, key: &str, value: &str) {
    attr.attributes.push((
        weavon_core::shared::text_from(key),
        weavon_core::shared::text_from(value),
    ));
}

pub(super) fn classed(name: &str) -> Attr {
    let mut attr = Attr::default();
    attr.classes.push(weavon_core::shared::text_from(name));
    attr
}

/// Splits a text at each comma that is not between quotation marks.
pub(super) fn fields(text: &str) -> Vec<&str> {
    let mut quoted = false;
    text.split(|ch| {
        if ch == '"' {
            quoted = !quoted;
        }
        ch == ',' && !quoted
    })
    .collect()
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
