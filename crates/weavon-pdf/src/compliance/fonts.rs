use super::*;
use weavon_archive::gather::{Gather as _, one};
use weavon_cos::read::{MAX_CMAP_DESTINATION, MAX_CMAP_ENTRIES};

/// The bytes of text that are sufficient for one destination, so the parse
/// stops early in a CMap that has mappings.
const FIRST_DESTINATION: usize = 2 * MAX_CMAP_DESTINATION;

pub(super) fn has_permitted_standard_encoding(doc: &mut Document<'_>, fdict: &Dict) -> bool {
    let is_standard = |name: &str| {
        weavon_ast::is_name!(
            name,
            "WinAnsiEncoding" | "MacRomanEncoding" | "MacExpertEncoding"
        )
    };
    match doc.entry(fdict, "Encoding") {
        Object::Name(name) => is_standard(&name),
        Object::Dict(enc_dict) => {
            let base = doc.entry(&enc_dict, "BaseEncoding");
            base.as_name().is_some_and(is_standard) && !enc_dict.contains_key("Differences")
        }
        _ => false,
    }
}

#[inline(never)]
pub(super) fn is_valid_tounicode_stream(
    doc: &mut Document<'_>,
    fdict: &Dict,
) -> std::result::Result<bool, String> {
    match doc.lookup(fdict, "ToUnicode") {
        Ok(Object::Null) => Ok(false),
        Ok(Object::Stream(stream)) => {
            let decoded = match doc.decode_stream(&stream) {
                Ok(Ok(bytes)) => bytes,
                Ok(Err(msg)) => return Err(say!("decode failed: {}", msg)),
                Err(err) => return Err(say!("stream error: {}", err)),
            };
            let mut steps = doc.font_steps(MAX_CMAP_ENTRIES);
            let parsed = cmap::parse_cmap(&decoded, &mut steps, FIRST_DESTINATION)
                .map_err(|err| say!("CMap parse failed: {}", err))?;
            doc.spend_font_steps(&steps);
            if parsed.is_empty() {
                return Err(say!("empty CMap with no beginbfchar/beginbfrange mappings"));
            }
            Ok(true)
        }
        Ok(_) => Err("/ToUnicode is not a stream".to_owned()),
        Err(err) => Err(say!("could not resolve /ToUnicode: {}", err)),
    }
}

/// Returns the resources of each normal appearance on the pages. The
/// `/N` entry is one form, or one form for each state (ISO 32000-1, 12.5.5).
#[inline(never)]
fn appearance_resources(doc: &mut Document<'_>, pages: &[Page]) -> Vec<Rc<Dict>> {
    let mut found = Vec::new();
    for page in pages {
        let annots = doc.entry(&page.dict, "Annots");
        for annot in annots.as_array().unwrap_or_default() {
            if !doc.visit(1) {
                return found;
            }
            let annot = doc.value(annot);
            let Some(appearances) = annot
                .as_dict()
                .and_then(|annot| doc.entry_dict(annot, "AP"))
            else {
                continue;
            };
            let forms: Vec<Object> = match doc.entry(&appearances, "N") {
                Object::Dict(states) if doc.visit(states.len()) => {
                    states.values().map(|state| doc.value(state)).gather()
                }
                form => one(form),
            };
            for form in forms {
                if let Object::Stream(form) = form {
                    found.extend(doc.entry_dict(&form.dict, "Resources"));
                }
            }
        }
    }
    found
}

#[inline(never)]
pub(super) fn check_fonts(doc: &mut Document<'_>, pages: &[Page]) -> [Verdict; 2] {
    let mut visited_resources: HashSet<u32> = HashSet::new();
    let mut visited_fonts: HashSet<u32> = HashSet::new();
    let mut total_fonts = 0usize;
    let mut unembedded: Vec<String> = Vec::new();
    let mut missing_to_unicode: Vec<String> = Vec::new();
    let mut truncated = false;

    let mut queue = appearance_resources(doc, pages);
    queue.put_all(pages.iter().map(|p| Rc::clone(&p.resources)));
    let mut res_count = 0usize;

    while let Some(resources) = queue.pop() {
        res_count += 1;
        if res_count > MAX_RESOURCE_NODES {
            truncated = true;
            break;
        }
        if let Some(font_dict) = doc.entry_dict(&resources, "Font") {
            if !doc.visit(font_dict.len()) {
                truncated = true;
                break;
            }
            for (font_key, font_val) in &*font_dict {
                if let Some(id) = font_val.ref_id()
                    && !visited_fonts.insert(id)
                {
                    continue;
                }
                let Ok(resolved) = doc.resolve(font_val) else {
                    let name = weavon_ast::join_text!(font_key, " (unresolvable)");
                    list(&mut unembedded, name.clone());
                    list(&mut missing_to_unicode, name);
                    continue;
                };
                let Some(fdict) = resolved.as_dict() else {
                    continue;
                };
                total_fonts += 1;
                let base_name = doc.entry(fdict, "BaseFont");
                let base_name = base_name.as_name().unwrap_or(font_key);
                let subtype = doc.entry(fdict, "Subtype");
                let subtype = subtype.as_name().unwrap_or_default();

                let embedded = match subtype {
                    "Type3" => doc.entry_dict(fdict, "CharProcs").is_some(),
                    "Type0" => check_type0_embedded(doc, fdict),
                    _ => check_descriptor_embedded(doc, fdict),
                };
                if !embedded {
                    list(&mut unembedded, base_name.to_owned());
                }

                let is_simple_font =
                    weavon_ast::is_name!(subtype, "Type1" | "MMType1" | "TrueType");
                match is_valid_tounicode_stream(doc, fdict) {
                    Ok(true) => {}
                    Ok(false) => {
                        if !(is_simple_font && has_permitted_standard_encoding(doc, fdict)) {
                            list(&mut missing_to_unicode, base_name.to_owned());
                        }
                    }
                    Err(reason) => {
                        list(
                            &mut missing_to_unicode,
                            weavon_ast::join_text!(base_name, " (", reason, ")"),
                        );
                    }
                }
            }
        }

        if let Some(xobj_dict) = doc.entry_dict(&resources, "XObject") {
            if !doc.visit(xobj_dict.len()) {
                truncated = true;
                break;
            }
            for xval in xobj_dict.values() {
                if let Some(id) = xval.ref_id()
                    && !visited_resources.insert(id)
                {
                    continue;
                }
                if let Object::Stream(stream) = doc.value(xval)
                    && doc.has_name(&stream.dict, "Subtype", "Form")
                {
                    queue.extend(doc.entry_dict(&stream.dict, "Resources"));
                }
            }
        }
    }

    if truncated {
        doc.limited = true;
        let msg = say!(
            "Resource traversal exceeded {}-node limit; font compliance audit is incomplete.",
            MAX_RESOURCE_NODES
        );
        return [(false, msg.clone()), (false, msg)];
    }

    let embed_ok = unembedded.is_empty();
    let embed_msg = if embed_ok {
        say!("All {} font(s) have embedded font programs.", total_fonts)
    } else {
        say!("Unembedded font(s) found: {}.", unembedded.join(", "))
    };
    let tu_ok = missing_to_unicode.is_empty();
    let tu_msg = if tu_ok {
        say!(
            "All {} font(s) have valid Unicode mappings (/ToUnicode CMap or permitted standard encoding).",
            total_fonts
        )
    } else {
        say!(
            "Font(s) missing valid /ToUnicode CMap: {}.",
            missing_to_unicode.join(", ")
        )
    };
    [(embed_ok, embed_msg), (tu_ok, tu_msg)]
}

pub(super) fn check_type0_embedded(doc: &mut Document<'_>, fdict: &Dict) -> bool {
    let descendants = doc.entry(fdict, "DescendantFonts");
    let descendants = descendants.as_array().unwrap_or_default();
    let mut is_embedded = |font: &Object| {
        let font = doc.value(font);
        font.as_dict()
            .is_some_and(|font| check_descriptor_embedded(doc, font))
    };
    !descendants.is_empty() && descendants.iter().all(&mut is_embedded)
}

pub(super) fn check_descriptor_embedded(doc: &mut Document<'_>, fdict: &Dict) -> bool {
    let Some(fd) = doc.entry_dict(fdict, "FontDescriptor") else {
        return false;
    };
    for key in ["FontFile", "FontFile2", "FontFile3"] {
        if let Object::Stream(stream) = doc.entry(&fd, key)
            && doc
                .encoded_stream_bytes(&stream)
                .is_ok_and(|data| data.is_some_and(|data| !data.is_empty()))
        {
            return true;
        }
    }
    false
}
