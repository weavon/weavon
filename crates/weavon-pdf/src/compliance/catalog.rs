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
    if let Some(names) = doc.entry_dict(catalog, "Names")
        && !doc.entry(&names, "JavaScript").is_null()
    {
        found.push(say!("Catalog /Names /JavaScript"));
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
    if let Some(acro) = doc.entry_dict(catalog, "AcroForm")
        && let Some(fields) = acro.get("Fields")
    {
        stack.push((say!("AcroForm /Fields"), fields.clone()));
    }
    for (idx, page) in pages.iter().enumerate() {
        if let Some(aa) = page.dict.get("AA") {
            stack.push((weavon_ast::join_text!("Page ", idx + 1, " /AA"), aa.clone()));
        }
        if let Some(annots) = doc.entry(&page.dict, "Annots").as_array() {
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
        match doc.value(&obj) {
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
            say!(
                "Action traversal exceeded {}-node limit; forbidden-action audit is incomplete.",
                MAX_ACTION_NODES
            ),
        );
    }

    if found.is_empty() {
        (true, say!("No prohibited PDF/A-2 actions detected."))
    } else {
        (
            false,
            say!("Forbidden action(s) found: {}.", shown(&found, ", ")),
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
        let annots = doc.entry(&page.dict, "Annots");
        let annots = annots.as_array().unwrap_or_default();
        if !doc.visit(annots.len()) {
            break;
        }
        for (idx, annot) in annots.iter().enumerate() {
            let (defect, is_dict) = match doc.resolve(annot) {
                Ok(Object::Null) => continue,
                Ok(Object::Dict(annot)) => {
                    let subtype = doc.entry(&annot, "Subtype");
                    let subtype = subtype.as_name().unwrap_or_default();
                    (defect(doc, &annot, subtype), true)
                }
                _ => (cold!("is not a dictionary"), false),
            };
            if !defect.is_empty() {
                let place = say!("page {} annotation {} ", page_idx + 1, idx + 1);
                list(&mut bad, place + defect);
            }
            if !is_dict {
                break 'pages;
            }
        }
    }
    if bad.is_empty() {
        return (true, say!("Each annotation satisfies the rules."));
    }
    let bad = shown(&bad, "; ");
    (false, say!("Annotation(s) not permitted: {}.", bad))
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
            return cold!("has a type that PDF/A-2 does not permit");
        }
        let flags = doc.entry(annot, "F").as_i64();
        if flags.map_or(subtype != "Popup", |flags| {
            flags & (PRINT | UNSEEN) != PRINT
        }) {
            return cold!("has no Print flag or is hidden");
        }
        if let Some(appearance) = doc.entry_dict(annot, "AP") {
            return appearance_defect(doc, annot, subtype, &appearance);
        }
        let rect = doc.entry(annot, "Rect");
        let is_point = match rect.as_array() {
            Some([x0, y0, x1, y1, rest @ ..]) if doc.visit(rest.len()) => {
                let mut number = |value: &Object| doc.value(value).as_f64();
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
            cold!("has no appearance")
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
        return cold!("has an /AP entry that is not only /N");
    }
    let normal = doc.entry(appearance, "N");
    if subtype == "Widget" && is_button(doc, annot) {
        let Object::Dict(states) = &normal else {
            return cold!(
                "is a button and has an /N appearance that is not a dictionary of states"
            );
        };
        if doc.visit(states.len()) && states.values().any(|state| is_stream(&doc.value(state))) {
            ""
        } else {
            cold!("is a button and has no state with an appearance")
        }
    } else if is_stream(&normal) {
        ""
    } else {
        cold!("has an /N appearance that is not a stream")
    }
}

fn is_stream(object: &Object) -> bool {
    matches!(object, Object::Stream(_))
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
        return (false, say!("Catalog /MarkInfo could not be resolved."));
    };
    let Some(dict) = mi.as_dict() else {
        return (
            false,
            "Catalog is missing /MarkInfo << /Marked true >>.".to_owned(),
        );
    };
    if doc.is_true(dict, "Suspects") {
        (false, say!("Catalog /MarkInfo sets /Suspects true."))
    } else if doc.is_true(dict, "Marked") {
        (true, "Catalog has /MarkInfo << /Marked true >>.".to_owned())
    } else {
        (false, say!("Catalog /MarkInfo does not set /Marked true."))
    }
}

/// Checks the mark of a tagged file (ISO 19005-2, 6.7.2.2). The rule permits
/// `/Suspects`.
pub(super) fn check_archive_mark_info(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let mark_info = doc.entry_dict(catalog, "MarkInfo").unwrap_or_default();
    if doc.is_true(&mark_info, "Marked") {
        (true, "Catalog has /MarkInfo << /Marked true >>.".to_owned())
    } else {
        (false, say!("Catalog /MarkInfo does not set /Marked true."))
    }
}

pub(super) fn check_viewer_preferences(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    let Ok(vp) = doc.lookup(catalog, "ViewerPreferences") else {
        return (
            false,
            say!("Catalog /ViewerPreferences could not be resolved."),
        );
    };
    let Some(dict) = vp.as_dict() else {
        return (
            false,
            "Catalog is missing /ViewerPreferences << /DisplayDocTitle true >>.".to_owned(),
        );
    };
    if doc.is_true(dict, "DisplayDocTitle") {
        (
            true,
            "Catalog has /ViewerPreferences << /DisplayDocTitle true >>.".to_owned(),
        )
    } else {
        (
            false,
            say!("Catalog /ViewerPreferences does not set /DisplayDocTitle true."),
        )
    }
}

/// Returns `true` when `tag` has the syntax of RFC 3066.
pub(crate) fn is_language(tag: &str) -> bool {
    let is_part = |part: &str| {
        (1..=8).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
    };
    let first = tag.split('-').next().unwrap_or_default();
    tag.split('-').all(is_part) && first.bytes().all(|byte| byte.is_ascii_alphabetic())
}

pub(super) fn check_catalog_lang(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    match doc.entry(catalog, "Lang") {
        Object::Str(bytes) => {
            let lang = text_string(&bytes);
            if is_language(&lang) {
                (true, say!("Catalog sets /Lang ({}).", lang))
            } else {
                (false, say!("Catalog /Lang is not a language tag."))
            }
        }
        _ => (false, say!("Catalog is missing /Lang entry.")),
    }
}

/// Checks the optional default language of the file (ISO 19005-2, 6.7.4).
pub(super) fn check_archive_lang(doc: &mut Document<'_>, catalog: &Dict) -> (bool, String) {
    if Rulebook::PdfA2a.has_wrong_language(doc, catalog) {
        (false, say!("Catalog /Lang is not a language tag."))
    } else {
        (
            true,
            say!("Catalog /Lang is a language tag, or the language is unknown."),
        )
    }
}

/// Checks that each visible annotation has a structure tag (ISO 14289-1,
/// 7.18), and that each link has a description.
pub(super) fn check_tagged_annotations(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    check_each_annotation(doc, pages, |doc, annot, subtype| {
        let is_hidden = doc.entry(annot, "F").as_i64().unwrap_or(0) & HIDDEN != 0;
        if is_hidden || subtype == "PrinterMark" {
            ""
        } else if !matches!(doc.entry(annot, "StructParent"), Object::Int(_)) {
            cold!("has no /StructParent")
        } else if subtype == "Link" && !has_non_empty_pdf_string(doc, annot, "Contents") {
            cold!("has no /Contents")
        } else {
            ""
        }
    })
}

pub(super) fn check_page_tabs(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    let mut annotated_pages = 0usize;
    let mut bad_pages: Vec<String> = Vec::new();
    for (page_idx, page) in pages.iter().enumerate() {
        let annots = doc.entry(&page.dict, "Annots");
        if annots.as_array().is_none_or(<[Object]>::is_empty) {
            continue;
        }
        annotated_pages += 1;
        if !doc.has_name(&page.dict, "Tabs", "S") {
            bad_pages.push(weavon_ast::join_text!("page ", page_idx + 1));
        }
    }
    if bad_pages.is_empty() {
        (
            true,
            say!("All {} annotated page(s) set /Tabs /S.", annotated_pages),
        )
    } else {
        (
            false,
            say!(
                "Page(s) with /Annots missing required /Tabs /S: {}.",
                shown(&bad_pages, ", ")
            ),
        )
    }
}
