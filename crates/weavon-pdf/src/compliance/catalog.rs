use super::*;

/// Prohibited PDF/A-2 action `/S` subtypes per ISO 19005-2 §6.6.1.
pub(super) const PROHIBITED_PDFA_ACTIONS: &str =
    "Launch Sound Movie ResetForm ImportData JavaScript SetOCGState Rendition Trans GoTo3DView";

const MAX_LOCATION: usize = 256;

pub(super) fn check_no_forbidden_actions(
    doc: &mut Document<'_>,
    catalog: &Dict,
    pages: &[Page],
) -> (bool, String) {
    let mut found: Vec<String> = Vec::new();
    let mut visited: HashSet<u32> = HashSet::new();
    let mut work = 0usize;
    let mut truncated = false;

    // Catalog /Names /JavaScript name tree
    if let Ok(names_obj) = doc.lookup(catalog, "Names")
        && let Some(names) = names_obj.as_dict()
        && let Ok(js_tree) = doc.lookup(names, "JavaScript")
        && !js_tree.is_null()
    {
        found.push("Catalog /Names /JavaScript".to_owned());
    }

    let mut stack: Vec<(String, Object)> = Vec::new();
    for key in ["OpenAction", "AA"] {
        if let Some(val) = catalog.get(key) {
            stack.push((weavon_ast::join_text!("Catalog /", key), val.clone()));
        }
    }
    if let Some(outlines) = catalog.get("Outlines") {
        stack.push(("Outlines".to_owned(), outlines.clone()));
    }
    if let Ok(acro_obj) = doc.lookup(catalog, "AcroForm")
        && let Some(acro) = acro_obj.as_dict()
        && let Some(fields) = acro.get("Fields")
    {
        stack.push(("AcroForm /Fields".to_owned(), fields.clone()));
    }
    for (idx, page) in pages.iter().enumerate() {
        if let Some(aa) = page.dict.get("AA") {
            stack.push((weavon_ast::join_text!("Page ", idx + 1, " /AA"), aa.clone()));
        }
        if let Ok(annots_obj) = doc.lookup(&page.dict, "Annots")
            && let Some(annots) = annots_obj.as_array()
        {
            if stack.len() + annots.len() > MAX_ACTION_NODES {
                truncated = true;
                break;
            }
            for (aidx, annot) in annots.iter().enumerate() {
                stack.push((
                    weavon_ast::join_text!("Page ", idx + 1, " Annot ", aidx + 1),
                    annot.clone(),
                ));
            }
        }
    }

    while let Some((loc, obj)) = stack.pop() {
        work += 1;
        if truncated || work + stack.len() > MAX_ACTION_NODES {
            truncated = true;
            break;
        }
        if let Some(id) = obj.ref_id()
            && !visited.insert(id)
        {
            continue;
        }
        let Ok(resolved) = doc.resolve(&obj) else {
            continue;
        };
        match resolved {
            Object::Dict(dict) => {
                if let Some(s) = dict.get("S").and_then(Object::as_name)
                    && PROHIBITED_PDFA_ACTIONS.split(' ').any(|a| a == s)
                {
                    list(&mut found, weavon_ast::join_text!(loc, " (/S /", s, ")"));
                }
                if dict.contains_key("JS") {
                    list(&mut found, weavon_ast::join_text!(loc, " (/JS)"));
                }
                for key in [
                    "A", "AA", "Next", "First", "Kids", "O", "C", "D", "U", "E", "X", "K", "F",
                    "V", "Fo", "Bl", "PO", "PC", "PV", "PI",
                ] {
                    if let Some(child) = dict.get(key) {
                        let loc = if loc.len() < MAX_LOCATION {
                            weavon_ast::join_text!(loc, "/", key)
                        } else {
                            loc.clone()
                        };
                        stack.push((loc, child.clone()));
                    }
                }
            }
            Object::Array(items) => {
                if work + stack.len() + items.len() > MAX_ACTION_NODES {
                    truncated = true;
                    break;
                }
                for item in items.iter() {
                    stack.push((loc.clone(), item.clone()));
                }
            }
            _ => {}
        }
    }

    if truncated {
        doc.limited = true;
        return (
            false,
            weavon_ast::join_text!(
                "Action traversal exceeded ",
                MAX_ACTION_NODES,
                "-node limit; forbidden-action audit is incomplete."
            ),
        );
    }

    if found.is_empty() {
        (true, "No prohibited PDF/A-2 actions detected.".to_owned())
    } else {
        (
            false,
            weavon_ast::join_text!("Forbidden action(s) found: ", shown(&found, ", "), "."),
        )
    }
}

/// Checks the types, the flags and the appearances of the annotations (ISO
/// 19005-2, 6.3.1 to 6.3.3).
pub(super) fn check_annotations(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    const PRINT: i64 = 1 << 2;
    /// Invisible, Hidden, NoView and ToggleNoView.
    const UNSEEN: i64 = 1 | 1 << 1 | 1 << 5 | 1 << 8;
    let mut bad: Vec<String> = Vec::new();
    for (page_idx, page) in pages.iter().enumerate() {
        let Ok(annots) = doc.lookup(&page.dict, "Annots") else {
            continue;
        };
        let annots = annots.as_array().unwrap_or_default();
        if !doc.visit(annots.len()) {
            break;
        }
        for (idx, annot) in annots.iter().enumerate() {
            let Ok(annot) = doc.resolve(annot) else {
                continue;
            };
            let Some(dict) = annot.as_dict() else {
                continue;
            };
            let mut entry = |dict: &Dict, key| doc.lookup(dict, key).unwrap_or(Object::Null);
            let subtype = entry(dict, "Subtype");
            let subtype = subtype.as_name().unwrap_or_default();
            let flags = entry(dict, "F").as_i64();
            let appearance = entry(dict, "AP");
            let shown = appearance
                .as_dict()
                .is_some_and(|ap| !entry(ap, "N").is_null());
            let rect = entry(dict, "Rect");
            let is_point = matches!(rect.as_array(), Some([x0, y0, x1, y1])
                if x0.as_f64() == x1.as_f64() && y0.as_f64() == y1.as_f64());
            let reason = if matches!(subtype, "3D" | "Sound" | "Screen" | "Movie") {
                " has a type that PDF/A-2 does not permit"
            } else if flags.map_or(subtype != "Popup", |flags| {
                flags & (PRINT | UNSEEN) != PRINT
            }) {
                " has no Print flag or is hidden"
            } else if !shown && !is_point && !matches!(subtype, "Popup" | "Link") {
                " has no appearance"
            } else {
                continue;
            };
            let place = weavon_ast::join_text!("page ", page_idx + 1, " annotation ", idx + 1);
            list(&mut bad, place + reason);
        }
    }
    if bad.is_empty() {
        return (
            true,
            "Each annotation prints and has an appearance.".to_owned(),
        );
    }
    (
        false,
        weavon_ast::join_text!("Annotation(s) not permitted: ", shown(&bad, "; "), "."),
    )
}

pub(super) fn check_mark_info(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let Ok(mi) = doc.lookup(catalog, "MarkInfo") else {
        return (false, "Catalog /MarkInfo could not be resolved.".to_owned());
    };
    let Some(dict) = mi.as_dict() else {
        return (
            false,
            "Catalog is missing /MarkInfo << /Marked true >>.".to_owned(),
        );
    };
    if matches!(doc.lookup(dict, "Marked"), Ok(Object::Bool(true))) {
        (true, "Catalog has /MarkInfo << /Marked true >>.".to_owned())
    } else {
        (
            false,
            "Catalog /MarkInfo does not set /Marked true.".to_owned(),
        )
    }
}

pub(super) fn check_viewer_preferences(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let Ok(vp) = doc.lookup(catalog, "ViewerPreferences") else {
        return (
            false,
            "Catalog /ViewerPreferences could not be resolved.".to_owned(),
        );
    };
    let Some(dict) = vp.as_dict() else {
        return (
            false,
            "Catalog is missing /ViewerPreferences << /DisplayDocTitle true >>.".to_owned(),
        );
    };
    if matches!(doc.lookup(dict, "DisplayDocTitle"), Ok(Object::Bool(true))) {
        (
            true,
            "Catalog has /ViewerPreferences << /DisplayDocTitle true >>.".to_owned(),
        )
    } else {
        (
            false,
            "Catalog /ViewerPreferences does not set /DisplayDocTitle true.".to_owned(),
        )
    }
}

pub(super) fn check_catalog_lang(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    match doc.lookup(catalog, "Lang") {
        Ok(Object::Str(bytes)) => {
            let lang = text_string(&bytes);
            if !lang.trim().is_empty() {
                (
                    true,
                    weavon_ast::join_text!("Catalog sets /Lang (", lang.trim(), ")."),
                )
            } else {
                (false, "Catalog /Lang is empty.".to_owned())
            }
        }
        _ => (false, "Catalog is missing /Lang entry.".to_owned()),
    }
}

pub(super) fn check_link_annotations(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    let mut total_links = 0usize;
    let mut bad_links: Vec<String> = Vec::new();
    for (page_idx, page) in pages.iter().enumerate() {
        let Ok(annots_obj) = doc.lookup(&page.dict, "Annots") else {
            continue;
        };
        let Some(annots) = annots_obj.as_array() else {
            continue;
        };
        if !doc.visit(annots.len()) {
            break;
        }
        for (aidx, annot) in annots.iter().enumerate() {
            let Ok(resolved) = doc.resolve(annot) else {
                continue;
            };
            let Some(dict) = resolved.as_dict() else {
                continue;
            };
            let is_link = doc
                .lookup(dict, "Subtype")
                .ok()
                .and_then(|o| o.as_name().map(str::to_owned))
                .as_deref()
                == Some("Link");
            if !is_link {
                continue;
            }
            total_links += 1;
            let has_contents = has_non_empty_pdf_string(doc, dict, "Contents");
            let has_struct_parent = matches!(doc.lookup(dict, "StructParent"), Ok(Object::Int(_)));
            if !has_contents || !has_struct_parent {
                let mut missing = Vec::new();
                if !has_contents {
                    missing.push("/Contents");
                }
                if !has_struct_parent {
                    missing.push("/StructParent");
                }
                list(
                    &mut bad_links,
                    format!(
                        "page {} link {} missing {}",
                        page_idx + 1,
                        aidx + 1,
                        missing.join(" and ")
                    ),
                );
            }
        }
    }
    if bad_links.is_empty() {
        (
            true,
            weavon_ast::join_text!(
                "All ",
                total_links,
                " /Link annotation(s) have /Contents and /StructParent."
            ),
        )
    } else {
        (
            false,
            weavon_ast::join_text!(
                "Non-compliant /Link annotation(s): ",
                shown(&bad_links, "; "),
                "."
            ),
        )
    }
}

pub(super) fn check_page_tabs(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    let mut annotated_pages = 0usize;
    let mut bad_pages: Vec<String> = Vec::new();
    for (page_idx, page) in pages.iter().enumerate() {
        let Ok(annots_obj) = doc.lookup(&page.dict, "Annots") else {
            continue;
        };
        let Some(annots) = annots_obj.as_array() else {
            continue;
        };
        if annots.is_empty() {
            continue;
        }
        annotated_pages += 1;
        let tabs_s = doc
            .lookup(&page.dict, "Tabs")
            .ok()
            .and_then(|o| o.as_name().map(str::to_owned))
            .as_deref()
            == Some("S");
        if !tabs_s {
            bad_pages.push(weavon_ast::join_text!("page ", page_idx + 1));
        }
    }
    if bad_pages.is_empty() {
        (
            true,
            weavon_ast::join_text!("All ", annotated_pages, " annotated page(s) set /Tabs /S."),
        )
    } else {
        (
            false,
            weavon_ast::join_text!(
                "Page(s) with /Annots missing required /Tabs /S: ",
                shown(&bad_pages, ", "),
                "."
            ),
        )
    }
}
