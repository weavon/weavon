//! The streaming XML parser that builds the DOM.

use crate::gather::{Put as _, one};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

use weavon_ast::Text;
use weavon_core::shared::named_entity;
use weavon_core::shared::xml_scan::{self, AttributeNames, Attributes, Kind, Scanner};

use super::chars::{first_invalid_xml_char, is_xml_whitespace};
use super::{
    ATTR_BYTES, DomCharge, ExternalEntities, LINEAR_ATTR_CHECK_MAX, MAX_ENTITY_DEPTH, NODE_BYTES,
    NS_DECL_BYTES, PiCallback, QName, SHARED_STR_BYTES, XML_NS_URI, XmlBudget, XmlElement,
    XmlError, XmlLimits, XmlNode, XmlOptions, XmlParseError, XmlPos, check_xmlns_binding,
    external_entity_error, syntax_at,
};

mod doctype;
mod plain;

use plain::{PlainTag, find_any};

pub(super) fn parse_nodes(
    input: &str,
    budget: &XmlBudget,
    options: XmlOptions,
    fragment: bool,
    on_pi: Option<PiCallback<'_>>,
    default_namespaces: &[(&str, &str)],
) -> (Result<Vec<XmlNode>, XmlParseError>, usize) {
    if let Some((idx, ch)) = first_invalid_xml_char(input) {
        let error = syntax_at(input, idx..idx + ch.len_utf8(), "invalid XML 1.0 character");
        return (Err(error.into()), 0);
    }
    let mut parser = Parser::new(input, budget, options, fragment, on_pi, default_namespaces);
    if let Err(error) = parser.parse_stream(input, 0, None) {
        return (Err(parser.external_reference(*error)), parser.entity_bytes);
    }
    budget.commit(parser.dom.used());
    parser.nodes.shrink_to_fit();
    (Ok(parser.nodes), parser.entity_bytes)
}

/// An error in a box, which keeps the results of the parser small.
type Fault = Box<XmlError>;
type Parsed<T> = Result<T, Fault>;

struct OpenElement {
    /// The index of the element in `Parser::nodes`. Its children follow it.
    node: usize,
    /// 0-based pre-order element index assigned when this element opened.
    element_id: usize,
    /// The range of the raw name in the input of the `parse_stream` call that
    /// opened the element.
    name: Range<usize>,
}

struct Namespace {
    prefix: Option<Arc<str>>,
    uris: Vec<Arc<str>>,
}

impl Namespace {
    fn new(prefix: Option<Arc<str>>, uri: Arc<str>) -> Self {
        Self {
            prefix,
            uris: one(uri),
        }
    }

    fn uri(&self) -> Option<Arc<str>> {
        self.uris.last().filter(|uri| !uri.is_empty()).cloned()
    }
}

#[derive(Clone)]
enum Entity {
    /// The text that replaces a reference.
    Internal(Text),
    /// The system identifier.
    External(Text),
}

struct Parser<'a, 'pi> {
    root_input: &'a str,
    limits: XmlLimits,
    external_entities: ExternalEntities,
    options: XmlOptions,
    stack: Vec<OpenElement>,
    /// The top-level nodes, then each open element after the earlier children
    /// of its parent. A closed element moves the nodes after it to a vector
    /// of the exact size.
    nodes: Vec<XmlNode>,
    plain: PlainTag,
    fragment: bool,
    element_count: usize,
    on_pi: Option<PiCallback<'pi>>,
    namespaces: Vec<Namespace>,
    /// The index in `namespaces` to look at first. Most names of a document
    /// use one prefix.
    last_namespace: usize,
    interned: Vec<Arc<str>>,
    entities: HashMap<Text, Entity>,
    /// The parameter entities under [`ExternalEntities::Refuse`]. The value of
    /// an internal one is empty.
    parameter_entities: HashMap<Text, Entity>,
    entity_bytes: usize,
    dom: DomCharge,
    expanding: Vec<Text>,
    seen_doctype: bool,
    /// Whether the DTD has parts that the parser does not read. A reference to
    /// an entity without a declaration then gives no text.
    partial_dtd: bool,
}

impl<'a, 'pi> Parser<'a, 'pi> {
    fn new(
        root_input: &'a str,
        budget: &XmlBudget,
        options: XmlOptions,
        fragment: bool,
        on_pi: Option<PiCallback<'pi>>,
        default_namespaces: &[(&str, &str)],
    ) -> Self {
        let mut parser = Self {
            root_input,
            limits: budget.limits,
            external_entities: budget.external_entities,
            options,
            stack: Vec::new(),
            nodes: Vec::new(),
            plain: PlainTag::default(),
            fragment,
            element_count: 0,
            on_pi,
            namespaces: Vec::new(),
            last_namespace: 0,
            interned: Vec::new(),
            entities: HashMap::new(),
            parameter_entities: HashMap::new(),
            entity_bytes: 0,
            dom: DomCharge::new(budget),
            expanding: Vec::new(),
            seen_doctype: false,
            partial_dtd: false,
        };
        let xml_prefix: Arc<str> = Arc::from("xml");
        let xml_uri: Arc<str> = Arc::from(XML_NS_URI);
        parser.interned.push(Arc::clone(&xml_uri));
        parser.interned.push(Arc::clone(&xml_prefix));
        parser
            .namespaces
            .push(Namespace::new(Some(xml_prefix), xml_uri));
        for &(prefix, uri) in default_namespaces {
            if prefix.is_empty()
                || uri.is_empty()
                || matches!(prefix, "xml" | "xmlns")
                || parser
                    .namespaces
                    .iter()
                    .any(|known| known.prefix.as_deref() == Some(prefix))
            {
                continue;
            }
            let p: Arc<str> = Arc::from(prefix);
            let u: Arc<str> = Arc::from(uri);
            for name in [&p, &u] {
                if let Err(at) = parser.interned.binary_search(name) {
                    parser.interned.insert_at(at, Arc::clone(name));
                }
            }
            parser.namespaces.push(Namespace::new(Some(p), u));
        }
        parser
    }

    fn push_ns(&mut self, prefix: Option<Arc<str>>, uri: Arc<str>) {
        if let Some(known) = self.namespaces.iter_mut().find(|n| n.prefix == prefix) {
            known.uris.push(uri);
        } else {
            self.namespaces.push(Namespace::new(prefix, uri));
        }
    }

    fn intern(&mut self, s: &str) -> Parsed<Arc<str>> {
        match self.interned.binary_search_by(|a| a.as_ref().cmp(s)) {
            Ok(i) => Ok(Arc::clone(&self.interned[i])),
            Err(i) => {
                self.charge(0, SHARED_STR_BYTES.saturating_add(s.len()))?;
                let arc: Arc<str> = Arc::from(s);
                self.interned.insert_at(i, Arc::clone(&arc));
                Ok(arc)
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn fault(&self, span: &Range<usize>, detail: &str) -> Fault {
        syntax_at(self.root_input, span.clone(), detail).into()
    }

    #[inline(never)]
    fn charge(&mut self, nodes: usize, bytes: usize) -> Parsed<()> {
        Ok(self.dom.charge_nodes(nodes, bytes)?)
    }

    #[cold]
    #[inline(never)]
    fn unknown_entity(&self, span: &Range<usize>, name: &str) -> Fault {
        XmlError::UnknownEntity {
            start: XmlPos::at(self.root_input, span.start),
            end: XmlPos::at(self.root_input, span.end),
            name: text_from(name),
        }
        .into()
    }

    fn undeclared_entity(&self, span: &Range<usize>, name: &str) -> Parsed<()> {
        let external = matches!(self.entities.get(name), Some(Entity::External(_)));
        if external && self.external_entities == ExternalEntities::Ignore {
            return Err(external_entity_error(XmlPos::at(self.root_input, span.end), name).into());
        }
        if self.partial_dtd && !external {
            return Ok(());
        }
        Err(self.unknown_entity(span, name))
    }

    /// Returns `error` as a reference to an external entity when it is an
    /// unknown entity whose name the DTD declares as external. A name after
    /// `%` is a parameter entity.
    fn external_reference(&self, error: XmlError) -> XmlParseError {
        let XmlError::UnknownEntity { start, end, name } = error else {
            return error.into();
        };
        let entity = match name.strip_prefix('%') {
            Some(parameter) => self.parameter_entities.get(parameter),
            None => self.entities.get(&*name),
        };
        match entity {
            Some(Entity::External(system_id)) => XmlParseError::ExternalEntity {
                start,
                end,
                name,
                system_id: system_id.clone(),
            },
            _ => XmlError::UnknownEntity { start, end, name }.into(),
        }
    }

    fn lookup_entity(&mut self, name: &str) -> Parsed<Option<&'static str>> {
        // The longest HTML entity name has 31 characters before its semicolon.
        if self.options.html_entities
            && name.len() <= 31
            && let Some(value) = named_entity(&weavon_ast::join_text!(name, ";"))
        {
            return Ok(Some(value));
        }
        let value = self.options.extra_entities.and_then(|lookup| lookup(name));
        if let Some(value) = value {
            self.charge_entity_bytes(value.len())?;
        }
        Ok(value)
    }

    fn parse_stream(
        &mut self,
        src: &str,
        entity_depth: usize,
        origin: Option<Range<usize>>,
    ) -> Parsed<()> {
        if entity_depth > MAX_ENTITY_DEPTH {
            return Err(XmlError::EntityBudget.into());
        }
        let input = if origin.is_none() {
            src.strip_prefix('\u{FEFF}').unwrap_or(src)
        } else {
            src
        };
        let bom_len = src.len() - input.len();
        let mut reader = Scanner::new(input.as_bytes());
        let base_depth = self.stack.len();
        let has_cr = input.contains('\r');
        loop {
            let at = reader.position();
            let place = |next: usize| origin.clone().unwrap_or(at + bom_len..next + bom_len);
            if let Some(next) = self.read_plain(input, at, base_depth, has_cr, place)? {
                reader.seek(next);
                continue;
            }
            let start = at + bom_len;
            let event = reader.read();
            let end = reader.position() + bom_len;
            let span = origin.clone().unwrap_or(start..end);
            let event = event.map_err(|error| {
                let at = if matches!(error, xml_scan::Error::DoctypeName) {
                    end - 1
                } else {
                    start
                };
                self.fault(&origin.clone().unwrap_or(at..end), error.message())
            })?;
            let body_start = event.body.start;
            let body = input.at(event.body);
            match event.kind {
                Kind::Start | Kind::Empty => {
                    let empty = event.kind == Kind::Empty;
                    self.on_start(input, body_start, Some((body, empty)), &span)?;
                }
                Kind::End => self.on_end(input, xml_scan::end_name(body), span, base_depth)?,
                Kind::Text => {
                    if body.starts_with('&') {
                        return Err(self.fault(
                            &span,
                            "entity or character reference not closed: `;` not found before end of input",
                        ));
                    }
                    self.push_text(&xml_scan::normalize_text(body), &span)?;
                }
                Kind::CData => self.push_text(body, &span)?,
                Kind::Reference => self.on_general_ref(body, span, entity_depth)?,
                Kind::Doctype => {
                    if entity_depth > 0 {
                        return Err(self.fault(&span, "DOCTYPE not allowed inside entity"));
                    }
                    if self.seen_doctype
                        || !self.stack.is_empty()
                        || self.nodes.iter().any(
                            |node| !matches!(node, XmlNode::Text(text) if is_xml_whitespace(text)),
                        )
                    {
                        return Err(self.fault(&span, "unexpected DOCTYPE"));
                    }
                    self.seen_doctype = true;
                    self.parse_doctype(body, span)?;
                }
                Kind::Comment => {
                    if let Some(at) = body
                        .find("--")
                        .or_else(|| body.ends_with('-').then(|| body.len() - 1))
                    {
                        let at = start + "<!--".len() + at;
                        return Err(self.fault(
                            &origin.clone().unwrap_or(at..end),
                            "forbidden string `--` was found in a comment",
                        ));
                    }
                }
                Kind::Declaration => {}
                Kind::Pi => {
                    if let Some(on_pi) = self.on_pi.as_deref_mut() {
                        let (target, content) = xml_scan::split_name(body);
                        let content = content.trim_start_matches([' ', '\t', '\r', '\n']);
                        let parent = self.stack.last().map(|open| open.element_id);
                        on_pi(parent, target, content);
                    }
                }
                Kind::Eof => {
                    if self.stack.len() > base_depth
                        && let Some(open) = self.stack.last()
                    {
                        let name = input.at(open.name.clone());
                        let local = name.split_once(':').map_or(name, |(_, local)| local);
                        return Err(self.fault(
                            &span,
                            &weavon_ast::join_text!("unclosed element <", local, ">"),
                        ));
                    }
                    return Ok(());
                }
            }
        }
    }

    /// Returns the position after the event at `at`, or `None` when the caller
    /// must read the event with the full scanner.
    fn read_plain(
        &mut self,
        input: &str,
        at: usize,
        base_depth: usize,
        has_cr: bool,
        place: impl Fn(usize) -> Range<usize>,
    ) -> Parsed<Option<usize>> {
        let bytes = input.as_bytes();
        match bytes.get(at..).unwrap_or_default() {
            [] | [b'&', ..] | [b'<', b'!' | b'?', ..] => Ok(None),
            [b'<', b'/', rest @ ..] => {
                let Some(open) = self.stack.get(base_depth..).and_then(<[_]>::last) else {
                    return Ok(None);
                };
                let name = open.name.clone();
                let next = at + "</>".len() + name.len();
                if rest
                    .get(..=name.len())
                    .and_then(|rest| rest.strip_suffix(b">"))
                    != Some(bytes.at(name))
                {
                    return Ok(None);
                }
                self.pop_element();
                Ok(Some(next))
            }
            [b'<', ..] => {
                if self.plain.read(bytes, at).is_none() {
                    return Ok(None);
                }
                let next = self.plain.after_tag;
                self.on_start(input, at + 1, None, &place(next))?;
                Ok(Some(next))
            }
            rest => {
                let next = at + find_any(rest, *b"<&&");
                let text = input.at(at..next);
                if has_cr {
                    self.push_text(&xml_scan::normalize_text(text), &place(next))?;
                } else {
                    self.push_text(text, &place(next))?;
                }
                Ok(Some(next))
            }
        }
    }

    /// Opens the element of the tag whose name is at `start`. `scanned` is the
    /// tag body and whether the element is empty, or `None` when `self.plain`
    /// has the tag.
    fn on_start(
        &mut self,
        input: &str,
        start: usize,
        scanned: Option<(&str, bool)>,
        span: &Range<usize>,
    ) -> Parsed<()> {
        if !self.fragment && self.stack.is_empty() && !self.nodes.is_empty() {
            return Err(self.fault(span, "multiple root elements"));
        }
        if self.stack.len() >= self.limits.max_depth {
            return Err(XmlError::Depth(self.limits.max_depth).into());
        }
        let (name_end, empty, mut scan) = match scanned {
            None => (self.plain.name_end, self.plain.empty, None),
            Some((tag, empty)) => {
                let (raw_name, _) = xml_scan::split_name(tag);
                if raw_name.is_empty() {
                    return Err(self.fault(span, "empty element name"));
                }
                if !self.fragment && !xml_scan::is_name(raw_name) {
                    return Err(self.fault(span, "invalid element name"));
                }
                let attributes = Attributes::new(tag, raw_name.len());
                let scan = (attributes, AttributeNames::new(tag));
                (start + raw_name.len(), empty, Some(scan))
            }
        };

        let mut ns_decls: Vec<(Option<Arc<str>>, Arc<str>)> = Vec::new();
        // The attributes keep the raw name in `local` until the namespace
        // declarations of the whole tag are known.
        let mut attrs: Vec<(QName, Text)> = Vec::new();
        let mut index = 0;
        loop {
            let (key, raw, has_markup, repeated) = if let Some((attributes, names)) = &mut scan {
                let attr = attributes.read().map_err(|error| {
                    self.fault(
                        span,
                        &weavon_ast::join_text!("position ", error.at, ": malformed attribute"),
                    )
                })?;
                let Some(attr) = attr else {
                    break;
                };
                let previous = names.insert(&attr).map(|previous| (attr.at, previous));
                (attr.name, attr.value, true, previous)
            } else {
                let (earlier, rest) = self.plain.attrs.split_at(index);
                let Some(attr) = rest.first().filter(|_| index < self.plain.count) else {
                    break;
                };
                let key = input.at(attr.name.0..attr.name.1);
                let previous = earlier
                    .iter()
                    .find(|other| input.at(other.name.0..other.name.1) == key)
                    .map(|other| (attr.name.0 - start, other.name.0 - start));
                index += 1;
                let raw = input.at(attr.value.0..attr.value.1);
                (key, raw, attr.has_markup, previous)
            };
            if let Some((at, previous)) = repeated {
                return Err(self.fault(span,
                    &format!(
                        "position {at}: duplicated attribute, previous declaration at position {previous}",
                    ),
                ));
            }
            if scan.is_some() && !self.fragment && !xml_scan::is_name(key) {
                return Err(self.fault(span, "invalid attribute name"));
            }
            if has_markup && !self.fragment && raw.contains('<') {
                return Err(self.fault(span, "unescaped '<' in attribute"));
            }
            let value = if has_markup && raw.contains('&') {
                let mut out = String::with_capacity(raw.len());
                self.expand_attr_into(raw, span, 0, &mut out)?;
                out.into_text()
            } else {
                text_from(raw)
            };
            if value.len() > self.limits.max_attr_bytes {
                return Err(XmlError::EntityBudget.into());
            }
            let prefix = match key.strip_prefix("xmlns") {
                Some("") => None,
                Some(rest) if rest.starts_with(':') => Some(rest.at(1..)),
                _ => {
                    self.charge(1, ATTR_BYTES + key.len().saturating_add(value.len()))?;
                    if scan.is_none() && attrs.capacity() == 0 {
                        attrs.reserve_exact(self.plain.count + 1 - index);
                    }
                    let raw = QName {
                        ns: None,
                        prefix: None,
                        local: text_from(key),
                    };
                    attrs.put((raw, value));
                    continue;
                }
            };
            if let Err(msg) = check_xmlns_binding(prefix, &value) {
                return Err(self.fault(span, msg));
            }
            let prefix = prefix.map(|prefix| self.intern(prefix)).transpose()?;
            let uri = self.intern(&value)?;
            self.charge(1, NS_DECL_BYTES)?;
            self.push_ns(prefix.clone(), Arc::clone(&uri));
            ns_decls.put((prefix, uri));
        }
        if scan.is_some() {
            attrs.shrink_to_fit();
        }

        let elem_name = self.resolve_qname(input.at(start..name_end), span)?;
        self.charge(1, NODE_BYTES + elem_name.local.len())?;
        for (name, _) in &mut attrs {
            self.resolve_attr_qname(name, span)?;
        }
        self.check_duplicate_resolved_attrs(&attrs, span)?;
        self.stack.put(OpenElement {
            node: self.nodes.len(),
            element_id: self.element_count,
            name: start..name_end,
        });
        self.element_count += 1;
        self.nodes.push(XmlNode::Element(XmlElement {
            name: elem_name,
            attrs,
            ns_decls,
            children: Vec::new(),
        }));
        if empty {
            self.pop_element();
        }
        Ok(())
    }

    fn on_end(
        &mut self,
        input: &str,
        raw_end: &str,
        span: Range<usize>,
        base_depth: usize,
    ) -> Parsed<()> {
        if self.stack.len() > base_depth
            && let Some(open) = self.stack.last()
            && input.at(open.name.clone()) == raw_end
        {
            self.pop_element();
            return Ok(());
        }
        Err(self.fault(
            &span,
            &weavon_ast::join_text!("Unexpected close tag ", raw_end),
        ))
    }

    fn pop_element(&mut self) {
        let Some(open) = self.stack.pop() else {
            return;
        };
        let children = if self.nodes.len() > open.node + 1 {
            self.nodes.split_off(open.node + 1)
        } else {
            Vec::new()
        };
        if let Some(XmlNode::Element(element)) = self.nodes.last_mut() {
            element.children = children;
            for (prefix, _) in &element.ns_decls {
                if let Some(known) = self.namespaces.iter_mut().find(|n| n.prefix == *prefix) {
                    known.uris.pop();
                }
            }
        }
    }

    /// Adds text that the caller has checked for forbidden characters.
    fn push_text(&mut self, text: &str, span: &Range<usize>) -> Parsed<()> {
        if text.is_empty() {
            return Ok(());
        }
        if !self.fragment && self.stack.is_empty() {
            if is_xml_whitespace(text) {
                return Ok(());
            }
            return Err(self.fault(span, "character data outside root element"));
        }
        let joins = matches!(self.nodes.last(), Some(XmlNode::Text(_)));
        let (nodes, own) = if joins { (0, 0) } else { (1, NODE_BYTES) };
        self.charge(nodes, own + text.len())?;
        if let Some(XmlNode::Text(prev)) = self.nodes.last_mut() {
            prev.push_str(text);
        } else {
            self.nodes.push(XmlNode::Text(text_from(text)));
        }
        Ok(())
    }

    fn on_general_ref(
        &mut self,
        name: &str,
        span: Range<usize>,
        entity_depth: usize,
    ) -> Parsed<()> {
        if let Some(resolved) = xml_scan::predefined_or_char_reference(name) {
            let ch = resolved.map_err(|bad| self.fault(&span, bad.message()))?;
            self.push_text(ch.encode_utf8(&mut [0; 4]), &span)?;
            return Ok(());
        }
        if let Some(Entity::Internal(replacement)) = self.entities.get(name).cloned() {
            if self.expanding.iter().any(|k| k.as_str() == name) {
                return Err(self.fault(
                    &span,
                    &weavon_ast::join_text!("recursive entity &", name, ";"),
                ));
            }
            self.charge_entity_bytes(replacement.len())?;
            let key = text_from(name);
            self.expanding.push(key);
            let res = if replacement.contains('<') || replacement.contains('&') {
                self.parse_stream(&replacement, entity_depth + 1, Some(span))
            } else {
                self.push_text(&replacement, &span)
            };
            self.expanding.pop();
            return res;
        }
        if let Some(val) = self.lookup_entity(name)? {
            if first_invalid_xml_char(val).is_some() {
                return Err(self.fault(&span, "invalid XML 1.0 character in text"));
            }
            self.push_text(val, &span)?;
            return Ok(());
        }
        self.undeclared_entity(&span, name)
    }

    fn expand_attr_into(
        &mut self,
        raw: &str,
        span: &Range<usize>,
        depth: usize,
        out: &mut String,
    ) -> Parsed<()> {
        if depth > MAX_ENTITY_DEPTH {
            return Err(XmlError::EntityBudget.into());
        }
        let mut rest = raw;
        while let Some(amp) = rest.find('&') {
            out.push_str(rest.at(..amp));
            let after_amp = rest.at(amp + 1..);
            let Some(semi) = after_amp.find(';') else {
                return Err(self.fault(span, "unterminated entity reference in attribute"));
            };
            let name = after_amp.at(..semi);
            rest = after_amp.at(semi + 1..);
            let reference = if self.expanding.is_empty() {
                let end = rest.as_ptr().addr() - self.root_input.as_ptr().addr();
                &(end - semi - 2..end)
            } else {
                span
            };
            if let Some(resolved) = xml_scan::predefined_or_char_reference(name) {
                out.push(resolved.map_err(|bad| self.fault(span, bad.message()))?);
            } else if let Some(Entity::Internal(replacement)) = self.entities.get(name).cloned() {
                if self.expanding.iter().any(|k| k.as_str() == name) {
                    return Err(self.fault(
                        span,
                        &weavon_ast::join_text!("recursive entity &", name, ";"),
                    ));
                }
                self.charge_entity_bytes(replacement.len())?;
                if out.len().saturating_add(replacement.len()) > self.limits.max_attr_bytes {
                    return Err(XmlError::EntityBudget.into());
                }
                let key = text_from(name);
                self.expanding.push(key);
                let r = self.expand_attr_into(&replacement, reference, depth + 1, out);
                self.expanding.pop();
                r?;
            } else if let Some(val) = self.lookup_entity(name)? {
                if out.len().saturating_add(val.len()) > self.limits.max_attr_bytes {
                    return Err(XmlError::EntityBudget.into());
                }
                if first_invalid_xml_char(val).is_some() {
                    return Err(self.fault(span, "invalid XML 1.0 character in attribute"));
                }
                out.push_str(val);
            } else {
                self.undeclared_entity(reference, name)?;
            }
            if out.len() > self.limits.max_attr_bytes {
                return Err(XmlError::EntityBudget.into());
            }
        }
        out.push_str(rest);
        Ok(())
    }

    fn charge_entity_bytes(&mut self, added: usize) -> Parsed<()> {
        self.entity_bytes = self.entity_bytes.saturating_add(added);
        if self.entity_bytes > self.limits.max_entity_bytes {
            return Err(XmlError::EntityBudget.into());
        }
        Ok(())
    }

    /// Checks that no two resolved attributes on the same start tag share the
    /// same `(ns_uri, local_name)` pair (XML Namespaces 1.0 §6.3).
    fn check_duplicate_resolved_attrs(
        &self,
        attrs: &[(QName, Text)],
        span: &Range<usize>,
    ) -> Parsed<()> {
        if attrs.len() <= 1 {
            return Ok(());
        }
        if attrs.len() <= LINEAR_ATTR_CHECK_MAX {
            for i in 1..attrs.len() {
                let (name, _) = &attrs[i];
                let Some(ns) = &name.ns else {
                    continue;
                };
                for (prev, _) in &attrs[..i] {
                    if prev.ns.as_ref().is_some_and(|p_ns| p_ns == ns) && prev.local == name.local {
                        return Err(self.fault(
                            span,
                            &weavon_ast::join_text!("duplicated attribute ", name.local),
                        ));
                    }
                }
            }
        } else {
            let mut seen: Vec<(&str, &str)> = Vec::with_capacity(attrs.len());
            for (name, _) in attrs {
                let Some(ns) = name.ns.as_deref() else {
                    continue;
                };
                let key = (ns, name.local.as_str());
                match seen.binary_search(&key) {
                    Ok(_) => {
                        return Err(self.fault(
                            span,
                            &weavon_ast::join_text!("duplicated attribute ", name.local),
                        ));
                    }
                    Err(pos) => seen.insert_at(pos, key),
                }
            }
        }
        Ok(())
    }

    /// Resolves an attribute name that holds the raw name in `local`, as
    /// [`Parser::resolve_qname`] does. The local part stays in its buffer.
    fn resolve_attr_qname(&mut self, name: &mut QName, span: &Range<usize>) -> Parsed<()> {
        if let Some(colon) = name.local.find(':') {
            let prefix = name.local.at(..colon);
            let local = name.local.at(colon + 1..);
            if prefix.is_empty() {
                return Err(self.fault(span, "empty namespace prefix"));
            }
            if local.is_empty() {
                return Err(self.fault(span, "empty attribute local name"));
            }
            if !self.fragment && local.contains(':') {
                return Err(self.fault(span, "multiple colons in attribute name"));
            }
            let (p, ns) = self.resolve_prefix(prefix, span)?;
            name.ns = ns;
            name.prefix = Some(p);
            name.local.replace_range(..=colon, "");
        }
        Ok(())
    }

    fn resolve_prefix(
        &mut self,
        prefix: &str,
        span: &Range<usize>,
    ) -> Parsed<(Arc<str>, Option<Arc<str>>)> {
        let declares = |known: &Namespace| known.prefix.as_deref() == Some(prefix);
        if !self
            .namespaces
            .get(self.last_namespace)
            .is_some_and(declares)
        {
            let found = self.namespaces.iter().position(declares);
            self.last_namespace = found.unwrap_or(usize::MAX);
        }
        let known = self.namespaces.get(self.last_namespace);
        let ns = known.and_then(Namespace::uri);
        let p = match known.and_then(|known| known.prefix.clone()) {
            Some(p) => p,
            None => self.intern(prefix)?,
        };
        if !self.fragment && ns.is_none() {
            return Err(self.fault(
                span,
                &weavon_ast::join_text!("undeclared namespace prefix '", prefix, "'"),
            ));
        }
        Ok((p, ns))
    }

    /// Resolves an element name. Unprefixed attributes do not inherit the
    /// default namespace in XML, so [`Parser::resolve_attr_qname`] resolves them.
    fn resolve_qname(&mut self, raw: &str, span: &Range<usize>) -> Parsed<QName> {
        let (prefix, ns, local) = match raw.split_once(':') {
            Some((prefix, local)) => {
                if prefix.is_empty() {
                    return Err(self.fault(span, "empty namespace prefix"));
                }
                if prefix == "xmlns" {
                    return Err(self.fault(
                        span,
                        "reserved 'xmlns' prefix is not allowed on an element name",
                    ));
                }
                if local.is_empty() {
                    return Err(self.fault(span, "empty element local name"));
                }
                if !self.fragment && local.contains(':') {
                    return Err(self.fault(span, "multiple colons in element name"));
                }
                let (p, ns) = self.resolve_prefix(prefix, span)?;
                (Some(p), ns, local)
            }
            None => {
                let default = self.namespaces.iter().find(|n| n.prefix.is_none());
                let ns = default.and_then(Namespace::uri);
                (None, ns, raw)
            }
        };
        Ok(QName {
            ns,
            prefix,
            local: text_from(local),
        })
    }
}
