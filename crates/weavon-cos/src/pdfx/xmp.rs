//! The properties of XMP metadata (ISO 16684-1) and their schemas.

mod extension;
mod types;
mod value;

use crate::gather::{Gather as _, Put as _};
use std::ops::Range;

use self::types::Structures;
use self::value::{Builder, Value};
use super::claims::{PDFA_ID, PDFUA_ID};
use super::follow;
use super::xml::{Attribute, Event, Grammar, QName, RDF, XML, XMLNS, decode, read};
use crate::doc::CosDoc;
use crate::error::{CosError, CosResult, Result, skip_damage};
use crate::limits::CosLimits;
use crate::object::{Dict, Indirect};
use crate::redact::is_inline_element;

const DC: &str = "http://purl.org/dc/elements/1.1/";
const XHTML: &str = "http://www.w3.org/1999/xhtml";
const EXTENSION: &str = "http://www.aiim.org/pdfa/ns/extension/";

const WRAPPER: &str =
    "xml version 1.0 encoding UTF-8 utf-8 xpacket begin id W5M0MpCehiHzreSzNTczkc9d end w r";

fn is_outside_rdf(name: &QName) -> bool {
    ![XMLNS, XML, RDF].contains(&&*name.namespace)
}

pub(crate) struct Property {
    name: QName,
    /// The text of the value. The items of an array are lines.
    text: String,
    /// `None` when the value has no form of RDF.
    value: Option<Value>,
    pub(crate) place: Range<usize>,
}

impl Property {
    pub(crate) fn is_free_text(&self) -> bool {
        types::type_of(&self.name).is_some_and(|code| code.ends_with(['t', 'L']))
    }
}

pub(crate) struct Text {
    pub(crate) value: String,
    pub(crate) place: Range<usize>,
    pub(crate) is_editable: bool,
}

/// An XMP packet.
#[derive(Default)]
pub struct Xmp {
    pub(crate) properties: Vec<Property>,
    pub(crate) texts: Vec<Text>,
    pub(crate) inline_tags: Vec<Range<usize>>,
    rdf_defect: Option<&'static str>,
    archive_defect: Option<&'static str>,
    /// The namespace of each standard that the packet names in a place where
    /// a claim cannot be.
    stray_claims: Vec<&'static str>,
}

#[derive(Default)]
struct Reader {
    xmp: Xmp,
    level: usize,
    rdf: usize,
    property: Option<Property>,
    values: Builder,
    open_is_inline: Vec<bool>,
}

impl Reader {
    #[inline(never)]
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Open(name, attributes, place) => self.open(name, attributes, place),
            Event::Text(text, place) => {
                self.values.text(text);
                if let Some(property) = &mut self.property {
                    property.text.push_str(text);
                }
                match self.xmp.texts.last_mut() {
                    Some(last) if last.is_editable && last.place.end == place.start => {
                        last.value.push_str(text);
                        last.place.end = place.end;
                    }
                    _ => self.text(text, place, true),
                }
            }
            Event::Comment(text, place) => self.text(text, place, false),
            Event::Instruction(text, place) => {
                self.check_instruction(text);
                let words = text.split(|c: char| c.is_whitespace() || "=\"'\u{FEFF}".contains(c));
                let words = words.filter(|word| !WRAPPER.split(' ').any(|known| known == *word));
                let words: Vec<&str> = words.collect();
                self.text(&words.join(" "), place, false);
            }
            Event::Close(place) => {
                let is_inline = self.open_is_inline.pop().unwrap_or_default();
                if is_inline && self.xmp.inline_tags.last() != Some(&place) {
                    self.xmp.inline_tags.push(place.clone());
                }
                let value = self.values.close();
                self.close(value, place);
                self.level -= 1;
            }
        }
    }

    /// PDF/A-2 permits no `bytes` and no `encoding` in the header of the packet
    /// (ISO 19005-2, 6.6.2.1).
    fn check_instruction(&mut self, text: &str) {
        if self.values.is_in_rdf() {
            self.values
                .refuse(cold!("RDF has a processing instruction"));
        }
        let mut words = text.split_whitespace();
        if words.next() == Some("xpacket")
            && words.any(|word| word.starts_with("bytes") || word.starts_with("encoding"))
        {
            let reason = "the header has a bytes or an encoding attribute";
            self.xmp.archive_defect.get_or_insert(reason);
        }
    }

    fn text(&mut self, value: &str, place: Range<usize>, is_editable: bool) {
        if !value.trim().is_empty() {
            self.xmp.texts.put(Text {
                value: value.to_owned(),
                place,
                is_editable,
            });
        }
    }

    fn open(&mut self, name: &QName, attributes: Vec<Attribute>, place: Range<usize>) {
        self.level += 1;
        self.values.open(name, &attributes);
        let is_no_property =
            matches!(&*name.namespace, "" | XHTML) || self.values.is_unknown_element();
        let is_inline = is_no_property && is_inline_element(&name.local);
        self.open_is_inline.push(is_inline);
        if is_inline {
            self.xmp.inline_tags.push(place.clone());
        }
        self.check_name(name);
        if types::type_of(name).is_none() {
            self.text(&name.local, place.clone(), false);
        }
        for attribute in &attributes {
            let Attribute { name, value, .. } = attribute;
            self.check_name(name);
            let (is_known, is_default) = if *name.namespace == *XMLNS {
                let is_known = types::is_usual_binding(&name.local, value);
                (is_known, is_known)
            } else {
                let is_default = matches!((&*name.local, &**value), ("lang", "x-default"));
                (types::type_of(name).is_some(), is_default)
            };
            if !is_known {
                self.text(&name.local, attribute.place.clone(), false);
            }
            if !is_default {
                self.text(value, attribute.value_place(), *name.namespace != *XMLNS);
            }
        }
        let is_property = self.rdf != 0 && self.level == self.rdf + 2;
        let is_resource = self.rdf != 0 && self.level == self.rdf + 1;
        for standard in [PDFA_ID, PDFUA_ID] {
            let names_it = |name: &QName| *name.namespace == *standard;
            let mut attributes = attributes.iter();
            if (!is_property && names_it(name))
                || (!is_resource && attributes.any(|attribute| names_it(&attribute.name)))
            {
                self.xmp.stray_claims.push(standard);
            }
        }
        if name.is(RDF, "RDF") && self.rdf == 0 {
            self.rdf = self.level;
        } else if is_resource {
            let properties = attributes
                .into_iter()
                .filter(|attribute| is_outside_rdf(&attribute.name))
                .filter(|attribute| !attribute.name.is("", "about"))
                .map(|attribute| Property {
                    name: attribute.name,
                    value: Some(Value::Text(attribute.value.clone())),
                    text: attribute.value,
                    place: attribute.place,
                });
            self.xmp.properties.put_all(properties);
        } else if is_property {
            self.property = Some(Property {
                name: name.clone(),
                text: String::new(),
                value: None,
                place,
            });
        }
    }

    fn check_name(&mut self, name: &QName) {
        if types::required_prefix(&name.namespace).is_some_and(|prefix| prefix != name.prefix) {
            let reason = "a name of PDF/A has another prefix";
            self.xmp.archive_defect.get_or_insert(reason);
        }
    }

    #[inline(never)]
    fn close(&mut self, value: Option<Value>, place: Range<usize>) {
        if self.level == self.rdf {
            self.rdf = 0;
        }
        let Some(mut property) = self.property.take() else {
            return;
        };
        if self.level == self.rdf + 2 {
            property.text = property.text.trim().to_owned();
            property.value = value;
            property.place.end = place.end;
            self.xmp.properties.put(property);
            return;
        }
        if self.level == self.rdf + 4 {
            property.text.push('\n');
        }
        self.property = Some(property);
    }
}

impl Xmp {
    /// Reads a packet.
    ///
    /// # Errors
    ///
    /// [`CosError::Malformed`] when the packet is not well-formed XML with
    /// namespaces. The other errors are a limit or a stop of the read.
    pub fn parse(packet: &str, limits: &CosLimits) -> CosResult<Self> {
        Ok(Self::read(packet, limits)?)
    }

    pub(crate) fn read(packet: &str, limits: &CosLimits) -> Result<Self> {
        let mut reader = Reader::default();
        let visit = &mut |event: Event<'_>| reader.event(event);
        read(packet, Grammar::Packet, limits, visit)?;
        if !reader.values.has_rdf {
            reader.values.refuse(cold!("the packet has no RDF element"));
        }
        reader.xmp.rdf_defect = reader.values.defect;
        Ok(reader.xmp)
    }

    pub(super) fn of(
        doc: &CosDoc<'_>,
        catalog: &Dict,
    ) -> Result<std::result::Result<Self, &'static str>> {
        let Some((_, found)) = follow(doc, catalog.get(b"Metadata"))? else {
            return Ok(Ok(Xmp::default()));
        };
        let Indirect::Stream(stream) = found else {
            return Ok(Err("the value is not a stream"));
        };
        let Some(bytes) = skip_damage(doc.stream_data(&stream))? else {
            return Ok(Err("the stream data is damaged"));
        };
        match decode(&bytes).and_then(|packet| Xmp::read(&packet, doc.limits())) {
            Ok(xmp) => Ok(Ok(xmp)),
            Err(error) => match *error {
                CosError::Malformed { reason, .. } => Ok(Err(reason)),
                _ => Err(error),
            },
        }
    }

    pub(super) fn without(text: &str, namespaces: &[&str], limits: &CosLimits) -> Result<String> {
        let xmp = Xmp::read(text, limits)?;
        let cuts = xmp.properties.into_iter();
        let cuts = cuts.filter(|property| namespaces.contains(&&*property.name.namespace));
        let cuts = cuts.map(|cut| (cut.place, String::new())).collect();
        Ok(replaced(text, cuts))
    }

    /// Returns the value of a property. The items of an array are lines.
    pub fn get(&self, namespace: &str, local: &str) -> Option<&str> {
        let mut properties = self.properties.iter();
        properties
            .find(|property| property.name.is(namespace, local))
            .map(|property| property.text.as_str())
    }

    /// Returns the part of the standard that the packet claims. The part is
    /// empty when the packet names the standard but does not have one part.
    pub(super) fn claimed_part(&self, namespace: &str) -> Option<String> {
        let properties = self.properties.iter();
        let properties = properties.filter(|property| *property.name.namespace == *namespace);
        let (parts, others): (Vec<_>, Vec<_>) =
            properties.partition(|property| property.name.local == "part");
        let is_stray = self.stray_claims.contains(&namespace);
        match &parts[..] {
            [part] if !is_stray => Some(part.text.clone()),
            [] if others.is_empty() && !is_stray => None,
            _ => Some(String::new()),
        }
    }

    /// Returns `true` when each property `local` of `namespace` has the
    /// prefix `prefix` and exactly the text `text`, and one property exists.
    pub fn is_exact(&self, namespace: &str, prefix: &str, local: &str, text: &str) -> bool {
        let properties = self.properties.iter();
        let mut properties = properties
            .filter(|property| property.name.is(namespace, local))
            .peekable();
        properties.peek().is_some()
            && properties.all(|property| {
                property.name.prefix == prefix
                    && matches!(&property.value, Some(Value::Text(value)) if value == text)
            })
    }

    /// Returns `true` when `dc:title` has an item in a language and has the
    /// prefix `dc`, as PDF/UA-1 needs (ISO 14289-1, 7.1).
    pub fn has_language_title(&self) -> bool {
        let mut properties = self.properties.iter();
        properties.any(|property| {
            property.name.is(DC, "title")
                && property.name.prefix == "dc"
                && matches!(&property.value, Some(value @ Value::Array(_, items))
                    if !items.is_empty() && types::fits(value, "L", &Structures::new()))
        })
    }

    /// Returns the first reason why the packet is not RDF of XMP (ISO 16684-1,
    /// 7). Each property must occur one time.
    pub fn defect(&self) -> Option<String> {
        if let Some(defect) = self.rdf_defect {
            return Some(defect.to_owned());
        }
        let name = value::repeated(self.properties.iter().map(|item| &item.name).gather())?;
        Some(say!("the property {} occurs two times", name.local))
    }

    /// Returns the first reason why PDF/A-2 does not permit the packet (ISO
    /// 19005-2, 6.6.2 and 6.6.4). The packet must have no [`Xmp::defect`]. Each
    /// property must belong to a predefined schema or to an extension schema of
    /// the packet, and have a value of the type of the schema. Each extension
    /// schema must have a full description.
    pub fn archive_defect(&self) -> Option<String> {
        let form = || self.archive_defect.map(str::to_owned);
        if let Some(defect) = self.defect().or_else(form) {
            return Some(defect);
        }
        let defect = |name: &QName, reason| Some(say!("the property {} {}", name.local, reason));
        let mut extensions = Structures::new();
        let mut schemas = self.properties.iter();
        if let Some(schemas) = schemas.find(|property| property.name.is(EXTENSION, "schemas")) {
            match schemas.value.as_ref().and_then(extension::read) {
                Some(found) => extensions = found,
                None => return defect(&schemas.name, cold!("does not describe each schema")),
            }
        }
        let own = Structures::new();
        self.properties.iter().find_map(|property| {
            let name = &property.name;
            if name.is(EXTENSION, "schemas") {
                return None;
            }
            let extension = extensions.get(&*name.namespace);
            let declared =
                extension.and_then(|schema| Some((schema.fields.get(&name.local)?, schema)));
            let (code, structures) = match (declared, types::type_of(name)) {
                (Some((code, schema)), _) => (&**code, &schema.types),
                (None, Some(code)) if !code.is_empty() => (code, &own),
                _ => return defect(name, "belongs to no schema"),
            };
            let value = property.value.as_ref();
            match value.is_some_and(|value| types::fits(value, code, structures)) {
                true => None,
                false => defect(name, "has a value of another type"),
            }
        })
    }
}

pub(crate) fn replaced(text: &str, cuts: Vec<(Range<usize>, String)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (place, new) in cuts {
        if place.start < at {
            continue;
        }
        out.push_str(text.get(at..place.start).unwrap_or_default());
        out.push_str(&new);
        at = place.end;
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}
