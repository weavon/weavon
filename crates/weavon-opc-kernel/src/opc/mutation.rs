use super::{view::find_change, *};
use crate::{
    session::Emit,
    xml_ns,
    zip::{Item, assemble},
};
use weavon_base::reserve_bounded;

impl ContentTypes {
    pub(super) fn render(
        &self,
        put: Option<(&str, &str)>,
        remove: &[&str],
        add_rels: bool,
        fuel: &mut Fuel,
    ) -> Result<String> {
        let mut overrides = BoundedVec::new();
        for (key, ty) in &self.overrides {
            fuel.step(remove.len())?;
            if remove.iter().any(|r| cmp(r, key).is_eq())
                || put.is_some_and(|(p, _)| cmp(p, key).is_eq())
            {
                continue;
            }
            overrides.push((join(&["/", key], fuel)?, ty.as_str()), fuel)?;
        }
        if let Some((key, ty)) = put
            && self.default_for(key) != Some(ty)
        {
            overrides.push((join(&["/", key], fuel)?, ty), fuel)?;
        }
        weavon_base::sort::sort_unstable_by(&mut overrides, |a, b| cmp(&a.0, &b.0));
        let mut writer = XmlWriter::new(fuel);
        writer.start("Types", &[("xmlns", CT_NS)])?;
        for (ext, ty) in &self.defaults {
            if add_rels && ext.eq_ignore_ascii_case("rels") {
                continue;
            }
            writer.empty("Default", &[("Extension", ext), ("ContentType", ty)])?;
        }
        if add_rels {
            writer.empty(
                "Default",
                &[("Extension", "rels"), ("ContentType", REL_TYPE)],
            )?;
        }
        for (key, ty) in overrides.iter() {
            writer.empty("Override", &[("PartName", key), ("ContentType", ty)])?;
        }
        writer.end("Types")?;
        Ok(writer.finish()?)
    }
}

pub(super) fn rel_path(source: Option<&str>, fuel: &mut Fuel) -> Result<String> {
    match source {
        None => join(&["_rels/.rels"], fuel),
        Some(p) => match p.rsplit_once('/') {
            Some((dir, leaf)) => join(&[dir, "/_rels/", leaf, ".rels"], fuel),
            None => join(&["_rels/", p, ".rels"], fuel),
        },
    }
}
impl Relationships {
    /// Returns the ID after the largest `rId` number that the source used.
    pub fn next_id(&self, fuel: &mut Fuel) -> Result<String> {
        next_id(&self.highest, fuel)
    }
}
fn next_id(highest: &str, fuel: &mut Fuel) -> Result<String> {
    let mut digits = join(&["rId0", highest], fuel)?.into_bytes();
    for byte in digits[3..].iter_mut().rev() {
        if *byte != b'9' {
            *byte += 1;
            break;
        }
        *byte = b'0';
    }
    if digits[3] == b'0' {
        digits.remove(3);
    }
    string(digits)
}
fn copied(bytes: &[u8], fuel: &mut Fuel) -> Result<Vec<u8>> {
    let mut data = BoundedBuf::new();
    data.extend_from_slice(bytes, fuel)?;
    Ok(data.into_vec())
}

fn points_to(link: &Relationship, name: &str) -> bool {
    matches!(&link.resolved,Target::Internal(p) if cmp(p.as_str(),name).is_eq())
}

fn add_link(
    existing: Option<Part<'_>>,
    id: &str,
    ty: &str,
    target: &str,
    external: bool,
    s: &mut Session<'_>,
) -> Result<String> {
    let attrs = [
        ("Id", id),
        ("Type", ty),
        ("Target", target),
        ("TargetMode", "External"),
    ];
    let attrs = &attrs[..if external { 4 } else { 3 }];
    if let Some(part) = existing {
        let bytes = part.read(s)?;
        let fuel = &mut s.fuel;
        let source = bytes.xml_text(fuel)?;
        let doc = XmlDoc::parse(source.as_bytes(), fuel)?;
        let root = doc
            .node(doc.root())
            .and_then(|n| n.element())
            .ok_or(Error::Relationship)?;
        let name = match root.name.prefix {
            Some(prefix) => join(&[prefix, ":Relationship"], fuel)?,
            None => join(&["Relationship"], fuel)?,
        };
        let mut writer = XmlWriter::new(fuel);
        writer.empty(&name, attrs)?;
        return doc.insert_child(doc.root(), &writer.finish()?, fuel);
    }
    let mut writer = XmlWriter::new(&mut s.fuel);
    writer.start("Relationships", &[("xmlns", REL_NS)])?;
    writer.empty("Relationship", attrs)?;
    writer.end("Relationships")?;
    Ok(writer.finish()?)
}

/// A relationship that the package lost with its source or its target.
#[derive(Debug)]
pub struct RemovedRelationship {
    /// The source part, or `None` for the package.
    pub source: Option<String>,
    /// The ID that the XML of the source can still have.
    pub id: String,
}

#[derive(Default)]
struct Changes(BoundedVec<Change>);
impl Changes {
    fn push(&mut self, name: &str, data: Option<Vec<u8>>, fuel: &mut Fuel) -> Result<()> {
        let name = join(&[name], fuel)?;
        self.0.push(Change { name, data }, fuel)?;
        Ok(())
    }
    fn types(&mut self, xml: String, fuel: &mut Fuel) -> Result<()> {
        self.push(TYPES, Some(xml.into_bytes()), fuel)
    }
}

/// The new metadata of a checked edit.
struct Update {
    types: Option<ContentTypes>,
    /// Each changed relationship part, by its place in the edit.
    sets: BoundedVec<(usize, Option<Relationships>)>,
}

impl Package<'_> {
    /// Checks the edit against the package that it gives, reserves the memory, and
    /// then changes the package. No step after the reservation can fail.
    fn apply(&mut self, changes: Changes, fuel: &mut Fuel) -> Result<()> {
        let mut staged = changes.0.into_vec();
        charge_sort(staged.len(), staged.len(), fuel)?;
        weavon_base::sort::sort_unstable_by(&mut staged, |a, b| cmp(&a.name, &b.name));
        let update = self.check(&staged, fuel)?;
        let sets = update.sets.into_vec();
        self.reserve(staged.len(), fuel)?;
        reserve_bounded(&mut self.relationships, sets.len(), fuel)?;
        let removed = sets.iter().filter(|(_, set)| set.is_none()).count();
        reserve_bounded(&mut self.reserved_counters, removed, fuel)?;
        for (at, set) in sets {
            let name = &staged[at].name;
            let pos = self.relationships.binary_search_by(|s| cmp(s.path(), name));
            match (pos, set) {
                (Ok(i), Some(set)) => self.relationships[i] = set,
                (Err(i), Some(set)) => {
                    self.relationships.insert(i, set);
                    if let Some(j) = self
                        .reserved_counters
                        .iter()
                        .position(|(path, _)| cmp(path, name).is_eq())
                    {
                        self.reserved_counters.swap_remove(j);
                    }
                }
                (Ok(i), None) => {
                    let old = self.relationships.remove(i);
                    self.reserved_counters.push((old.path, old.highest));
                }
                (Err(_), None) => {}
            }
        }
        if let Some(types) = update.types {
            self.types = types;
        }
        self.commit(staged);
        Ok(())
    }

    fn reserve(&mut self, count: usize, fuel: &mut Fuel) -> Result<()> {
        let work = count.checked_mul(self.view().len().saturating_add(count));
        fuel.step(work.ok_or(crate::BudgetError::Overflow)?)?;
        reserve_bounded(&mut self.changes, count, fuel)?;
        Ok(())
    }

    /// Adds changes to the package. The caller reserved the space for them.
    fn commit(&mut self, staged: Vec<Change>) {
        for change in staged {
            let is_gone = change.data.is_none()
                && self
                    .index
                    .as_ref()
                    .is_none_or(|index| index.member(&change.name).is_none());
            let found = self
                .changes
                .binary_search_by(|c| cmp(&c.name, &change.name));
            match found {
                Ok(i) if is_gone => drop(self.changes.remove(i)),
                Ok(i) => self.changes[i] = change,
                Err(_) if is_gone => {}
                Err(i) => self.changes.insert(i, change),
            }
        }
    }

    fn check(&self, staged: &[Change], fuel: &mut Fuel) -> Result<Update> {
        let view = View {
            staged,
            ..self.view()
        };
        let mut types = None;
        let mut sets = BoundedVec::new();
        for (at, change) in staged.iter().enumerate() {
            let name = change.name.as_str();
            if name == TYPES {
                let xml = change.data.as_deref().ok_or(Error::ContentTypes)?;
                types = Some(ContentTypes::parse(xml, fuel)?);
            } else if rels(name) {
                let mut replacement = None;
                if let Some(xml) = &change.data {
                    let mut set = Relationships::parse(name, xml, fuel)?;
                    check_links(view, &mut set, fuel)?;
                    let previous = self.relationships(set.source());
                    for link in set.links().iter().filter(|l| l.resolved == Target::Missing) {
                        charge_sort(previous.map_or(0, |s| s.links.len()), link.id.len(), fuel)?;
                        if !previous.and_then(|s| s.get(&link.id)).is_some_and(|old| {
                            old.resolved == Target::Missing && old.target == link.target
                        }) {
                            return Err(Error::Dangling);
                        }
                    }
                    if let Some(old) = previous
                        && (old.highest.len(), &old.highest) > (set.highest.len(), &set.highest)
                    {
                        set.highest = join(&[&old.highest], fuel)?;
                    }
                    replacement = Some(set);
                }
                sets.push((at, replacement), fuel)?;
            }
        }
        let manifest = types.as_ref().unwrap_or(&self.types);
        for entry in view.entries() {
            if !physical(entry.name()) {
                checked_type(view, manifest, entry.name(), fuel)?;
            }
        }
        Ok(Update { types, sets })
    }

    pub(crate) fn write(&self, s: &mut Session<'_>, emit: &mut Emit<'_>) -> Result<()> {
        if self.changes.is_empty() {
            if let Some(index) = &self.index {
                return index.copy_all(s, emit);
            }
            let types = self.types.render(None, &[], false, &mut s.fuel)?;
            let data = types.as_bytes();
            return assemble(&[Item::Encode { name: TYPES, data }], s, emit);
        }
        let mut items = BoundedVec::new();
        items.try_reserve_exact(self.view().len(), &mut s.fuel)?;
        for member in self.index.iter().flat_map(Index::members) {
            charge_sort(self.changes.len(), member.name().len(), &mut s.fuel)?;
            let item = match find_change(&self.changes, member.name()) {
                None => Item::Copy(member),
                Some(change) => match &change.data {
                    Some(data) => Item::Encode {
                        name: &change.name,
                        data,
                    },
                    None => continue,
                },
            };
            items.push(item, &mut s.fuel)?;
        }
        for Change { name, data } in &self.changes {
            charge_sort(self.view().len(), name.len(), &mut s.fuel)?;
            let is_new = self
                .index
                .as_ref()
                .is_none_or(|index| index.member(name).is_none());
            if let Some(data) = data
                && is_new
            {
                items.push(Item::Encode { name, data }, &mut s.fuel)?;
            }
        }
        assemble(&items, s, emit)
    }

    /// Writes the package.
    ///
    /// With no edit, the output is a copy of all the bytes of the source. With an
    /// edit, each unchanged entry keeps its local header, its compressed content and
    /// its data descriptor byte for byte. The entries keep the order of the source
    /// directory, a changed entry stays in its place, and new entries follow in the
    /// order of their names. The new archive has no archive comment.
    pub fn write_to(&self, s: &mut Session<'_>, sink: &mut dyn Sink) -> Result<()> {
        self.write(s, &mut |chunk, _| sink.write_all(chunk))
    }

    /// Returns the bytes that [`Package::write_to`] writes.
    pub fn write_bytes(&self, s: &mut Session<'_>) -> Result<Vec<u8>> {
        s.collect(0, |s, emit| self.write(s, emit))
    }

    /// Replaces the content of existing parts. When one edit is not valid, no part
    /// changes. A name can be there only once.
    pub fn replace_parts(&mut self, edits: &[(&str, &[u8])], s: &mut Session<'_>) -> Result<()> {
        let mut names = BoundedVec::new();
        let mut changes = Changes::default();
        for &(name, bytes) in edits {
            charge_sort(self.view().len(), name.len(), &mut s.fuel)?;
            let entry = self.view().find(name).ok_or(Error::Dangling)?;
            let part = self
                .as_part(entry)
                .filter(|p| !rels(p.name()))
                .ok_or(Error::Relationship)?;
            names.push(part.name(), &mut s.fuel)?;
            if entry.has_content(bytes, s)? {
                continue;
            }
            let fuel = &mut s.fuel;
            fuel.step(bytes.len())?;
            if is_xml(part.name(), part.content_type) {
                xml_ns::validate(&xml_text(bytes, fuel)?, fuel)?;
            }
            changes.push(part.name(), Some(copied(bytes, fuel)?), fuel)?;
        }
        let fuel = &mut s.fuel;
        for name in names.iter() {
            charge_sort(names.len(), name.len(), fuel)?;
        }
        weavon_base::sort::sort_unstable(&mut names);
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::InvalidEdit);
        }
        self.store(changes, fuel)
    }

    /// Stores content that changes no metadata.
    fn store(&mut self, changes: Changes, fuel: &mut Fuel) -> Result<()> {
        self.reserve(changes.0.len(), fuel)?;
        self.commit(changes.0.into_vec());
        Ok(())
    }

    /// Replaces ranges of the UTF-8 text of an XML part. The ranges are in order, do
    /// not overlap, and all refer to the text before the edit.
    pub fn edit_xml(
        &mut self,
        name: &str,
        edits: &[(core::ops::Range<usize>, &str)],
        s: &mut Session<'_>,
    ) -> Result<()> {
        let entry = self.view().find(name).ok_or(Error::Dangling)?;
        let part = self
            .as_part(entry)
            .filter(|p| is_xml(p.name(), p.content_type) && !rels(p.name()))
            .ok_or(Error::InvalidEdit)?;
        let bytes = part.read(s)?;
        let fuel = &mut s.fuel;
        let source = bytes.xml_text(fuel)?;
        let result = xml_ns::replace_spans(&source, edits, fuel)?;
        if result == source {
            return Ok(());
        }
        let mut changes = Changes::default();
        changes.push(part.name(), Some(result.into_bytes()), fuel)?;
        self.store(changes, fuel)
    }

    /// Adds a part or replaces its content and type. An existing part keeps the
    /// spelling of its name.
    pub fn put_part(
        &mut self,
        name: &str,
        ty: &str,
        bytes: &[u8],
        s: &mut Session<'_>,
    ) -> Result<()> {
        check_part(name)?;
        if rels(name) || ty.eq_ignore_ascii_case(REL_TYPE) {
            return Err(Error::Relationship);
        }
        if !mime(ty) {
            return Err(Error::ContentTypes);
        }
        let existing = self.part(name);
        if existing.is_some_and(|p| p.content_type == ty) {
            return self.replace_parts(&[(name, bytes)], s);
        }
        if physical(name) {
            return Err(Error::PartName);
        }
        let fuel = &mut s.fuel;
        if is_xml(name, ty) {
            xml_ns::validate(&xml_text(bytes, fuel)?, fuel)?;
        }
        let mut restored = BoundedVec::new();
        if existing.is_none() {
            for (i, set) in self.relationships.iter().enumerate() {
                fuel.step(set.links.len())?;
                for (j, link) in set.links.iter().enumerate() {
                    if link.resolved == Target::Missing && link.target != "NULL" {
                        let path = PartName::resolve(set.source(), &link.target, fuel)?;
                        if cmp(path.as_str(), name).is_eq() {
                            restored.push((i, j, path), fuel)?;
                        }
                    }
                }
            }
        }
        let name = existing.map_or(name, Part::name);
        let mut changes = Changes::default();
        if self.types.content_type(name) != Some(ty) {
            changes.types(self.types.render(Some((name, ty)), &[], false, fuel)?, fuel)?;
        }
        changes.push(name, Some(copied(bytes, fuel)?), fuel)?;
        self.apply(changes, fuel)?;
        for (i, j, path) in restored.into_vec() {
            self.relationships[i].links[j].resolved = Target::Internal(path);
        }
        Ok(())
    }
    /// Removes a part, its relationships and each relationship to it. Returns `false`
    /// when there is no such part.
    pub fn remove_part(&mut self, name: &str, s: &mut Session<'_>) -> Result<bool> {
        Ok(self.remove_part_with_links(name, s)?.is_some())
    }
    /// Removes a part like [`Package::remove_part`], and returns the removed
    /// relationships. The caller can then correct the XML that uses their IDs.
    pub fn remove_part_with_links(
        &mut self,
        name: &str,
        s: &mut Session<'_>,
    ) -> Result<Option<Vec<RemovedRelationship>>> {
        let mut deleted = BoundedVec::new();
        check_part(name)?;
        if rels(name) {
            return Err(Error::Relationship);
        }
        if self.part(name).is_none() {
            return Ok(None);
        }
        let mut changes = Changes::default();
        let mut removed = BoundedVec::new();
        removed.push(name, &mut s.fuel)?;
        for set in &self.relationships {
            s.checkpoint(1 + set.links.len())?;
            let outgoing = same_source(set.source(), Some(name));
            for link in set
                .links()
                .iter()
                .filter(|r| outgoing || points_to(r, name))
            {
                let fuel = &mut s.fuel;
                deleted.push(
                    RemovedRelationship {
                        source: set.source().map(|s| join(&[s], fuel)).transpose()?,
                        id: join(&[&link.id], fuel)?,
                    },
                    fuel,
                )?;
            }
            if outgoing {
                removed.push(set.path(), &mut s.fuel)?;
                continue;
            }
            if set.links.iter().any(|r| points_to(r, name)) {
                let part = self.part(set.path()).ok_or(Error::Relationship)?;
                let bytes = part.read(s)?;
                let fuel = &mut s.fuel;
                let source = bytes.xml_text(fuel)?;
                let doc = XmlDoc::parse(source.as_bytes(), fuel)?;
                let mut edits = BoundedVec::new();
                for child in doc.children(doc.root()) {
                    if let Some(id) = child.element().and_then(|e| e.attr("", "Id"))
                        && set.get(id).is_some_and(|r| points_to(r, name))
                    {
                        edits.push((child.span.clone(), ""), fuel)?;
                    }
                }
                let xml = xml_ns::splice(&source, &edits, fuel)?;
                changes.push(set.path(), Some(xml.into_bytes()), fuel)?;
            }
        }
        let fuel = &mut s.fuel;
        for &path in removed.iter() {
            changes.push(path, None, fuel)?;
        }
        if removed
            .iter()
            .any(|s| lookup(&self.types.overrides, s).is_some())
        {
            changes.types(self.types.render(None, &removed, false, fuel)?, fuel)?;
        }
        self.apply(changes, fuel)?;
        Ok(Some(deleted.into_vec()))
    }
    /// Adds a relationship and returns its ID. `None` is the package as the source.
    ///
    /// The number of the ID is larger than each `rId` number that the source used, also
    /// in its XML and for removed relationships. An internal target must be a part.
    pub fn add_relationship(
        &mut self,
        source: Option<&str>,
        ty: &str,
        target: &str,
        external: bool,
        s: &mut Session<'_>,
    ) -> Result<String> {
        let source = match source {
            Some(p) => Some(
                self.part(p)
                    .filter(|p| !rels(p.name()))
                    .ok_or(Error::Dangling)?
                    .name(),
            ),
            None => None,
        };
        let fuel = &mut s.fuel;
        let set = self.relationships(source);
        let path = match set {
            Some(set) => join(&[set.path()], fuel)?,
            None => rel_path(source, fuel)?,
        };
        let id = match set {
            Some(set) => set.next_id(fuel)?,
            None => {
                fuel.step(self.reserved_counters.len())?;
                let highest = self
                    .reserved_counters
                    .iter()
                    .find(|(key, _)| cmp(key, &path).is_eq())
                    .map_or("", |(_, high)| high.as_str());
                next_id(highest, fuel)?
            }
        };
        let xml = add_link(self.part(&path), &id, ty, target, external, s)?;
        let fuel = &mut s.fuel;
        let mut changes = Changes::default();
        if self.types.content_type(&path) != Some(REL_TYPE) {
            changes.types(self.types.render(None, &[], true, fuel)?, fuel)?;
        }
        changes.push(&path, Some(xml.into_bytes()), fuel)?;
        self.apply(changes, fuel)?;
        Ok(id)
    }
}
