use super::*;

pub(super) fn references(
    package: &Package<'_>,
    path: &str,
    doc: &XmlDoc<'_>,
    s: &mut Session<'_>,
) -> Result<Vec<(String, String)>> {
    let mut refs = BoundedVec::new();
    let Some(root) = doc
        .node(doc.root())
        .and_then(Node::element)
        .filter(|e| family(e) == Family::Word)
    else {
        return Ok(Vec::new());
    };
    let reference = match root.expanded.local {
        "footnotes" => "footnoteReference",
        "endnotes" => "endnoteReference",
        "comments" => "commentReference",
        _ => return Ok(Vec::new()),
    };
    for set in package.all_relationships() {
        s.fuel.step(set.links().len())?;
        let targets_notes = set.links().iter().any(|link| match &link.resolved {
            Target::Internal(name) => crate::zip::cmp(name.as_str(), path).is_eq(),
            _ => false,
        });
        if !targets_notes {
            continue;
        }
        let Some(source) = set.source().and_then(|s| package.part(s)) else {
            continue;
        };
        if !crate::opc::is_xml(source.name(), source.content_type) {
            continue;
        }
        let bytes = source.read(s)?;
        let fuel = &mut s.fuel;
        let Some(text) = input_xml(source.name(), bytes.xml_text(fuel))? else {
            continue;
        };
        let Some(tree) = input_xml(source.name(), XmlDoc::parse(text.as_bytes(), fuel))? else {
            continue;
        };
        let mut paragraphs = BoundedVec::new();
        for n in tree.nodes() {
            let Some(e) = n.element() else {
                continue;
            };
            if family(e) != Family::Word {
                continue;
            }
            if e.expanded.local == "p"
                && let Some(id) = para_id(e)
            {
                paragraphs.push(id, fuel)?;
            }
        }
        charge_sort(paragraphs.len(), paragraphs.len(), fuel)?;
        weavon_base::sort::sort_unstable(&mut paragraphs);
        for n in tree.nodes() {
            let Some(e) = n
                .element()
                .filter(|e| family(e) == Family::Word && e.expanded.local == reference)
            else {
                continue;
            };
            let Some(number) = e.attr(&e.expanded.namespace, "id") else {
                continue;
            };
            let mut parent = n.parent;
            while let Some(node) = parent.and_then(|id| tree.node(id)) {
                fuel.step(1)?;
                if let Some(p) = node
                    .element()
                    .filter(|p| family(p) == Family::Word && p.expanded.local == "p")
                {
                    if let Some(id) = para_id(p) {
                        let i = paragraphs.partition_point(|v| *v < id);
                        if paragraphs.get(i + 1) != Some(&id) {
                            let anchor = token(
                                "para",
                                &[source.name(), hex(&id.to_be_bytes(), &mut [0; 64])?],
                                fuel,
                            )?;
                            refs.push((join(&[number], fuel)?, anchor), fuel)?;
                        }
                    }
                    break;
                }
                parent = node.parent;
            }
        }
    }
    let fuel = &mut s.fuel;
    for (id, _) in refs.iter() {
        charge_sort(refs.len(), id.len(), fuel)?;
    }
    weavon_base::sort::sort_unstable_by(&mut refs, |a, b| a.0.cmp(&b.0));
    Ok(refs.into_vec())
}
