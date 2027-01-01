use crate::gather::{Gather as _, Put as _};
use std::io::Write;

use weavon_core::shared::Sha256Hasher;

use crate::content::{self, Item};
use crate::cursor::read_range;
use crate::doc::CosDoc;
use crate::error::{CosError, CosResult, Result, skip_damage};
use crate::filters::flate_encode;
use crate::forms::{FieldTree, has_signature, strip_signatures};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, ObjRef, Object};
use crate::output::Layout;
use crate::overlay::{Data, Node, Overlay, Rewrite, Stream, collect_refs};
use crate::page_edit::{content_refs, join_content};
use crate::serialize::write_object;
use crate::syntax::is_one_of;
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
    /// Removes each signature and the `/Perms` of the catalog. A new file
    /// breaks each signature of the source, so without this option an
    /// optimize refuses a signed or certified document.
    pub strip_signatures: bool,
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

const NEVER_MERGED_TYPES: &str = "\
    Catalog Pages Page Annot StructTreeRoot StructElem OBJR MCR Outlines OCG \
    Sig Thread Bead";

const NEVER_MERGED_KEYS: [&[u8]; 4] = [b"Parent", b"Kids", b"P", b"FT"];

/// The color spaces that a page uses with no name in its content (ISO
/// 32000-1, 8.6.5.6).
const DEFAULT_COLOR_SPACES: &str = "DefaultGray DefaultRGB DefaultCMYK";

const CHUNK: usize = 1 << 20;

/// The resource categories that a content stream names (ISO 32000-1,
/// Table 33).
const CATEGORIES: &str = "Font XObject ExtGState ColorSpace Pattern Shading Properties";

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
/// [`CosError::Invalid`] for a signed or certified document without
/// [`OptimizeOptions::strip_signatures`], with no output.
/// [`CosError::Limit`] when the new file passes
/// [`CosLimits::max_objects`](crate::CosLimits::max_objects) or
/// [`CosLimits::max_output_len`](crate::CosLimits::max_output_len), or when
/// the content streams of a page pass
/// [`CosLimits::max_decoded_len`](crate::CosLimits::max_decoded_len)
/// together, with no output. The errors of a read of an object that the
/// catalog reaches.
pub fn optimize_pdf(
    doc: &CosDoc<'_>,
    options: &OptimizeOptions,
    out: &mut dyn Write,
) -> CosResult<OptimizeStats> {
    let mut overlay = Overlay::new(doc);
    if options.strip_signatures {
        strip_signatures(&mut overlay)?;
    } else if has_signature(&overlay, FieldTree::read(&overlay)?.as_ref())? {
        return Err(CosError::Invalid(cold!(
            "an optimize breaks the signature of the document"
        )));
    }
    if options.strip_metadata {
        strip_metadata(&mut overlay)?;
    }
    if options.remove_unused_resources {
        remove_unused_resources(&mut overlay)?;
    }
    let reachable = overlay.reachable()?;
    let redirects = equal_objects(&overlay, &reachable)?;
    let mut compressed_streams = 0;
    for &r in reachable.iter().filter(|&&r| {
        redirects
            .binary_search_by_key(&r, |&(from, _)| from)
            .is_err()
    }) {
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
    let written = overlay.write_rewrite(&rewrite, out)?;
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
        objects_after: written.objects,
        bytes_before: doc.source().len(),
        bytes_after: written.bytes,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Owner {
    Shared(ObjRef),
    Direct(ObjRef),
}

enum Used {
    All,
    Names(CosSet<(Vec<u8>, Vec<u8>)>),
}

fn remove_unused_resources(overlay: &mut Overlay<'_, '_>) -> Result<()> {
    let mut owners: CosMap<Owner, (Dict, Used)> = CosMap::new();
    for page in overlay.doc().page_list()? {
        overlay.limits().check()?;
        let Some(value) = page.get(b"Resources") else {
            continue;
        };
        let owner = match value {
            Object::Ref(r) => Owner::Shared(*r),
            _ => Owner::Direct(page.r),
        };
        let Some(resources) = overlay.dict(Some(value))? else {
            continue;
        };
        let used = used_names(overlay, page.dict.get(b"Contents"))?;
        let entry = owners.get_or_insert_with(owner, || (resources, Used::Names(CosSet::new())));
        if let (Used::Names(all), Used::Names(used)) = (&mut entry.1, &used) {
            all.extend(used.iter().cloned());
        } else {
            entry.1 = Used::All;
        }
    }
    let only_pages = shared_by_pages_only(overlay, &owners)?;
    for (owner, (resources, used)) in owners.into_sorted_vec() {
        let Used::Names(used) = used else {
            continue;
        };
        let mut pruned = resources.clone();
        for category in CATEGORIES.split(' ') {
            let Some(named) = overlay.dict(resources.get(category.as_bytes()))? else {
                continue;
            };
            let mut kept = Dict::new();
            for (name, value) in named.iter() {
                let implicit =
                    category == "ColorSpace" && is_one_of(name.as_bytes(), DEFAULT_COLOR_SPACES);
                if implicit || used.contains(&(category.into(), name.as_bytes().to_vec())) {
                    kept.insert(name.clone(), value.clone());
                }
            }
            if kept.is_empty() {
                pruned.remove(category.as_bytes());
            } else if kept.len() < named.len() {
                pruned.insert(category, Object::Dict(kept));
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
            Owner::Direct(page) => {
                overlay.set_entry(page, "Resources", Object::Dict(pruned))?;
            }
        }
    }
    Ok(())
}

fn shared_by_pages_only(
    overlay: &Overlay<'_, '_>,
    owners: &CosMap<Owner, (Dict, Used)>,
) -> Result<CosSet<ObjRef>> {
    let mut shared: CosSet<ObjRef> = owners
        .keys()
        .filter_map(|owner| match owner {
            Owner::Shared(r) => Some(*r),
            Owner::Direct(_) => None,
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

fn used_names(overlay: &Overlay<'_, '_>, contents: Option<&Object>) -> Result<Used> {
    let mut data = Vec::new();
    for r in content_refs(overlay, contents)? {
        overlay.limits().check()?;
        let Some((_, stream)) = overlay.stream(Some(&Object::Ref(r)))? else {
            return Ok(Used::All);
        };
        let Some(part) = skip_damage(overlay.decode(&stream))? else {
            return Ok(Used::All);
        };
        join_content(&mut data, &part, overlay.limits())?;
    }
    let Some(items) = skip_damage(content::parse(&data, overlay.limits()))? else {
        return Ok(Used::All);
    };
    let mut used = CosSet::new();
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
    Ok(Used::Names(used))
}

#[inline(never)]
fn equal_objects(overlay: &Overlay<'_, '_>, reachable: &[ObjRef]) -> Result<Vec<(ObjRef, ObjRef)>> {
    let root = overlay.root()?;
    let info = match overlay.info() {
        Some(Object::Ref(r)) => Some(*r),
        _ => None,
    };
    let mut digests: CosMap<[u8; 32], u32> = CosMap::new();
    let mut nodes: Vec<(ObjRef, u32, Vec<ObjRef>)> = Vec::with_capacity(reachable.len());
    for &r in reachable {
        overlay.limits().check()?;
        let node = overlay.get(r)?;
        let mut children = Vec::new();
        let unique = r == root || Some(r) == info || node.dict().is_some_and(never_merged);
        let digest = masked_digest(overlay, &node, &mut children)?;
        let next = digests.len() as u32;
        let class = if unique {
            digests.insert(digest_of_ref(r), next);
            next
        } else {
            *digests.get_or_insert(digest, next)
        };
        nodes.put((r, class, children));
    }
    let classes = split_by_children(overlay, &nodes, digests.len())?;
    let mut first: CosMap<u32, ObjRef> = CosMap::new();
    let mut redirects = Vec::new();
    for &r in reachable {
        let class = classes.get(&r).copied().unwrap_or(u32::MAX);
        match first.get(&class) {
            Some(&to) => {
                redirects.push((r, to));
            }
            None => {
                first.insert(class, r);
            }
        }
    }
    Ok(redirects)
}

#[inline(never)]
fn split_by_children(
    overlay: &Overlay<'_, '_>,
    nodes: &[(ObjRef, u32, Vec<ObjRef>)],
    mut count: usize,
) -> Result<CosMap<ObjRef, u32>> {
    let mut classes: CosMap<ObjRef, u32> = nodes.iter().map(|(r, class, _)| (*r, *class)).collect();
    loop {
        overlay.limits().check()?;
        let mut signatures: CosMap<(u32, Vec<u32>), u32> = CosMap::new();
        let mut next = CosMap::with_capacity(classes.len());
        for (r, _, children) in nodes {
            let signature = (
                classes.get(r).copied().unwrap_or(u32::MAX),
                children
                    .iter()
                    .map(|child| classes.get(child).copied().unwrap_or(u32::MAX))
                    .collect(),
            );
            let fresh = signatures.len() as u32;
            let assigned = *signatures.get_or_insert(signature, fresh);
            next.insert(*r, assigned);
        }
        classes = next;
        if signatures.len() == count {
            return Ok(classes);
        }
        count = signatures.len();
    }
}

fn never_merged(dict: &Dict) -> bool {
    dict.get_name(b"Type")
        .is_some_and(|kind| is_one_of(kind.as_bytes(), NEVER_MERGED_TYPES))
        || NEVER_MERGED_KEYS.iter().any(|key| dict.get(key).is_some())
        || (dict.get(b"Rect").is_some() && dict.get(b"Subtype").is_some())
}

fn digest_of_ref(r: ObjRef) -> [u8; 32] {
    let mut hasher = Sha256Hasher::new();
    hasher.update(b"identity");
    hasher.update(&r.num.to_be_bytes());
    hasher.update(&r.generation.to_be_bytes());
    hasher.finish()
}

#[inline(never)]
fn masked_digest(
    overlay: &Overlay<'_, '_>,
    node: &Node,
    children: &mut Vec<ObjRef>,
) -> Result<[u8; 32]> {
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
            match &stream.data {
                Data::Source { offset, len } => {
                    let mut at = 0;
                    while at < *len {
                        overlay.limits().check()?;
                        let part = (*len - at).min(CHUNK as u64) as usize;
                        hasher.update(&read_range(overlay.doc().source(), offset + at, part)?);
                        at += part as u64;
                    }
                }
                Data::Owned(data) => hasher.update(data),
            }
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
            Object::Array(items.iter().map(|item| marked(item, children)).gather())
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
    dict.insert_name("Filter", "FlateDecode");
    dict.remove(b"DecodeParms");
    Ok(Some(Stream::owned(dict, encoded)))
}

fn is_empty_array(filter: &Object) -> bool {
    filter.as_array().is_some_and(<[Object]>::is_empty)
}
