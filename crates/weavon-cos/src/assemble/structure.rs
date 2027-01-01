use crate::error::{CosError, Fault, Result};
use crate::gather::{Put as _, one};
use crate::limits::{CosLimits, Limit};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, Indirect, Name, ObjRef, Object, PdfString};
use crate::pdfx::shared_packet;
use crate::rewrite::{Copier, Source};

#[derive(Default)]
struct Tree {
    document: Option<ObjRef>,
    kids: Vec<Object>,
    parents: Vec<Object>,
    ids: CosMap<Vec<u8>, ObjRef>,
    roles: CosMap<Name, Object>,
    reserved_roles: CosSet<Name>,
    classes: CosMap<Name, Object>,
    reserved_classes: CosSet<Name>,
    namespaces: CosSet<ObjRef>,
    entries: usize,
}

struct Part<'a, 's> {
    source: Source<'a, 's>,
    nodes: Vec<Element>,
    roles: Dict,
    classes: Dict,
    to: ObjRef,
    lang: Option<PdfString>,
}

struct Element {
    from: Option<ObjRef>,
    parent: usize,
    depth: usize,
    dict: Dict,
    kids: Vec<Kid>,
    keep: bool,
}

enum Kid {
    Element(usize),
    Content {
        item: Object,
        owner: ObjRef,
        mcid: Option<usize>,
    },
}

fn invalid() -> Fault {
    Fault::malformed(0, cold!("invalid PDF structure tree"))
}

fn resolve(source: Source<'_, '_>, value: Object) -> Result<Object> {
    Ok(resolve_with_holder(source, value)?.1)
}

fn resolve_with_holder(source: Source<'_, '_>, value: Object) -> Result<(Option<ObjRef>, Object)> {
    if !matches!(value, Object::Ref(_)) {
        return Ok((None, value));
    }
    match source.doc.resolve_with_holder(&value)? {
        (r, Indirect::Object(value)) => Ok((r, value)),
        (_, Indirect::Stream(_)) => Err(invalid()),
    }
}

/// Which source gives the entries of the catalog that a file has one time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lead {
    First,
    /// The source with this index, which also gives `/Lang`. It counts as a
    /// tagged file when it has no `/MarkInfo`.
    Main(usize),
}

pub(super) fn assemble<'a, 's>(
    copier: &mut Copier<'a, 's>,
    sources: &[Source<'a, 's>],
    lead: Lead,
    catalog: &mut Dict,
    limits: &CosLimits,
) -> Result<()> {
    let mut tree = Tree::default();
    let mut root = None;
    let mut mark = Dict::new();
    let mut all_marked = true;
    let mut parts = Vec::new();
    let mut lead_input = None;
    let mut inputs = Vec::with_capacity(sources.len());
    for &source in sources {
        limits.check()?;
        let mut input = source.doc.catalog()?;
        let lang = match input.remove(b"Lang") {
            Some(value) => match resolve(source, value)? {
                Object::String(lang) => Some(lang),
                _ => return Err(invalid()),
            },
            None => None,
        };
        inputs.put((source, input, lang));
    }
    let same_lang =
        |a: &Option<PdfString>, b: &PdfString| a.as_ref().is_some_and(|a| a.bytes == b.bytes);
    let at = match lead {
        Lead::First => 0,
        Lead::Main(at) => at,
    };
    let shared = inputs
        .get(at)
        .and_then(|(_, _, lang)| lang.clone())
        .filter(|shared| {
            lead != Lead::First || inputs.iter().all(|(_, _, lang)| same_lang(lang, shared))
        });
    if let Some(lang) = &shared {
        catalog.set("Lang", Object::String(lang.clone()));
    }
    for (source, mut input, lang) in inputs {
        limits.check()?;
        let mark_info = input.remove(b"MarkInfo");
        let mut marked = mark_info.is_none() && lead == Lead::Main(source.index);
        if let Some(value) = mark_info {
            let Object::Dict(info) = resolve(source, value)? else {
                return Err(invalid());
            };
            if let Some(value) = info.get(b"Marked") {
                marked = resolve(source, value.clone())?.as_bool() == Some(true);
            }
            let info = copier.remap_dict(source, &info)?;
            for (key, value) in info.iter() {
                if mark.get(key.as_bytes()).is_none() || value.as_bool() == Some(true) {
                    mark.insert(key.clone(), value.clone());
                }
            }
        }
        let Some(value) = input.remove(b"StructTreeRoot") else {
            all_marked = false;
            continue;
        };
        all_marked &= marked;
        let to = match root {
            Some(to) => to,
            None => {
                let to = copier.reserve()?;
                root = Some(to);
                if sources.len() > 1 {
                    tree.document = Some(copier.reserve()?);
                }
                to
            }
        };
        if let Object::Ref(r) = value {
            copier.redirect(source, r, Object::Ref(to));
        }
        let Object::Dict(dict) = resolve(source, value)? else {
            return Err(invalid());
        };
        if source.index == at {
            lead_input = Some((source, input));
        }
        let lang = lang.filter(|lang| !same_lang(&shared, lang));
        parts.put(tree.part(copier, source, dict, to, lang, limits)?);
    }
    for part in parts {
        tree.append(copier, part, limits)?;
    }
    if let Some((source, input)) = lead_input {
        let others = sources.iter().skip(1).map(|other| other.doc);
        if lead == Lead::First
            && let Some(packet) = shared_packet(source.doc, others, all_marked)?
        {
            let packet = copier.add_metadata(source, packet.into_bytes())?;
            catalog.set("Metadata", packet);
        }
        for key in ["Metadata", "ViewerPreferences", "OutputIntents"] {
            if catalog.get(key.as_bytes()).is_none()
                && let Some(value) = input.get(key.as_bytes())
            {
                catalog.insert(key, copier.remap(source, value)?);
            }
        }
    }
    if !mark.is_empty() {
        mark.set("Marked", Object::Bool(all_marked));
        catalog.set("MarkInfo", Object::Dict(mark));
    }
    if let Some(root) = root {
        tree.write(copier, root, limits)?;
        catalog.set("StructTreeRoot", Object::Ref(root));
    }
    Ok(())
}

impl Tree {
    #[inline(never)]
    fn part<'a, 's>(
        &mut self,
        copier: &Copier<'a, 's>,
        source: Source<'a, 's>,
        mut dict: Dict,
        to: ObjRef,
        lang: Option<PdfString>,
        limits: &CosLimits,
    ) -> Result<Part<'a, 's>> {
        let roles = map_of(source, dict.remove(b"RoleMap"))?;
        let classes = map_of(source, dict.remove(b"ClassMap"))?;
        let nodes = self.read(copier, source, dict, limits)?;
        for (_, value) in roles.iter() {
            reserve(source, value, &roles, &mut self.reserved_roles, limits)?;
        }
        for node in nodes.iter().skip(1).filter(|node| node.keep) {
            if let Some(role) = node.dict.get(b"S") {
                reserve(source, role, &roles, &mut self.reserved_roles, limits)?;
            }
            if let Some(class) = node.dict.get(b"C") {
                reserve(source, class, &classes, &mut self.reserved_classes, limits)?;
            }
        }
        Ok(Part {
            source,
            nodes,
            roles,
            classes,
            to,
            lang,
        })
    }

    #[inline(never)]
    fn append<'a, 's>(
        &mut self,
        copier: &mut Copier<'a, 's>,
        part: Part<'a, 's>,
        limits: &CosLimits,
    ) -> Result<()> {
        let Part {
            source,
            mut nodes,
            roles,
            classes,
            to,
            lang,
        } = part;
        let mut seen = CosSet::new();
        let mut ids = CosMap::new();
        let mut refs = vec![None; nodes.len()];
        if nodes[0].kids.len() > 1 && self.document.is_none() {
            self.document = Some(copier.reserve()?);
        }
        refs[0] = Some(self.document.unwrap_or(to));
        for (i, node) in nodes.iter_mut().enumerate().skip(1) {
            limits.check()?;
            if node.keep {
                refs[i] = Some(copier.reserve()?);
            }
            if let Some(from) = node.from {
                copier.redirect(source, from, refs[i].map_or(Object::Null, Object::Ref));
            }
            if let Some(id) = node.dict.remove(b"ID") {
                let Object::String(mut id) = resolve(source, id)? else {
                    return Err(invalid());
                };
                let Some(target) = refs[i] else {
                    ids.insert(id.bytes, None);
                    continue;
                };
                if self.ids.contains_key(&id.bytes) {
                    let mut n = self.ids.len();
                    let old = id.bytes;
                    loop {
                        limits.check()?;
                        id.bytes = format!("id-{n}").into_bytes();
                        if !self.ids.contains_key(&id.bytes) {
                            break;
                        }
                        n += 1;
                    }
                    ids.insert(old, Some(id.clone()));
                }
                self.ids.insert(id.bytes.clone(), target);
                node.dict.set("ID", Object::String(id));
            }
        }
        let roles = merge_map(
            copier,
            source,
            roles,
            &mut self.roles,
            &self.reserved_roles,
            None,
            limits,
        )?;
        let classes = merge_map(
            copier,
            source,
            classes,
            &mut self.classes,
            &self.reserved_classes,
            Some(&ids),
            limits,
        )?;
        for (i, node) in nodes.into_iter().enumerate() {
            limits.check()?;
            let Some(target) = refs[i] else { continue };
            let mut kids = Vec::new();
            for kid in node.kids {
                limits.check()?;
                match kid {
                    Kid::Element(index) => {
                        if let Some(child) = refs[index] {
                            kids.push(Object::Ref(child));
                        }
                    }
                    Kid::Content { item, owner, mcid } => {
                        let name = if mcid.is_some() {
                            "StructParents"
                        } else {
                            "StructParent"
                        };
                        let key = copier.parent_key(source, owner, name)?;
                        self.bind(key as usize, mcid, target, limits)?;
                        let mut item = copier.remap(source, &item)?;
                        if mcid.is_some()
                            && let Some(form) = copier.content_form(source, owner)?
                        {
                            item = in_form(item, copier.remap(source, &Object::Ref(owner))?, form);
                        }
                        kids.push(item);
                    }
                }
            }
            if i == 0 {
                self.kids.extend(kids);
                continue;
            }
            let mut elem = node.dict;
            elem.remove(b"P");
            if self.document.is_some() && node.parent == 0 && elem.has_name(b"S", b"Document") {
                elem.insert_name("S", "Part");
            }
            if node.parent == 0
                && elem.get(b"Lang").is_none()
                && let Some(lang) = &lang
            {
                elem.set("Lang", Object::String(lang.clone()));
            }
            rename(source, &mut elem, "S", &roles)?;
            rename(source, &mut elem, "C", &classes)?;
            if !ids.is_empty()
                && let Some(value) = elem.remove(b"A")
            {
                elem.set("A", attributes(source, value, &ids, limits)?);
            }
            let ns = elem.get_ref(b"NS");
            let mut elem = copier.remap_dict(source, &elem)?;
            if let Some(ns) = ns {
                self.add_namespaces(copier, source, ns, &mut seen, limits)?;
            }
            elem.set("P", Object::Ref(refs[node.parent].ok_or_else(invalid)?));
            if !kids.is_empty() {
                elem.set("K", Object::Array(kids));
            }
            copier.put(target, &Object::Dict(elem))?;
        }
        Ok(())
    }

    #[inline(never)]
    fn write(self, copier: &mut Copier<'_, '_>, root: ObjRef, limits: &CosLimits) -> Result<()> {
        let mut dict = Dict::new();
        dict.insert_name("Type", "StructTreeRoot");
        if let Some(document) = self.document {
            let mut elem = Dict::new();
            elem.insert_name("Type", "StructElem");
            elem.insert_name("S", "Document");
            elem.set("P", Object::Ref(root));
            elem.set("K", Object::Array(self.kids));
            copier.put(document, &Object::Dict(elem))?;
            dict.set("K", Object::Ref(document));
        } else {
            dict.set("K", Object::Array(self.kids));
        }
        let mut nums = Vec::new();
        dict.set("ParentTreeNextKey", Object::Int(self.parents.len() as i64));
        for (i, value) in self.parents.into_iter().enumerate() {
            limits.check()?;
            nums.put_all([Object::Int(i as i64), value]);
        }
        let mut parents = Dict::new();
        parents.set("Nums", Object::Array(nums));
        let parent_ref = copier.reserve()?;
        copier.put(parent_ref, &Object::Dict(parents))?;
        dict.set("ParentTree", Object::Ref(parent_ref));
        if !self.ids.is_empty() {
            let mut names = Vec::new();
            for (id, target) in self.ids.into_sorted_vec() {
                limits.check()?;
                names.extend([Object::String(PdfString::literal(id)), Object::Ref(target)]);
            }
            let mut ids = Dict::new();
            ids.set("Names", Object::Array(names));
            dict.set("IDTree", Object::Dict(ids));
        }
        if !self.namespaces.is_empty() {
            let namespaces = self
                .namespaces
                .into_sorted_vec()
                .into_iter()
                .map(Object::Ref)
                .collect();
            dict.set("Namespaces", Object::Array(namespaces));
        }
        for (key, map) in [("RoleMap", self.roles), ("ClassMap", self.classes)] {
            if !map.is_empty() {
                dict.insert(
                    key,
                    Object::Dict(map.into_sorted_vec().into_iter().collect()),
                );
            }
        }
        copier.put(root, &Object::Dict(dict))?;
        Ok(())
    }

    #[inline(never)]
    fn add_namespaces<'a, 's>(
        &mut self,
        copier: &mut Copier<'a, 's>,
        source: Source<'a, 's>,
        ns: ObjRef,
        seen: &mut CosSet<ObjRef>,
        limits: &CosLimits,
    ) -> Result<()> {
        let mut stack = one(ns);
        while let Some(r) = stack.pop() {
            limits.check()?;
            if !seen.insert(r) {
                continue;
            }
            let Indirect::Object(Object::Dict(dict)) = source.doc.load_object(r)? else {
                continue;
            };
            if let Object::Ref(to) = copier.remap(source, &Object::Ref(r))? {
                self.namespaces.insert(to);
            }
            let Some(map) = dict.get(b"RoleMapNS") else {
                continue;
            };
            let Indirect::Object(Object::Dict(map)) = source.doc.resolve_value(map)? else {
                continue;
            };
            for (_, target) in map.iter() {
                limits.check()?;
                if let Indirect::Object(Object::Array(target)) = source.doc.resolve_value(target)?
                    && let Some(&Object::Ref(next)) = target.get(1)
                {
                    stack.push(next);
                }
            }
        }
        Ok(())
    }

    fn charge(&mut self, count: usize, limits: &CosLimits) -> Result<()> {
        self.entries = self.entries.saturating_add(count);
        if self.entries > limits.max_entries {
            return Err(Fault::limit(Limit::Entries));
        }
        Ok(())
    }

    #[inline(never)]
    fn bind(
        &mut self,
        key: usize,
        mcid: Option<usize>,
        target: ObjRef,
        limits: &CosLimits,
    ) -> Result<()> {
        if key == self.parents.len() {
            self.charge(2, limits)?;
            self.parents.push(Object::Null);
        }
        let Some(mcid) = mcid else {
            if self.parents[key] != Object::Null {
                return Err(invalid());
            }
            self.parents[key] = Object::Ref(target);
            return Ok(());
        };
        let size = mcid
            .checked_add(1)
            .ok_or_else(|| Fault::limit(Limit::Entries))?;
        let len = self.parents[key].as_array().map_or(0, <[_]>::len);
        self.charge(size.saturating_sub(len), limits)?;
        if self.parents[key] == Object::Null {
            self.parents[key] = Object::Array(Vec::new());
        }
        let Object::Array(items) = &mut self.parents[key] else {
            return Err(invalid());
        };
        if size > items.len() {
            items.resize(size, Object::Null);
        }
        if items[mcid] != Object::Null {
            return Err(invalid());
        }
        items[mcid] = Object::Ref(target);
        Ok(())
    }

    #[inline(never)]
    fn read<'a, 's>(
        &mut self,
        copier: &Copier<'a, 's>,
        source: Source<'a, 's>,
        root: Dict,
        limits: &CosLimits,
    ) -> Result<Vec<Element>> {
        let mut nodes = one(Element {
            from: None,
            parent: 0,
            depth: 0,
            dict: root,
            kids: Vec::new(),
            keep: true,
        });
        let mut seen = CosSet::new();
        let mut at = 0;
        while at < nodes.len() {
            limits.check()?;
            let depth = nodes[at].depth + 1;
            if depth > limits.max_depth.min(source.doc.limits().max_depth) {
                return Err(Fault::limit(Limit::Depth));
            }
            let dict = &mut nodes[at].dict;
            let page = page_of(dict, None)?;
            let selected = page.map(|p| copier.selected(source, p)).transpose()?;
            if selected == Some(false) {
                dict.remove(b"Pg");
            }
            let value = dict.remove(b"K").unwrap_or(Object::Null);
            let (holder, value) = resolve_with_holder(source, value)?;
            let (single, kids) = match value {
                Object::Array(kids) => (None, kids),
                Object::Null if holder.is_none() => (None, Vec::new()),
                kid => (holder, one(kid)),
            };
            self.charge(kids.len(), limits)?;
            if kids.is_empty() && selected != Some(false) {
                nodes[at].keep = true;
            }
            for value in kids {
                limits.check()?;
                let (holder, item) = resolve_with_holder(source, value)?;
                let from = single.or(holder);
                let (owner, mcid) = match &item {
                    Object::Int(id) => {
                        let page = page.ok_or_else(invalid)?;
                        if selected != Some(true) {
                            continue;
                        }
                        (page, Some(*id))
                    }
                    Object::Dict(d)
                        if d.has_name(b"Type", b"MCR") || d.has_name(b"Type", b"OBJR") =>
                    {
                        let page = page_of(d, page)?.ok_or_else(invalid)?;
                        if !copier.selected(source, page)? {
                            continue;
                        }
                        if d.has_name(b"Type", b"OBJR") {
                            let obj = d.get_ref(b"Obj").ok_or_else(invalid)?;
                            if copier.omitted(source, obj) {
                                continue;
                            }
                            if source.doc.load_object(obj)?.dict().is_none() {
                                return Err(invalid());
                            }
                            (obj, None)
                        } else {
                            let owner = match d.get(b"Stm") {
                                Some(Object::Ref(stream))
                                    if source.doc.load_object(*stream)?.as_stream().is_some() =>
                                {
                                    if copier.omitted(source, *stream) {
                                        continue;
                                    }
                                    *stream
                                }
                                Some(_) => return Err(invalid()),
                                None => page,
                            };
                            (owner, Some(d.get_int(b"MCID").ok_or_else(invalid)?))
                        }
                    }
                    Object::Dict(d) if d.get(b"S").is_some() => {
                        if let Some(r) = from
                            && !seen.insert(r)
                        {
                            return Err(CosError::Cycle(r).into());
                        }
                        if nodes.len() >= limits.max_objects as usize {
                            return Err(Fault::limit(Limit::Objects));
                        }
                        self.charge(d.len(), limits)?;
                        let index = nodes.len();
                        nodes[at].kids.push(Kid::Element(index));
                        let Object::Dict(dict) = item else {
                            return Err(invalid());
                        };
                        nodes.put(Element {
                            from,
                            parent: at,
                            depth,
                            dict,
                            kids: Vec::new(),
                            keep: false,
                        });
                        continue;
                    }
                    _ => return Err(invalid()),
                };
                if at == 0 {
                    return Err(invalid());
                }
                let mcid = mcid
                    .map(usize::try_from)
                    .transpose()
                    .map_err(|_| invalid())?;
                nodes[at].kids.push(Kid::Content { item, owner, mcid });
                nodes[at].keep = true;
            }
            at += 1;
        }
        keep_ancestors(&mut nodes, limits)?;
        Ok(nodes)
    }
}

/// A reference to marked content in a form XObject names the form in `/Stm`
/// (ISO 32000-1, 14.7.4).
fn in_form(item: Object, page: Object, form: ObjRef) -> Object {
    let mut content = match item {
        Object::Dict(content) => content,
        mcid => {
            let mut content = Dict::new();
            content.insert_name("Type", "MCR");
            content.set("Pg", page);
            content.set("MCID", mcid);
            content
        }
    };
    content.set("Stm", Object::Ref(form));
    Object::Dict(content)
}

fn keep_ancestors(nodes: &mut [Element], limits: &CosLimits) -> Result<()> {
    for i in (1..nodes.len()).rev() {
        limits.check()?;
        let parent = nodes[i].parent;
        debug_assert!(parent < i);
        if nodes[i].keep {
            nodes[parent].keep = true;
        }
    }
    Ok(())
}

fn page_of(dict: &Dict, default: Option<ObjRef>) -> Result<Option<ObjRef>> {
    match dict.get(b"Pg") {
        Some(Object::Ref(r)) => Ok(Some(*r)),
        None => Ok(default),
        _ => Err(invalid()),
    }
}

type IdChanges = CosMap<Vec<u8>, Option<PdfString>>;

fn attributes(
    source: Source<'_, '_>,
    value: Object,
    ids: &IdChanges,
    limits: &CosLimits,
) -> Result<Object> {
    let mut value = resolve(source, value)?;
    let entries = match &mut value {
        Object::Array(items) => items.as_mut_slice(),
        single => std::slice::from_mut(single),
    };
    for entry in entries {
        limits.check()?;
        if let Object::Ref(_) = entry {
            *entry = resolve(source, entry.clone())?;
        }
        let Object::Dict(dict) = entry else { continue };
        let Some(headers) = dict.remove(b"Headers") else {
            continue;
        };
        let Object::Array(headers) = resolve(source, headers)? else {
            return Err(invalid());
        };
        let mut kept = Vec::new();
        for header in headers {
            limits.check()?;
            let Object::String(id) = resolve(source, header)? else {
                return Err(invalid());
            };
            match ids.get(&id.bytes) {
                Some(Some(new)) => kept.push(Object::String(new.clone())),
                None => kept.push(Object::String(id)),
                Some(None) => {}
            }
        }
        if !kept.is_empty() {
            dict.set("Headers", Object::Array(kept));
        }
    }
    Ok(value)
}

fn map_of(source: Source<'_, '_>, value: Option<Object>) -> Result<Dict> {
    match value.map(|value| resolve(source, value)).transpose()? {
        Some(Object::Dict(dict)) => Ok(dict),
        Some(_) => Err(invalid()),
        None => Ok(Dict::new()),
    }
}

fn reserve(
    source: Source<'_, '_>,
    value: &Object,
    map: &Dict,
    reserved: &mut CosSet<Name>,
    limits: &CosLimits,
) -> Result<()> {
    let value = resolve(source, value.clone())?;
    let items = match &value {
        Object::Array(items) => items.as_slice(),
        single => std::slice::from_ref(single),
    };
    for item in items {
        limits.check()?;
        if let Object::Name(name) = item
            && map.get(name.as_bytes()).is_none()
        {
            reserved.insert(name.clone());
        }
    }
    Ok(())
}

fn merge_map<'a, 's>(
    copier: &mut Copier<'a, 's>,
    source: Source<'a, 's>,
    dict: Dict,
    map: &mut CosMap<Name, Object>,
    reserved: &CosSet<Name>,
    ids: Option<&IdChanges>,
    limits: &CosLimits,
) -> Result<CosMap<Name, Name>> {
    let mut changes = CosMap::new();
    let mut entries = Vec::with_capacity(dict.len());
    let mut stale = Vec::new();
    let mut shared: CosMap<Name, Vec<Name>> = CosMap::new();
    for (key, value) in dict.iter() {
        limits.check()?;
        let value = if let Some(changes) = ids.filter(|changes| !changes.is_empty()) {
            copier.remap(source, &attributes(source, value.clone(), changes, limits)?)?
        } else {
            copier.remap(source, value)?
        };
        match map.get(key) {
            Some(old) if *old == value => {
                if let Object::Name(target) = &value {
                    shared.get_or_default(target.clone()).push(key.clone());
                }
            }
            None if !reserved.contains(key) => {}
            _ => stale.push(key.clone()),
        }
        entries.push((key.clone(), value));
    }
    let mut next = map.len();
    while let Some(key) = stale.pop() {
        if changes.contains_key(&key) {
            continue;
        }
        let name = loop {
            limits.check()?;
            let name = Name::new(format!("Tag{next}"));
            next += 1;
            if !map.contains_key(&name)
                && dict.get(name.as_bytes()).is_none()
                && !reserved.contains(&name)
            {
                break name;
            }
        };
        stale.extend(shared.remove(&key).unwrap_or_default());
        changes.insert(key, name);
    }
    for (key, mut value) in entries {
        limits.check()?;
        if let Object::Name(target) = &mut value
            && let Some(new) = changes.get(target)
        {
            *target = new.clone();
        }
        let name = changes.get(&key).cloned().unwrap_or(key);
        if map.get(&name) == Some(&value) {
            continue;
        }
        if map.len() >= limits.max_entries {
            return Err(Fault::limit(Limit::Entries));
        }
        map.insert(name, value);
    }
    Ok(changes)
}

fn rename(
    source: Source<'_, '_>,
    dict: &mut Dict,
    key: &str,
    changes: &CosMap<Name, Name>,
) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    if let Some(value) = dict.remove(key.as_bytes()) {
        let mut value = resolve(source, value)?;
        let items = match &mut value {
            Object::Array(items) => items.as_mut_slice(),
            single => std::slice::from_mut(single),
        };
        for item in items {
            if let Object::Name(name) = item
                && let Some(new) = changes.get(name)
            {
                *name = new.clone();
            }
        }
        dict.insert(key, value);
    }
    Ok(())
}
