use std::collections::HashMap;
use weavon_archive::gather::Put as _;

use weavon_archive::xml::{XmlBudget, XmlElement, XmlError, XmlOptions, XmlParseError, XmlPos};
use weavon_core::shared::xml_scan::{
    Kind, Scanner, doctype_subset, predefined_or_char_reference, split_name,
};
use weavon_core::{Context, XmlMemory};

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
        let (doc, entity_bytes) = self.limits_now().parse_with_entity_bytes(text, options);
        self.charge(entity_bytes);
        Ok(doc?.root)
    }

    pub(crate) fn charge_chapter(&mut self, text: &str) -> Result<(), XmlParseError> {
        const ELEMENT_DOM_BYTES: u64 =
            2 * std::mem::size_of::<weavon_archive::xml::XmlNode>() as u64;
        let mut open_tags = 0u64;
        let mut prev_lt = false;
        for &byte in text.as_bytes() {
            if prev_lt && (byte.is_ascii_alphabetic() || byte == b'_') {
                open_tags += 1;
            }
            prev_lt = byte == b'<';
        }
        let estimated =
            (text.len() as u64).saturating_add(open_tags.saturating_mul(ELEMENT_DOM_BYTES));
        let limit = self.limits.limits.max_dom_bytes as u64;
        if self.limits.memory.used().saturating_add(estimated) > limit {
            return Err(XmlError::DomBudget.into());
        }
        self.limits.memory.add(estimated);
        Ok(())
    }

    /// Refuses a chapter that uses an external entity or too many bytes of
    /// entities. The XML parser decides, or a scan of the text when the
    /// parser cannot read the chapter, because the HTML reader still can.
    pub(crate) fn check_entities(&mut self, text: &str) -> Result<(), XmlParseError> {
        if !text.contains("<!ENTITY") {
            return Ok(());
        }
        let mut limits = self.limits_now();
        // The reader does not keep this tree.
        limits.memory = XmlMemory::default();
        let options = XmlOptions {
            html_entities: true,
            ..XmlOptions::default()
        };
        let (doc, mut entity_bytes) = limits.parse_with_entity_bytes(text, options);
        match doc {
            Ok(_) => {}
            Err(
                error @ (XmlParseError::ExternalEntity { .. }
                | XmlParseError::Xml(XmlError::EntityBudget)),
            ) => return Err(error),
            Err(_) => entity_bytes = entity_bytes.max(Declarations::of(text).scan_references()?),
        }
        if entity_bytes > limits.limits.max_entity_bytes {
            return Err(XmlError::EntityBudget.into());
        }
        self.charge(entity_bytes);
        Ok(())
    }

    fn limits_now(&self) -> XmlBudget {
        let mut limits = self.limits.clone();
        let max_entity_bytes = &mut limits.limits.max_entity_bytes;
        *max_entity_bytes = self.entity_bytes_left.min(*max_entity_bytes);
        limits
    }

    fn charge(&mut self, entity_bytes: usize) {
        self.entity_bytes_left = self.entity_bytes_left.saturating_sub(entity_bytes);
    }
}

#[derive(Clone, Copy)]
enum Value<'a> {
    Internal(&'a str),
    External { system_id: &'a str, at: usize },
}

/// The size of an entity with all entities in it.
#[derive(Clone, Copy, Default)]
struct Size {
    bytes: usize,
    levels: usize,
}

/// The entity declarations of a text, also outside its DTD. A name keeps all
/// of them, because HTML has no rule that selects one.
#[derive(Default)]
struct Declarations<'a> {
    text: &'a str,
    general: HashMap<&'a str, Vec<Value<'a>>>,
    parameters: HashMap<&'a str, Vec<Value<'a>>>,
}

impl<'a> Declarations<'a> {
    #[inline(never)]
    fn of(text: &'a str) -> Self {
        let mut declarations = Self {
            text,
            ..Self::default()
        };
        for (at, keyword) in text.match_indices("<!ENTITY") {
            let rest = text.get(at + keyword.len()..).and_then(after_space);
            let Some(rest) = rest else { continue };
            let (table, rest) = match rest.strip_prefix('%') {
                Some(rest) => (&mut declarations.parameters, trim_space(rest)),
                None => (&mut declarations.general, rest),
            };
            let (name, rest) = split_name(rest);
            if let Some(value) = entity_value(trim_space(rest), at) {
                table.entry(name).or_default().put(value);
            }
        }
        declarations
            .general
            .retain(|name, _| predefined_or_char_reference(name).is_none());
        declarations
    }

    /// Returns the bytes of the entities that the text can use. References in
    /// comments and scripts count too.
    #[inline(never)]
    fn scan_references(&self) -> Result<usize, XmlParseError> {
        for name in references(self.text, '%') {
            for value in self.parameters.get(name).into_iter().flatten() {
                if let Value::External { system_id, at } = *value {
                    return Err(self.external(weavon_data::concat2("%", name), system_id, at));
                }
            }
        }
        let mut sizes = HashMap::new();
        let (before, after) = around_dtd_subset(self.text);
        let mut total = 0usize;
        for name in references(before, '&').chain(references(after, '&')) {
            total = total.saturating_add(self.size(name, 0, &mut sizes)?.bytes);
        }
        Ok(total)
    }

    fn size(
        &self,
        name: &'a str,
        level: usize,
        sizes: &mut HashMap<&'a str, Size>,
    ) -> Result<Size, XmlParseError> {
        let known = sizes.get(name).copied();
        if level + known.map_or(1, |size| size.levels) > MAX_ENTITY_LEVELS {
            return Err(XmlError::EntityBudget.into());
        }
        if let Some(size) = known {
            return Ok(size);
        }
        let mut largest = Size::default();
        for value in self.general.get(name).into_iter().flatten() {
            let text = match *value {
                Value::Internal(text) => text,
                Value::External { system_id, at } => {
                    return Err(self.external(name.into(), system_id, at));
                }
            };
            let mut bytes = text.len();
            for name in references(text, '&') {
                let inner = self.size(name, level + 1, sizes)?;
                bytes = bytes.saturating_add(inner.bytes);
                largest.levels = largest.levels.max(inner.levels);
            }
            largest.bytes = largest.bytes.max(bytes);
        }
        largest.levels += 1;
        sizes.insert(name, largest);
        Ok(largest)
    }

    fn external(&self, name: String, system_id: &str, at: usize) -> XmlParseError {
        let start = XmlPos::at(self.text, at);
        XmlParseError::ExternalEntity {
            start,
            end: start,
            name: name.into(),
            system_id: system_id.into(),
        }
    }
}

const MAX_ENTITY_LEVELS: usize = 64;

fn references(text: &str, mark: char) -> impl Iterator<Item = &str> {
    text.split(mark)
        .skip(1)
        .filter_map(|rest| Some(rest.split_once(';')?.0))
}

/// Splits the text around the DTD subset that the HTML reader removes. The
/// reader uses the first `<!DOCTYPE`, also in a comment, so each other subset
/// stays in the text.
fn around_dtd_subset(text: &str) -> (&str, &str) {
    let mut scanner = Scanner::new(text.as_bytes());
    loop {
        let (before, rest) = text.split_at(scanner.position());
        match scanner.read().map(|token| token.kind) {
            Ok(Kind::Doctype) if !contains_doctype(before) => {
                let subset = doctype_subset(rest.as_bytes());
                let after = subset.and_then(|subset| rest.get(subset.end..));
                return after.map_or((text, ""), |after| (before, after));
            }
            Ok(Kind::Declaration | Kind::Comment | Kind::Pi) => {}
            Ok(Kind::Text) if after_space(rest).is_some_and(|rest| rest.starts_with('<')) => {}
            _ => return (text, ""),
        }
    }
}

fn contains_doctype(text: &str) -> bool {
    let mut parts = text.as_bytes().windows(9);
    parts.any(|part| part.eq_ignore_ascii_case(b"<!DOCTYPE"))
}

fn entity_value(text: &str, at: usize) -> Option<Value<'_>> {
    if let Some((value, _)) = split_quoted(text) {
        return Some(Value::Internal(value));
    }
    let system = match text.strip_prefix("PUBLIC") {
        Some(public) => split_quoted(after_space(public)?)?.1,
        None => text.strip_prefix("SYSTEM")?,
    };
    let (system_id, _) = split_quoted(after_space(system)?)?;
    Some(Value::External { system_id, at })
}

fn split_quoted(text: &str) -> Option<(&str, &str)> {
    let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    text.get(1..)?.split_once(quote)
}

fn after_space(text: &str) -> Option<&str> {
    let rest = trim_space(text);
    (rest.len() < text.len()).then_some(rest)
}

fn trim_space(text: &str) -> &str {
    text.trim_start_matches([' ', '\t', '\n', '\r'])
}
