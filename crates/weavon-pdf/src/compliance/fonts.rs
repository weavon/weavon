use super::*;

/// The bytes of text that are sufficient for one destination, so the parse
/// stops early in a CMap that has mappings.
const FIRST_DESTINATION: usize = 2 * cmap::MAX_CMAP_DESTINATION;

pub(super) fn has_permitted_standard_encoding(doc: &mut Document<'_>, fdict: &Dict) -> bool {
    let Ok(enc) = doc.lookup(fdict, "Encoding") else {
        return false;
    };
    let is_standard = |name: &str| {
        weavon_ast::is_name!(
            name,
            "WinAnsiEncoding" | "MacRomanEncoding" | "MacExpertEncoding"
        )
    };
    match enc {
        Object::Name(name) => is_standard(&name),
        Object::Dict(enc_dict) => {
            let base_ok = doc
                .lookup(&enc_dict, "BaseEncoding")
                .ok()
                .and_then(|o| o.as_name().map(str::to_owned))
                .is_some_and(|name| is_standard(&name));
            let has_differences = enc_dict.contains_key("Differences");
            base_ok && !has_differences
        }
        _ => false,
    }
}

pub(super) fn is_valid_tounicode_stream(
    doc: &mut Document<'_>,
    fdict: &Dict,
) -> std::result::Result<bool, String> {
    match doc.lookup(fdict, "ToUnicode") {
        Ok(Object::Null) => Ok(false),
        Ok(Object::Stream(stream)) => {
            let decoded = match doc.decode_stream(&stream) {
                Ok(Ok(bytes)) => bytes,
                Ok(Err(msg)) => return Err(weavon_ast::join_text!("decode failed: ", msg)),
                Err(err) => return Err(weavon_ast::join_text!("stream error: ", err)),
            };
            let mut steps = doc.font_steps(cmap::MAX_CMAP_ENTRIES);
            let parsed = cmap::parse_cmap(&decoded, &mut steps, FIRST_DESTINATION)
                .map_err(|err| weavon_ast::join_text!("CMap parse failed: ", err))?;
            doc.spend_font_steps(&steps);
            if parsed.is_empty() {
                return Err("empty CMap with no beginbfchar/beginbfrange mappings".to_owned());
            }
            Ok(true)
        }
        Ok(_) => Err("/ToUnicode is not a stream".to_owned()),
        Err(err) => Err(weavon_ast::join_text!(
            "could not resolve /ToUnicode: ",
            err
        )),
    }
}

/// Returns the resources of each normal appearance on the pages. The
/// `/N` entry is one form, or one form for each state (ISO 32000-1, 12.5.5).
fn appearance_resources(doc: &mut Document<'_>, pages: &[Page]) -> Vec<Rc<Dict>> {
    let mut found = Vec::new();
    for page in pages {
        let Ok(annots) = doc.lookup(&page.dict, "Annots") else {
            continue;
        };
        for annot in annots.as_array().unwrap_or_default() {
            if !doc.visit(1) {
                return found;
            }
            let Ok(annot) = doc.resolve(annot) else {
                continue;
            };
            let Some(Ok(appearances)) = annot.as_dict().map(|annot| doc.lookup(annot, "AP")) else {
                continue;
            };
            let Some(Ok(normal)) = appearances.as_dict().map(|ap| doc.lookup(ap, "N")) else {
                continue;
            };
            let forms: Vec<Object> = match normal {
                Object::Dict(states) if doc.visit(states.len()) => states
                    .values()
                    .filter_map(|state| doc.resolve(state).ok())
                    .collect(),
                form => vec![form],
            };
            for form in forms {
                if let Object::Stream(form) = form
                    && let Ok(resources) = doc.lookup(&form.dict, "Resources")
                    && let Some(resources) = resources.shared_dict()
                {
                    found.push(Rc::clone(resources));
                }
            }
        }
    }
    found
}

pub(super) fn check_fonts(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String, bool, String) {
    let mut visited_resources: HashSet<u32> = HashSet::new();
    let mut visited_fonts: HashSet<u32> = HashSet::new();
    let mut total_fonts = 0usize;
    let mut unembedded: Vec<String> = Vec::new();
    let mut missing_to_unicode: Vec<String> = Vec::new();
    let mut truncated = false;

    let mut queue = appearance_resources(doc, pages);
    queue.extend(pages.iter().map(|p| Rc::clone(&p.resources)));
    let mut res_count = 0usize;

    while let Some(resources) = queue.pop() {
        res_count += 1;
        if res_count > MAX_RESOURCE_NODES {
            truncated = true;
            break;
        }
        if let Ok(font_obj) = doc.lookup(&resources, "Font")
            && let Some(font_dict) = font_obj.as_dict()
        {
            if !doc.visit(font_dict.len()) {
                truncated = true;
                break;
            }
            for (font_key, font_val) in font_dict {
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
                let base_name = doc
                    .lookup(fdict, "BaseFont")
                    .ok()
                    .and_then(|o| o.as_name().map(str::to_owned))
                    .unwrap_or_else(|| font_key.clone());
                let subtype = doc
                    .lookup(fdict, "Subtype")
                    .ok()
                    .and_then(|o| o.as_name().map(str::to_owned))
                    .unwrap_or_default();

                let embedded = match subtype.as_str() {
                    "Type3" => doc
                        .lookup(fdict, "CharProcs")
                        .ok()
                        .and_then(|o| o.as_dict().map(|_| ()))
                        .is_some(),
                    "Type0" => check_type0_embedded(doc, fdict),
                    _ => check_descriptor_embedded(doc, fdict),
                };
                if !embedded {
                    list(&mut unembedded, base_name.clone());
                }

                let is_simple_font =
                    weavon_ast::is_name!(subtype.as_str(), "Type1" | "MMType1" | "TrueType");
                match is_valid_tounicode_stream(doc, fdict) {
                    Ok(true) => {}
                    Ok(false) => {
                        if !(is_simple_font && has_permitted_standard_encoding(doc, fdict)) {
                            list(&mut missing_to_unicode, base_name);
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

        if let Ok(xobj_obj) = doc.lookup(&resources, "XObject")
            && let Some(xobj_dict) = xobj_obj.as_dict()
        {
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
                if let Ok(Object::Stream(stream)) = doc.resolve(xval)
                    && doc
                        .lookup(&stream.dict, "Subtype")
                        .ok()
                        .and_then(|o| o.as_name().map(str::to_owned))
                        .as_deref()
                        == Some("Form")
                    && let Ok(sub_res) = doc.lookup(&stream.dict, "Resources")
                    && let Some(sub_dict) = sub_res.shared_dict()
                {
                    queue.push(Rc::clone(sub_dict));
                }
            }
        }
    }

    if truncated {
        doc.limited = true;
        let msg = weavon_ast::join_text!(
            "Resource traversal exceeded ",
            MAX_RESOURCE_NODES,
            "-node limit; font compliance audit is incomplete."
        );
        return (false, msg.clone(), false, msg);
    }

    let embed_ok = unembedded.is_empty();
    let embed_msg = if embed_ok {
        weavon_ast::join_text!("All ", total_fonts, " font(s) have embedded font programs.")
    } else {
        weavon_ast::join_text!("Unembedded font(s) found: ", unembedded.join(", "), ".")
    };
    let tu_ok = missing_to_unicode.is_empty();
    let tu_msg = if tu_ok {
        weavon_ast::join_text!(
            "All ",
            total_fonts,
            " font(s) have valid Unicode mappings (/ToUnicode CMap or permitted standard encoding)."
        )
    } else {
        weavon_ast::join_text!(
            "Font(s) missing valid /ToUnicode CMap: ",
            missing_to_unicode.join(", "),
            "."
        )
    };
    (embed_ok, embed_msg, tu_ok, tu_msg)
}

pub(super) fn check_type0_embedded(doc: &mut Document<'_>, fdict: &Dict) -> bool {
    let Ok(desc_obj) = doc.lookup(fdict, "DescendantFonts") else {
        return false;
    };
    let Some(descendants) = desc_obj.as_array() else {
        return false;
    };
    if descendants.is_empty() {
        return false;
    }
    for desc in descendants {
        let Ok(resolved) = doc.resolve(desc) else {
            return false;
        };
        let Some(cid_dict) = resolved.as_dict() else {
            return false;
        };
        if !check_descriptor_embedded(doc, cid_dict) {
            return false;
        }
    }
    true
}

pub(super) fn check_descriptor_embedded(doc: &mut Document<'_>, fdict: &Dict) -> bool {
    let Ok(fd_obj) = doc.lookup(fdict, "FontDescriptor") else {
        return false;
    };
    let Some(fd) = fd_obj.as_dict() else {
        return false;
    };
    for key in ["FontFile", "FontFile2", "FontFile3"] {
        if let Ok(Object::Stream(stream)) = doc.lookup(fd, key)
            && doc
                .encoded_stream_bytes(&stream)
                .is_ok_and(|data| data.is_some_and(|data| !data.is_empty()))
        {
            return true;
        }
    }
    false
}
