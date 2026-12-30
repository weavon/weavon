use super::*;
use opc::xml_ns::{Element, XML};

fn word(e: &Element<'_>) -> bool {
    matches!(
        e.expanded.namespace.as_ref(),
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            | "http://purl.oclc.org/ooxml/wordprocessingml/main"
    )
}

pub(super) fn inline_domain(e: &Element<'_>) -> Option<&'static str> {
    if word(e) {
        match e.expanded.local {
            "bookmarkStart" | "bookmarkEnd" => Some("bookmark"),
            "ins" | "del" => Some("revision"),
            _ => None,
        }
    } else if e.expanded.local == "docPr"
        && matches!(
            e.expanded.namespace.as_ref(),
            "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"
        )
    {
        Some("drawing")
    } else {
        None
    }
}

#[derive(Default)]
pub(super) struct InlineIds {
    bookmarks: Map<String, u32>,
    base: Set<(&'static str, u32)>,
    allocated: Set<(&'static str, u32)>,
    next: Map<&'static str, u32>,
}
impl InlineIds {
    pub fn collect(
        &mut self,
        pkg: &Package,
        base: bool,
        remap: &mut Map<String, Map<String, String>>,
        f: &mut Fuel,
    ) -> Result<()> {
        for part in pkg
            .parts()
            .filter(|p| p.name().starts_with("word/") && p.name().ends_with(".xml"))
        {
            let content = part.read(&mut weavon_office_io::session(f))?;
            let source = content.xml_text(f)?;
            if !["bookmarkStart", "docPr", ":ins", ":del", "<ins", "<del"]
                .iter()
                .any(|tag| source.contains(tag))
            {
                continue;
            }
            let doc = XmlDoc::parse(source.as_bytes(), f)?;
            for e in doc.nodes().iter().filter_map(Node::element) {
                let Some(domain) = inline_domain(e) else {
                    continue;
                };
                if e.expanded.local == "bookmarkEnd" {
                    continue;
                }
                let ns = if domain == "drawing" {
                    ""
                } else {
                    &e.expanded.namespace
                };
                let Some(raw) = e.attr(ns, "id") else {
                    continue;
                };
                let Some(id) = raw.parse::<u32>().ok() else {
                    continue;
                };
                f.reserve(256)?;
                f.step(1)?;
                let name = e.attr(ns, "name").filter(|_| domain == "bookmark");
                let known = if let Some(name) = name {
                    self.bookmarks.get(name).copied()
                } else {
                    self.base.contains(&(domain, id)).then_some(id)
                };
                let mapped = if let Some(n) = known {
                    n
                } else if self.allocated.insert((domain, id)) {
                    id
                } else {
                    let next = self.next.entry(domain).or_insert(1);
                    while !self.allocated.insert((domain, *next)) {
                        f.step(1)?;
                        *next = next.checked_add(1).ok_or(Invalid)?;
                    }
                    *next
                };
                if base {
                    self.base.insert((domain, id));
                }
                if let Some(name) = name {
                    self.bookmarks.insert(name.to_owned(), mapped);
                }
                if mapped != id {
                    remap
                        .entry(domain.into())
                        .or_default()
                        .insert(raw.into(), mapped.to_string());
                }
            }
        }
        Ok(())
    }
}

pub(super) fn semantic_digest(
    doc: &XmlDoc<'_>,
    root: NodeId,
    alignment: Digest32,
    f: &mut Fuel,
) -> Result<Digest32> {
    let mut hash = Sha256::new();
    hash.update(alignment.as_bytes());
    let mut offset = 0usize;
    for n in doc.subtree(root) {
        f.step(1)?;
        match &n.kind {
            Kind::Text(text) | Kind::Cdata(text) => offset += text.len(),
            Kind::Element(e) if word(e) => {
                let reference = matches!(
                    e.expanded.local,
                    "footnoteReference"
                        | "endnoteReference"
                        | "commentReference"
                        | "commentRangeStart"
                        | "commentRangeEnd"
                );
                let value = if reference {
                    e.attr(&e.expanded.namespace, "id")
                } else {
                    e.attr(XML, "space")
                };
                if let Some(v) = value {
                    hash.update(&(offset as u64).to_be_bytes());
                    hash.update(e.expanded.local.as_bytes());
                    hash.update(&[0]);
                    hash.update(v.as_bytes());
                    hash.update(&[0]);
                }
            }
            _ => {}
        }
    }
    Ok(hash.finalize())
}

pub(super) fn check(data: &[u8], f: &mut Fuel) -> Result<()> {
    let doc = XmlDoc::parse(data, f)?;
    let mut fields = vec![];
    let mut styles = Set::new();
    for el in doc
        .nodes()
        .iter()
        .filter_map(Node::element)
        .filter(|e| word(e))
    {
        f.step(1)?;
        let ns = &el.expanded.namespace;
        match el.expanded.local {
            "style" => {
                if let Some(id) = el.attr(ns, "styleId")
                    && !styles.insert(id)
                {
                    return Err(Error::Conflict(StyleRenameCollision));
                }
            }
            "fldChar" => match el.attr(ns, "fldCharType") {
                Some("begin") => {
                    f.reserve(1)?;
                    fields.push(false);
                }
                Some("separate") => match fields.last_mut() {
                    Some(separated @ false) => *separated = true,
                    _ => return Err(Error::Conflict(DeletedTarget)),
                },
                Some("end") if fields.pop().is_none() => {
                    return Err(Error::Conflict(DeletedTarget));
                }
                _ => {}
            },
            _ => {}
        }
    }
    if !fields.is_empty() {
        return Err(Error::Conflict(DeletedTarget));
    }
    Ok(())
}
