use super::structure::Rulebook;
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

const INVISIBLE: i64 = 1;
const HIDDEN: i64 = 1 << 1;
const PRINT: i64 = 1 << 2;
const NO_VIEW: i64 = 1 << 5;
const TOGGLE_NO_VIEW: i64 = 1 << 8;
const UNSEEN: i64 = INVISIBLE | HIDDEN | NO_VIEW | TOGGLE_NO_VIEW;

fn check_each_annotation(
    doc: &mut Document<'_>,
    pages: &[Page],
    defect: fn(&mut Document<'_>, &Dict, &str) -> &'static str,
) -> (bool, String) {
    let mut bad: Vec<String> = Vec::new();
    'pages: for (page_idx, page) in pages.iter().enumerate() {
        let Ok(annots) = doc.lookup(&page.dict, "Annots") else {
            continue;
        };
        let annots = annots.as_array().unwrap_or_default();
        if !doc.visit(annots.len()) {
            break;
        }
        for (idx, annot) in annots.iter().enumerate() {
            let (defect, is_dict) = match doc.resolve(annot) {
                Ok(Object::Null) => continue,
                Ok(Object::Dict(annot)) => {
                    let subtype = doc.lookup(&annot, "Subtype").unwrap_or(Object::Null);
                    let subtype = subtype.as_name().unwrap_or_default();
                    (defect(doc, &annot, subtype), true)
                }
                _ => ("is not a dictionary", false),
            };
            if !defect.is_empty() {
                let place =
                    weavon_ast::join_text!("page ", page_idx + 1, " annotation ", idx + 1, " ");
                list(&mut bad, place + defect);
            }
            if !is_dict {
                break 'pages;
            }
        }
    }
    if bad.is_empty() {
        return (true, "Each annotation satisfies the rules.".to_owned());
    }
    let bad = shown(&bad, "; ");
    (
        false,
        weavon_ast::join_text!("Annotation(s) not permitted: ", bad, "."),
    )
}

/// The annotation types that PDF/A-2 permits (ISO 19005-2, 6.3.1).
const ANNOTATION_TYPES: &str = "Text Link FreeText Line Square Circle Polygon PolyLine Highlight \
    Underline Squiggly StrikeOut Stamp Caret Ink Popup FileAttachment Widget PrinterMark TrapNet \
    Watermark Redact";

/// Checks the types, the flags and the appearances of the annotations (ISO
/// 19005-2, 6.3.1 to 6.3.3).
pub(super) fn check_annotations(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    check_each_annotation(doc, pages, |doc, annot, subtype| {
        if !ANNOTATION_TYPES.split(' ').any(|known| known == subtype) {
            return "has a type that PDF/A-2 does not permit";
        }
        let flags = doc.lookup(annot, "F").unwrap_or(Object::Null).as_i64();
        if flags.map_or(subtype != "Popup", |flags| {
            flags & (PRINT | UNSEEN) != PRINT
        }) {
            return "has no Print flag or is hidden";
        }
        let appearance = doc.lookup(annot, "AP").unwrap_or(Object::Null);
        if let Some(appearance) = appearance.as_dict() {
            return appearance_defect(doc, annot, subtype, appearance);
        }
        let rect = doc.lookup(annot, "Rect").unwrap_or(Object::Null);
        let is_point = match rect.as_array() {
            Some([x0, y0, x1, y1, rest @ ..]) if doc.visit(rest.len()) => {
                let mut number = |value: &Object| doc.resolve(value).ok()?.as_f64();
                let mut is_same = |a, b| number(a).is_some_and(|a| number(b) == Some(a));
                is_same(x0, x1)
                    && is_same(y0, y1)
                    && rest.iter().all(|value| number(value).is_some())
            }
            _ => false,
        };
        if is_point || matches!(subtype, "Popup" | "Link") {
            ""
        } else {
            "has no appearance"
        }
    })
}

fn appearance_defect(
    doc: &mut Document<'_>,
    annot: &Dict,
    subtype: &str,
    appearance: &Dict,
) -> &'static str {
    let mut entries = appearance.iter().filter(|(_, value)| !value.is_null());
    let is_only_normal =
        entries.next().is_some_and(|(key, _)| key == "N") && entries.next().is_none();
    if !is_only_normal {
        return "has an /AP entry that is not only /N";
    }
    let normal = doc.lookup(appearance, "N").unwrap_or(Object::Null);
    if subtype == "Widget" && is_button(doc, annot) {
        let Object::Dict(states) = &normal else {
            return "is a button and has an /N appearance that is not a dictionary of states";
        };
        if doc.visit(states.len()) && states.values().any(|state| is_stream(doc.resolve(state))) {
            ""
        } else {
            "is a button and has no state with an appearance"
        }
    } else if is_stream(Ok(normal)) {
        ""
    } else {
        "has an /N appearance that is not a stream"
    }
}

fn is_stream(object: crate::PdfResult<Object>) -> bool {
    matches!(object, Ok(Object::Stream(_)))
}

/// A field inherits its type (ISO 32000-1, 12.7.3.1).
fn is_button(doc: &mut Document<'_>, widget: &Dict) -> bool {
    let mut parent: Option<Rc<Dict>> = None;
    loop {
        let field = parent.as_deref().unwrap_or(widget);
        match doc.lookup(field, "FT") {
            Ok(Object::Null) => {}
            kind => return kind.is_ok_and(|kind| kind.as_name() == Some("Btn")),
        }
        parent = match doc.lookup(field, "Parent") {
            Ok(Object::Dict(next)) if doc.visit(1) => Some(next),
            _ => return false,
        };
    }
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
    if matches!(doc.lookup(dict, "Suspects"), Ok(Object::Bool(true))) {
        (false, "Catalog /MarkInfo sets /Suspects true.".to_owned())
    } else if matches!(doc.lookup(dict, "Marked"), Ok(Object::Bool(true))) {
        (true, "Catalog has /MarkInfo << /Marked true >>.".to_owned())
    } else {
        (
            false,
            "Catalog /MarkInfo does not set /Marked true.".to_owned(),
        )
    }
}

/// Checks the mark of a tagged file (ISO 19005-2, 6.7.2.2). The rule permits
/// `/Suspects`.
pub(super) fn check_archive_mark_info(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let mark_info = doc.lookup_dict(catalog, "MarkInfo").unwrap_or_default();
    if matches!(doc.lookup(&mark_info, "Marked"), Ok(Object::Bool(true))) {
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

/// Returns `true` when `tag` has the syntax of RFC 3066.
pub(super) fn is_language(tag: &str) -> bool {
    let is_part = |part: &str| {
        (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    let first = tag.split('-').next().unwrap_or_default();
    tag.split('-').all(is_part) && first.bytes().all(|byte| byte.is_ascii_alphabetic())
}

pub(super) fn check_catalog_lang(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    match doc.lookup(catalog, "Lang") {
        Ok(Object::Str(bytes)) => {
            let lang = text_string(&bytes);
            if is_language(&lang) {
                (
                    true,
                    weavon_ast::join_text!("Catalog sets /Lang (", lang, ")."),
                )
            } else {
                (false, "Catalog /Lang is not a language tag.".to_owned())
            }
        }
        _ => (false, "Catalog is missing /Lang entry.".to_owned()),
    }
}

/// Checks the optional default language of the file (ISO 19005-2, 6.7.4).
pub(super) fn check_archive_lang(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    if Rulebook::PdfA2a.has_wrong_language(doc, catalog) {
        (false, "Catalog /Lang is not a language tag.".to_owned())
    } else {
        (
            true,
            "Catalog /Lang is a language tag, or the language is unknown.".to_owned(),
        )
    }
}

/// Checks that each visible annotation has a structure tag (ISO 14289-1,
/// 7.18), and that each link has a description.
pub(super) fn check_tagged_annotations(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    check_each_annotation(doc, pages, |doc, annot, subtype| {
        let flags = doc.lookup(annot, "F").unwrap_or(Object::Null);
        let is_hidden = flags.as_i64().unwrap_or(0) & HIDDEN != 0;
        if is_hidden || subtype == "PrinterMark" {
            ""
        } else if !matches!(doc.lookup(annot, "StructParent"), Ok(Object::Int(_))) {
            "has no /StructParent"
        } else if subtype == "Link" && !has_non_empty_pdf_string(doc, annot, "Contents") {
            "has no /Contents"
        } else {
            ""
        }
    })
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
