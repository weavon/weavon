//! The elements of an XML file, in their order. A page of a document has
//! thousands of small elements, and a tree of them uses most of the fuel.

use std::borrow::Cow;

use weavon_core::shared::xml_scan::{
    Attributes, Kind, Scanner, end_name, predefined_or_char_reference, split_name,
};
use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Kept, Work, check_fuel, push_text};
use weavon_plugin_kit::xml::{MAX_DEPTH, local};
use weavon_plugin_sdk::Failure;

/// The measured fuel to skip an element with no content.
const UNITS_PER_SKIPPED_EVENT: u64 = 950;
const UNITS_PER_REFERENCE: u64 = 1_300;
const UNITS_PER_HIDDEN_EVENT: u64 = 500;
const UNITS_PER_ATTRIBUTE_BYTE: u64 = 25;
/// The fuel of the output has the cost of a usual element.
const USUAL_ATTRIBUTE_BYTES: usize = 200;
/// The measured fuel to find the end of a part of the file, for each byte.
const UNITS_PER_SCANNED_BYTE: u64 = 60;
/// The measured fuel to compare the bytes of a long tag or name.
const UNITS_PER_TAG_BYTE: u64 = 90;
/// The measured fuel to find the spaces at the ends of a long text.
const UNITS_PER_TEXT_BYTE: u64 = 60;

/// Asks the host for `units` of fuel for each byte of `text` when it is long.
fn check_long(text: &str, units: u64) -> Result<(), Failure> {
    const LONG_BYTES: usize = 1 << 8;
    if text.len() > LONG_BYTES {
        check_fuel(text.len() as u64 * units)?;
    }
    Ok(())
}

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
        check_long(self.tag, UNITS_PER_TAG_BYTE)?;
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
    parse_number(text?.trim_ascii())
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
    /// The events after the last question to the host.
    events: usize,
}

impl<'x> Elements<'x> {
    pub(crate) fn new(xml: &'x str, work: &'x Work) -> Self {
        Elements {
            xml,
            scanner: Scanner::new(xml.as_bytes()),
            open: Vec::new(),
            is_empty_tag: false,
            work,
            events: 0,
        }
    }

    /// Asks the host for the fuel of the next events and of the search for the ends of all
    /// the parts from `at`.
    fn check_events(&mut self, at: usize) -> Result<(), Failure> {
        const EVENTS: usize = 64;
        if self.events.is_multiple_of(EVENTS) {
            let rest = self.xml.len().saturating_sub(at);
            check_fuel(rest as u64 * UNITS_PER_SCANNED_BYTE)?;
        }
        self.events += 1;
        Ok(())
    }

    fn next(&mut self) -> Result<Event<'x>, Failure> {
        if self.events == 0 {
            self.check_events(0)?;
        }
        if std::mem::take(&mut self.is_empty_tag) {
            self.open.pop();
            return Ok(Event::End);
        }
        loop {
            let token = self.scanner.read().map_err(|_| Failure::Malformed)?;
            self.check_events(token.body.end)?;
            let body = self.xml.get(token.body).unwrap_or_default();
            if matches!(token.kind, Kind::Start | Kind::Empty | Kind::End) {
                check_long(body, UNITS_PER_TAG_BYTE)?;
            }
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
                Event::Text(text) => {
                    let mut joined = Kept::new(match all {
                        Cow::Borrowed(all) => copy(all),
                        Cow::Owned(all) => all,
                    });
                    push_text(&mut joined, &text)?;
                    all = Cow::Owned(Kept::into_inner(joined));
                }
                Event::End if self.open.len() < depth => {
                    check_long(&all, UNITS_PER_TEXT_BYTE)?;
                    return Ok(all);
                }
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
