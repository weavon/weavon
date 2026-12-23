//! The properties of XMP metadata (ISO 16684-1) and their schemas.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::claims::PDFUA_ID;
use super::follow;
use super::xml::{Attribute, Event, QName, RDF, XML, XMLNS, decode, read};
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::CosLimits;
use crate::object::{Dict, Indirect};
use crate::sort::sorted_by;
use crate::syntax::is_one_of;

const EXTENSION: &str = "http://www.aiim.org/pdfa/ns/extension/";
const EXTENSION_SCHEMA: &str = "http://www.aiim.org/pdfa/ns/schema#";
const EXTENSION_PROPERTY: &str = "http://www.aiim.org/pdfa/ns/property#";

/// One line for each schema that a packet can use, with the usual prefix, the
/// namespace and the names. After the name of a property that PDF/A-2 predefines (ISO
/// 19005-2, 6.6.2.3) comes its array type (`A`, `S`, `B` or `-`) and its
/// value type (`t` text, `d` date, `m` MIME type, `b` Boolean, `s` structure
/// or `o` other). The schemas with `*` are predefined too.
const SCHEMAS: &str = "\
    x adobe:ns:meta/ xmpmeta xapmeta xmptk\n\
    xml http://www.w3.org/XML/1998/namespace lang space\n\
    rdf http://www.w3.org/1999/02/22-rdf-syntax-ns# RDF Description Alt Seq Bag \
        li about parseType resource\n\
    pdfaExtension http://www.aiim.org/pdfa/ns/extension/ schemas\n\
    pdfaSchema http://www.aiim.org/pdfa/ns/schema# schema namespaceURI prefix \
        property valueType\n\
    pdfaProperty http://www.aiim.org/pdfa/ns/property# name valueType category \
        description\n\
    pdfuaid http://www.aiim.org/pdfua/ns/id/ part\n\
    pdfaid http://www.aiim.org/pdfa/ns/id/ part=-o conformance=-o amd=-o corr=-o\n\
    dc http://purl.org/dc/elements/1.1/ contributor=Bt coverage=-t creator=St \
        date=Sd description=At format=-m identifier=-t language=Bo publisher=Bt \
        relation=Bt rights=At source=-t subject=Bt title=At type=Bt\n\
    pdf http://ns.adobe.com/pdf/1.3/ Keywords=-t PDFVersion=-o Producer=-t\n\
    xmp http://ns.adobe.com/xap/1.0/ Advisory=Bo BaseURL=-o CreateDate=-d \
        CreatorTool=-t Identifier=Bt Label=-t MetadataDate=-d ModifyDate=-d \
        Nickname=-t Rating=-o Thumbnails=As\n\
    xmpRights http://ns.adobe.com/xap/1.0/rights/ Certificate=-o Marked=-b \
        Owner=Bt UsageTerms=At WebStatement=-o\n\
    xmpMM http://ns.adobe.com/xap/1.0/mm/ DerivedFrom=-s DocumentID=-o \
        History=Ss InstanceID=-o LastURL=-o ManageTo=-o ManageUI=-o \
        ManagedFrom=-s Manager=-o ManagerVariant=-o RenditionClass=-o \
        RenditionOf=-s RenditionParams=-o SaveID=-o VersionID=-o Versions=Ss\n\
    xmpBJ http://ns.adobe.com/xap/1.0/bj/ *\n\
    xmpTPg http://ns.adobe.com/xap/1.0/t/pg/ *\n\
    xmpDM http://ns.adobe.com/xmp/1.0/DynamicMedia/ *\n\
    photoshop http://ns.adobe.com/photoshop/1.0/ *\n\
    crs http://ns.adobe.com/camera-raw-settings/1.0/ *\n\
    tiff http://ns.adobe.com/tiff/1.0/ *\n\
    exif http://ns.adobe.com/exif/1.0/ *\n\
    aux http://ns.adobe.com/exif/1.0/aux/ *";

const WRAPPER: &str =
    "xml version 1.0 encoding UTF-8 utf-8 xpacket begin id W5M0MpCehiHzreSzNTczkc9d end w r";

/// Returns the prefix, the namespace and the names of each schema.
fn schemas() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    SCHEMAS.lines().filter_map(|line| {
        let (prefix, rest) = line.split_once(' ')?;
        let (namespace, names) = rest.split_once(' ')?;
        Some((prefix, namespace, names))
    })
}

fn names_of(namespace: &str) -> &'static str {
    schemas()
        .find(|schema| schema.1 == namespace)
        .map_or("", |schema| schema.2)
}

fn is_outside_rdf(name: &QName) -> bool {
    ![XMLNS, XML, RDF].contains(&&*name.namespace)
}

fn types_of(name: &QName) -> Option<&'static str> {
    names_of(&name.namespace)
        .split_whitespace()
        .map(|entry| entry.split_once('=').unwrap_or((entry, "")))
        .find(|(local, _)| *local == name.local)
        .map(|(_, types)| types)
}

pub(crate) struct Property {
    name: QName,
    value: String,
    array: u8,
    is_structure: bool,
    pub(crate) place: Range<usize>,
}

impl Property {
    pub(crate) fn is_free_text(&self) -> bool {
        types_of(&self.name).is_some_and(|types| types.ends_with('t'))
    }

    fn fits(&self, types: &str) -> bool {
        let value = &*self.value;
        types.as_bytes().first() == Some(&self.array)
            && match types.as_bytes().last() {
                Some(b'd') => !value.is_empty() && value.lines().map(str::trim).all(is_date),
                Some(b'm') => is_mime_type(value),
                Some(b'b') => is_one_of(value.as_bytes(), "True False"),
                Some(b's') => self.is_structure,
                _ => true,
            }
    }
}

/// Returns `true` for a date of XMP (ISO 16684-1, 8.2.1.2), such as
/// `2026-05-01T10:30:00+02:00`.
fn is_date(text: &str) -> bool {
    let digit = |c: char| if c.is_ascii_digit() { '0' } else { c };
    let shape: String = text.chars().map(digit).collect();
    let (day, time) = shape.split_once('T').unwrap_or((&shape, ""));
    if day.len() == shape.len() {
        return is_one_of(day.as_bytes(), "0000 0000-00 0000-00-00");
    }
    let (time, zone) = time.split_at(time.find(['Z', '+', '-']).unwrap_or(time.len()));
    let (time, fraction) = time.split_once('.').unwrap_or((time, "0"));
    day == "0000-00-00"
        && is_one_of(time.as_bytes(), "00:00 00:00:00")
        && fraction.starts_with('0')
        && fraction.trim_matches('0').is_empty()
        && (zone.is_empty() || is_one_of(zone.as_bytes(), "Z +00:00 -00:00"))
}

fn is_mime_type(text: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && byte != b'/')
    };
    text.split_once('/')
        .is_some_and(|(kind, subtype)| is_part(kind) && is_part(subtype))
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
    /// The number of the extension schema of each namespace.
    extensions: HashMap<String, usize>,
    /// Each property name, with the number of its extension schema.
    declared: HashSet<(String, usize)>,
}

struct Reader {
    xmp: Xmp,
    level: usize,
    rdf: usize,
    property: Option<Property>,
    extension: usize,
    declaration: Option<Declaration>,
}

struct Declaration {
    level: usize,
    start: usize,
    is_namespace: bool,
}

impl Reader {
    fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Open(name, attributes, place) => self.open(name, attributes, place),
            Event::Text(text, place) => {
                if let Some(property) = &mut self.property {
                    property.value.push_str(text);
                }
                match self.xmp.texts.last_mut() {
                    Some(last) if last.is_editable && last.place.end == place.start => {
                        last.value.push_str(text);
                        last.place.end = place.end;
                    }
                    _ => self.text(text, place, true),
                }
            }
            Event::Markup(text, place) => {
                let words = text.split(|c: char| c.is_whitespace() || "=\"'\u{FEFF}".contains(c));
                let words = words.filter(|word| !WRAPPER.split(' ').any(|known| known == *word));
                let words: Vec<&str> = words.collect();
                self.text(&words.join(" "), place, true);
            }
            Event::Close(place) => {
                self.close(place);
                self.level -= 1;
            }
        }
    }

    fn text(&mut self, value: &str, place: Range<usize>, is_editable: bool) {
        if !value.trim().is_empty() {
            self.xmp.texts.push(Text {
                value: value.to_owned(),
                place,
                is_editable,
            });
        }
    }

    fn open(&mut self, name: &QName, attributes: Vec<Attribute>, place: Range<usize>) {
        self.level += 1;
        if types_of(name).is_none() {
            self.text(&name.local, place.clone(), false);
        }
        for attribute in &attributes {
            let Attribute { name, value, .. } = attribute;
            let (is_known, is_default) = if *name.namespace == *XMLNS {
                let known = (&*name.local, &**value);
                let is_known = schemas().any(|schema| (schema.0, schema.1) == known);
                (is_known, is_known)
            } else {
                let is_default = matches!((&*name.local, &**value), ("lang", "x-default"));
                (types_of(name).is_some(), is_default)
            };
            if !is_known {
                self.text(&name.local, attribute.place.clone(), false);
            }
            if !is_default {
                self.text(value, attribute.value_place(), *name.namespace != *XMLNS);
            }
        }
        if name.is(RDF, "RDF") && self.rdf == 0 {
            self.rdf = self.level;
        } else if self.rdf != 0 && self.level == self.rdf + 1 {
            let properties = attributes
                .into_iter()
                .filter(|attribute| is_outside_rdf(&attribute.name))
                .map(|attribute| Property {
                    name: attribute.name,
                    value: attribute.value,
                    array: b'-',
                    is_structure: false,
                    place: attribute.place,
                });
            self.xmp.properties.extend(properties);
        } else if self.rdf != 0 && self.level == self.rdf + 2 {
            self.property = Some(Property {
                name: name.clone(),
                value: String::new(),
                array: b'-',
                is_structure: attributes
                    .iter()
                    .any(|attribute| is_outside_rdf(&attribute.name)),
                place,
            });
        } else if let Some(property) = &mut self.property {
            property.is_structure |= is_outside_rdf(name);
            let is_array =
                *name.namespace == *RDF && is_one_of(name.local.as_bytes(), "Alt Seq Bag");
            if self.level == self.rdf + 3 && is_array {
                property.array = name.local.as_bytes()[0];
            }
            if property.name.is(EXTENSION, "schemas") {
                if self.level == self.rdf + 4 {
                    self.extension += 1;
                }
                if let Some(is_namespace) = declares_namespace(name) {
                    self.declaration = Some(Declaration {
                        level: self.level,
                        start: property.value.len(),
                        is_namespace,
                    });
                }
                for attribute in attributes {
                    if let Some(is_namespace) = declares_namespace(&attribute.name) {
                        self.declare(&attribute.value, is_namespace);
                    }
                }
            }
        }
    }

    fn declare(&mut self, text: &str, is_namespace: bool) {
        let text = text.trim().to_owned();
        if is_namespace {
            self.xmp.extensions.insert(text, self.extension);
        } else {
            self.xmp.declared.insert((text, self.extension));
        }
    }

    fn close(&mut self, place: Range<usize>) {
        let Some(mut property) = self.property.take() else {
            return;
        };
        if let Some(declaration) = &self.declaration
            && declaration.level == self.level
        {
            let text = property.value.get(declaration.start..).unwrap_or_default();
            self.declare(text, declaration.is_namespace);
            self.declaration = None;
        }
        if self.level == self.rdf + 2 {
            property.value = property.value.trim().to_owned();
            property.place.end = place.end;
            self.xmp.properties.push(property);
            return;
        }
        if self.level == self.rdf + 4 {
            property.value.push('\n');
        }
        self.property = Some(property);
    }
}

fn declares_namespace(name: &QName) -> Option<bool> {
    let is_namespace = name.is(EXTENSION_SCHEMA, "namespaceURI");
    (is_namespace || name.is(EXTENSION_PROPERTY, "name")).then_some(is_namespace)
}

impl Xmp {
    /// Reads a packet.
    ///
    /// # Errors
    ///
    /// [`CosError::Malformed`] when the packet is not well-formed XML with
    /// namespaces. The other errors are a limit or a stop of the read.
    pub fn parse(packet: &str, limits: &CosLimits) -> Result<Self> {
        let mut reader = Reader {
            xmp: Xmp::default(),
            level: 0,
            rdf: 0,
            property: None,
            extension: 0,
            declaration: None,
        };
        read(packet, limits, &mut |event| reader.event(event))?;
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
        let Some(bytes) = skip_damage(doc.decode_stream(&stream))? else {
            return Ok(Err("the stream data is damaged"));
        };
        match decode(&bytes).and_then(|packet| Xmp::parse(&packet, doc.limits())) {
            Ok(xmp) => Ok(Ok(xmp)),
            Err(CosError::Malformed { reason, .. }) => Ok(Err(reason)),
            Err(error) => Err(error),
        }
    }

    pub(super) fn without(
        packet: &[u8],
        namespaces: &[&str],
        limits: &CosLimits,
    ) -> Result<String> {
        let text = decode(packet)?;
        let xmp = Xmp::parse(&text, limits)?;
        let cuts = xmp.properties.into_iter();
        let cuts = cuts.filter(|property| namespaces.contains(&&*property.name.namespace));
        let cuts = cuts.map(|cut| (cut.place, String::new())).collect();
        Ok(replaced(&text, cuts))
    }

    /// Returns the value of a property. The items of an array are lines.
    pub fn get(&self, namespace: &str, local: &str) -> Option<&str> {
        let mut properties = self.properties.iter();
        properties
            .find(|property| property.name.is(namespace, local))
            .map(|property| property.value.as_str())
    }

    /// Returns the first reason why PDF/A-2 does not permit the packet (ISO
    /// 19005-2, 6.6.2.3). Each property must occur one time, and belong to a
    /// predefined schema or to an extension schema of the packet. The check
    /// reads the array type of each predefined value, and the format of a
    /// date, a MIME type and a Boolean.
    pub fn archive_defect(&self) -> Option<String> {
        let defect = |name: &QName, reason| Some(format!("the property {} {reason}", name.local));
        let names: Vec<&QName> = self.properties.iter().map(|item| &item.name).collect();
        let names = sorted_by(names, |a, b| a.cmp(b));
        if let Some(pair) = names.windows(2).find(|pair| pair[0] == pair[1]) {
            return defect(pair[0], "occurs two times");
        }
        self.properties.iter().find_map(|property| {
            let name = &property.name;
            let is_declared = || {
                let extension = self.extensions.get(&*name.namespace);
                extension
                    .is_some_and(|&number| self.declared.contains(&(name.local.clone(), number)))
            };
            let reason = match types_of(name) {
                Some("") if *name.namespace != *PDFUA_ID => return None,
                Some(types) if !types.is_empty() => {
                    if property.fits(types) {
                        return None;
                    }
                    "has a value of another type"
                }
                _ if is_declared() => return None,
                _ if names_of(&name.namespace) == "*" => return None,
                _ => "belongs to no schema",
            };
            defect(name, reason)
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
