//! The parse of an XML file, after a count of its fuel.

use std::collections::HashSet;
use std::mem::ManuallyDrop;

use weavon_core::shared::xml_scan::{
    Attributes, Kind, Scanner, predefined_or_char_reference, split_name,
};
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_kit::xml::{Document, MAX_ENTITY_BYTES, decode, parse_text};
use weavon_plugin_sdk::Failure;

/// Parses `bytes` when the host has the fuel for the parse. The count of the fuel uses
/// the measured fuel of each part of the text. It has no fuel for the steps after the
/// parse, because each of them asks the host for its own fuel.
///
/// # Errors
///
/// [`Failure::Limit`] when the fuel is not sufficient, and the errors of
/// [`weavon_plugin_kit::xml::parse`].
pub(crate) fn parse(bytes: &[u8]) -> Result<ManuallyDrop<Document>, Failure> {
    const UNITS_PER_DECODED_BYTE: u64 = 55;
    check_fuel(bytes.len() as u64 * UNITS_PER_DECODED_BYTE)?;
    let text = decode(bytes)?;
    let mut count = Count::default();
    count.text(&text)?;
    let search = count.units_per_search();
    check_fuel(count.units_with(0, search))?;
    let max_entity_bytes = if count.has_entities {
        count.max_entity_bytes(search)
    } else {
        MAX_ENTITY_BYTES
    };
    // The run ends after the document, so it uses no fuel to release the document.
    parse_text(&text, false, max_entity_bytes).map(ManuallyDrop::new)
}

/// The fuel to compare one byte of two texts that start with the same bytes.
const UNITS_PER_EQUAL_BYTE: u64 = 26;

/// The fuel to compare the name of an entity with a different name, for each byte of a
/// reference to the entity. The smallest reference is `&a;`.
const UNITS_PER_COMPARED_BYTE: u64 = 36;

/// The fuel to read one byte of a character reference.
const UNITS_PER_REFERENCE_BYTE: u64 = 125;

/// The names of the references in `text`.
fn references(text: &str) -> impl Iterator<Item = &str> {
    let after = text.split('&').skip(1);
    after.map(|after| after.split_once(';').map_or(after, |(name, _)| name))
}

/// Tells whether the parser searches the entity of the reference `&name;`.
fn is_entity(name: &str) -> bool {
    predefined_or_char_reference(name).is_none()
}

/// The number of bytes of the reference `&name;`.
fn reference_len(name: &str) -> u64 {
    name.len() as u64 + 2
}

/// The fuel of the parts of an XML text.
#[derive(Debug, Default)]
struct Count<'t> {
    units: u64,
    ask_at: u64,
    /// The prefixes of the namespaces. The parser compares a name with each of them, one
    /// after the other.
    prefixes: Vec<&'t str>,
    prefix_bytes: u64,
    uris: HashSet<&'t str>,
    /// The number of bytes of the longest URI of a namespace, and the number of times that
    /// the parser compares the URIs of two attributes.
    uri_bytes: u64,
    compared_uris: u64,
    /// The number of tags and of names with a prefix.
    names: u64,
    has_entities: bool,
    /// The number of entities, and of entities whose text has a reference to an entity.
    entities: u64,
    nested_entities: u64,
    /// The number of bytes of the references to entities.
    reference_bytes: u64,
    /// An entity can give a tag with attributes.
    has_entity_attributes: bool,
    /// An entity can give a part of a URI.
    has_entity_uris: bool,
}

/// The fuel to compare a prefix with `count` prefixes that start with the same bytes,
/// which are `equal_bytes` for all of them.
fn search_units(count: u64, equal_bytes: u64) -> u64 {
    const UNITS_PER_PREFIX: u64 = 40;
    count
        .saturating_mul(UNITS_PER_PREFIX)
        .saturating_add(equal_bytes.saturating_mul(UNITS_PER_EQUAL_BYTE))
}

impl<'t> Count<'t> {
    /// Adds `units`, and asks the host for all the units at some of the calls. So the
    /// count stops before it uses the fuel of the host.
    fn add(&mut self, units: u64) -> Result<(), Failure> {
        const UNASKED_UNITS: u64 = 100_000;
        self.units = self.units.saturating_add(units);
        if self.units < self.ask_at {
            return Ok(());
        }
        self.ask_at = self.units.saturating_add(UNASKED_UNITS);
        check_fuel(self.units)
    }

    /// Counts the parts of `text` up to the first error, where the parser also stops.
    fn text(&mut self, text: &'t str) -> Result<(), Failure> {
        const UNITS_PER_TAG: u64 = 1_050;
        const UNITS_PER_END: u64 = 450;
        const UNITS_PER_NAME_BYTE: u64 = 45;
        const UNITS_PER_TEXT: u64 = 600;
        const UNITS_PER_TEXT_BYTE: u64 = 25;
        const UNITS_PER_RETURN: u64 = 500;
        const UNITS_PER_REFERENCE: u64 = 1_000;
        const UNITS_PER_HIDDEN_PART: u64 = 900;
        const UNITS_PER_HIDDEN_BYTE: u64 = 55;
        let mut scanner = Scanner::new(text.as_bytes());
        while let Ok(token) = scanner.read() {
            let body = text.get(token.body).unwrap_or_default();
            let len = body.len() as u64;
            match token.kind {
                Kind::Start | Kind::Empty => {
                    self.names += 1;
                    self.add(UNITS_PER_TAG + len * UNITS_PER_NAME_BYTE)?;
                    self.tag(body)?;
                }
                Kind::End => self.add(UNITS_PER_END + len * UNITS_PER_NAME_BYTE)?,
                Kind::Text => {
                    self.add(UNITS_PER_TEXT + len * UNITS_PER_TEXT_BYTE)?;
                    let returns = body.bytes().filter(|&byte| byte == b'\r').count() as u64;
                    self.add(returns * UNITS_PER_RETURN)?;
                }
                Kind::Reference => {
                    self.reference(body);
                    self.add(UNITS_PER_REFERENCE + len * UNITS_PER_REFERENCE_BYTE)?;
                }
                Kind::Comment | Kind::Pi | Kind::CData | Kind::Declaration | Kind::Doctype => {
                    if token.kind == Kind::Doctype && body.contains("<!ENTITY") {
                        self.has_entities = true;
                        self.has_entity_attributes |= body.contains('=');
                        self.entities(body)?;
                        let mut declarations = body.split("xmlns").skip(1);
                        declarations.try_for_each(|rest| {
                            let (prefix, value) = rest.split_once('=').unwrap_or_default();
                            let mut value = value.trim_start().chars();
                            let quote = value.next().unwrap_or_default();
                            let value = value.as_str();
                            let uri = value.split_once(quote).map_or(value, |(uri, _)| uri);
                            self.declaration(prefix, uri)
                        })?;
                    }
                    self.add(UNITS_PER_HIDDEN_PART + len * UNITS_PER_HIDDEN_BYTE)?;
                }
                Kind::Eof => break,
            }
        }
        Ok(())
    }

    /// Counts the names and the values of the tag that has the text `body`, up to the first
    /// error.
    fn tag(&mut self, body: &'t str) -> Result<(), Failure> {
        const UNITS_PER_ATTRIBUTE: u64 = 1_200;
        const UNITS_PER_REFERENCE: u64 = 1_500;
        const UNITS_PER_PREFIX: u64 = 1_300;
        /// The parser compares an attribute with the other attributes of its tag.
        const UNITS_PER_OTHER: u64 = 330;
        const USUAL_ATTRIBUTES: u64 = 3;
        const MAX_OTHERS: u64 = 18;
        /// The parser has a different search for the attributes of a larger tag.
        const LARGE_TAG: u64 = 8;
        const UNITS_IN_LARGE_TAG: u64 = 5_000;
        const USUAL_NAME_BYTES: usize = 16;
        const UNITS_PER_USUAL_BYTE: u64 = 15;
        /// The parser compares the name of an attribute with this number of names, and it
        /// reads a large tag two times.
        const MAX_COMPARED: u64 = 32;
        /// The parser also reads a tag two times when it has a name that is not ASCII.
        const UNITS_PER_WIDE_NAME: u64 = 1_000;
        const UNITS_PER_WIDE_BYTE: u64 = 75;
        /// A longer name has its own memory.
        const MAX_INLINE_NAME: usize = 12;
        const UNITS_PER_LONG_NAME: u64 = 350;
        let name_units = |name: &str| {
            let mut units = 0;
            if name.len() > MAX_INLINE_NAME {
                units += UNITS_PER_LONG_NAME;
            }
            if !name.is_ascii() {
                units += UNITS_PER_WIDE_NAME + name.len() as u64 * UNITS_PER_WIDE_BYTE;
            }
            units
        };
        let (name, _) = split_name(body);
        let mut attributes = Attributes::new(body, name.len());
        let mut before = 0_u64;
        if name.contains(':') {
            self.names += 1;
            self.add(UNITS_PER_PREFIX)?;
        }
        self.add(name_units(name))?;
        while let Ok(Some(attribute)) = attributes.read() {
            let others = before.saturating_sub(USUAL_ATTRIBUTES).min(MAX_OTHERS);
            before += 1;
            let compared = before.min(MAX_COMPARED);
            let usual = attribute.name.len().min(USUAL_NAME_BYTES) as u64;
            let long = attribute.name.len() as u64 - usual;
            let name_bytes = usual * UNITS_PER_USUAL_BYTE + long * 2 * UNITS_PER_EQUAL_BYTE;
            for name in references(attribute.value) {
                self.reference(name);
                let len = name.len() as u64;
                self.add(UNITS_PER_REFERENCE + len * UNITS_PER_REFERENCE_BYTE)?;
            }
            // The memory of a large tag grows with its attributes.
            self.add(UNITS_PER_ATTRIBUTE + others * UNITS_PER_OTHER + before / 8)?;
            self.add(compared * name_bytes + name_units(attribute.name))?;
            if let Some(prefix) = attribute.name.strip_prefix("xmlns") {
                self.declaration(prefix, attribute.value)?;
            } else if attribute.name.contains(':') {
                self.names += 1;
                self.compared_uris += compared;
                self.add(UNITS_PER_PREFIX + others * UNITS_PER_OTHER)?;
                if before > LARGE_TAG {
                    self.add(UNITS_IN_LARGE_TAG)?;
                }
            }
        }
        Ok(())
    }

    /// Counts the declarations of entities in the document type `body`.
    fn entities(&mut self, body: &str) -> Result<(), Failure> {
        const UNITS_PER_DECLARATION: u64 = 3_000;
        /// The parser searches a name before it adds the name.
        const SEARCHES: u64 = 2;
        for declaration in body.split("<!ENTITY").skip(1) {
            let (name, _) = split_name(declaration.trim_start());
            self.entities += 1;
            self.nested_entities += u64::from(references(declaration).any(is_entity));
            let search = self.compared_names() * reference_len(name) * UNITS_PER_COMPARED_BYTE;
            self.add(UNITS_PER_DECLARATION + SEARCHES * search)?;
        }
        Ok(())
    }

    /// Counts the bytes of the reference `&name;`.
    fn reference(&mut self, name: &str) {
        if self.has_entities && is_entity(name) {
            self.reference_bytes += reference_len(name);
        }
    }

    /// The largest number of names that the parser compares with a name to find its
    /// entity. The entities are in a B-tree.
    fn compared_names(&self) -> u64 {
        const NAMES_PER_NODE: u64 = 11;
        const CHILDREN_PER_NODE: u64 = 6;
        /// The names on the longest way in a tree of 1,024 names. The parser does not
        /// read more entities.
        const MAX_NAMES: u64 = 35;
        let names = NAMES_PER_NODE + self.entities / CHILDREN_PER_NODE;
        self.entities.min(names).min(MAX_NAMES)
    }

    /// Counts the declaration of a namespace.
    fn declaration(&mut self, prefix: &'t str, uri: &'t str) -> Result<(), Failure> {
        const UNITS_PER_DECLARATION: u64 = 1_000;
        // The parser searches at the start and at the end of an element, and this count
        // searches one time.
        const SEARCHES: u64 = 3;
        // The parser keeps the different prefixes and URIs in one list in order. It finds
        // the place of a text with a binary search, and moves the texts after this place.
        const TEXTS_PER_MOVE_UNIT: u64 = 8;
        const FIRST_TEXTS: usize = 2;
        self.uris.insert(uri);
        let texts = (self.uris.len() + self.prefixes.len() + FIRST_TEXTS) as u64;
        let compared = u64::from(texts.ilog2()) + 2;
        let bytes = (prefix.len() + uri.len()) as u64;
        self.add(compared * bytes * UNITS_PER_EQUAL_BYTE + texts / TEXTS_PER_MOVE_UNIT)?;
        self.uri_bytes = self.uri_bytes.max(uri.len() as u64);
        self.has_entity_uris |= uri.contains('&');
        let search = search_units(self.prefixes.len() as u64, self.prefix_bytes);
        self.add(UNITS_PER_DECLARATION.saturating_add(search.saturating_mul(SEARCHES)))?;
        if !self.prefixes.contains(&prefix) {
            self.prefixes.push(prefix);
            self.prefix_bytes += prefix.len() as u64;
        }
        Ok(())
    }

    /// The fuel of the parse when the entities give `entity_bytes` bytes.
    fn units_with(&self, entity_bytes: u64, units_per_search: u64) -> u64 {
        const UNITS_PER_BYTE: u64 = 450;
        const UNITS_PER_ATTRIBUTE_BYTE: u64 = 1_200;
        /// The parser compares the URI of an attribute with the URIs of the attributes
        /// before it. The smallest attribute with a prefix is ` a:b=""`.
        const UNITS_PER_URI_BYTE: u64 = 60;
        /// The smallest tag, which is `<x/>`.
        const BYTES_PER_NAME: u64 = 4;
        /// The parser does not read a reference that is in more entities.
        const MAX_ENTITY_DEPTH: u64 = 64;
        /// The URI of the prefix `xml`, which has no declaration.
        const MIN_URI_BYTES: u64 = 36;
        let mut uri_bytes = self.uri_bytes.max(MIN_URI_BYTES);
        if self.has_entity_uris {
            uri_bytes += entity_bytes;
        }
        let mut units_per_byte = UNITS_PER_BYTE;
        if self.has_entity_attributes {
            units_per_byte = UNITS_PER_ATTRIBUTE_BYTE + uri_bytes * UNITS_PER_URI_BYTE;
        }
        let units_per_byte = units_per_byte.saturating_add(units_per_search / BYTES_PER_NAME);
        // The parser also compares a name with the names of the entities around it.
        let names = self.compared_names() + self.nested_entities.min(MAX_ENTITY_DEPTH);
        let references = entity_bytes.saturating_add(self.reference_bytes);
        let uris = self.compared_uris.saturating_mul(uri_bytes);
        self.units
            .saturating_add(uris.saturating_mul(UNITS_PER_EQUAL_BYTE))
            .saturating_add(self.names.saturating_mul(units_per_search))
            .saturating_add(entity_bytes.saturating_mul(units_per_byte))
            .saturating_add(references.saturating_mul(names * UNITS_PER_COMPARED_BYTE))
    }

    /// The number of bytes that the entities can give with the fuel of the host.
    fn max_entity_bytes(&self, units_per_search: u64) -> usize {
        const MIN_STEP: usize = 1 << 10;
        let has_fuel = |bytes: usize| {
            let units = self.units_with(bytes as u64, units_per_search);
            check_fuel(units).is_ok()
        };
        if has_fuel(MAX_ENTITY_BYTES) {
            return MAX_ENTITY_BYTES;
        }
        let (mut bytes, mut step) = (0, MAX_ENTITY_BYTES / 2);
        while step >= MIN_STEP {
            if has_fuel(bytes + step) {
                bytes += step;
            }
            step /= 2;
        }
        bytes
    }

    /// The fuel to find the namespace of one name, above the units of a tag.
    fn units_per_search(&mut self) -> u64 {
        const UNITS_IN_TAG: u64 = 300;
        self.prefixes.sort_unstable();
        let pairs = self.prefixes.iter().zip(self.prefixes.iter().skip(1));
        let equal_bytes = pairs.map(|(a, b)| {
            let bytes = a.bytes().zip(b.bytes());
            bytes.take_while(|(a, b)| a == b).count()
        });
        let count = self.prefixes.len() as u64;
        let equal_bytes = equal_bytes.max().unwrap_or_default() as u64;
        let units = search_units(count, count.saturating_mul(equal_bytes));
        units.saturating_sub(UNITS_IN_TAG)
    }
}
