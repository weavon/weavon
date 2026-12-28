//! The fuel of the parse of an XML text whose document type has declarations.

use std::collections::HashSet;

use weavon_core::shared::xml_scan::{
    AttributeNames, Attributes, Kind, Scanner, predefined_or_char_reference, split_name,
};
use weavon_plugin_sdk::Failure;

use super::MAX_ENTITY_BYTES;
use crate::entity;
use crate::text::{find, split};
use crate::work::{UNITS_PER_MESSAGES, check_fuel};

/// The number of bytes that the entities of `text` can give with the fuel of the host. This
/// counts the fuel for the parse with the measured fuel of each part of the text, and asks
/// the host for it. It has no fuel for the steps after the parse, because each of them asks
/// the host for its own fuel.
///
/// # Errors
///
/// [`Failure::Limit`] when the fuel is not sufficient, and [`Failure::Malformed`] when a
/// part of the text has no end.
pub(super) fn max_entity_bytes(text: &str, html_entities: bool) -> Result<usize, Failure> {
    let mut count = Count {
        html_entities,
        text_bytes: text.len() as u64,
        ..Count::default()
    };
    count.text(text)?;
    let search = count.units_per_search();
    let units = count.units_with(0, search);
    check_fuel(units.saturating_add(count.units_of_texts()))?;
    Ok(if count.has_entities {
        count.max_entity_bytes(search)
    } else {
        MAX_ENTITY_BYTES
    })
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
    text_bytes: u64,
    /// The parser reads the names of HTML.
    html_entities: bool,
    /// A reference can have a name that is only in the table of names.
    needs_table: bool,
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
        /// The measured fuel to find the end of a part, and to check a long tag.
        const UNITS_PER_SCANNED_BYTE: u64 = 40;
        const UNITS_PER_TAG_BYTE: u64 = 70;
        const LONG_TAG: u64 = 1_000;
        check_fuel(text.len() as u64 * UNITS_PER_SCANNED_BYTE)?;
        let mut scanner = Scanner::new(text.as_bytes());
        loop {
            let token = scanner.read().map_err(|_| Failure::Malformed)?;
            let body = text.get(token.body).unwrap_or_default();
            let len = body.len() as u64;
            if len > LONG_TAG && matches!(token.kind, Kind::Start | Kind::Empty | Kind::End) {
                check_fuel(self.units + len * UNITS_PER_TAG_BYTE)?;
            }
            match token.kind {
                Kind::Start | Kind::Empty => {
                    self.names += 1;
                    self.add(UNITS_PER_TAG + len * UNITS_PER_NAME_BYTE)?;
                    self.tag(body)?;
                }
                Kind::End => {
                    self.add(UNITS_PER_END + len * UNITS_PER_NAME_BYTE)?;
                }
                Kind::Text => {
                    self.add(UNITS_PER_TEXT + len * UNITS_PER_TEXT_BYTE)?;
                    // The scanner gives a reference with no end as a text.
                    if body.starts_with('&') {
                        return Err(Failure::Malformed);
                    }
                    let returns = body.bytes().filter(|&byte| byte == b'\r').count() as u64;
                    self.add(returns * UNITS_PER_RETURN)?;
                }
                Kind::Reference => {
                    self.add(UNITS_PER_REFERENCE + len * UNITS_PER_REFERENCE_BYTE)?;
                    self.reference(body);
                }
                Kind::Comment | Kind::Pi | Kind::CData | Kind::Declaration | Kind::Doctype => {
                    if token.kind == Kind::Doctype && find(body, "<!ENTITY").is_some() {
                        self.has_entities = true;
                        self.has_entity_attributes |= find(body, "=").is_some();
                        self.entities(body)?;
                        let mut declarations = split(body, "xmlns").skip(1);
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
                Kind::Eof => return Ok(()),
            }
        }
    }

    /// Asks the host for the fuel to check a name that is much longer than a usual name.
    fn long_name(&self, name: &str) -> Result<(), Failure> {
        const USUAL_BYTES: usize = 1_000;
        const UNITS_PER_BYTE: u64 = 120;
        if name.len() <= USUAL_BYTES {
            return Ok(());
        }
        check_fuel(self.units + name.len() as u64 * UNITS_PER_BYTE)
    }

    /// Counts the names and the values of the tag that has the text `body`.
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
        self.long_name(name)?;
        let mut attributes = Attributes::new(body, name.len());
        let mut names = AttributeNames::new(body);
        let mut before = 0_u64;
        if name.contains(':') {
            self.names += 1;
            self.add(UNITS_PER_PREFIX)?;
        }
        self.add(name_units(name))?;
        while let Some(attribute) = attributes.read().map_err(|_| Failure::Malformed)? {
            self.long_name(attribute.name)?;
            if names.insert(&attribute).is_some() {
                return Err(Failure::Malformed);
            }
            let others = before.saturating_sub(USUAL_ATTRIBUTES).min(MAX_OTHERS);
            before += 1;
            let compared = before.min(MAX_COMPARED);
            let usual = attribute.name.len().min(USUAL_NAME_BYTES) as u64;
            let long = attribute.name.len() as u64 - usual;
            let name_bytes = usual * UNITS_PER_USUAL_BYTE + long * 2 * UNITS_PER_EQUAL_BYTE;
            for name in attribute.value.split('&').skip(1) {
                let (name, _) = name.split_once(';').ok_or(Failure::Malformed)?;
                let len = name.len() as u64;
                self.add(UNITS_PER_REFERENCE + len * UNITS_PER_REFERENCE_BYTE)?;
                self.reference(name);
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
        for declaration in split(body, "<!ENTITY").skip(1) {
            let (name, _) = split_name(declaration.trim_start());
            self.entities += 1;
            self.nested_entities += u64::from(references(declaration).any(is_entity));
            let search = self.compared_names() * reference_len(name) * UNITS_PER_COMPARED_BYTE;
            self.add(UNITS_PER_DECLARATION + SEARCHES * search)?;
        }
        Ok(())
    }

    /// Counts the reference `&name;`.
    fn reference(&mut self, name: &str) {
        if is_entity(name) {
            self.reference_bytes += reference_len(name);
            let can_make_table = self.has_entities || entity::can_make_table(name);
            self.needs_table |= self.html_entities && can_make_table;
        }
    }

    /// The fuel of the texts that the parse can unpack, and of the position of an error.
    fn units_of_texts(&self) -> u64 {
        const UNITS_PER_BYTE_BEFORE_ERROR: u64 = 80;
        let mut units = UNITS_PER_MESSAGES + self.text_bytes * UNITS_PER_BYTE_BEFORE_ERROR;
        if self.needs_table {
            units += entity::units_of_table();
        }
        units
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
            check_fuel(units.saturating_add(self.units_of_texts())).is_ok()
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
