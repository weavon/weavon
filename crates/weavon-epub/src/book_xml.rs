use std::collections::HashMap;

use weavon_archive::xml::{XmlBudget, XmlElement, XmlError, XmlOptions, XmlParseError, XmlPos};
use weavon_core::Context;
use weavon_core::shared::xml_scan::{
    Kind, Scanner, doctype_subset, dtd_markup_len, is_space, predefined_or_char_reference,
    split_name,
};

/// The XML limits of one book. The files that [`BookXml::parse`] and
/// [`BookXml::check_entities`] read share the bytes that their entities can add.
pub(crate) struct BookXml {
    limits: XmlBudget,
    entity_bytes_left: usize,
}

impl BookXml {
    pub(crate) fn new(context: &Context, max_depth: usize) -> Self {
        let mut limits = XmlBudget::for_document(context);
        limits.limits.max_depth = limits.limits.max_depth.min(max_depth);
        Self {
            limits,
            entity_bytes_left: usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX),
        }
    }

    pub(crate) fn parse(
        &mut self,
        text: &str,
        options: XmlOptions,
    ) -> Result<XmlElement, XmlParseError> {
        let mut limits = self.limits.clone();
        limits.limits.max_entity_bytes = self.max_entity_bytes();
        let parsed = limits.parse(text, options);
        let read = match &parsed {
            Err(XmlParseError::Xml(
                XmlError::Syntax { end, .. } | XmlError::UnknownEntity { end, .. },
            )) => {
                let end = text.char_indices().nth(end.offset);
                end.and_then(|(end, _)| text.get(..end)).unwrap_or(text)
            }
            _ => text,
        };
        let used = Entities::of(read).bytes;
        self.entity_bytes_left = self.entity_bytes_left.saturating_sub(used);
        Ok(parsed?.root)
    }

    /// Accepts a text that is not correct XML, as the HTML reader does.
    pub(crate) fn check_entities(&mut self, text: &str) -> Result<(), XmlParseError> {
        let used = Entities::of(text);
        if let Some(External {
            name,
            system_id,
            at,
        }) = used.first_external
        {
            let start = XmlPos::at(text, at);
            return Err(XmlParseError::ExternalEntity {
                start,
                end: start,
                name: name.into(),
                system_id: system_id.into(),
            });
        }
        if used.bytes > self.max_entity_bytes() {
            return Err(XmlError::EntityBudget.into());
        }
        self.entity_bytes_left -= used.bytes;
        Ok(())
    }

    fn max_entity_bytes(&self) -> usize {
        self.entity_bytes_left
            .min(self.limits.limits.max_entity_bytes)
    }
}

/// The parser stops at 64 levels in the content, and at 64 more in an
/// attribute there.
const MAX_LEVELS: usize = 2 * 64;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    Content,
    Attribute,
}

#[derive(Clone, Copy)]
enum Value<'a> {
    Internal(&'a str),
    External { system_id: &'a str },
}

struct External<'a> {
    name: String,
    system_id: &'a str,
    at: usize,
}

#[derive(Default)]
struct Entities<'a> {
    /// The parser counts these bytes too, but does not report them.
    bytes: usize,
    first_external: Option<External<'a>>,
    token_start: usize,
    values: HashMap<&'a str, Value<'a>>,
    parameters: HashMap<&'a str, Value<'a>>,
    sizes: HashMap<(&'a str, Place), usize>,
}

impl<'a> Entities<'a> {
    fn of(text: &'a str) -> Self {
        let mut entities = Self::default();
        if text.contains("<!ENTITY") {
            entities.bytes = entities.in_content(text, 0);
        }
        entities
    }

    fn in_content(&mut self, text: &'a str, level: usize) -> usize {
        let mut scanner = Scanner::new(text.as_bytes());
        let mut total = 0usize;
        loop {
            let start = scanner.position();
            if level == 0 {
                self.token_start = start;
            }
            let Ok(token) = scanner.read() else { break };
            let body = text.get(token.body).unwrap_or_default();
            total = total.saturating_add(match token.kind {
                Kind::Eof => break,
                Kind::Doctype => {
                    self.declare(text.get(start..).unwrap_or_default());
                    0
                }
                Kind::Reference => self.size(body, Place::Content, level),
                Kind::Start | Kind::Empty => self.in_attribute(body, level),
                _ => 0,
            });
        }
        total
    }

    fn in_attribute(&mut self, text: &'a str, level: usize) -> usize {
        text.split('&')
            .skip(1)
            .filter_map(|rest| rest.split_once(';'))
            .map(|(name, _)| self.size(name, Place::Attribute, level))
            .fold(0, usize::saturating_add)
    }

    fn size(&mut self, name: &'a str, place: Place, level: usize) -> usize {
        if let Some(size) = self.sizes.get(&(name, place)) {
            return *size;
        }
        let value = match self.values.get(name).copied() {
            Some(Value::Internal(value)) if level < MAX_LEVELS => value,
            Some(Value::External { system_id }) => {
                self.use_external(name.into(), system_id);
                return 0;
            }
            _ => return 0,
        };
        self.sizes.insert((name, place), value.len());
        let inner = match place {
            Place::Content => self.in_content(value, level + 1),
            Place::Attribute => self.in_attribute(value, level + 1),
        };
        let size = value.len().saturating_add(inner);
        self.sizes.insert((name, place), size);
        size
    }

    fn use_external(&mut self, name: String, system_id: &'a str) {
        let at = self.token_start;
        self.first_external.get_or_insert(External {
            name,
            system_id,
            at,
        });
    }

    fn declare(&mut self, doctype: &'a str) {
        let subset = doctype_subset(doctype.as_bytes()).and_then(|range| doctype.get(range));
        let mut rest = subset.unwrap_or_default();
        loop {
            let (between, markup) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
            self.use_parameters(between);
            let length = dtd_markup_len(markup.as_bytes());
            let Some((markup, next)) = length.and_then(|length| markup.split_at_checked(length))
            else {
                return;
            };
            rest = next;
            let Some(declaration) = markup
                .strip_prefix("<!ENTITY")
                .filter(|rest| rest.bytes().next().is_some_and(is_space))
                .map(str::trim_start)
            else {
                continue;
            };
            let (table, declaration) = match declaration.strip_prefix('%') {
                Some(parameter) => (&mut self.parameters, parameter.trim_start()),
                None => (&mut self.values, declaration),
            };
            let (name, value) = split_name(declaration);
            if let Some(value) = entity_value(value.trim_start())
                && predefined_or_char_reference(name).is_none()
            {
                table.entry(name).or_insert(value);
            }
        }
    }

    fn use_parameters(&mut self, text: &str) {
        for (name, _) in text
            .split('%')
            .skip(1)
            .filter_map(|rest| rest.split_once(';'))
        {
            if let Some(Value::External { system_id }) = self.parameters.get(name).copied() {
                self.use_external(weavon_data::concat2("%", name), system_id);
            }
        }
    }
}

fn entity_value(text: &str) -> Option<Value<'_>> {
    if let Some((value, _)) = split_quoted(text) {
        return Some(Value::Internal(value));
    }
    let system = match text.strip_prefix("PUBLIC") {
        Some(public) => split_quoted(after_space(public)?)?.1,
        None => text.strip_prefix("SYSTEM")?,
    };
    split_quoted(after_space(system)?).map(|(system_id, _)| Value::External { system_id })
}

fn split_quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    text.get(1..)?.split_once(quote)
}

fn after_space(text: &str) -> Option<&str> {
    let rest = text.trim_start_matches([' ', '\t', '\n', '\r']);
    (rest.len() < text.len()).then_some(rest)
}
