use crate::{BoundedVec, BudgetError, Fuel, Result};
use alloc::{borrow::Cow, string::String, vec::Vec};
use weavon_base::{
    BoundedBuf,
    xml::{XmlAttribute, XmlError, XmlEvent, XmlReader},
};

struct Entry<'a> {
    name: &'a str,
    attrs: Vec<XmlAttribute<'a>>,
    text: Cow<'a, str>,
    end: usize,
    parent: usize,
}
pub(crate) struct Document<'a>(Vec<Entry<'a>>);
#[derive(Clone, Copy)]
pub(crate) struct Node<'a>(&'a [Entry<'a>], usize);

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl<'a> Document<'a> {
    pub fn parse(input: &'a str, f: &mut Fuel) -> Result<Self> {
        f.step(input.len())?;
        let slots = input
            .as_bytes()
            .windows(2)
            .filter(|p| (p[0] == b'<' && p[1] != b'/') || (p[0] == b'>' && p[1] != b'<'))
            .count();
        let mut storage = BoundedVec::new();
        storage.try_reserve_exact(slots, f)?;
        let mut rows: Vec<Entry<'a>> = storage.into_vec();
        let mut depth = 0;
        let mut parent = usize::MAX;
        for event in XmlReader::new(input, f) {
            let end = rows.len() + 1;
            match event? {
                XmlEvent::Start {
                    name,
                    attributes,
                    empty,
                } => {
                    if depth >= 64 {
                        return Err(BudgetError::DepthExceeded.into());
                    }
                    if name.starts_with(':') || name.ends_with(':') || name.split(':').count() > 2 {
                        return Err(XmlError::InvalidName.into());
                    }
                    rows.push(Entry {
                        name: local(name),
                        attrs: attributes,
                        text: Cow::Borrowed(""),
                        end,
                        parent,
                    });
                    if !empty {
                        depth += 1;
                        parent = end - 1;
                    }
                }
                XmlEvent::End(_) => {
                    depth -= 1;
                    rows[parent].end = end - 1;
                    parent = rows[parent].parent;
                }
                XmlEvent::Text(text) | XmlEvent::Cdata(text) => rows.push(Entry {
                    name: "",
                    attrs: Vec::new(),
                    text,
                    end,
                    parent,
                }),
                _ => {}
            }
        }
        if rows.is_empty() {
            return Err(XmlError::MissingRoot.into());
        }
        f.step(rows.len().saturating_mul(48))?;
        let mut i = 0;
        while i < rows.len() {
            if !rows[i].name.is_empty() {
                let node = Node(&rows, i);
                node.check_attributes(f)?;
                i += 1;
                continue;
            }
            let start = i;
            i += 1;
            while i < rows.len() && rows[i].name.is_empty() && rows[i].parent == rows[start].parent
            {
                i += 1;
            }
            if i > start + 1 {
                let mut bytes = BoundedBuf::new();
                for part in &mut rows[start..i] {
                    f.step(part.text.len())?;
                    bytes.extend_from_slice(part.text.as_bytes(), f)?;
                    part.name = "#omit";
                }
                rows[start].name = "";
                rows[start].text = Cow::Owned(
                    String::from_utf8(bytes.into_vec()).map_err(|_| XmlError::InvalidCharacter)?,
                );
                rows[start].end = i;
            }
        }
        for i in 0..rows.len() {
            if rows[i].name != "AlternateContent" {
                continue;
            }
            let wrapper = Node(&rows, i);
            let mut fallback = None;
            let mut selected = None;
            for branch in wrapper.children() {
                f.step(1)?;
                if branch.name() == "Fallback" {
                    fallback = Some(branch.1);
                }
                if branch.name() == "Choice" && branch.supported(f)? {
                    selected = Some(branch.1);
                    break;
                }
            }
            let mut j = i + 1;
            while j < rows[i].end {
                rows[j].name = if Some(j) == selected.or(fallback) {
                    "#unwrap"
                } else {
                    "#omit"
                };
                j = rows[j].end;
            }
            rows[i].name = "#unwrap";
        }
        Ok(Self(rows))
    }
    pub fn root(&self) -> Node<'_> {
        Node(&self.0, 0)
    }
}
impl<'a> Node<'a> {
    fn namespace(self, prefix: &str, f: &mut Fuel) -> Result<Option<&'a str>> {
        if prefix == "xml" {
            return Ok(Some("http://www.w3.org/XML/1998/namespace"));
        }
        let mut i = self.1;
        while i != usize::MAX {
            let entry = &self.0[i];
            f.step(
                1 + (prefix.len() + 6)
                    .saturating_mul(entry.attrs.len().max(1).ilog2() as usize + 1),
            )?;
            if let Ok(j) = entry
                .attrs
                .binary_search_by(|a| match a.name.strip_prefix("xmlns:") {
                    Some(p) => p.cmp(prefix),
                    None => a.name.cmp("xmlns:"),
                })
            {
                return Ok(Some(&entry.attrs[j].value));
            }
            i = entry.parent;
        }
        Ok(None)
    }
    fn check_attributes(self, f: &mut Fuel) -> Result<()> {
        let attrs = &self.0[self.1].attrs;
        if attrs.len() < 2 {
            return Ok(());
        }
        let mut names = BoundedVec::new();
        for a in attrs {
            f.step(a.name.len() + 1)?;
            let Some((prefix, key)) = a.name.split_once(':') else {
                continue;
            };
            if prefix == "xmlns" {
                continue;
            }
            if let Some(uri) = self.namespace(prefix, f)? {
                f.step((uri.len() + key.len()).saturating_mul(attrs.len().ilog2() as usize + 1))?;
                names.push((uri, key), f)?;
            }
        }
        names.sort_unstable();
        if names.windows(2).any(|p| p[0] == p[1]) {
            return Err(XmlError::DuplicateAttribute.into());
        }
        Ok(())
    }
    fn supported(self, f: &mut Fuel) -> Result<bool> {
        let required = self.get("Requires");
        if required.trim().is_empty() {
            return Ok(false);
        }
        for prefix in required.split_ascii_whitespace() {
            let Some(uri) = self.namespace(prefix, f)? else {
                return Ok(false);
            };
            f.step(uri.len())?;
            if !matches!(
                uri,
                "http://schemas.openxmlformats.org/drawingml/2006/main"
                    | "http://schemas.openxmlformats.org/drawingml/2006/chart"
                    | "http://schemas.openxmlformats.org/drawingml/2006/diagram"
                    | "http://schemas.openxmlformats.org/drawingml/2006/picture"
                    | "http://schemas.openxmlformats.org/presentationml/2006/main"
                    | "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
                    | "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"
                    | "http://purl.oclc.org/ooxml/drawingml/main"
                    | "http://purl.oclc.org/ooxml/drawingml/chart"
                    | "http://purl.oclc.org/ooxml/drawingml/diagram"
                    | "http://purl.oclc.org/ooxml/drawingml/picture"
            ) {
                return Ok(false);
            }
        }
        Ok(true)
    }
    pub fn name(self) -> &'a str {
        self.0[self.1].name
    }
    pub fn attr(self, k: &str) -> Option<&'a str> {
        let attrs = &self.0[self.1].attrs;
        attrs
            .binary_search_by_key(&k, |a| a.name)
            .ok()
            .map(|i| attrs[i].value.as_ref())
    }
    pub fn get(self, k: &str) -> &'a str {
        self.attr(k).unwrap_or("")
    }
    pub fn int(self, k: &str, default: i64) -> i64 {
        self.get(k).parse().unwrap_or(default)
    }
    pub fn geometry_int(self, k: &str) -> Result<i64> {
        self.attr(k)
            .map_or(Ok(0), str::parse)
            .map_err(|_| crate::DrawingError::InvalidGeometry("geometry number"))
    }
    pub fn bool(self, k: &str) -> bool {
        matches!(self.get(k), "1" | "true" | "on")
    }
    fn iter(self, direct: bool) -> impl Iterator<Item = Self> {
        let mut pos = self.1 + usize::from(direct);
        core::iter::from_fn(move || {
            while pos < self.0[self.1].end {
                let node = Self(self.0, pos);
                let name = node.name();
                pos = if name == "#omit" || (direct && name != "#unwrap") {
                    self.0[pos].end
                } else {
                    pos + 1
                };
                if !matches!(name, "#omit" | "#unwrap") && (!direct || !name.is_empty()) {
                    return Some(node);
                }
            }
            None
        })
    }
    pub fn children(self) -> impl Iterator<Item = Self> {
        self.iter(true)
    }
    pub fn child(self, name: &str) -> Option<Self> {
        self.children().find(|n| n.name() == name)
    }
    pub fn all(self) -> impl Iterator<Item = Self> {
        self.iter(false)
    }
    pub fn find(self, name: &str) -> Option<Self> {
        self.all().find(|n| n.name() == name)
    }
    pub fn val(self, name: &str) -> &'a str {
        self.child(name).map_or("", |n| n.get("val"))
    }
    pub fn flag(self, name: &str) -> bool {
        self.child(name)
            .is_some_and(|n| n.attr("val").is_none() || n.bool("val"))
    }
    pub fn text(self) -> &'a str {
        self.all()
            .find(|n| n.name().is_empty())
            .map_or("", |n| n.0[n.1].text.as_ref())
    }
    pub fn words(self, f: &mut Fuel) -> Result<String> {
        let mut bytes = BoundedBuf::new();
        let mut paragraph = false;
        for n in self.all() {
            f.step(1)?;
            if n.name() == "p" {
                if paragraph {
                    bytes.push(b'\n', f)?
                }
                paragraph = true;
            }
            if n.name().is_empty() && matches!(n.0[n.0[n.1].parent].name, "t" | "v") {
                bytes.extend_from_slice(n.0[n.1].text.as_bytes(), f)?;
            }
        }
        String::from_utf8(bytes.into_vec()).map_err(|_| XmlError::InvalidCharacter.into())
    }
}
