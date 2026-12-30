use super::*;
use weavon_base::xml::XmlWriter;

#[derive(Debug, Clone)]
pub(crate) struct Tab {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub tables: Vec<String>,
}
pub(crate) fn tabs(p: &Package, f: &mut Fuel) -> Result<Vec<Tab>> {
    let Some(book) = p.part(BOOK) else {
        return Ok(Vec::new());
    };
    let content = book.read(&mut weavon_office_io::session(f))?;
    let xml = content.xml_text(f)?;
    let doc = XmlDoc::parse(xml.as_bytes(), f)?;
    let mut tabs = vec![];
    let mut ids = Set::new();
    let mut paths = Set::new();
    for e in doc
        .nodes()
        .iter()
        .filter_map(Node::element)
        .filter(|e| e.expanded.local == "sheet")
    {
        let id = e
            .attr("", "sheetId")
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or(Invalid)?;
        let name = e.attr("", "name").ok_or(Invalid)?.to_owned();
        let rel = e
            .attr(REL, "id")
            .or_else(|| e.attr(STRICT_REL, "id"))
            .ok_or(Invalid)?;
        let link = p
            .relationships(Some(BOOK))
            .and_then(|r| r.get(rel))
            .ok_or(Invalid)?;
        let Target::Internal(target) = &link.resolved else {
            return Err(Error::Conflict(DeletedTarget));
        };
        let path = p.part(target.as_str()).ok_or(Invalid)?.name().to_owned();
        if !ids.insert(id) || !paths.insert(path.clone()) {
            return Err(Invalid);
        }
        let tables = p
            .relationships(Some(&path))
            .into_iter()
            .flat_map(|r| r.links())
            .filter_map(|r| {
                if r.relationship_type.ends_with("/table")
                    && let Target::Internal(t) = &r.resolved
                {
                    Some(t.as_str().to_owned())
                } else {
                    None
                }
            })
            .collect();
        tabs.push(Tab {
            id,
            name,
            path,
            tables,
        });
    }
    Ok(tabs)
}
type Names = Map<String, String>;
type Remap = Map<String, Names>;
fn canonical<'a>(aliases: &'a Names, path: &'a str) -> &'a str {
    aliases.get(path).map_or(path, String::as_str)
}
fn note(tag: &str) -> Option<&'static str> {
    match tag {
        "comment" | "commentReference" | "commentRangeStart" | "commentRangeEnd" => Some("comment"),
        "footnote" | "footnoteReference" => Some("footnote"),
        "endnote" | "endnoteReference" => Some("endnote"),
        _ => None,
    }
}

fn mapped_xml(doc: &XmlDoc<'_>, path: &str, remap: &Remap, f: &mut Fuel) -> Result<Option<String>> {
    if remap.is_empty() {
        return Ok(None);
    }
    let mut patches = vec![];
    for n in doc.nodes() {
        let Some(e) = n.element() else { continue };
        let mut attrs = Vec::new();
        let mut changed = false;
        for a in &e.attributes {
            let domain = match a.expanded.namespace.as_ref() {
                REL | STRICT_REL => Some(path),
                ns if a.expanded.local == "id" && ns == e.expanded.namespace => {
                    note(e.expanded.local).or_else(|| word::inline_domain(e))
                }
                "" if a.expanded.local == "id" && e.expanded.local == "docPr" => {
                    word::inline_domain(e)
                }
                _ => None,
            };
            let value = domain
                .and_then(|k| remap.get(k))
                .and_then(|m| m.get(a.value.as_ref()))
                .map_or(a.value.as_ref(), String::as_str);
            changed |= value != a.value;
            attrs.push((a.name.raw, value));
        }
        if !changed {
            continue;
        }
        let mut w = XmlWriter::new(f);
        if e.empty {
            w.empty(e.name.raw, &attrs)?
        } else {
            w.start(e.name.raw, &attrs)?;
            w.end(e.name.raw)?
        }
        let mut start = w.finish()?;
        if !e.empty {
            start.truncate(start.len() - e.name.raw.len() - 3)
        }
        patches.push((n.span.start..n.content_span().start, start))
    }
    if patches.is_empty() {
        return Ok(None);
    }
    let refs: Vec<_> = patches
        .iter()
        .map(|(r, t)| (r.clone(), t.as_str()))
        .collect();
    Ok(Some(doc.replace_spans(&refs, f)?))
}

fn notes<'a>(
    p: &'a Package,
    path: &str,
    ids: &[StableId<'a>],
    f: &mut Fuel,
) -> Result<Vec<(String, String, Option<Digest32>)>> {
    let Some(part) = p.part(path) else {
        return Ok(vec![]);
    };
    let content = part.read(&mut weavon_office_io::session(f))?;
    let xml = content.xml_text(f)?;
    let doc = XmlDoc::parse(xml.as_bytes(), f)?;
    let mut out = vec![];
    for id in ids
        .iter()
        .filter(|i| matches!(i.kind, "docx_comment" | "docx_footnote" | "docx_endnote"))
    {
        let e = id
            .node
            .and_then(|n| doc.node(n))
            .and_then(Node::element)
            .ok_or(Invalid)?;
        let number = e.attr(&e.expanded.namespace, "id").ok_or(Invalid)?;
        if matches!(
            e.attr(&e.expanded.namespace, "type"),
            Some("separator" | "continuationSeparator" | "continuationNotice")
        ) {
            continue;
        }
        out.push((id.id.clone(), number.to_owned(), id.fingerprint));
    }
    Ok(out)
}

#[derive(Default)]
pub(crate) struct Links {
    pub aliases: [Names; 3],
    maps: [Remap; 3],
    removed: Set<(String, String)>,
    additions: Vec<(String, String, String, bool, String)>,
    pub problem: Option<ConflictReason>,
}
fn equal_link(a: &opc::opc::Relationship, b: &opc::opc::Relationship, aliases: &Names) -> bool {
    a.relationship_type == b.relationship_type
        && match (&a.resolved, &b.resolved) {
            (Target::Internal(x), Target::Internal(y)) => {
                x.as_str() == canonical(aliases, y.as_str())
            }
            (Target::External, Target::External) | (Target::Missing, Target::Missing) => {
                a.target == b.target
            }
            _ => false,
        }
}
impl Links {
    pub fn prepare(
        bytes: &[u8],
        pkgs: &[Package; 3],
        tabs: &[Vec<Tab>; 3],
        fuel: &mut [Fuel; 3],
    ) -> Result<Self> {
        let mut plan = Self::default();
        let mut allocator = Package::open(bytes, &mut weavon_office_io::session(&mut fuel[0]))?;
        for i in 1..3 {
            for t in &tabs[i] {
                if let Some(base) = tabs[0].iter().find(|b| b.id == t.id) {
                    plan.aliases[i].insert(t.path.clone(), base.path.clone());
                } else if i == 2
                    && tabs[1].iter().any(|a| {
                        a.id == t.id || a.name.eq_ignore_ascii_case(&t.name) || a.path == t.path
                    })
                {
                    plan.problem = Some(StyleRenameCollision)
                }
            }
        }
        let mut inline = word::InlineIds::default();
        for i in 0..3 {
            inline.collect(&pkgs[i], i == 0, &mut plan.maps[i], &mut fuel[i])?;
        }
        for family in ["comment", "footnote", "endnote"] {
            let path = format!("word/{family}s.xml");
            let old = if pkgs[0].part(&path).is_some() {
                pkgs[0].part_identities(&path, &mut weavon_office_io::session(&mut fuel[0]))?
            } else {
                vec![]
            };
            let base = notes(&pkgs[0], &path, &old, &mut fuel[0])?;
            let mut high = base
                .iter()
                .filter_map(|n| n.1.parse::<i64>().ok())
                .max()
                .map_or(0, |n| n.max(0));
            for i in 1..3 {
                if pkgs[i].part(&path).is_none() {
                    continue;
                }
                let ids =
                    pkgs[i].part_identities(&path, &mut weavon_office_io::session(&mut fuel[i]))?;
                let ids = identity::align(&old, ids, &mut fuel[i])?;
                let list = notes(&pkgs[i], &path, &ids, &mut fuel[i])?;
                let mut used = Set::new();
                for (key, id, fp) in list {
                    fuel[i].step(base.len())?;
                    let matched = base
                        .iter()
                        .find(|n| n.1 == id && n.2 == fp)
                        .or_else(|| base.iter().find(|n| n.0 == key))
                        .or_else(|| base.iter().find(|n| n.1 == id));
                    let new = if let Some(n) = matched {
                        n.1.clone()
                    } else if id.starts_with('-') {
                        id.clone()
                    } else {
                        high = high
                            .checked_add(1)
                            .ok_or(Invalid)?
                            .max(id.parse().map_err(|_| Invalid)?);
                        high.to_string()
                    };
                    if !used.insert(new.clone()) {
                        plan.problem = Some(MoveAnchorCollision)
                    }
                    if id != new {
                        plan.maps[i]
                            .entry(family.into())
                            .or_default()
                            .insert(id, new);
                    }
                }
            }
        }
        for i in 1..3 {
            let p = &pkgs[i];
            let aliases = &plan.aliases[i];
            let f = &mut fuel[i];
            for part in p.parts().filter(|p| !p.name().ends_with(".rels")) {
                let path = canonical(aliases, part.name());
                if allocator.part(path).is_none() {
                    let data = part.read(&mut weavon_office_io::session(f))?;
                    allocator.put_part(
                        path,
                        part.content_type,
                        &data,
                        &mut weavon_office_io::session(f),
                    )?
                }
            }
            let mut retained = Set::new();
            for set in p.all_relationships() {
                let source = set.source().map(|s| canonical(aliases, s));
                let path = source.map_or("", |s| s);
                let base = pkgs[0].relationships(source);
                for link in set.links() {
                    let matches = |l: &&opc::opc::Relationship| {
                        equal_link(l, link, aliases)
                            && !retained.contains(&(path.to_owned(), l.id.clone()))
                    };
                    f.step(base.map_or(0, |r| r.links().len()))?;
                    let existing = base.and_then(|r| {
                        r.get(&link.id)
                            .filter(matches)
                            .or_else(|| r.links().iter().find(matches))
                    });
                    let id = if let Some(old) = existing {
                        retained.insert((path.to_owned(), old.id.clone()));
                        old.id.clone()
                    } else {
                        let (target, external) = match &link.resolved {
                            Target::Missing => {
                                plan.problem = Some(DeletedTarget);
                                continue;
                            }
                            Target::External => (link.target.clone(), true),
                            Target::Internal(t) => (
                                format!(
                                    "/{}{}",
                                    canonical(aliases, t.as_str()),
                                    link.target.find('#').map_or("", |i| &link.target[i..])
                                ),
                                false,
                            ),
                        };
                        let typ = &link.relationship_type;
                        if let Some(old) = plan.additions.iter().find(|(s, k, t, e, _)| {
                            s == path && k == typ && t == &target && *e == external
                        }) {
                            old.4.clone()
                        } else {
                            let id = allocator.add_relationship(
                                source,
                                typ,
                                &target,
                                external,
                                &mut weavon_office_io::session(f),
                            )?;
                            plan.additions.push((
                                path.into(),
                                typ.clone(),
                                target,
                                external,
                                id.clone(),
                            ));
                            id
                        }
                    };
                    if link.id != id {
                        plan.maps[i]
                            .entry(path.into())
                            .or_default()
                            .insert(link.id.clone(), id);
                    }
                }
            }
            for set in pkgs[0].all_relationships() {
                let path = set.source().map_or("", |s| s);
                for link in set.links() {
                    let key = (path.to_owned(), link.id.clone());
                    if !retained.contains(&key) {
                        plan.removed.insert(key);
                    }
                }
            }
        }
        Ok(plan)
    }

    fn add(&self, p: &mut Package, f: &mut Fuel) -> Result<()> {
        for (src, typ, target, ext, id) in &self.additions {
            let source = (!src.is_empty()).then_some(src.as_str());
            if p.add_relationship(source, typ, target, *ext, &mut weavon_office_io::session(f))
                .map_err(|e| {
                    if e == opc::Error::Dangling {
                        Error::Conflict(DeletedTarget)
                    } else {
                        e.into()
                    }
                })?
                != *id
            {
                return Err(Error::Conflict(MoveAnchorCollision));
            }
        }
        Ok(())
    }
    fn prune(&self, p: &Package, mut bytes: Vec<u8>, f: &mut Fuel) -> Result<Vec<u8>> {
        for set in p.all_relationships() {
            let path = set.source().map_or("", |s| s);
            let drop: Set<_> = self
                .removed
                .iter()
                .filter(|(s, _)| s == path)
                .map(|(_, id)| id.as_str())
                .collect();
            if drop.is_empty() {
                continue;
            }
            let content = p
                .part(set.path())
                .ok_or(Invalid)?
                .read(&mut weavon_office_io::session(f))?;
            let xml = content.xml_text(f)?;
            let doc = XmlDoc::parse(xml.as_bytes(), f)?;
            let edits: Vec<_> = doc
                .children(doc.root())
                .filter(|n| {
                    n.element()
                        .and_then(|e| e.attr("", "Id"))
                        .is_some_and(|id| drop.contains(id))
                })
                .map(|n| (n.span.clone(), ""))
                .collect();
            if !edits.is_empty() {
                let update = doc.replace_spans(&edits, f)?;
                bytes = zip::Index::open(&bytes, f)?.write_replacing(
                    set.path(),
                    update.as_bytes(),
                    f,
                )?;
            }
        }
        Ok(bytes)
    }
}

pub(crate) fn snapshots(
    packages: &[Package; 3],
    links: &Links,
    fuel: &mut [Fuel; 3],
) -> Result<[Block; 3]> {
    let mut trees: [Block; 3] = std::array::from_fn(|_| Block {
        tag: "package".into(),
        ..Block::default()
    });
    let mut paths = Map::<&str, [Option<&str>; 3]>::new();
    for (i, p) in packages.iter().enumerate() {
        for part in p.parts().filter(|p| {
            !p.name().ends_with(".rels") && !p.name().eq_ignore_ascii_case("xl/calcChain.xml")
        }) {
            let key = canonical(&links.aliases[i], part.name());
            if paths.entry(key).or_default()[i]
                .replace(part.name())
                .is_some()
            {
                return Err(Error::Conflict(StyleRenameCollision));
            }
        }
    }
    for (path, actual) in paths {
        let mut base_ids = vec![];
        for i in 0..3 {
            let Some(name) = actual[i] else { continue };
            let p = &packages[i];
            let part = p.part(name).ok_or(Invalid)?;
            let f = &mut fuel[i];
            let word = path.starts_with("word/");
            let structural = path.ends_with(".xml")
                && (word || path == BOOK || path == SST || path.starts_with("xl/worksheets/"));
            let content = part.read(&mut weavon_office_io::session(f))?;
            f.reserve(content.len().saturating_mul(3))?;
            let mut b = Block {
                key: path.into(),
                kind: "package_part",
                ..Block::default()
            };
            b.skin.ty = part.content_type.into();
            if !structural {
                b.skin.binary = Some((&*content).into());
            } else {
                let ids = p.part_identities(name, &mut weavon_office_io::session(f))?;
                let aligned = if i == 0 {
                    ids
                } else if path == name {
                    identity::align(&base_ids, ids, f)?
                } else {
                    identity::align_renamed_part(&base_ids, ids, f)?
                };
                let xml = content.xml_text(f)?;
                let original = XmlDoc::parse(xml.as_bytes(), f)?;
                let mapped = mapped_xml(&original, path, &links.maps[i], f)?;
                let doc = if let Some(x) = &mapped {
                    XmlDoc::parse(x.as_bytes(), f)?
                } else {
                    original
                };
                let root = doc.node(doc.root()).ok_or(Invalid)?;
                b.skin.head = doc.source()[..root.span.start].into();
                b.skin.tail = doc.source()[root.span.end..].into();
                let reader = Reader {
                    doc: &doc,
                    ids: aligned
                        .iter()
                        .filter_map(|id| Some((id.node?, id)))
                        .collect(),
                    base_keys: base_ids.iter().map(|s| s.id.as_str()).collect(),
                    side: [None, Some(Side::Ours), Some(Side::Theirs)][i],
                    word,
                };
                let mut tree = reader.read(root, "root".into(), f)?;
                tree.key = "root".into();
                if word
                    && i != 0
                    && let Some(old) = trees[0].by_key(path).and_then(|b| b.kids.first())
                {
                    resolve_twins(old, &mut tree);
                }
                b.kids.push(tree);
                if i == 0 {
                    base_ids = aligned
                }
            }
            trees[i].kids.push(b)
        }
    }
    Ok(trees)
}
fn resolve_twins(old: &Block, new: &mut Block) {
    if old.kids.len() != new.kids.len() {
        return;
    }
    for (a, b) in old.kids.iter().zip(&mut new.kids) {
        if a.tag == b.tag {
            resolve_twins(a, b);
            if b.ambiguous && a.same(b) {
                b.key = a.key.clone();
                b.ambiguous = false;
            }
        }
    }
    let mut changed = old
        .kids
        .iter()
        .zip(&new.kids)
        .enumerate()
        .filter(|(_, (a, b))| a.key != b.key || !a.same(b));
    if let Some((i, (a, b))) = changed.next()
        && changed.next().is_none()
        && b.ambiguous
        && a.tag == b.tag
        && a.key.contains(":at:")
    {
        new.kids[i].key = a.key.clone();
        new.kids[i].ambiguous = false;
    }
}

fn unresolved(p: &Package, f: &mut Fuel) -> Result<Set<(String, String)>> {
    let mut missing = Set::new();
    for part in p.parts().filter(|p| {
        p.name().ends_with(".xml") && (p.name().starts_with("word/") || p.name().starts_with("xl/"))
    }) {
        let content = part.read(&mut weavon_office_io::session(f))?;
        let text = content.xml_text(f)?;
        if !text.contains(REL) && !text.contains(STRICT_REL) {
            continue;
        }
        let rels = p.relationships(Some(part.name()));
        let doc = XmlDoc::parse(text.as_bytes(), f)?;
        for attr in doc
            .nodes()
            .iter()
            .filter_map(Node::element)
            .flat_map(|e| &e.attributes)
        {
            if matches!(attr.expanded.namespace.as_ref(), REL | STRICT_REL)
                && !attr.value.is_empty()
                && rels.and_then(|r| r.get(&attr.value)).is_none()
            {
                missing.insert((part.name().to_owned(), attr.value.to_string()));
            }
        }
    }
    Ok(missing)
}

pub(crate) fn save(
    bytes: &[u8],
    doc: &Block,
    links: &Links,
    invalidate: bool,
    f: &mut Fuel,
) -> Result<Vec<u8>> {
    let mut p = Package::open(bytes, &mut weavon_office_io::session(f))?;
    let prior_missing = unresolved(&p, f)?;
    let remove: Vec<_> = p
        .parts()
        .filter(|p| {
            !p.name().ends_with(".rels")
                && doc.by_key(p.name()).is_none()
                && (invalidate || !p.name().eq_ignore_ascii_case("xl/calcChain.xml"))
        })
        .map(|p| p.name().to_owned())
        .collect();
    for n in &doc.kids {
        if p.part(&n.key).is_none() {
            p.put_part(
                &n.key,
                &n.skin.ty,
                &n.bytes(f)?,
                &mut weavon_office_io::session(f),
            )?
        }
    }
    links.add(&mut p, f)?;
    for path in &remove {
        p.remove_part_with_links(path, &mut weavon_office_io::session(f))?;
    }
    for n in &doc.kids {
        let data = n.bytes(f)?;
        if n.key.starts_with("word/")
            && n.key.ends_with(".xml")
            && (n.key.as_ref() == "word/styles.xml" || data.windows(7).any(|w| w == b"fldChar"))
        {
            word::check(&data, f)?;
        }
        let part = p.part(&n.key).ok_or(Invalid)?;
        let content = part.read(&mut weavon_office_io::session(f))?;
        let identical =
            *content == data || n.skin.binary.is_none() && content.xml_text(f)?.as_bytes() == data;
        if !identical || part.content_type != n.skin.ty.as_ref() {
            p.put_part(&n.key, &n.skin.ty, &data, &mut weavon_office_io::session(f))?
        }
    }
    let bytes_written = p.write_bytes(&mut weavon_office_io::session(f))?;
    let output = links.prune(&p, bytes_written, f)?;
    let verified = Package::open(&output, &mut weavon_office_io::session(f))?;
    if !unresolved(&verified, f)?.is_subset(&prior_missing) {
        return Err(Error::Conflict(DeletedTarget));
    }
    let before = zip::Index::open(bytes, f)?;
    let after = zip::Index::open(&output, f)?;
    for name in before.names() {
        if before.local_record(name) == after.local_record(name) {
            continue;
        }
        if let Some(new) = after.read(name, f)?
            && before.read(name, f)?.is_some_and(|v| v == new)
        {
            return Err(Error::RecordChanged);
        }
    }
    for set in verified.all_relationships() {
        for link in set.links() {
            if link.resolved == Target::Missing
                && !p
                    .relationships(set.source())
                    .and_then(|r| r.get(&link.id))
                    .is_some_and(|r| r.resolved == Target::Missing)
            {
                return Err(Error::Conflict(DeletedTarget));
            }
        }
    }
    Ok(output)
}
