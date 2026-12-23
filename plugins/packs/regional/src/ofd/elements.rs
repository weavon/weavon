//! The elements of an XML file, in their order. A page of a document has
//! thousands of small elements, and a tree of them uses most of the fuel.

use std::borrow::Cow;

use weavon_core::shared::xml_scan::{
    Attributes, Kind, Scanner, end_name, predefined_or_char_reference, split_name,
};
use weavon_plugin_kit::work::Work;
use weavon_plugin_kit::xml::{MAX_DEPTH, local};
use weavon_plugin_sdk::Failure;

/// The measured fuel to skip an element with no content.
const UNITS_PER_SKIPPED_EVENT: u64 = 950;
const UNITS_PER_REFERENCE: u64 = 1_300;
const UNITS_PER_HIDDEN_EVENT: u64 = 500;
const UNITS_PER_ATTRIBUTE_BYTE: u64 = 25;
/// The fuel of the output has the cost of a usual element.
const USUAL_ATTRIBUTE_BYTES: usize = 200;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Element<'x> {
    tag: &'x str,
    name: &'x str,
}

impl<'x> Element<'x> {
    pub(crate) fn name(&self) -> &'x str {
        local(self.name)
    }

    pub(crate) fn attributes<const N: usize>(
        &self,
        names: [&str; N],
    ) -> Result<[Option<&'x str>; N], Failure> {
        let mut values = [None; N];
        let mut attributes = Attributes::new(self.tag, self.name.len());
        while let Some(attribute) = attributes.read().map_err(|_| Failure::Malformed)? {
            let slot = names.iter().position(|name| *name == attribute.name);
            if let Some(value) = slot.and_then(|slot| values.get_mut(slot)) {
                *value = Some(attribute.value);
            }
        }
        Ok(values)
    }
}

/// An identifier of a document, of the type `ST_ID` or `ST_RefID`.
pub(crate) fn id(text: Option<&str>) -> Option<u32> {
    text?.trim_ascii().parse().ok()
}

enum Event<'x> {
    Start(Element<'x>),
    Text(Cow<'x, str>),
    End,
}

/// The caller reads each element of [`Elements::child`] to its end, with
/// `child`, `text`, or `skip`.
pub(crate) struct Elements<'x> {
    xml: &'x str,
    scanner: Scanner<'x>,
    open: Vec<&'x str>,
    is_empty_tag: bool,
    work: &'x Work,
}

impl<'x> Elements<'x> {
    pub(crate) fn new(xml: &'x str, work: &'x Work) -> Self {
        Elements {
            xml,
            scanner: Scanner::new(xml.as_bytes()),
            open: Vec::new(),
            is_empty_tag: false,
            work,
        }
    }

    fn next(&mut self) -> Result<Event<'x>, Failure> {
        if std::mem::take(&mut self.is_empty_tag) {
            self.open.pop();
            return Ok(Event::End);
        }
        loop {
            let token = self.scanner.read().map_err(|_| Failure::Malformed)?;
            let body = self.xml.get(token.body).unwrap_or_default();
            match token.kind {
                Kind::Start | Kind::Empty => {
                    if self.open.len() == MAX_DEPTH {
                        return Err(Failure::Limit);
                    }
                    let more = body.len().saturating_sub(USUAL_ATTRIBUTE_BYTES);
                    self.work.spend(more, UNITS_PER_ATTRIBUTE_BYTE)?;
                    let (name, _) = split_name(body);
                    self.open.push(name);
                    self.is_empty_tag = token.kind == Kind::Empty;
                    return Ok(Event::Start(Element { tag: body, name }));
                }
                Kind::End if self.open.pop() == Some(end_name(body)) => return Ok(Event::End),
                Kind::End | Kind::Eof => return Err(Failure::Malformed),
                Kind::Text | Kind::CData => return Ok(Event::Text(body.into())),
                Kind::Reference => {
                    self.work.spend(1, UNITS_PER_REFERENCE)?;
                    let text = match predefined_or_char_reference(body) {
                        Some(Ok(ch)) => ch.to_string(),
                        _ => return Err(Failure::Malformed),
                    };
                    return Ok(Event::Text(text.into()));
                }
                Kind::Comment | Kind::Pi | Kind::Declaration | Kind::Doctype => {
                    self.work.spend(1, UNITS_PER_HIDDEN_EVENT)?;
                }
            }
        }
    }

    pub(crate) fn child(&mut self) -> Result<Option<Element<'x>>, Failure> {
        loop {
            match self.next()? {
                Event::Start(element) => return Ok(Some(element)),
                Event::End => return Ok(None),
                Event::Text(_) => {}
            }
        }
    }

    pub(crate) fn text(&mut self) -> Result<Cow<'x, str>, Failure> {
        let depth = self.open.len();
        let mut all = Cow::Borrowed("");
        loop {
            match self.next()? {
                Event::Text(text) if all.is_empty() => all = text,
                Event::Text(text) => all.to_mut().push_str(&text),
                Event::End if self.open.len() < depth => return Ok(all),
                Event::Start(_) | Event::End => {}
            }
        }
    }

    pub(crate) fn skip(&mut self) -> Result<(), Failure> {
        let depth = self.open.len();
        while self.open.len() >= depth {
            self.work.spend(1, UNITS_PER_SKIPPED_EVENT)?;
            self.next()?;
        }
        Ok(())
    }
}
