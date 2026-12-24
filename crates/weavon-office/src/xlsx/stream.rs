//! A reader for the plain XML that spreadsheet programs write for rows and
//! shared strings. It gives borrowed text and builds no tree.
//!
//! The reader gives up on each form that it does not know. The caller then
//! parses the part as a tree, which gives the exact error for bad XML.

use std::borrow::Cow;

use weavon_archive::xml::{QName, XmlBudget, XmlElement, XmlNode, first_invalid_xml_char};
use weavon_ast::Text;
use weavon_core::shared::xml_scan;

use crate::package::PartXml;

const NODE_BYTES: usize = std::mem::size_of::<XmlNode>();
const ATTR_BYTES: usize = std::mem::size_of::<(QName, Text)>();
const MAX_ATTRS: usize = 16;

/// The XML needs the tree parser.
pub(super) struct NotPlain;

type Plain<T> = Result<T, NotPlain>;

enum Event<'a> {
    Open(&'a str),
    Close,
    Text(Cow<'a, str>),
}

/// Reads the children of one container element.
pub(super) struct Stream<'a> {
    /// The input up to the end of the start tag of the container.
    head: &'a str,
    /// The input after the last event.
    rest: &'a str,
    /// The names of the open elements. The first is the container.
    open: Vec<&'a str>,
    attrs: Vec<(&'a str, &'a str)>,
    /// The last start tag ended with `/>`.
    empty: bool,
    after_text: bool,
    /// The prefix and the full name of the first attribute with a prefix.
    prefixed: Option<(&'a str, &'a str)>,
    /// The bytes that the tree parser counts for the same nodes.
    used: usize,
    /// The bytes that stay in the budget.
    left: usize,
    budget: XmlBudget,
}

impl<'a> Stream<'a> {
    /// Starts after the start tag of the only `container` in `text`.
    pub(super) fn open(text: &'a str, container: &'static str, budget: &XmlBudget) -> Option<Self> {
        let name_at = text.find(container)?;
        let (before, tag) = text.split_at_checked(name_at)?;
        let prolog = before.strip_suffix('<')?;
        let after_declaration = if prolog.starts_with("<?") {
            prolog.split_once("?>")?.1
        } else {
            prolog
        };
        let name_end = tag.as_bytes().get(container.len())?;
        let tag_end = tag.find('>')?;
        if after_declaration.contains("<!")
            || after_declaration.contains("<?")
            || !(*name_end == b'>' || xml_scan::is_space(*name_end))
            || tag.as_bytes().get(tag_end.checked_sub(1)?) == Some(&b'/')
            || first_invalid_xml_char(text).is_some()
        {
            return None;
        }
        let (head, rest) = text.split_at_checked(name_at + tag_end + 1)?;
        Some(Self {
            head,
            rest,
            open: vec![container],
            attrs: Vec::new(),
            empty: false,
            after_text: false,
            prefixed: None,
            used: 0,
            left: budget.remaining(),
            budget: budget.clone(),
        })
    }

    /// Returns the part without the children of the container, after a read
    /// to the end of the container. Counts the whole part in the budget.
    ///
    /// The result is `None` when the tree parser refuses the rest of the
    /// part, or when the container is not at `depth` below the root.
    pub(super) fn finish(self, container: &str, depth: usize) -> Option<PartXml> {
        if !self.open.is_empty() || self.rest.contains(container) {
            return None;
        }
        let mut shell = self.head.to_owned();
        let mut added = self.used;
        if let Some((_, name)) = self.prefixed {
            // This element makes the tree parser resolve the prefix.
            weavon_data::push_slices(&mut shell, &["<c ", name, "=\"\"/>"]);
            added = added.checked_sub(NODE_BYTES + 1 + ATTR_BYTES + name.len())?;
        }
        weavon_data::push_slices(&mut shell, &["</", container, ">", self.rest]);
        let mut budget = XmlBudget::new(self.budget.limits);
        budget.external_entities = self.budget.external_entities;
        budget.limits.max_dom_bytes = self.left.checked_sub(added)?;
        let part = PartXml::parse(&shell, &budget).ok()?;
        let found =
            |element: &XmlElement| element.name.prefix.is_none() && element.name.local == container;
        if !(if depth == 0 {
            found(&part.root)
        } else {
            part.root.elements().any(found)
        }) {
            return None;
        }
        self.budget
            .commit(added.checked_add(usize::try_from(budget.memory.used()).ok()?)?);
        Some(part)
    }

    /// The value of an attribute of the last element of [`Stream::child`].
    pub(super) fn attr(&self, name: &str) -> Option<&'a str> {
        self.attrs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|&(_, value)| value)
    }

    /// Moves to the next child of the open element and returns its name, or
    /// closes the element.
    pub(super) fn child(&mut self) -> Plain<Option<&'a str>> {
        loop {
            match self.next()? {
                Event::Open(name) => return Ok(Some(name)),
                Event::Close => return Ok(None),
                Event::Text(_) => {}
            }
        }
    }

    /// Closes the open element and returns the text that is its direct child.
    pub(super) fn text(&mut self) -> Plain<Cow<'a, str>> {
        let mut out = Cow::Borrowed("");
        loop {
            match self.next()? {
                Event::Open(_) => self.skip()?,
                Event::Close => return Ok(out),
                Event::Text(text) if out.is_empty() => out = text,
                Event::Text(text) => out.to_mut().push_str(&text),
            }
        }
    }

    /// Closes the open element.
    pub(super) fn skip(&mut self) -> Plain<()> {
        let depth = self.open.len();
        while self.open.len() >= depth {
            self.next()?;
        }
        Ok(())
    }

    fn next(&mut self) -> Plain<Event<'a>> {
        if std::mem::take(&mut self.empty) {
            self.open.pop();
            return Ok(Event::Close);
        }
        let text = match self.rest.as_bytes() {
            [b'<', b'/', ..] => {
                let name = self.open.pop().ok_or(NotPlain)?;
                self.rest = self
                    .rest
                    .get(2..)
                    .and_then(|rest| rest.strip_prefix(name)?.strip_prefix('>'))
                    .ok_or(NotPlain)?;
                self.after_text = false;
                return Ok(Event::Close);
            }
            [b'<', ..] => return self.start_tag().map(Event::Open),
            [b'&', ..] => {
                self.take(1)?;
                let name = self.until(|byte| matches!(byte, b';' | b'<' | b'&'))?;
                self.byte(b';')?;
                xml_scan::predefined_or_char_reference(name)
                    .and_then(Result::ok)
                    .ok_or(NotPlain)?
                    .to_string()
                    .into()
            }
            _ => xml_scan::normalize_text(self.until(|byte| matches!(byte, b'<' | b'&'))?),
        };
        if !std::mem::replace(&mut self.after_text, true) {
            self.used = self.used.saturating_add(NODE_BYTES);
        }
        self.count(text.len())?;
        Ok(Event::Text(text))
    }

    fn start_tag(&mut self) -> Plain<&'a str> {
        self.take(1)?;
        let name = self.name()?;
        let limits = &self.budget.limits;
        if self.open.len() + 1 >= limits.max_depth {
            return Err(NotPlain);
        }
        self.attrs.clear();
        self.after_text = false;
        self.count(NODE_BYTES + name.len())?;
        self.open.push(name);
        loop {
            let spaces = self.until(|byte| !xml_scan::is_space(byte))?;
            match self.rest.as_bytes() {
                [b'>', ..] => {
                    self.take(1)?;
                    return Ok(name);
                }
                [b'/', b'>', ..] => {
                    self.take(2)?;
                    self.empty = true;
                    return Ok(name);
                }
                _ if spaces.is_empty() || self.attrs.len() == MAX_ATTRS => return Err(NotPlain),
                _ => self.attribute()?,
            }
        }
    }

    fn attribute(&mut self) -> Plain<()> {
        let start = self.rest;
        let mut key = self.name()?;
        if self.rest.starts_with(':') {
            let prefix = key;
            self.take(1)?;
            self.name()?;
            key = start.get(..start.len() - self.rest.len()).ok_or(NotPlain)?;
            let (first, _) = *self.prefixed.get_or_insert((prefix, key));
            if prefix == "xmlns" || prefix != first {
                return Err(NotPlain);
            }
        }
        let quote = match self.rest.as_bytes() {
            [b'=', quote @ (b'"' | b'\''), ..] => *quote,
            _ => return Err(NotPlain),
        };
        self.take(2)?;
        let value = self.until(|byte| byte == quote || matches!(byte, b'<' | b'&'))?;
        self.byte(quote)?;
        if key == "xmlns"
            || value.len() > self.budget.limits.max_attr_bytes
            || self.attr(key).is_some()
        {
            return Err(NotPlain);
        }
        self.attrs.push((key, value));
        self.count(ATTR_BYTES + key.len() + value.len())
    }

    /// Reads an ASCII name without a colon.
    fn name(&mut self) -> Plain<&'a str> {
        let name = self
            .until(|byte| !(byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')))?;
        match name.as_bytes() {
            [b'_' | b'a'..=b'z' | b'A'..=b'Z', ..] => Ok(name),
            _ => Err(NotPlain),
        }
    }

    /// Takes the input before the first byte that `stop` selects.
    fn until(&mut self, stop: impl Fn(u8) -> bool) -> Plain<&'a str> {
        let length = self.rest.bytes().position(stop).ok_or(NotPlain)?;
        self.take(length)
    }

    fn byte(&mut self, byte: u8) -> Plain<()> {
        if self.take(1)?.as_bytes() == [byte] {
            Ok(())
        } else {
            Err(NotPlain)
        }
    }

    fn take(&mut self, length: usize) -> Plain<&'a str> {
        let (taken, rest) = self.rest.split_at_checked(length).ok_or(NotPlain)?;
        self.rest = rest;
        Ok(taken)
    }

    /// Counts `bytes`, and stops a part that is too large for the budget.
    fn count(&mut self, bytes: usize) -> Plain<()> {
        self.used = self.used.saturating_add(bytes);
        if self.used > self.left {
            return Err(NotPlain);
        }
        Ok(())
    }
}
