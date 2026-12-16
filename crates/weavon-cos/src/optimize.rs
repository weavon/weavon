//! A smaller copy of a file: only the objects that the catalog reaches,
//! one copy of each set of equal objects, compressed streams, and object
//! streams.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Write;

use weavon_core::shared::Sha256Hasher;

use crate::content::{self, Item};
use crate::doc::CosDoc;
use crate::error::{Result, skip_damage};
use crate::filters::flate_encode;
use crate::object::{Dict, Name, ObjRef, Object};
use crate::output::Layout;
use crate::overlay::{Data, Node, Overlay, Rewrite, Stream, collect_refs};
use crate::page_edit::content_refs;
use crate::serialize::write_object;
use crate::xref::XrefEntry;

/// What [`optimize_pdf`] removes beyond the objects that the catalog does
/// not reach.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OptimizeOptions {
    /// Removes the document information dictionary, the `/Metadata`
    /// streams and the `/PieceInfo` data of the catalog and of each
    /// object.
    pub strip_metadata: bool,
    /// Removes the resources that no content stream of a page names.
    pub remove_unused_resources: bool,
}

/// The counts of one [`optimize_pdf`] run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OptimizeStats {
    /// The objects in use in the cross-reference index of the source.
    pub objects_before: u64,
    /// The objects of the new file, with its object streams and its
    /// cross-reference stream.
    pub objects_after: u64,
    /// The length of the source.
    pub bytes_before: u64,
    /// The length of the new file.
    pub bytes_after: u64,
    /// The objects that became a reference to an equal object.
    pub deduped_objects: u64,
    /// The streams with no filter that Flate made smaller.
    pub compressed_streams: u64,
}

/// The `/Type` values of objects whose identity matters, so two equal
/// objects of these types stay two objects.
const IDENTITY_TYPES: [&[u8]; 13] = [
    b"Catalog",
    b"Pages",
    b"Page",
    b"Annot",
    b"StructTreeRoot",
    b"StructElem",
    b"OBJR",
    b"MCR",
    b"Outlines",
    b"OCG",
    b"Sig",
    b"Thread",
    b"Bead",
];

/// Keys that link an object into a tree, so the object has an identity.
const IDENTITY_KEYS: [&[u8]; 4] = [b"Parent", b"Kids", b"P", b"FT"];

/// The resource categories that a content stream names (ISO 32000-1,
/// Table 33).
const CATEGORIES: [&[u8]; 7] = [
    b"Font",
    b"XObject",
    b"ExtGState",
    b"ColorSpace",
    b"Pattern",
    b"Shading",
    b"Properties",
];

/// Writes a new file with the objects of `doc` that the catalog reaches,
/// and returns the counts. The new file has one revision, so it keeps no
/// earlier revision of an object.
///
/// Two objects with the same SHA-256 digest of their syntax, whose
/// references go to equal objects, become one object. Pages,
/// annotations, form fields, outline items and other objects with an
/// identity never become one. A stream with no filter gets
/// `/FlateDecode` when that makes it smaller. Image data with a DCT, JPX,
/// JBIG2 or CCITT filter and XMP metadata do not change.
///
/// # Errors
///
/// [`CosError::Limit`](crate::CosError::Limit) when the new file passes
/// [`CosLimits::max_objects`](crate::CosLimits::max_objects) or
/// [`CosLimits::max_output_len`](crate::CosLimits::max_output_len), with
/// no output. The errors of a read of an object that the catalog reaches.
pub fn optimize_pdf(
    doc: &CosDoc<'_>,
    options: &OptimizeOptions,
    out: &mut dyn Write,
) -> Result<OptimizeStats> {
    let mut overlay = Overlay::new(doc);
    if options.strip_metadata {
        strip_metadata(&mut overlay)?;
    }
    if options.remove_unused_resources {
        remove_unused_resources(&mut overlay)?;
    }
    let reachable = overlay.reachable()?;
    let redirects = equal_objects(&overlay, &reachable)?;
    let mut compressed_streams = 0;
    for &r in reachable.iter().filter(|r| !redirects.contains_key(r)) {
        overlay.limits().check()?;
        if let Node::Stream(stream) = overlay.get(r)?
            && let Some(smaller) = compress(&overlay, &stream)?
        {
            overlay.set(r, Node::Stream(smaller));
            compressed_streams += 1;
        }
    }
    let deduped_objects = redirects.len() as u64;
    let rewrite = Rewrite {
        layout: Layout::Packed,
        redirects,
        keep_id: true,
    };
    let (objects_after, bytes_after) = overlay.write_rewrite(&rewrite, out)?;
    let objects_before = doc
        .index()
        .values()
        .filter(|entry| {
            matches!(
                entry,
                XrefEntry::InUse { .. } | XrefEntry::Compressed { .. }
            )
        })
        .count() as u64;
    Ok(OptimizeStats {
        objects_before,
        objects_after,
        bytes_before: doc.source().len(),
        bytes_after,
        deduped_objects,
        compressed_streams,
    })
}

fn strip_metadata(overlay: &mut Overlay<'_, '_>) -> Result<()> {
    overlay.set_info(None);
    for r in overlay.reachable()? {
        overlay.limits().check()?;
        let node = overlay.get(r)?;
        let Some(dict) = node.dict() else {
            continue;
        };
        if dict.get(b"Metadata").is_none() && dict.get(b"PieceInfo").is_none() {
            continue;
        }
        let mut dict = dict.clone();
        dict.remove(b"Metadata");
        dict.remove(b"PieceInfo");
        overlay.set(
            r,
            match node {
                Node::Object(_) => Node::Object(Object::Dict(dict)),
                Node::Stream(stream) => Node::Stream(Stream { dict, ..stream }),
            },
        );
    }
    Ok(())
}

/// Where the resources of a page are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owner {
    /// An indirect dictionary that pages can share.
    Shared(ObjRef),
    /// A direct dictionary of the page or of an ancestor, which the page
    /// gets its own copy of.
    Page(ObjRef),
}

/// The names that the content of some pages uses, or `None` when a content
/// stream cannot be read, so each resource stays.
type Used = Option<BTreeSet<(Vec<u8>, Vec<u8>)>>;

fn remove_unused_resources(overlay: &mut Overlay<'_, '_>) -> Result<()> {
    let mut owners: BTreeMap<Owner, (Dict, Used)> = BTreeMap::new();
    for page in overlay.doc().pages()? {
        overlay.limits().check()?;
        let Some(value) = page.get(b"Resources") else {
            continue;
        };
        let owner = match value {
            Object::Ref(r) => Owner::Shared(*r),
            _ => Owner::Page(page.r),
        };
        let Some(resources) = overlay.dict(Some(value))? else {
            continue;
        };
        let used = used_names(overlay, page.dict.get(b"Contents"))?;
        let entry = owners
            .entry(owner)
            .or_insert((resources, Some(BTreeSet::new())));
        entry.1 = match (entry.1.take(), used) {
            (Some(mut all), Some(used)) => {
                all.extend(used);
                Some(all)
            }
            _ => None,
        };
    }
    let only_pages = shared_by_pages_only(overlay, &owners)?;
    for (owner, (resources, used)) in owners {
        let Some(used) = used else {
            continue;
        };
        let mut pruned = resources.clone();
        for category in CATEGORIES {
            let Some(named) = overlay.dict(resources.get(category))? else {
                continue;
            };
            let mut kept = Dict::new();
            for (name, value) in named.iter() {
                if used.contains(&(category.to_vec(), name.as_bytes().to_vec())) {
                    kept.insert(name.clone(), value.clone());
                }
            }
            if kept.is_empty() {
                pruned.remove(category);
            } else if kept.len() < named.len() {
                pruned.insert(Name::new(category), Object::Dict(kept));
            }
        }
        if pruned == resources {
            continue;
        }
        match owner {
            Owner::Shared(r) if only_pages.contains(&r) => {
                overlay.set_object(r, Object::Dict(pruned))
            }
            Owner::Shared(_) => {}
            Owner::Page(page) => {
                let mut dict = overlay.dict(Some(&Object::Ref(page)))?.unwrap_or_default();
                dict.insert("Resources", Object::Dict(pruned));
                overlay.set_object(page, Object::Dict(dict));
            }
        }
    }
    Ok(())
}

/// Returns the shared resource dictionaries that only the `/Resources`
/// entries of pages and page tree nodes name. A form XObject or a pattern
/// can name the same dictionary, and its content uses other names.
fn shared_by_pages_only(
    overlay: &Overlay<'_, '_>,
    owners: &BTreeMap<Owner, (Dict, Used)>,
) -> Result<BTreeSet<ObjRef>> {
    let mut shared: BTreeSet<ObjRef> = owners
        .keys()
        .filter_map(|owner| match owner {
            Owner::Shared(r) => Some(*r),
            Owner::Page(_) => None,
        })
        .collect();
    let mut refs = Vec::new();
    for r in overlay.reachable()? {
        overlay.limits().check()?;
        let node = overlay.get(r)?;
        let Some(dict) = node.dict() else {
            if let Node::Object(object) = &node {
                refs.clear();
                collect_refs(object, &mut refs);
                shared.retain(|owner| !refs.contains(owner));
            }
            continue;
        };
        let in_tree = dict.has_name(b"Type", b"Page") || dict.has_name(b"Type", b"Pages");
        for (key, value) in dict.iter() {
            if in_tree && key.as_bytes() == b"Resources" && matches!(value, Object::Ref(_)) {
                continue;
            }
            refs.clear();
            collect_refs(value, &mut refs);
            shared.retain(|owner| !refs.contains(owner));
        }
    }
    Ok(shared)
}

/// Returns each (category, name) pair that the content streams name.
fn used_names(overlay: &Overlay<'_, '_>, contents: Option<&Object>) -> Result<Used> {
    let mut used = BTreeSet::new();
    for r in content_refs(overlay, contents)? {
        overlay.limits().check()?;
        let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))? else {
            return Ok(None);
        };
        let Some(data) = skip_damage(overlay.decode(&stream))? else {
            return Ok(None);
        };
        let Some(items) = skip_damage(content::parse(&data, overlay.limits()))? else {
            return Ok(None);
        };
        for item in &items {
            let (category, name): (&[u8], Option<&Object>) = match item {
                Item::Op { operands, operator } => match operator.as_slice() {
                    b"Tf" => (b"Font", operands.first()),
                    b"Do" => (b"XObject", operands.first()),
                    b"gs" => (b"ExtGState", operands.first()),
                    b"cs" | b"CS" => (b"ColorSpace", operands.first()),
                    b"scn" | b"SCN" => (b"Pattern", operands.last()),
                    b"sh" => (b"Shading", operands.first()),
                    b"BDC" | b"DP" => (b"Properties", operands.get(1)),
                    _ => continue,
                },
                Item::Image { dict, .. } => (
                    b"ColorSpace",
                    dict.get(b"CS").or_else(|| dict.get(b"ColorSpace")),
                ),
            };
            if let Some(Object::Name(name)) = name {
                used.insert((category.to_vec(), name.as_bytes().to_vec()));
            }
        }
    }
    Ok(Some(used))
}

/// Finds the sets of equal objects, and returns a redirect from each object
/// of a set to the first object of the set.
///
/// Two objects are equal when their syntax, with each reference replaced
/// by a mark, has the same SHA-256 digest, and their references go to
/// equal objects in the same order. Each round of the loop splits the sets
/// by the sets of the referenced objects, until no set splits.
fn equal_objects(
    overlay: &Overlay<'_, '_>,
    reachable: &BTreeSet<ObjRef>,
) -> Result<BTreeMap<ObjRef, ObjRef>> {
    let root = overlay.root()?;
    let info = match overlay.info() {
        Some(Object::Ref(r)) => Some(*r),
        _ => None,
    };
    let mut digests: HashMap<[u8; 32], u32> = HashMap::new();
    let mut nodes: Vec<(ObjRef, u32, Vec<ObjRef>)> = Vec::with_capacity(reachable.len());
    for &r in reachable {
        overlay.limits().check()?;
        let node = overlay.get(r)?;
        let mut children = Vec::new();
        let unique = r == root || Some(r) == info || node.dict().is_some_and(has_identity);
        let shape = shape(overlay, &node, &mut children)?;
        let next = digests.len() as u32;
        let class = if unique {
            digests.insert(digest_of_ref(r), next);
            next
        } else {
            *digests.entry(shape).or_insert(next)
        };
        nodes.push((r, class, children));
    }
    let mut classes: HashMap<ObjRef, u32> =
        nodes.iter().map(|(r, class, _)| (*r, *class)).collect();
    let mut count = digests.len();
    loop {
        overlay.limits().check()?;
        let mut signatures: HashMap<(u32, Vec<u32>), u32> = HashMap::new();
        let mut next = HashMap::with_capacity(classes.len());
        for (r, _, children) in &nodes {
            let signature = (
                classes[r],
                children
                    .iter()
                    .map(|child| classes.get(child).copied().unwrap_or(u32::MAX))
                    .collect(),
            );
            let fresh = signatures.len() as u32;
            next.insert(*r, *signatures.entry(signature).or_insert(fresh));
        }
        classes = next;
        if signatures.len() == count {
            break;
        }
        count = signatures.len();
    }
    let mut first: HashMap<u32, ObjRef> = HashMap::new();
    let mut redirects = BTreeMap::new();
    for &r in reachable {
        let class = classes[&r];
        match first.get(&class) {
            Some(&to) => {
                redirects.insert(r, to);
            }
            None => {
                first.insert(class, r);
            }
        }
    }
    Ok(redirects)
}

fn has_identity(dict: &Dict) -> bool {
    IDENTITY_TYPES
        .iter()
        .any(|kind| dict.has_name(b"Type", kind))
        || IDENTITY_KEYS.iter().any(|key| dict.get(key).is_some())
        || (dict.get(b"Rect").is_some() && dict.get(b"Subtype").is_some())
}

fn digest_of_ref(r: ObjRef) -> [u8; 32] {
    let mut hasher = Sha256Hasher::new();
    hasher.update(b"identity");
    hasher.update(&r.num.to_be_bytes());
    hasher.update(&r.generation.to_be_bytes());
    hasher.finish()
}

/// Returns the SHA-256 digest of the syntax of `node` with each reference
/// replaced by `0 0 R`, and appends the references to `children`.
fn shape(overlay: &Overlay<'_, '_>, node: &Node, children: &mut Vec<ObjRef>) -> Result<[u8; 32]> {
    let mut hasher = Sha256Hasher::new();
    let mut bytes = Vec::new();
    match node {
        Node::Object(object) => {
            hasher.update(b"object ");
            write_object(&marked(object, children), &mut bytes);
            hasher.update(&bytes);
        }
        Node::Stream(stream) => {
            let mut dict = stream.dict.clone();
            dict.remove(b"Length");
            hasher.update(b"stream ");
            write_object(&marked(&Object::Dict(dict), children), &mut bytes);
            hasher.update(&bytes);
            hasher.update(b" data ");
            hasher.update(&overlay.raw(stream)?);
        }
    }
    Ok(hasher.finish())
}

fn marked(object: &Object, children: &mut Vec<ObjRef>) -> Object {
    match object {
        Object::Ref(r) => {
            children.push(*r);
            Object::Ref(ObjRef::new(0, 0))
        }
        Object::Array(items) => {
            Object::Array(items.iter().map(|item| marked(item, children)).collect())
        }
        Object::Dict(dict) => {
            let mut out = Dict::new();
            for (key, value) in dict.iter() {
                out.insert(key.clone(), marked(value, children));
            }
            Object::Dict(out)
        }
        other => other.clone(),
    }
}

/// Returns the stream with `/FlateDecode` when it has no filter and Flate
/// makes it smaller.
fn compress(overlay: &Overlay<'_, '_>, stream: &Stream) -> Result<Option<Stream>> {
    let filtered = stream
        .dict
        .get(b"Filter")
        .is_some_and(|filter| !is_empty_array(filter));
    let metadata = stream.dict.has_name(b"Type", b"Metadata");
    let length = match &stream.data {
        Data::Source { len, .. } => *len,
        Data::Owned(data) => data.len() as u64,
    };
    if filtered || metadata || length > overlay.limits().max_decoded_len {
        return Ok(None);
    }
    let raw = overlay.raw(stream)?;
    let encoded = flate_encode(&raw)?;
    const FILTER_ENTRY: usize = b" /Filter /FlateDecode".len();
    if encoded.len() + FILTER_ENTRY >= raw.len() {
        return Ok(None);
    }
    let mut dict = stream.dict.clone();
    dict.insert("Filter", Object::Name(Name::from("FlateDecode")));
    dict.remove(b"DecodeParms");
    Ok(Some(Stream::owned(dict, encoded)))
}

fn is_empty_array(filter: &Object) -> bool {
    filter.as_array().is_some_and(<[Object]>::is_empty)
}
