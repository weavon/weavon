//! Builds a document tree from XML events.
//! The parser uses the error text of `xml-conduit` in `tests/replay/parse-errors.txt`.

use std::collections::{BTreeSet, HashMap};
use weavon_ast::slicing::EditExt as _;

use weavon_core::shared::show_string;
use weavon_core::shared::xml_scan::{self, Error as ScanError, Kind, Scanner};

mod subset;
use subset::parse_subset;

/// The largest number of bytes that entity references can add to one document.
const MAX_ENTITY_BYTES: usize = 16 << 20;

/// The largest number of entity declarations in one document.
const MAX_ENTITIES: usize = 100_000;

/// An element name with its namespace, as `xml-conduit` gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Name {
    pub(crate) local: String,
    pub(crate) namespace: Option<String>,
    pub(crate) prefix: Option<String>,
}

/// One child of an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Element(XmlElement),
    Text(String),
}

/// An element. The attributes are keyed by local name, sorted by name, as
/// `getAttributes` of the upstream code keys them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XmlElement {
    pub(crate) name: Name,
    pub(crate) attributes: Vec<(String, String)>,
    pub(crate) children: Vec<Node>,
}

impl XmlElement {
    /// The element children with the given local name (`getChildren`).
    pub(crate) fn children_named<'a>(
        &'a self,
        local: &'a str,
    ) -> impl Iterator<Item = &'a XmlElement> {
        self.elements().filter(move |e| e.name.local == local)
    }

    /// All element children (`allChildren`).
    pub(crate) fn elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// The text children joined (`getTextContent`).
    pub(crate) fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|node| match node {
                Node::Text(text) => Some(text.as_str()),
                Node::Element(_) => None,
            })
            .collect()
    }

    /// The value of an attribute.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
            .ok()
            .and_then(|idx| self.attributes.get(idx))
            .map(|(_, v)| v.as_str())
    }
}

/// An XML error: the text after `CiteprocXMLError: `. Boxed to 8 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::box_collection,
    reason = "the box keeps `XmlError` at 8 bytes, so each parser `Result` stays small"
)]
pub(crate) struct XmlError(pub(crate) Box<String>);

impl XmlError {
    #[cold]
    #[inline(never)]
    fn new(message: String) -> Self {
        Self(Box::new(message))
    }
}

/// Parses a document and returns its root element.
pub(crate) fn parse_document(input: &str, max_depth: usize) -> Result<XmlElement, XmlError> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let parser = Parser::new(input, max_depth);
    if input.starts_with('\u{feff}') {
        // The scanner drops a byte order mark, but the oracle reads a second one as text.
        let end = input.find('<').unwrap_or(input.len());
        let text = input.get(..end).unwrap_or(input).to_owned();
        return Err(parser.after_root(ShownEvent::Content(text), 0, end));
    }
    parser.run()
}

/// An event of the `xml-conduit` stream, for error texts.
enum ShownEvent {
    Begin(Name, Vec<(Name, String)>),
    End(Name),
    Content(String),
}

struct Open {
    element: XmlElement,
    /// Previous namespace URIs for the prefixes bound on this element (`""` for default).
    bindings: Vec<(String, Option<String>)>,
}

struct Parser<'a> {
    input: &'a str,
    max_depth: usize,
    stack: Vec<Open>,
    root: Option<XmlElement>,
    /// Active namespace binding for each prefix (`""` for default).
    namespaces: HashMap<String, String>,
    entities: Vec<(String, String)>,
    entity_bytes: usize,
    /// A document type declaration was read.
    seen_doctype: bool,
    /// The entities that are expanding now.
    expanding: Vec<String>,
    /// The oracle reports all unresolved entities after the other errors.
    unresolved: BTreeSet<String>,
}

/// Why the replacement text of an entity does not expand.
enum FragmentError {
    /// An error that the oracle shows as it is.
    Keep(XmlError),
    /// An error that the oracle shows as the entity being unresolved.
    Unresolved,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str, max_depth: usize) -> Self {
        Parser {
            input,
            max_depth,
            stack: Vec::new(),
            root: None,
            namespaces: HashMap::new(),
            entities: Vec::new(),
            entity_bytes: 0,
            seen_doctype: false,
            expanding: Vec::new(),
            unresolved: BTreeSet::new(),
        }
    }

    fn run(mut self) -> Result<XmlElement, XmlError> {
        let mut reader = Scanner::new(self.input.as_bytes()).open_dtd_markup();
        loop {
            let start = reader.position();
            let event = reader
                .read()
                .map_err(|error| self.scan_error(error, start, reader.position()))?;
            let end = reader.position();
            let tag = self.input.get(event.body.start..end).unwrap_or("");
            let body = self.input.get(event.body).unwrap_or("");
            match event.kind {
                Kind::Start | Kind::Empty => self.start(tag, start, end)?,
                Kind::End => {
                    let local = xml_scan::end_name(body);
                    if name_length(local) == 0 {
                        return Err(self.name_error("close tag", start + 2));
                    }
                    self.end(local, start, end)?;
                }
                Kind::Text => {
                    if body.starts_with('&') {
                        return Err(self.text_error(ValueError::Syntax, start));
                    }
                    self.text(&xml_scan::normalize_text(body), start, end)?;
                }
                Kind::CData => self.text(body, start, end)?,
                Kind::Reference => match self.simple_reference(body) {
                    Some(text) => {
                        let text = text.map_err(|e| self.text_error(e, start))?;
                        self.text(&text, start, end)?;
                    }
                    None => self.content_entity(body, start, end)?,
                },
                Kind::Doctype => self.doctype(start, end)?,
                Kind::Pi => {
                    if xml_scan::split_name(body).0.is_empty() {
                        return Err(parse_error(
                            &["instruction", "identifier"],
                            "Failed reading: takeWhile1",
                            &position(self.input, start + 2),
                        ));
                    }
                    self.declaration(start, end)?;
                }
                Kind::Declaration => self.declaration(start, end)?,
                Kind::Comment => {}
                Kind::Eof => return self.finish(),
            }
        }
    }

    fn finish(mut self) -> Result<XmlElement, XmlError> {
        if let Some(open) = self.stack.last() {
            return Err(XmlError::new(weavon_data::concat3(
                "Expected end element for: ",
                &show_name(&open.element.name),
                ", but received: EventEndDocument",
            )));
        }
        let root = self
            .root
            .take()
            .ok_or_else(|| XmlError::new("Missing root element".to_owned()))?;
        if self.unresolved.is_empty() {
            return Ok(root);
        }
        let names: Vec<String> = self
            .unresolved
            .iter()
            .map(|name| show_string(name))
            .collect();
        Err(XmlError::new(weavon_data::concat3(
            "UnresolvedEntityException (fromList [",
            &names.join(","),
            "])",
        )))
    }

    /// Checks the attributes of `<?xml ...?>`. Other instructions have free text.
    fn declaration(&self, start: usize, end: usize) -> Result<(), XmlError> {
        let text = self.input.get(start + 2..end).unwrap_or("");
        let name = name_length(text);
        if name != 3 || !text.starts_with("xml") {
            return Ok(());
        }
        let (_, at) = read_attributes(text, name);
        if text.get(at..).is_some_and(|rest| rest.starts_with('?')) {
            return Ok(());
        }
        Err(self.expected_error(&["instruction", "'?'"], start + 2 + at))
    }

    fn range(&self, start: usize, end: usize) -> String {
        weavon_data::concat3(
            &(position(self.input, start)),
            "-",
            &(position(self.input, end)),
        )
    }

    fn after_root(&self, event: ShownEvent, start: usize, end: usize) -> XmlError {
        XmlError::new(weavon_data::concat3(
            &(self.range(start, end)),
            ": Found content after root element: ",
            &show_event(&event),
        ))
    }

    /// Reads a start tag. `tag` is the text between `<` and the end of `>`.
    fn start(&mut self, tag: &str, start: usize, end: usize) -> Result<(), XmlError> {
        let Tag {
            name: qname,
            attributes: raw_attributes,
            empty,
        } = read_tag(tag).map_err(|error| self.tag_error(error, start + 1))?;
        let mut bindings = Vec::new();
        let mut plain = Vec::new();
        for attr in raw_attributes {
            let name = attr.name;
            let value = self
                .attribute_value(attr.value)
                .map_err(|error| match error {
                    ValueError::Budget => budget_error(),
                    _ => self.open_tag_error(start + 1 + attr.at),
                })?;
            let prefix = match name.strip_prefix("xmlns") {
                Some("") => Some(String::new()),
                Some(rest) => rest.strip_prefix(':').map(str::to_owned),
                None => None,
            };
            if let Some(prefix) = prefix {
                let prev = self.namespaces.insert(prefix.clone(), value);
                bindings.push((prefix, prev));
            } else {
                plain.push((name.to_owned(), value));
            }
        }
        let name = self.resolve(qname, false);
        let attributes: Vec<(Name, String)> = plain
            .into_iter()
            .map(|(qname, value)| (self.resolve(&qname, true), value))
            .collect();
        if self.root.is_some() {
            return Err(self.after_root(ShownEvent::Begin(name, attributes), start, end));
        }
        if self.stack.len() >= self.max_depth {
            return Err(XmlError::new(weavon_data::wrap_u64(
                "the style is nested deeper than ",
                (self.max_depth) as u64,
                " levels (a Weavon limit)",
            )));
        }
        let mut keyed: Vec<(String, Option<String>, String)> = Vec::new();
        for (name, value) in attributes {
            // `M.mapKeys` keeps the value of the greatest name: a namespace beats none.
            match keyed.binary_search_by(|(k, _, _)| k.as_str().cmp(name.local.as_str())) {
                Ok(idx) => {
                    if let Some(slot) = keyed.get_mut(idx)
                        && slot.1 <= name.namespace
                    {
                        slot.1 = name.namespace;
                        slot.2 = value;
                    }
                }
                Err(idx) => keyed.insert(idx, (name.local, name.namespace, value)),
            }
        }
        let element = XmlElement {
            name,
            attributes: keyed.into_iter().map(|(k, _, v)| (k, v)).collect(),
            children: Vec::new(),
        };
        self.stack.push(Open { element, bindings });
        if empty {
            self.close();
        }
        Ok(())
    }

    fn close(&mut self) {
        if let Some(open) = self.stack.pop() {
            for (prefix, prev) in open.bindings.into_iter().rev() {
                match prev {
                    Some(uri) => {
                        self.namespaces.insert(prefix, uri);
                    }
                    None => {
                        self.namespaces.remove(&prefix);
                    }
                }
            }
            match self.stack.last_mut() {
                Some(parent) => parent.element.children.push(Node::Element(open.element)),
                None => self.root = Some(open.element),
            }
        }
    }

    fn end(&mut self, qname: &str, start: usize, end: usize) -> Result<(), XmlError> {
        let name = self.resolve(qname, false);
        let Some(open) = self.stack.last() else {
            return Err(self.after_root(ShownEvent::End(name), start, end));
        };
        if open.element.name != name {
            return Err(XmlError::new(weavon_data::concat5(
                &(self.range(start, end)),
                ": Expected end element for: ",
                &show_name(&open.element.name),
                ", but received: ",
                &show_event(&ShownEvent::End(name)),
            )));
        }
        self.close();
        Ok(())
    }

    fn text(&mut self, text: &str, start: usize, end: usize) -> Result<(), XmlError> {
        if text.is_empty() {
            return Ok(());
        }
        match self.stack.last_mut() {
            Some(open) => {
                match open.element.children.last_mut() {
                    Some(Node::Text(previous)) => previous.push_str(text),
                    _ => open.element.children.push(Node::Text(text.to_owned())),
                }
                Ok(())
            }
            None if text.chars().all(char::is_whitespace) => Ok(()),
            None => Err(self.after_root(ShownEvent::Content(text.to_owned()), start, end)),
        }
    }

    fn resolve(&self, qname: &str, attribute: bool) -> Name {
        let (prefix, local) = match qname.split_once(':') {
            Some((prefix, local)) => (Some(prefix), local),
            None => (None, qname),
        };
        let namespace = match prefix {
            Some("xml") => Some("http://www.w3.org/XML/1998/namespace".to_owned()),
            Some(prefix) => self.lookup(Some(prefix)),
            None if attribute => None,
            None => self.lookup(None).filter(|uri| !uri.is_empty()),
        };
        let prefix = match (prefix, &namespace) {
            (Some(prefix), None) => Some(prefix.to_owned()),
            _ => None,
        };
        Name {
            local: local.to_owned(),
            namespace,
            prefix,
        }
    }

    fn lookup(&self, prefix: Option<&str>) -> Option<String> {
        let key = prefix.unwrap_or("");
        self.namespaces.get(key).cloned()
    }

    /// Reads a document type declaration: checks its place and reads the
    /// `ENTITY` declarations of the internal subset in one pass.
    fn doctype(&mut self, start: usize, end: usize) -> Result<(), XmlError> {
        let raw = self.input.get(start..end).unwrap_or("");
        if !raw.starts_with("<!DOCTYPE") {
            return Err(parse_error(
                &["DOCTYPE"],
                "string",
                &position(self.input, start + 2),
            ));
        }
        let body = raw
            .get("<!DOCTYPE".len()..raw.len().saturating_sub(1))
            .unwrap_or("");
        let rest = skip_space(body);
        let (name, tail) = rest.split_at(name_length(rest));
        if name.is_empty() {
            return Err(self.name_error("DOCTYPE", end - 1 - rest.len()));
        }
        let tail = skip_space(tail);
        if !tail.is_empty()
            && !["[", "PUBLIC", "SYSTEM"]
                .iter()
                .any(|part| tail.starts_with(part))
        {
            return Err(self.expected_error(&["DOCTYPE", "'>'"], end - 1 - tail.len()));
        }
        let shown = weavon_data::concat3("EventBeginDoctype ", &show_string(name), " Nothing");
        if let Some(open) = self.stack.last() {
            return Err(XmlError::new(weavon_data::concat5(
                &(self.range(start, end)),
                ": Expected end element for: ",
                &show_name(&open.element.name),
                ", but received: ",
                &shown,
            )));
        }
        if self.root.is_some() || self.seen_doctype {
            return Err(XmlError::new(weavon_data::concat3(
                &(self.range(start, end)),
                ": Found content after root element: ",
                &shown,
            )));
        }
        self.seen_doctype = true;
        let base = start + "<!DOCTYPE".len();
        let Some(open) = body.find('[') else {
            return Ok(());
        };
        let entities = parse_subset(body, open + 1).map_err(|(at, contexts)| {
            parse_error(
                contexts,
                "Failed reading: satisfy",
                &position(self.input, base + at),
            )
        })?;
        for (name, value) in entities {
            if self.entities.len() >= MAX_ENTITIES {
                return Err(XmlError::new(weavon_data::wrap_u64(
                    "the style declares more than ",
                    (MAX_ENTITIES) as u64,
                    " entities (a Weavon limit)",
                )));
            }
            if let Err(idx) = self
                .entities
                .binary_search_by(|(k, _)| k.as_str().cmp(name.as_str()))
            {
                self.entities.insert_at(idx, (name, value));
            }
        }
        Ok(())
    }

    /// A character reference or one of the five predefined entities, or
    /// `None` for a name that the DTD must declare.
    fn simple_reference(&mut self, name: &str) -> Option<Result<String, ValueError>> {
        let Ok(ch) = xml_scan::predefined_or_char_reference(name)? else {
            return Some(Err(ValueError::Syntax));
        };
        let counted = if name.starts_with('#') {
            Ok(())
        } else {
            self.count(ch.len_utf8())
        };
        Some(counted.map(|()| String::from(ch)))
    }

    fn count(&mut self, bytes: usize) -> Result<(), ValueError> {
        self.entity_bytes += bytes;
        if self.entity_bytes > MAX_ENTITY_BYTES {
            return Err(ValueError::Budget);
        }
        Ok(())
    }

    /// The replacement text of a declared entity. An entity that expands
    /// inside itself, or deeper than the depth limit, is unresolved.
    fn replacement(&mut self, name: &str) -> Result<String, ValueError> {
        let unresolved = || ValueError::Unresolved(name.to_owned());
        if self.expanding.iter().any(|s| s == name) || self.expanding.len() >= self.max_depth {
            return Err(unresolved());
        }
        let value = self
            .entities
            .binary_search_by(|(k, _)| k.as_str().cmp(name))
            .ok()
            .and_then(|idx| self.entities.get(idx))
            .map(|(_, v)| v.clone())
            .ok_or_else(unresolved)?;
        self.count(value.len())?;
        Ok(value)
    }

    /// Expands a declared entity in text content. Markup in the replacement
    /// text goes on the same element stack.
    fn content_entity(&mut self, name: &str, start: usize, end: usize) -> Result<(), XmlError> {
        let value = match self.replacement(name) {
            Ok(value) => value,
            Err(ValueError::Unresolved(name)) if self.expanding.is_empty() => {
                self.unresolved.insert(name);
                return Ok(());
            }
            Err(error) => return Err(self.text_error(error, start)),
        };
        if !value.contains(['<', '&']) {
            return self.text(&value, start, end);
        }
        self.expanding.push(name.to_owned());
        let depth = self.stack.len();
        let result = self.fragment(&value, start, end);
        self.expanding.pop();
        match result {
            Err(FragmentError::Unresolved) if self.expanding.is_empty() => {
                self.unresolved.insert(name.to_owned());
                self.stack.truncate(depth);
                Ok(())
            }
            Err(FragmentError::Unresolved) => Err(unresolved(name)),
            Err(FragmentError::Keep(error)) => Err(error),
            Ok(()) => Ok(()),
        }
    }

    fn fragment(&mut self, value: &str, start: usize, end: usize) -> Result<(), FragmentError> {
        let mut reader = Scanner::new(value.as_bytes());
        loop {
            let event = reader.read().map_err(|_| FragmentError::Unresolved)?;
            let tag = value.get(event.body.start..reader.position()).unwrap_or("");
            let body = value.get(event.body).unwrap_or("");
            match event.kind {
                Kind::Start | Kind::Empty => {
                    self.start(tag, start, end).map_err(FragmentError::Keep)?
                }
                Kind::End => self
                    .end(xml_scan::end_name(body), start, end)
                    .map_err(FragmentError::Keep)?,
                Kind::Text => {
                    if body.starts_with('&') {
                        return Err(FragmentError::Unresolved);
                    }
                    self.text(&xml_scan::normalize_text(body), start, end)
                        .map_err(FragmentError::Keep)?;
                }
                Kind::CData => self.text(body, start, end).map_err(FragmentError::Keep)?,
                Kind::Reference => match self.simple_reference(body) {
                    Some(Ok(text)) => {
                        self.text(&text, start, end).map_err(FragmentError::Keep)?;
                    }
                    Some(Err(ValueError::Budget)) => {
                        return Err(FragmentError::Keep(budget_error()));
                    }
                    Some(Err(_)) => return Err(FragmentError::Unresolved),
                    None => self
                        .content_entity(body, start, end)
                        .map_err(|_| FragmentError::Unresolved)?,
                },
                Kind::Eof => return Ok(()),
                Kind::Doctype | Kind::Pi | Kind::Comment | Kind::Declaration => {}
            }
        }
    }

    /// Expands a declared entity in an attribute value: the text of its
    /// replacement text, with the references in it expanded.
    fn attribute_entity(&mut self, name: &str) -> Result<String, ValueError> {
        if !self.expanding.is_empty() {
            // The oracle does not expand a declared entity in an attribute
            // of markup that comes from an entity.
            return Err(ValueError::Unresolved(name.to_owned()));
        }
        self.attribute_entity_text(name)
    }

    fn attribute_entity_text(&mut self, name: &str) -> Result<String, ValueError> {
        let value = self.replacement(name)?;
        if !value.contains(['<', '&']) {
            return Ok(value);
        }
        self.expanding.push(name.to_owned());
        let result = self.attribute_fragment(name, &value);
        self.expanding.pop();
        result
    }

    fn attribute_fragment(&mut self, name: &str, value: &str) -> Result<String, ValueError> {
        let unresolved = || ValueError::Unresolved(name.to_owned());
        let mut reader = Scanner::new(value.as_bytes());
        let mut out = String::new();
        loop {
            let event = reader.read().map_err(|_| unresolved())?;
            let body = value.get(event.body).unwrap_or("");
            match event.kind {
                Kind::Text => {
                    if body.starts_with('&') {
                        return Err(unresolved());
                    }
                    out.push_str(&xml_scan::normalize_text(body));
                }
                Kind::Reference => {
                    let inner = body;
                    let text = match self.simple_reference(inner) {
                        Some(text) => text,
                        None => self.attribute_entity_text(inner),
                    };
                    match text {
                        Ok(text) => out.push_str(&text),
                        Err(ValueError::Budget) => return Err(ValueError::Budget),
                        Err(_) => return Err(unresolved()),
                    }
                }
                Kind::Eof => return Ok(out),
                // The oracle drops markup and CDATA here.
                _ => {}
            }
        }
    }

    fn attribute_value(&mut self, raw: &str) -> Result<String, ValueError> {
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(index) = rest.find('&') {
            out.push_str(rest.get(..index).unwrap_or(""));
            let after = rest.get(index + 1..).unwrap_or("");
            let (name, tail) = after.split_once(';').ok_or(ValueError::Syntax)?;
            if name.is_empty() || name.contains(|c: char| c.is_whitespace() || c == '&') {
                return Err(ValueError::Syntax);
            }
            let text = match self.simple_reference(name) {
                Some(text) => text?,
                None => match self.attribute_entity(name) {
                    Err(ValueError::Unresolved(name)) => {
                        self.unresolved.insert(name);
                        String::new()
                    }
                    text => text?,
                },
            };
            out.push_str(&text);
            rest = tail;
        }
        out.push_str(rest);
        Ok(out)
    }

    /// The error of a parser that expects one character at `at`.
    fn expected_error(&self, contexts: &[&str], at: usize) -> XmlError {
        let message = if at >= self.input.len() {
            "not enough input"
        } else {
            "Failed reading: satisfy"
        };
        parse_error(contexts, message, &position(self.input, at))
    }

    fn open_tag_error(&self, at: usize) -> XmlError {
        self.expected_error(&["open tag", "'>'"], at)
    }

    fn name_error(&self, context: &str, at: usize) -> XmlError {
        let message = if at >= self.input.len() {
            "not enough input"
        } else {
            "Failed reading: takeWhile1"
        };
        parse_error(
            &[context, "name", "identifier"],
            message,
            &position(self.input, at),
        )
    }

    fn tag_error(&self, error: TagError, base: usize) -> XmlError {
        match error {
            TagError::Name(at) => self.name_error("open tag", base + at),
            TagError::End(at) => self.open_tag_error(base + at),
        }
    }

    fn text_error(&self, error: ValueError, at: usize) -> XmlError {
        match error {
            ValueError::Syntax => parse_error(
                &["text content"],
                "Failed reading: parseTextContent",
                &position(self.input, at),
            ),
            ValueError::Unresolved(name) => unresolved(&name),
            ValueError::Budget => budget_error(),
        }
    }

    fn scan_error(&self, error: ScanError, start: usize, end: usize) -> XmlError {
        let eof = position(self.input, self.input.len());
        match error {
            ScanError::Bang
                if self
                    .input
                    .get(start..)
                    .is_some_and(|rest| "<!DOCTYPE".starts_with(rest)) =>
            {
                let at = position(self.input, start + 2);
                parse_error(&["DOCTYPE"], "not enough input", &at)
            }
            ScanError::Comment | ScanError::CData | ScanError::Bang => {
                parse_error(&["DOCTYPE"], "string", &position(self.input, start + 2))
            }
            ScanError::Doctype if self.input.get(start + 9..).map(skip_space) == Some("") => {
                self.name_error("DOCTYPE", self.input.len())
            }
            ScanError::Doctype => {
                // With an internal subset, the recursive upstream parser
                // reports the first item of the subset.
                match self.input.get(start..).and_then(|rest| rest.find('[')) {
                    Some(open) => {
                        let first = start + open + 1;
                        let message = if first >= self.input.len() {
                            "not enough input"
                        } else {
                            "Failed reading: satisfy"
                        };
                        parse_error(&["DOCTYPE"], message, &position(self.input, first))
                    }
                    None => self.expected_error(&["DOCTYPE", "'>'"], self.input.len()),
                }
            }
            ScanError::Declaration => {
                parse_error(&["instruction", "'?'"], "not enough input", &eof)
            }
            ScanError::Pi if start + 2 >= self.input.len() => {
                parse_error(&["instruction", "identifier"], "not enough input", &eof)
            }
            ScanError::Pi => parse_error(&["instruction"], "not enough input", &eof),
            ScanError::Tag | ScanError::Quote(_) => {
                let tag = self.input.get(start + 1..).unwrap_or("");
                if let Some(name) = tag.strip_prefix('/') {
                    if name.is_empty() {
                        return self.name_error("close tag", start + 2);
                    }
                    return parse_error(&["close tag", "'>'"], "not enough input", &eof);
                }
                match read_tag(tag) {
                    Ok(_) => self.open_tag_error(self.input.len()),
                    Err(error) => self.tag_error(error, start + 1),
                }
            }
            ScanError::DoctypeName => self.name_error("DOCTYPE", end - 1),
        }
    }
}

enum ValueError {
    Syntax,
    Unresolved(String),
    Budget,
}

#[cold]
#[inline(never)]
fn unresolved(name: &str) -> XmlError {
    XmlError::new(weavon_data::concat3(
        "UnresolvedEntityException (fromList [",
        &show_string(name),
        "])",
    ))
}

#[cold]
#[inline(never)]
fn budget_error() -> XmlError {
    XmlError::new(weavon_data::wrap_u64(
        "entity references add more than ",
        (MAX_ENTITY_BYTES) as u64,
        " bytes (a Weavon limit)",
    ))
}

/// A character of a name for the attoparsec grammar of `xml-conduit`.
fn is_name_char(c: char) -> bool {
    !matches!(
        c,
        ' ' | '\t'
            | '\n'
            | '\r'
            | '/'
            | '>'
            | '<'
            | '='
            | '"'
            | '\''
            | '?'
            | '!'
            | '&'
            | ';'
            | ':'
            | '['
            | ']'
    )
}

/// The length of the name at the start of `text`, with one prefix at most.
fn name_length(text: &str) -> usize {
    let word = |text: &str| text.find(|c| !is_name_char(c)).unwrap_or(text.len());
    let first = word(text);
    match text.get(first..).and_then(|rest| rest.strip_prefix(':')) {
        Some(rest) if first > 0 && word(rest) > 0 => first + 1 + word(rest),
        _ => first,
    }
}

struct Attribute<'a> {
    at: usize,
    name: &'a str,
    value: &'a str,
}

/// A start tag, from the character after `<` to its `>`.
struct Tag<'a> {
    name: &'a str,
    attributes: Vec<Attribute<'a>>,
    empty: bool,
}

/// The place where a start tag has no name, or no `>`.
enum TagError {
    Name(usize),
    End(usize),
}

fn read_tag(text: &str) -> Result<Tag<'_>, TagError> {
    let after_space = |at: usize| text.len() - skip_space(text.get(at..).unwrap_or("")).len();
    let start = after_space(0);
    let length = name_length(text.get(start..).unwrap_or(""));
    if length == 0 {
        return Err(TagError::Name(start));
    }
    let (attributes, mut at) = read_attributes(text, start + length);
    let starts_with = |at: usize, c: char| text.get(at..).is_some_and(|rest| rest.starts_with(c));
    let empty = starts_with(at, '/');
    if empty {
        at = after_space(at + 1);
    }
    if !starts_with(at, '>') {
        return Err(TagError::End(at));
    }
    Ok(Tag {
        name: text.get(start..start + length).unwrap_or(""),
        attributes,
        empty,
    })
}

/// Reads `NAME="VALUE"` items from `at`, with or without space between them.
/// Gives the place of the first text that is not space or an item.
fn read_attributes(text: &str, mut at: usize) -> (Vec<Attribute<'_>>, usize) {
    let mut attributes = Vec::new();
    loop {
        let rest = skip_space(text.get(at..).unwrap_or(""));
        at = text.len() - rest.len();
        let (name, tail) = rest.split_at(name_length(rest));
        let value = skip_space(tail).strip_prefix('=').map(skip_space);
        let item = value.filter(|_| !name.is_empty()).and_then(|value| {
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, tail) = value.get(1..)?.split_once(quote)?;
            (!value.contains('<')).then_some((value, tail))
        });
        let Some((value, tail)) = item else {
            return (attributes, at);
        };
        attributes.push(Attribute { at, name, value });
        at = text.len() - tail.len();
    }
}

fn skip_space(text: &str) -> &str {
    text.trim_start_matches([' ', '\t', '\n', '\r'])
}

#[cold]
#[inline(never)]
fn parse_error(contexts: &[&str], message: &str, position: &str) -> XmlError {
    let contexts: Vec<String> = contexts.iter().map(|c| show_string(c)).collect();
    XmlError::new(format!(
        "ParseError {{errorContexts = [{}], errorMessage = {}, errorPosition = {position}}}",
        contexts.join(","),
        show_string(message)
    ))
}

/// The `xml-conduit` position of a byte offset: `LINE:COLUMN (OFFSET)`,
/// counted in characters.
fn position(input: &str, byte: usize) -> String {
    let prefix = input.get(..byte.min(input.len())).unwrap_or(input);
    let line = 1 + prefix.matches('\n').count();
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let column = 1 + prefix.get(line_start..).unwrap_or("").chars().count();
    format!("{line}:{column} ({})", prefix.chars().count())
}

fn show_name(name: &Name) -> String {
    let maybe = |value: &Option<String>| match value {
        Some(text) => weavon_ast::join_text!("Just ", show_string(text)),
        None => "Nothing".to_owned(),
    };
    format!(
        "Name {{nameLocalName = {}, nameNamespace = {}, namePrefix = {}}}",
        show_string(&name.local),
        maybe(&name.namespace),
        maybe(&name.prefix)
    )
}

fn show_event(event: &ShownEvent) -> String {
    match event {
        ShownEvent::Begin(name, attributes) => {
            let attributes: Vec<String> = attributes
                .iter()
                .map(|(name, value)| {
                    weavon_ast::join_text!(
                        "(",
                        show_name(name),
                        ",[ContentText ",
                        show_string(value),
                        "])"
                    )
                })
                .collect();
            weavon_ast::join_text!(
                "EventBeginElement (",
                show_name(name),
                ") [",
                attributes.join(","),
                "]"
            )
        }
        ShownEvent::End(name) => weavon_ast::join_text!("EventEndElement (", show_name(name), ")"),
        ShownEvent::Content(text) => {
            weavon_ast::join_text!("EventContent (ContentText ", show_string(text), ")")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> Result<XmlElement, String> {
        parse_document(input, 128).map_err(|e| *e.0)
    }

    #[test]
    fn the_tree_keeps_text_children_and_attributes_by_local_name() {
        let root = parse("<a xmlns='u' xml:lang='de' b='1'>x<c/>y&amp;z<![CDATA[<w>]]></a>")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.name.namespace.as_deref(), Some("u"));
        assert_eq!(root.attr("lang"), Some("de"));
        assert_eq!(root.attr("b"), Some("1"));
        assert_eq!(root.attr("xmlns"), None);
        assert_eq!(root.text(), "xy&z<w>");
        assert_eq!(root.elements().count(), 1);
        assert_eq!(root.children_named("c").count(), 1);
    }

    #[test]
    fn a_namespaced_attribute_beats_a_plain_one_and_the_last_duplicate_wins() {
        let root =
            parse("<a xml:lang='x' lang='y' b='1' b='2'/>").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("lang"), Some("x"));
        assert_eq!(root.attr("b"), Some("2"));
        let root = parse("<a lang='y' xml:lang='x'/>").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("lang"), Some("x"));
    }

    #[test]
    fn entities_of_the_internal_subset_expand() {
        let root = parse(
            "<!DOCTYPE a [<!ENTITY e \"vv\"><!ENTITY % p \"q\">]><a t='&e;&#65;&#x42;'>&e;</a>",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("t"), Some("vvAB"));
        assert_eq!(root.text(), "vv");
    }

    #[test]
    fn errors_have_the_texts_of_xml_conduit() {
        assert_eq!(parse(""), Err("Missing root element".to_owned()));
        assert_eq!(parse("<!-- c -->"), Err("Missing root element".to_owned()));
        assert_eq!(
            parse("hello"),
            Err("1:1 (0)-1:6 (5): Found content after root element: EventContent (ContentText \"hello\")".to_owned())
        );
        assert_eq!(
            parse("<a/><b c='1'/>"),
            Err("1:5 (4)-1:15 (14): Found content after root element: EventBeginElement (Name {nameLocalName = \"b\", nameNamespace = Nothing, namePrefix = Nothing}) [(Name {nameLocalName = \"c\", nameNamespace = Nothing, namePrefix = Nothing},[ContentText \"1\"])]".to_owned())
        );
        assert_eq!(
            parse("<a>"),
            Err("Expected end element for: Name {nameLocalName = \"a\", nameNamespace = Nothing, namePrefix = Nothing}, but received: EventEndDocument".to_owned())
        );
        assert_eq!(
            parse("<a t='&e;'/>"),
            Err("UnresolvedEntityException (fromList [\"e\"])".to_owned())
        );
        assert_eq!(
            parse("<a>&e;</a>"),
            Err("UnresolvedEntityException (fromList [\"e\"])".to_owned())
        );
        assert_eq!(
            parse("<a b=c>"),
            Err("ParseError {errorContexts = [\"open tag\",\"'>'\"], errorMessage = \"Failed reading: satisfy\", errorPosition = 1:4 (3)}".to_owned())
        );
        assert_eq!(
            parse("<a"),
            Err("ParseError {errorContexts = [\"open tag\",\"'>'\"], errorMessage = \"not enough input\", errorPosition = 1:3 (2)}".to_owned())
        );
        assert_eq!(
            parse("<a/><!-- x"),
            Err("ParseError {errorContexts = [\"DOCTYPE\"], errorMessage = \"string\", errorPosition = 1:7 (6)}".to_owned())
        );
    }

    #[test]
    fn attribute_values_reject_lt_bare_amp_and_bad_char_refs() {
        for value in [
            "a<b",
            "a & b",
            "&#0;",
            "&#xD800;",
            "&#x110000;",
            "&#xZ;",
            "&;",
            "&#;",
        ] {
            let input = format!("<a x='1' b='{value}'/>");
            assert_eq!(
                parse(&input),
                Err("ParseError {errorContexts = [\"open tag\",\"'>'\"], errorMessage = \"Failed reading: satisfy\", errorPosition = 1:10 (9)}".to_owned()),
                "{value}"
            );
        }
    }

    #[test]
    fn positions_count_characters_and_lines() {
        assert_eq!(position("ab\ncé\nx", 7), "3:1 (6)");
        assert_eq!(position("é", 2), "1:2 (1)");
    }

    #[test]
    fn show_string_escapes_as_haskell_does() {
        assert_eq!(show_string("a\"b\\"), "\"a\\\"b\\\\\"");
        assert_eq!(show_string("é1é"), "\"\\233\\&1\\233\"");
        assert_eq!(show_string("\n\u{e}H\u{7f}"), "\"\\n\\SO\\&H\\DEL\"");
    }

    fn steps_of(input: &str) -> usize {
        subset::SUBSET_STEPS.with(|steps| steps.set(0));
        let _ = parse(input);
        subset::SUBSET_STEPS.with(std::cell::Cell::get)
    }

    #[test]
    fn the_internal_subset_reads_in_linear_steps() {
        // Overlapping declarations in the internal subset should scan linearly.
        const BODY: &str = "<style><citation><layout/></citation></style>";
        let overlap: fn(usize) -> String = |n| {
            format!(
                "<!DOCTYPE s [{}{}]>{BODY}",
                "<!ENTITY".repeat(n),
                " x>".repeat(n)
            )
        };
        let many: fn(usize) -> String = |n| {
            let decls: String = (0..n)
                .map(|i| format!("<!ENTITY e{i} 'v'><!-- c --><!ELEMENT a ANY>t"))
                .collect();
            format!("<!DOCTYPE s [{decls}]>{BODY}")
        };
        for make in [overlap, many] {
            let (small, large) = (make(1_000), make(4_000));
            let (a, b) = (steps_of(&small), steps_of(&large));
            assert!(a <= 3 * small.len() && b <= 3 * large.len(), "{a} {b}");
        }
    }

    #[test]
    fn entities_with_markup_go_on_the_element_stack() {
        // Oracle: each style renders the text in the comment (replay cases `entity-*`).
        let root =
            parse("<!DOCTYPE s [<!ENTITY f '<c v=\"q\"/>'><!ENTITY e \"&f;<d/>\">]><a>&e;</a>")
                .unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<&str> = root.elements().map(|e| e.name.local.as_str()).collect();
        assert_eq!(names, ["c", "d"]);
        assert_eq!(root.elements().next().and_then(|c| c.attr("v")), Some("q"));
        let root = parse("<!DOCTYPE s [<!ENTITY a 'x'><!ENTITY b '&a;y&#65;&amp;'>]><a t='&b;'/>")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(root.attr("t"), Some("xyA&"));
        assert_eq!(
            parse("<!DOCTYPE s [<!ENTITY f 'y'><!ENTITY e '<c v=\"&f;\"/>'>]><a>&e;</a>"),
            Err("UnresolvedEntityException (fromList [\"f\"])".to_owned())
        );
        assert_eq!(
            parse("<!DOCTYPE s [<!ENTITY a '&b;'><!ENTITY b '&a;'>]><a>&a;</a>"),
            Err("UnresolvedEntityException (fromList [\"a\"])".to_owned())
        );
        assert_eq!(
            parse("<!DOCTYPE s [<!-- <!ENTITY e 'x'> -->]><a>&e;</a>"),
            Err("UnresolvedEntityException (fromList [\"e\"])".to_owned())
        );
    }

    #[test]
    fn nesting_stops_at_the_limit() {
        let deep = format!("{}{}", "<g>".repeat(5), "</g>".repeat(5));
        assert!(parse_document(&deep, 5).is_ok());
        let error = parse_document(&deep, 4)
            .err()
            .map(|e| e.0)
            .unwrap_or_default();
        assert!(error.contains("nested deeper than 4 levels"), "{error}");
    }
}
