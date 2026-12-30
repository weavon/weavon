use crate::{Error, Result, copy};
use alloc::string::String;
use core::ops::{Deref, Index, Range};
use weavon_base::{
    BoundedBuf, BoundedVec, Fuel,
    xml::{XmlEvent, XmlReader},
};

pub const XS: &str = "http://www.w3.org/2001/XMLSchema";
pub const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
pub const SCH: &str = "http://purl.oclc.org/dsdl/schematron";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const XMLNS: &str = "http://www.w3.org/2000/xmlns/";
const BAD: Error = Error::UnsafeXml;

#[derive(Default)]
pub struct Node {
    pub name: String,
    pub uri: String,
    pub parent: usize,
    pub attrs: BoundedVec<usize>,
    pub children: BoundedVec<usize>,
    pub attribute: bool,
    pub nonwhite: bool,
    pub end: usize,
    ns: BoundedVec<(String, String)>,
    text: Range<usize>,
    value: String,
}
impl Node {
    pub fn local(&self) -> &str {
        self.name.rsplit(':').next().unwrap_or("")
    }
    pub fn is(&self, uri: &str, local: &str) -> bool {
        self.uri == uri && self.local() == local
    }
}

#[derive(Default)]
pub struct Doc {
    pub nodes: BoundedVec<Node>,
    text: String,
}
impl Index<usize> for Doc {
    type Output = Node;
    fn index(&self, i: usize) -> &Node {
        &self.nodes[i]
    }
}

#[derive(Clone, Copy)]
pub struct El<'a> {
    pub doc: &'a Doc,
    pub id: usize,
}
impl Deref for El<'_> {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.doc[self.id]
    }
}
impl<'a> El<'a> {
    pub fn attr(self, name: &str) -> Option<&'a str> {
        self.doc[self.id]
            .attrs
            .iter()
            .map(|&a| &self.doc[a])
            .find(|a| a.name == name)
            .map(|a| a.value.as_str())
    }
    pub fn children(self) -> impl Iterator<Item = El<'a>> {
        self.doc[self.id]
            .children
            .iter()
            .map(move |&i| self.doc.el(i))
    }
    pub fn local_name(self) -> &'a str {
        self.doc[self.id].local()
    }
    pub fn text(self) -> &'a str {
        self.doc.text(self.id)
    }
    pub fn ns(self, prefix: &str) -> Option<&'a str> {
        if prefix == "xml" {
            return Some(XML);
        }
        let mut i = self.id;
        while i != 0 {
            if let Some((_, uri)) = self.doc[i].ns.iter().find(|(p, _)| p == prefix) {
                return Some(uri);
            }
            i = self.doc[i].parent;
        }
        prefix.is_empty().then_some("")
    }
    pub fn expand(self, name: &'a str) -> Result<(&'a str, &'a str)> {
        let (prefix, local) = qname(name)?;
        Ok((self.ns(prefix).ok_or(BAD)?, local))
    }
}
pub fn ncname(s: &str) -> bool {
    fn start(c: char) -> bool {
        matches!(c,'A'..='Z'|'_'|'a'..='z'|'\u{c0}'..='\u{d6}'|'\u{d8}'..='\u{f6}'|'\u{f8}'..='\u{2ff}'|'\u{370}'..='\u{37d}'|'\u{37f}'..='\u{1fff}'|'\u{200c}'..='\u{200d}'|'\u{2070}'..='\u{218f}'|'\u{2c00}'..='\u{2fef}'|'\u{3001}'..='\u{d7ff}'|'\u{f900}'..='\u{fdcf}'|'\u{fdf0}'..='\u{fffd}'|'\u{10000}'..='\u{effff}')
    }
    let mut chars = s.chars();
    chars.next().is_some_and(start) && chars.all(|c| {
        start(c)
            || matches!(c,'-'|'.'|'0'..='9'|'\u{b7}'|'\u{300}'..='\u{36f}'|'\u{203f}'..='\u{2040}')
    })
}
fn qname(s: &str) -> Result<(&str, &str)> {
    let (p, l) = s.split_once(':').unwrap_or(("", s));
    if !ncname(l) || s.starts_with(':') || (!p.is_empty() && !ncname(p)) {
        return Err(BAD);
    }
    Ok((p, l))
}
pub fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

impl Doc {
    pub fn el(&self, id: usize) -> El<'_> {
        El { doc: self, id }
    }
    pub fn root(&self) -> El<'_> {
        self.el(1)
    }
    pub fn text(&self, i: usize) -> &str {
        if self[i].attribute {
            &self[i].value
        } else {
            &self.text[self[i].text.clone()]
        }
    }
    pub fn parse(bytes: &[u8], f: &mut Fuel) -> Result<Self> {
        f.step(bytes.len())?;
        let s = core::str::from_utf8(bytes).map_err(|_| BAD)?;
        // XmlReader borrows the budget for its lifetime. Size the event buffer before the second pass.
        let mut count = 0;
        for event in XmlReader::new(s, f) {
            match event.map_err(|_| BAD)? {
                XmlEvent::Start { .. }
                | XmlEvent::Text(_)
                | XmlEvent::End(_)
                | XmlEvent::Cdata(_) => count += 1,
                XmlEvent::ProcessingInstruction { target, .. }
                    if target.contains(':') || target == "xml-stylesheet" =>
                {
                    return Err(BAD);
                }
                _ => {}
            }
        }
        let mut events = alloc::vec::Vec::new();
        weavon_base::try_reserve_exact(&mut events, count, f)?;
        for e in XmlReader::new(s, f) {
            let e = e.map_err(|_| BAD)?;
            if matches!(
                e,
                XmlEvent::Start { .. } | XmlEvent::Text(_) | XmlEvent::End(_) | XmlEvent::Cdata(_)
            ) {
                events.push(e)
            }
        }
        let mut d = Doc::default();
        d.nodes.push(Node::default(), f)?;
        let mut parent = 0;
        let mut text = BoundedBuf::new();
        for e in events {
            f.step(1)?;
            match e {
                XmlEvent::Start {
                    name,
                    attributes,
                    empty,
                } => {
                    let id = d.nodes.len();
                    let mut node = Node {
                        name: copy(name, f)?,
                        parent,
                        text: text.len()..text.len(),
                        ..Node::default()
                    };
                    for a in &attributes {
                        let (p, l) = qname(a.name)?;
                        if a.name != "xmlns" && p != "xmlns" {
                            continue;
                        }
                        let key = if p.is_empty() { "" } else { l };
                        let uri = a.value.as_ref();
                        if key == "xmlns"
                            || uri == XMLNS
                            || (key == "xml") != (uri == XML)
                            || (!key.is_empty() && uri.is_empty())
                            || uri.chars().any(space)
                        {
                            return Err(BAD);
                        }
                        node.ns.push((copy(key, f)?, copy(uri, f)?), f)?;
                    }
                    d.nodes.push(node, f)?;
                    d.nodes[parent].children.push(id, f)?;
                    d.nodes[id].uri = d.resolve(id, name, false, f)?;
                    if d[id].uri == "http://www.w3.org/2001/XInclude" {
                        return Err(BAD);
                    }
                    for a in attributes {
                        if a.name == "xmlns" || a.name.starts_with("xmlns:") {
                            continue;
                        }
                        let uri = d.resolve(id, a.name, true, f)?;
                        let (_, l) = qname(a.name)?;
                        if uri == XML && l == "base" {
                            return Err(BAD);
                        }
                        for &prev in d[id].attrs.iter() {
                            f.step(1 + a.name.len() + uri.len())?;
                            if d[prev].is(&uri, l) {
                                return Err(BAD);
                            }
                        }
                        let index = d.nodes.len();
                        let node = Node {
                            name: copy(a.name, f)?,
                            uri,
                            parent: id,
                            attribute: true,
                            value: copy(&a.value, f)?,
                            end: index + 1,
                            ..Node::default()
                        };
                        d.nodes.push(node, f)?;
                        d.nodes[id].attrs.push(index, f)?;
                    }
                    if empty {
                        d.nodes[id].end = d.nodes.len()
                    } else {
                        parent = id
                    }
                }
                XmlEvent::Text(t) | XmlEvent::Cdata(t) => {
                    d.nodes[parent].nonwhite |= t.chars().any(|c| !space(c));
                    text.extend_from_slice(t.as_bytes(), f)?;
                }
                XmlEvent::End(_) => {
                    d.nodes[parent].text.end = text.len();
                    d.nodes[parent].end = d.nodes.len();
                    parent = d[parent].parent;
                }
                _ => {}
            }
        }
        d.nodes[0].end = d.nodes.len();
        d.nodes[0].text.end = text.len();
        d.text = String::from_utf8(text.into_vec()).map_err(|_| BAD)?;
        Ok(d)
    }
    fn resolve(&self, mut id: usize, name: &str, attr: bool, f: &mut Fuel) -> Result<String> {
        let (prefix, _) = qname(name)?;
        if attr && prefix.is_empty() {
            return Ok(String::new());
        }
        if prefix == "xml" {
            return copy(XML, f);
        }
        while id != 0 {
            f.step(
                self[id]
                    .ns
                    .len()
                    .saturating_mul(1 + prefix.len())
                    .saturating_add(1),
            )?;
            if let Some((_, uri)) = self[id].ns.iter().find(|(k, _)| k == prefix) {
                return copy(uri, f);
            }
            id = self[id].parent;
        }
        if prefix.is_empty() {
            Ok(String::new())
        } else {
            Err(BAD)
        }
    }
    pub fn path(&self, mut id: usize, f: &mut Fuel) -> Result<String> {
        let mut chain = BoundedVec::new();
        while id != 0 {
            chain.push(id, f)?;
            id = self[id].parent
        }
        let mut out = BoundedBuf::new();
        if chain.is_empty() {
            out.push(b'/', f)?
        }
        for &i in chain.iter().rev() {
            let n = &self[i];
            out.push(b'/', f)?;
            if n.attribute {
                out.push(b'@', f)?
            }
            f.step(n.name.len() + 1)?;
            let bound_at_root = if let Some((prefix, _)) = n.name.split_once(':') {
                f.step(self[1].ns.len().saturating_mul(1 + prefix.len()))?;
                self.root().ns(prefix) == Some(n.uri.as_str())
            } else {
                n.uri.is_empty()
            };
            if bound_at_root {
                out.extend_from_slice(n.name.as_bytes(), f)?;
            } else {
                f.step(n.uri.len())?;
                out.extend_from_slice(b"*[local-name()='", f)?;
                out.extend_from_slice(n.local().as_bytes(), f)?;
                out.extend_from_slice(b"' and namespace-uri()='", f)?;
                for b in n.uri.bytes() {
                    out.push(b, f)?;
                    if b == b'\'' {
                        out.push(b, f)?
                    }
                }
                out.extend_from_slice(b"']", f)?;
            }
            if !n.attribute {
                let mut ordinal = 1usize;
                for &other in self[n.parent].children.iter().take_while(|&&k| k != i) {
                    f.step(1 + n.uri.len() + n.name.len())?;
                    ordinal += usize::from(self[other].is(&n.uri, n.local()));
                }
                out.push(b'[', f)?;
                let mut digits = [0u8; 20];
                let mut pos = digits.len();
                while ordinal > 0 {
                    pos -= 1;
                    digits[pos] = b'0' + (ordinal % 10) as u8;
                    ordinal /= 10
                }
                out.extend_from_slice(&digits[pos..], f)?;
                out.push(b']', f)?;
            }
        }
        String::from_utf8(out.into_vec()).map_err(|_| BAD)
    }
}
