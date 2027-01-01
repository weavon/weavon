//! The values of the properties of a packet, as RDF gives them (ISO
//! 16684-1, 7).

use crate::gather::{Gather as _, Put as _};
use crate::pdfx::xml::{Attribute, QName, RDF, XML, XMLNS};
use crate::sort::sorted_by;
use crate::syntax::is_one_of;

pub(super) enum Value {
    Text(String),
    /// `B`, `S` or `A` for an unordered, an ordered or an alternative array.
    Array(u8, Vec<Item>),
    Structure(Vec<(QName, Value)>),
}

pub(super) struct Item {
    pub(super) value: Value,
    pub(super) has_language: bool,
}

/// Returns a name that occurs two times or more.
pub(super) fn repeated(names: Vec<&QName>) -> Option<&QName> {
    let names = sorted_by(names, |a, b| a.key().cmp(&b.key()));
    let next = names.iter().skip(1);
    let mut pairs = names.iter().zip(next);
    pairs.find_map(|(name, next)| (name.key() == next.key()).then_some(*name))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Outside,
    Rdf,
    /// An element whose attributes and children are properties.
    Node,
    /// A property or an array item.
    Holder,
    /// A property or an array item that is also a node.
    Structure,
    Array(u8),
    Unknown,
}

struct Frame {
    kind: Kind,
    name: QName,
    text: String,
    value: Option<Value>,
    fields: Vec<(QName, Value)>,
    items: Vec<Item>,
    has_language: bool,
}

#[derive(Default)]
pub(super) struct Builder {
    stack: Vec<Frame>,
    pub(super) has_rdf: bool,
    pub(super) defect: Option<&'static str>,
}

const NOT_RDF: &str = "an element or an attribute has no place in RDF";
const MIXED: &str = "a property has text and elements together";

impl Builder {
    pub(super) fn refuse(&mut self, defect: &'static str) {
        self.defect.get_or_insert(defect);
    }

    fn is_top(&self) -> bool {
        matches!(self.stack.last(), Some(frame) if frame.kind == Kind::Rdf)
    }

    pub(super) fn is_unknown_element(&self) -> bool {
        matches!(self.stack.last(), Some(frame) if frame.kind == Kind::Unknown)
    }

    pub(super) fn is_in_rdf(&self) -> bool {
        self.has_rdf && !self.stack.iter().all(|frame| frame.kind == Kind::Outside)
    }

    pub(super) fn open(&mut self, name: &QName, attributes: &[Attribute]) {
        let is_rdf = *name.namespace == *RDF;
        let is_item = is_rdf
            && (name.local == "li"
                || name
                    .local
                    .strip_prefix('_')
                    .is_some_and(|number| number.parse::<u32>().is_ok()));
        let is_array = is_rdf && is_one_of(name.local.as_bytes(), "Bag Seq Alt");
        let is_node = name.is(RDF, "Description");
        let is_top = self.is_top();
        let is_resource = attributes
            .iter()
            .any(|attribute| attribute.name.is(RDF, "parseType") && attribute.value == "Resource");
        let holder = match is_resource {
            true => Kind::Structure,
            false => Kind::Holder,
        };
        let parent = self.stack.last().map_or(Kind::Outside, |frame| frame.kind);
        let kind = match parent {
            Kind::Outside if name.is(RDF, "RDF") => {
                if std::mem::replace(&mut self.has_rdf, true) {
                    self.refuse(cold!("the packet has two RDF elements"));
                }
                Kind::Rdf
            }
            Kind::Outside => Kind::Outside,
            Kind::Rdf | Kind::Holder if is_node => Kind::Node,
            Kind::Holder if is_array => Kind::Array(name.local.as_bytes()[0]),
            Kind::Node | Kind::Structure if !is_rdf || name.local == "value" => holder,
            Kind::Array(_) if is_item => holder,
            _ => {
                self.refuse(NOT_RDF);
                Kind::Unknown
            }
        };
        let mut frame = Frame {
            kind,
            name: name.clone(),
            text: String::new(),
            value: None,
            fields: Vec::new(),
            items: Vec::new(),
            has_language: false,
        };
        if !matches!(kind, Kind::Outside | Kind::Rdf | Kind::Unknown) {
            for attribute in attributes {
                self.attribute(&mut frame, attribute, is_top);
            }
        }
        self.stack.put(frame);
    }

    #[inline(never)]
    fn attribute(&mut self, frame: &mut Frame, attribute: &Attribute, is_top: bool) {
        let Attribute { name, value, .. } = attribute;
        let text = || Value::Text(value.clone());
        let is_holder = matches!(frame.kind, Kind::Holder | Kind::Structure);
        let is_permitted = match (&*name.namespace, &*name.local) {
            (XMLNS, _) => true,
            (XML, "lang") if is_holder => {
                frame.has_language = true;
                true
            }
            (XML, "space") => true,
            ("" | RDF, "about") => is_top,
            (RDF, "nodeID") => !matches!(frame.kind, Kind::Array(_)),
            (RDF, "datatype") => is_holder,
            (RDF, "parseType") => is_holder && value == "Resource",
            (RDF, "resource" | "value") if frame.kind == Kind::Holder && frame.value.is_none() => {
                frame.value = Some(text());
                true
            }
            ("" | XML | RDF, _) => false,
            _ if matches!(frame.kind, Kind::Array(_)) => false,
            _ => {
                frame.fields.push((name.clone(), text()));
                true
            }
        };
        if !is_permitted {
            self.refuse(NOT_RDF);
        }
    }

    pub(super) fn text(&mut self, text: &str) {
        match self.stack.last_mut() {
            Some(frame) if frame.kind == Kind::Holder => frame.text.push_str(text),
            Some(frame) if frame.kind == Kind::Outside => {}
            _ if text.trim().is_empty() => {}
            _ => self.refuse(MIXED),
        }
    }

    /// Ends the last element. Returns the value of a property of the
    /// resource that the packet describes.
    #[inline(never)]
    pub(super) fn close(&mut self) -> Option<Value> {
        let mut frame = self.stack.pop()?;
        let value = match frame.kind {
            Kind::Outside | Kind::Rdf | Kind::Unknown => return None,
            Kind::Array(kind) => Value::Array(kind, frame.items),
            Kind::Node | Kind::Structure => self.structure(frame.fields),
            Kind::Holder => {
                let is_blank = frame.text.trim().is_empty();
                match frame.value.take() {
                    Some(value) if is_blank && frame.fields.is_empty() => value,
                    None if frame.fields.is_empty() => Value::Text(frame.text),
                    None if is_blank => self.structure(frame.fields),
                    _ => {
                        self.refuse(MIXED);
                        return None;
                    }
                }
            }
        };
        let is_property = matches!(self.stack.as_slice(), [.., rdf, _] if rdf.kind == Kind::Rdf);
        let parent = self.stack.last_mut()?;
        match parent.kind {
            Kind::Node if is_property => return Some(value),
            Kind::Node | Kind::Structure => parent.fields.push((frame.name, value)),
            Kind::Holder => {
                if parent.value.replace(value).is_some() {
                    self.refuse(cold!("a property has two values"));
                }
            }
            Kind::Array(_) => parent.items.put(Item {
                value,
                has_language: frame.has_language,
            }),
            _ => {}
        }
        None
    }

    /// A node with a `rdf:value` is that value with qualifiers (ISO 16684-1,
    /// 7.8).
    fn structure(&mut self, mut fields: Vec<(QName, Value)>) -> Value {
        if repeated(fields.iter().map(|(name, _)| name).gather()).is_some() {
            self.refuse(cold!("a structure has the same field two times"));
        }
        match fields.iter().position(|(name, _)| name.is(RDF, "value")) {
            Some(at) => fields.swap_remove(at).1,
            None => Value::Structure(fields),
        }
    }
}
