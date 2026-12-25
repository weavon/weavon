//! The parse of an XML file, after a count of its fuel.

use std::mem::ManuallyDrop;

use weavon_core::shared::xml_scan::{Attributes, Kind, Scanner, split_name};
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_kit::xml::{Document, MAX_ENTITY_BYTES, decode, parse_text};
use weavon_plugin_sdk::Failure;

/// Parses `bytes` when the host has the fuel for the parse and for the checks of the
/// document. Each number of this module is a little above the measured fuel.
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
    let units = count
        .units
        .saturating_add(count.uri_units())
        .saturating_add(count.names.saturating_mul(search));
    check_fuel(units)?;
    let max_entity_bytes = if count.has_entities {
        max_entity_bytes(units, search)
    } else {
        MAX_ENTITY_BYTES
    };
    // The run ends after the document, so it uses no fuel to release the document.
    let document = ManuallyDrop::new(parse_text(&text, false, max_entity_bytes)?);
    // The checks of the document use less than a half of these units.
    check_fuel(units / 2)?;
    Ok(document)
}

/// The fuel to compare one byte of two texts that start with the same bytes.
const UNITS_PER_EQUAL_BYTE: u64 = 26;

/// The fuel of the parts of an XML text.
#[derive(Debug, Default)]
struct Count<'t> {
    units: u64,
    ask_at: u64,
    /// The prefixes of the namespaces. The parser compares a name with each of them, one
    /// after the other.
    prefixes: Vec<&'t str>,
    prefix_bytes: usize,
    /// The number of bytes of the longest prefix or URI of a namespace, and the number of
    /// times that the parser compares two of them.
    uri_bytes: usize,
    compared_uris: u64,
    /// The number of tags and of names with a prefix.
    names: u64,
    has_entities: bool,
}

/// The fuel to compare a prefix with `count` prefixes that start with the same bytes,
/// which are `equal_bytes` for all of them.
fn search_units(count: usize, equal_bytes: usize) -> u64 {
    const UNITS_PER_PREFIX: u64 = 40;
    count as u64 * UNITS_PER_PREFIX + equal_bytes as u64 * UNITS_PER_EQUAL_BYTE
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
        const UNITS_PER_END: u64 = 250;
        const UNITS_PER_NAME_BYTE: u64 = 45;
        const UNITS_PER_TEXT: u64 = 600;
        const UNITS_PER_TEXT_BYTE: u64 = 25;
        const UNITS_PER_RETURN: u64 = 500;
        const UNITS_PER_REFERENCE: u64 = 1_000;
        const UNITS_PER_HIDDEN_PART: u64 = 900;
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
                Kind::Reference => self.add(UNITS_PER_REFERENCE)?,
                Kind::Comment | Kind::Pi | Kind::CData | Kind::Declaration | Kind::Doctype => {
                    if token.kind == Kind::Doctype && body.contains("<!ENTITY") {
                        self.has_entities = true;
                        let mut declarations = body.split("xmlns").skip(1);
                        declarations.try_for_each(|rest| {
                            let prefix = rest.split('=').next().unwrap_or_default();
                            self.declaration(prefix, rest.len())
                        })?;
                    }
                    self.add(UNITS_PER_HIDDEN_PART + len * UNITS_PER_NAME_BYTE)?;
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
        /// The parser compares the name of an attribute with this number of names, and it
        /// reads a large tag two times.
        const MAX_COMPARED: u64 = 32;
        /// The parser also reads a tag two times when it has a name that is not ASCII.
        const UNITS_PER_WIDE_NAME: u64 = 1_000;
        let (name, _) = split_name(body);
        let mut attributes = Attributes::new(body, name.len());
        let mut before = 0_u64;
        if name.contains(':') {
            self.names += 1;
            self.add(UNITS_PER_PREFIX)?;
        }
        if !name.is_ascii() {
            self.add(UNITS_PER_WIDE_NAME)?;
        }
        while let Ok(Some(attribute)) = attributes.read() {
            let others = before.saturating_sub(USUAL_ATTRIBUTES).min(MAX_OTHERS);
            before += 1;
            let long = attribute.name.len().saturating_sub(USUAL_NAME_BYTES) as u64;
            let compared = long.saturating_mul(before.min(MAX_COMPARED));
            let references = attribute.value.bytes().filter(|&byte| byte == b'&');
            self.add(references.count() as u64 * UNITS_PER_REFERENCE)?;
            // The memory of a large tag grows with its attributes.
            self.add(UNITS_PER_ATTRIBUTE + others * UNITS_PER_OTHER + before / 8)?;
            self.add(compared.saturating_mul(2 * UNITS_PER_EQUAL_BYTE))?;
            if !attribute.name.is_ascii() {
                self.add(UNITS_PER_WIDE_NAME)?;
            }
            if let Some(prefix) = attribute.name.strip_prefix("xmlns") {
                self.declaration(prefix, attribute.value.len())?;
            } else if attribute.name.contains(':') {
                self.names += 1;
                self.compared_uris += before.min(MAX_COMPARED);
                self.add(UNITS_PER_PREFIX + others * UNITS_PER_OTHER)?;
                if before > LARGE_TAG {
                    self.add(UNITS_IN_LARGE_TAG)?;
                }
            }
        }
        Ok(())
    }

    /// Counts the declaration of a namespace that has `uri_bytes` bytes in its URI.
    fn declaration(&mut self, prefix: &'t str, uri_bytes: usize) -> Result<(), Failure> {
        const UNITS_PER_DECLARATION: u64 = 3_000;
        // The parser searches at the start and at the end of an element, and this count
        // searches one time.
        const SEARCHES: u64 = 3;
        // The parser keeps the prefixes and the URIs in order.
        const COMPARED_URIS: u64 = 16;
        self.compared_uris += COMPARED_URIS;
        self.uri_bytes = self.uri_bytes.max(uri_bytes).max(prefix.len());
        let search = search_units(self.prefixes.len(), self.prefix_bytes);
        self.add(UNITS_PER_DECLARATION + SEARCHES.saturating_mul(search))?;
        if !self.prefixes.contains(&prefix) {
            self.prefixes.push(prefix);
            self.prefix_bytes += prefix.len();
        }
        Ok(())
    }

    /// The fuel to compare the long URIs. The units of a declaration are sufficient for a
    /// short URI.
    fn uri_units(&self) -> u64 {
        const USUAL_URI_BYTES: usize = 32;
        let long = self.uri_bytes.saturating_sub(USUAL_URI_BYTES) as u64;
        self.compared_uris
            .saturating_mul(long * UNITS_PER_EQUAL_BYTE)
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
        let count = self.prefixes.len();
        let units = search_units(count, count * equal_bytes.max().unwrap_or_default());
        units.saturating_sub(UNITS_IN_TAG)
    }
}

/// The number of bytes that the entities can give with the fuel after `units`.
fn max_entity_bytes(units: u64, units_per_search: u64) -> usize {
    const UNITS_PER_BYTE: u64 = 300;
    /// The smallest tag, which is `<x/>`.
    const BYTES_PER_NAME: u64 = 4;
    let units_per_byte = UNITS_PER_BYTE + units_per_search / BYTES_PER_NAME;
    let is_too_large = |bytes: usize| {
        let entities = units_per_byte.saturating_mul(bytes as u64);
        check_fuel(units.saturating_add(entities)).is_err()
    };
    let mut bytes = MAX_ENTITY_BYTES;
    while bytes > 0 && is_too_large(bytes) {
        bytes /= 2;
    }
    bytes
}
