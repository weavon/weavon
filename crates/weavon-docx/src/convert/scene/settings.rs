use super::*;
pub(super) fn field_kind(instruction: &str) -> FieldKind {
    let Some(field) = weavon_office_layout_rules::fields::Instruction::parse(instruction) else {
        return FieldKind::Other;
    };
    weavon_ast::match_name! { field.name.as_str(),
        "PAGE" => FieldKind::Page,
        "NUMPAGES" => FieldKind::NumPages,
        "SECTIONPAGES" => FieldKind::SectionPages,
        "TOC" => FieldKind::Toc,
        "REF" | "PAGEREF" | "NOTEREF" => FieldKind::Ref,
        "HYPERLINK" => FieldKind::Hyperlink,
        _ => FieldKind::Other,
    }
}

/// The version of Word whose layout rules the file has. A file that does not
/// say it has the rules of Word 2007.
pub(super) fn compatibility_mode(settings: Option<&CompactDoc>) -> u32 {
    let mode = settings.and_then(|doc| {
        let ns = DocxNs::from_doc(doc);
        let compat = ns.w_child(doc.root(), "compat")?;
        let settings = ns.w_children(compat, "compatSetting");
        let mode = settings
            .filter(|setting| ns.w_attr(*setting, "name") == Some("compatibilityMode"))
            .find_map(|setting| ns.w_attr_val(setting));
        mode?.trim().parse().ok()
    });
    mode.unwrap_or(12)
}

pub(super) fn doc_settings(
    settings: Option<&CompactDoc>,
    track_changes: TrackChanges,
) -> DocSettings {
    let mut out = DocSettings::default();
    out.track_changes = match track_changes {
        TrackChanges::AcceptChanges => SourceChanges::Accept,
        TrackChanges::RejectChanges => SourceChanges::Reject,
        TrackChanges::AllChanges => SourceChanges::All,
    };
    out.compatibility_mode = Some(compatibility_mode(settings));
    out.default_tab = Length::twips(720);
    let Some(doc) = settings else {
        return out;
    };
    let ns = DocxNs::from_doc(doc);
    let root = doc.root();
    let flag = |name: &str| ns.w_child(root, name).is_some_and(|el| on(&ns, el));
    if let Some(compat) = ns.w_child(root, "compat") {
        let has = |name: &str| ns.w_child(compat, name).is_some_and(|el| on(&ns, el));
        out.no_leading = has("noLeading");
        out.no_html_spacing = has("doNotUseHTMLParagraphAutoSpacing");
    }
    out.even_and_odd_headers = flag("evenAndOddHeaders");
    out.mirror_margins = flag("mirrorMargins");
    let tab = ns
        .w_child(root, "defaultTabStop")
        .and_then(|el| el.attr_w(ns.w_uri, "val"))
        .and_then(twips)
        .and_then(|n| u32::try_from(n).ok());
    if let Some(tab) = tab {
        out.default_tab = Length::twips(tab);
    }
    out
}
