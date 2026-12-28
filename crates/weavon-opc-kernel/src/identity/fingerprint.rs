use super::{Family, REL, STRICT_REL, W14, family};
use crate::opc::{Relationships, Target};
use crate::{
    Fuel, Result,
    xml_ns::{Element, Kind, Node, XML, XMLNS, XmlDoc},
};
use weavon_base::{
    BoundedVec,
    hash::{Digest32, Sha256},
};

fn atom(hash: &mut Sha256, text: &str, fuel: &mut Fuel) -> Result<()> {
    fuel.step(text.len())?;
    hash.update(text.as_bytes());
    hash.update(&[0]);
    Ok(())
}
fn renumbered(local: &str) -> bool {
    matches!(
        local,
        "footnote"
            | "endnote"
            | "comment"
            | "footnoteReference"
            | "endnoteReference"
            | "commentReference"
            | "commentRangeStart"
            | "commentRangeEnd"
    )
}

fn start(
    hash: &mut Sha256,
    e: &Element<'_>,
    links: Option<&Relationships>,
    fuel: &mut Fuel,
) -> Result<()> {
    hash.update(&[0, 1]);
    atom(hash, &e.expanded.namespace, fuel)?;
    atom(hash, e.expanded.local, fuel)?;
    for a in &e.attributes {
        let ns = a.expanded.namespace.as_ref();
        let local = a.expanded.local;
        let word_metadata = ns == e.expanded.namespace
            && family(e) == Family::Word
            && (local.starts_with("rsid") || (local == "id" && renumbered(e.expanded.local)));
        if ns == XMLNS
            || (ns == W14 && matches!(local, "paraId" | "textId"))
            || word_metadata
            || (ns == XML && local == "space")
        {
            continue;
        }
        hash.update(&[2]);
        atom(hash, ns, fuel)?;
        atom(hash, local, fuel)?;
        if matches!(ns, REL | STRICT_REL) {
            let value =
                links
                    .and_then(|set| set.get(&a.value))
                    .map_or("", |link| match &link.resolved {
                        Target::Internal(name) => name.as_str(),
                        Target::External | Target::Missing => &link.target,
                    });
            atom(hash, value, fuel)?;
        } else {
            atom(hash, &a.value, fuel)?;
        }
    }
    hash.update(&[0, 3]);
    Ok(())
}

struct Structure {
    hash: Sha256,
    ends: BoundedVec<usize>,
}
impl Structure {
    fn new() -> Self {
        Self {
            hash: Sha256::new(),
            ends: BoundedVec::new(),
        }
    }
    fn close(&mut self, at: usize) {
        while self.ends.last().is_some_and(|end| *end <= at) {
            self.hash.update(&[0, 4]);
            self.ends.pop();
        }
    }
    fn open(
        &mut self,
        node: &Node<'_>,
        e: &Element<'_>,
        links: Option<&Relationships>,
        fuel: &mut Fuel,
    ) -> Result<()> {
        start(&mut self.hash, e, links, fuel)?;
        self.ends.push(node.span.end, fuel)?;
        Ok(())
    }
    fn finish(mut self) -> Digest32 {
        self.close(usize::MAX);
        self.hash.finalize()
    }
}
fn properties(doc: &XmlDoc<'_>, id: crate::xml_ns::NodeId, fuel: &mut Fuel) -> Result<Digest32> {
    let mut style = Structure::new();
    for n in doc.subtree(id) {
        style.close(n.span.start);
        if let Some(e) = n.element() {
            style.open(n, e, None, fuel)?;
        }
    }
    Ok(style.finish())
}

/// Adjacent text runs with the same properties form one text stream.
/// XML forbids NUL in text and names, so it delimits structural records.
pub(super) fn fingerprint(
    doc: &XmlDoc<'_>,
    root: &Node<'_>,
    links: Option<&Relationships>,
    fuel: &mut Fuel,
) -> Result<Digest32> {
    fuel.step(root.span.len())?;
    let mut tree = Structure::new();
    let mut skip = 0;
    let mut run_style = None;
    let mut last_style = None;
    for n in doc.subtree(root.id) {
        if n.span.start < skip {
            continue;
        }
        tree.close(n.span.start);
        match &n.kind {
            Kind::Element(e) => {
                if family(e) == Family::Word {
                    match e.expanded.local {
                        "proofErr" | "lastRenderedPageBreak" => {
                            skip = n.span.end;
                            continue;
                        }
                        "r" => {
                            run_style = None;
                            continue;
                        }
                        "rPr"
                            if n.parent
                                .and_then(|id| doc.node(id))
                                .and_then(Node::element)
                                .is_some_and(|el| {
                                    family(el) == Family::Word && el.expanded.local == "r"
                                }) =>
                        {
                            run_style = if doc.children(n.id).any(|n| n.element().is_some()) {
                                Some(properties(doc, n.id, fuel)?)
                            } else {
                                None
                            };
                            skip = n.span.end;
                            continue;
                        }
                        "t" => continue,
                        _ => {}
                    }
                }
                if n.parent
                    .and_then(|id| doc.node(id))
                    .and_then(Node::element)
                    .is_some_and(|el| family(el) == Family::Word && el.expanded.local == "r")
                    && let Some(style) = run_style
                {
                    tree.hash.update(&[0, 5]);
                    tree.hash.update(style.as_bytes());
                }
                tree.open(n, e, links, fuel)?;
                last_style = None;
            }
            Kind::Text(t) | Kind::Cdata(t) => {
                let in_text = n
                    .parent
                    .and_then(|id| doc.node(id))
                    .and_then(Node::element)
                    .is_some_and(|e| matches!(e.expanded.local, "t" | "instrText" | "delText"));
                if !in_text && t.trim().is_empty() {
                    continue;
                }
                if run_style != last_style {
                    tree.hash.update(&[0, 5]);
                    if let Some(style) = run_style {
                        tree.hash.update(style.as_bytes());
                    }
                    tree.hash.update(&[0]);
                    last_style = run_style;
                }
                tree.hash.update(t.as_bytes());
            }
            _ => {}
        }
    }
    Ok(tree.finish())
}
