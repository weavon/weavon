use std::collections::HashMap;

use weavon_archive::xml::{XmlBudget, XmlElement, XmlOptions, XmlParseError};
use weavon_core::Context;
use weavon_core::shared::xml_scan::{
    Kind, Scanner, doctype_subset, dtd_markup_len, is_space, predefined_or_char_reference,
    split_name,
};

/// The XML limits of one book. The files that [`BookXml::parse`] reads share
/// the bytes that their entities can add.
pub(crate) struct BookXml {
    pub limits: XmlBudget,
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
        let max_entity_bytes = &mut limits.limits.max_entity_bytes;
        *max_entity_bytes = self.entity_bytes_left.min(*max_entity_bytes);
        self.entity_bytes_left -= entity_bytes(text).min(*max_entity_bytes);
        Ok(limits.parse(text, options)?.root)
    }
}

/// The parser stops at 64 levels in the content and in an attribute.
const MAX_LEVELS: usize = 128;

/// Returns the bytes that the parser counts for the entities of `text`. The
/// parser does not report them.
fn entity_bytes(text: &str) -> usize {
    if text.contains("<!ENTITY") {
        Entities::default().in_content(text, 0)
    } else {
        0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    Content,
    Attribute,
}

#[derive(Default)]
struct Entities<'a> {
    values: HashMap<&'a str, &'a str>,
    sizes: HashMap<(&'a str, Place), usize>,
}

impl<'a> Entities<'a> {
    fn in_content(&mut self, text: &'a str, level: usize) -> usize {
        let mut scanner = Scanner::new(text.as_bytes());
        let mut total = 0usize;
        loop {
            let start = scanner.position();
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
        let value = self.values.get(name).copied();
        let Some(value) = value.filter(|_| level < MAX_LEVELS) else {
            return 0;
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

    fn declare(&mut self, doctype: &'a str) {
        let subset = doctype_subset(doctype.as_bytes()).and_then(|range| doctype.get(range));
        let mut rest = subset.unwrap_or_default();
        while let Some((markup, next)) = rest
            .find('<')
            .and_then(|at| rest.get(at..))
            .and_then(|rest| rest.split_at_checked(dtd_markup_len(rest.as_bytes())?))
        {
            rest = next;
            if let Some((name, value)) = internal_entity(markup)
                && predefined_or_char_reference(name).is_none()
            {
                self.values.entry(name).or_insert(value);
            }
        }
    }
}

fn internal_entity(markup: &str) -> Option<(&str, &str)> {
    let declaration = markup
        .strip_prefix("<!ENTITY")
        .filter(|rest| rest.bytes().next().is_some_and(is_space))?;
    let (name, rest) = split_name(declaration.trim_start());
    let rest = rest.trim_start();
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let (value, _) = rest.get(1..)?.split_once(quote)?;
    Some((name, value))
}
