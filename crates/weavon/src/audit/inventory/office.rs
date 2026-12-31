//! Independent ZIP/OPC source inventory for DOCX, PPTX, XLSX, ODT, and EPUB.

use std::collections::HashSet;

use weavon_core::{Context, Result};

use super::super::SourceInput;
#[cfg(feature = "format-office")]
use super::super::xml_ns::{Check, NsKind, XmlEvent, decode_xml_text, walk_xml};
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::super::{
    InventoryItem, InventoryState, LossCategory, LossEvent, LossOrigin, LossSeverity,
};
use super::InspectCtx;
#[cfg(feature = "format-office")]
use super::preview;
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::{extract_xml_visible_text, strip_markup_and_decode};

#[cfg(any(feature = "format-office", feature = "format-html"))]
pub(super) fn extract_zip_output_text(
    bytes: &[u8],
    entries: &mut HashSet<String>,
    context: &Context,
) -> Result<String> {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let Ok(mut archive) = Archive::open(bytes, ArchiveLimits::from_limits(&context.limits)) else {
        return Ok(String::new());
    };
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for name in &names {
        entries.insert(name.clone());
    }
    let check = || context.check_deadline();
    let mut out = String::new();
    for name in &names {
        let lower = name.to_ascii_lowercase();
        let readable = lower.ends_with(".xml")
            || lower.ends_with(".xhtml")
            || lower.ends_with(".html")
            || lower.ends_with(".htm");
        if !readable || lower.ends_with(".rels") || lower == "[content_types].xml" {
            continue;
        }
        let Ok(Some(part_bytes)) = archive.read(name) else {
            continue;
        };
        let xml = String::from_utf8_lossy(&part_bytes);
        extract_xml_visible_text(&xml, &check, &mut out)?;
        out.push(' ');
    }
    Ok(out)
}

#[cfg(not(any(feature = "format-office", feature = "format-html")))]
pub(super) fn extract_zip_output_text(
    _bytes: &[u8],
    _entries: &mut HashSet<String>,
    _context: &Context,
) -> Result<String> {
    Ok(String::new())
}

#[cfg(feature = "format-office")]
struct DocxParts {
    main_part: String,
    headers: HashSet<String>,
    footers: HashSet<String>,
    comments: String,
    footnotes: String,
    endnotes: String,
}

#[cfg(feature = "format-office")]
fn resolve_docx_parts(
    archive: &mut weavon_archive::zip::Archive<'_>,
    check: Check<'_>,
) -> Result<DocxParts> {
    let mut parts = DocxParts {
        main_part: "word/document.xml".to_owned(),
        headers: HashSet::new(),
        footers: HashSet::new(),
        comments: "word/comments.xml".to_owned(),
        footnotes: "word/footnotes.xml".to_owned(),
        endnotes: "word/endnotes.xml".to_owned(),
    };
    if let Ok(Some(root_rels)) = archive.read("_rels/.rels") {
        let xml = String::from_utf8_lossy(&root_rels);
        walk_xml(&xml, check, &mut |event| {
            let XmlEvent::Start(tag, _) = event else {
                return;
            };
            if tag.local == "Relationship"
                && !tag
                    .attr_unqualified("TargetMode")
                    .is_some_and(|m| m.eq_ignore_ascii_case("External"))
                && tag
                    .attr_unqualified("Type")
                    .is_some_and(|t| t.ends_with("/officeDocument"))
                && let Some(target) = tag.attr_unqualified("Target")
            {
                parts.main_part = target.trim_start_matches('/').to_owned();
            }
        })?;
    }
    let main_rels = rels_path_for(&parts.main_part);
    if let Ok(Some(doc_rels)) = archive.read(&main_rels) {
        let xml = String::from_utf8_lossy(&doc_rels);
        let base_dir = parts.main_part.rsplit_once('/').map_or("", |(d, _)| d);
        walk_xml(&xml, check, &mut |event| {
            let XmlEvent::Start(tag, _) = event else {
                return;
            };
            if tag.local != "Relationship"
                || tag
                    .attr_unqualified("TargetMode")
                    .is_some_and(|m| m.eq_ignore_ascii_case("External"))
            {
                return;
            }
            let (Some(ty), Some(target)) =
                (tag.attr_unqualified("Type"), tag.attr_unqualified("Target"))
            else {
                return;
            };
            let resolved = resolve_rel_path(base_dir, target);
            if ty.ends_with("/header") {
                parts.headers.insert(resolved);
            } else if ty.ends_with("/footer") {
                parts.footers.insert(resolved);
            } else if ty.ends_with("/comments") {
                parts.comments = resolved;
            } else if ty.ends_with("/footnotes") {
                parts.footnotes = resolved;
            } else if ty.ends_with("/endnotes") {
                parts.endnotes = resolved;
            }
        })?;
    }
    Ok(parts)
}

#[cfg(feature = "format-office")]
pub(super) fn inspect_docx(source: &SourceInput<'_>, ctx: &mut InspectCtx<'_>) -> Result<()> {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let Ok(mut archive) = Archive::open(
        source.bytes,
        ArchiveLimits::from_limits(&ctx.context.limits),
    ) else {
        return Ok(());
    };
    let check = || ctx.context.check_deadline();
    let mut names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    names.sort();

    let parts = resolve_docx_parts(&mut archive, &check)?;
    let mut accounted: HashSet<String> = HashSet::new();

    inspect_docx_body(&mut archive, &parts.main_part, &mut accounted, &check, ctx)?;
    inspect_docx_headers_footers(&mut archive, &names, &parts, &mut accounted, &check, ctx)?;
    inspect_docx_comments(
        &mut archive,
        &names,
        &parts.comments,
        &mut accounted,
        &check,
        ctx,
    )?;
    inspect_docx_notes(&mut archive, &names, &parts, &mut accounted, &check, ctx)?;
    inspect_docx_remaining(&mut archive, &names, &mut accounted, &check, ctx)?;
    Ok(())
}

#[cfg(feature = "format-office")]
fn inspect_docx_body(
    archive: &mut weavon_archive::zip::Archive<'_>,
    main_part: &str,
    accounted: &mut HashSet<String>,
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    accounted.insert(main_part.to_owned());
    let Ok(Some(doc_bytes)) = archive.read(main_part) else {
        return Ok(());
    };
    let xml = String::from_utf8_lossy(&doc_bytes);
    let body_text =
        extract_word_text_filtered(&xml, Some(ctx.reader_options.track_changes), check)?;
    let mut tracked_changes = 0usize;
    walk_xml(&xml, check, &mut |event| {
        if let XmlEvent::Start(tag, _) = event
            && tag.ns == NsKind::Word
            && matches!(tag.local, "ins" | "del" | "moveFrom" | "moveTo")
        {
            tracked_changes += 1;
        }
    })?;
    let body_kept =
        ctx.replayed || body_text.trim().is_empty() || ctx.view.contains_source_text(&body_text);
    if body_kept {
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: Some(main_part.to_owned()),
            state: InventoryState::Kept,
            count: 1,
            detail: "document body text verified in written output".to_owned(),
        });
    } else {
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: Some(main_part.to_owned()),
            state: InventoryState::Lost,
            count: 1,
            detail: format!(
                "body text absent from written output: {}",
                preview(&body_text)
            ),
        });
        ctx.extra_events.push(
            LossEvent::new(
                "source-body-lost",
                LossSeverity::Dropped,
                LossCategory::Element,
                LossOrigin::Reader,
                format!("body text from {main_part} was not found in the written output"),
            )
            .with_subject(main_part.to_owned()),
        );
    }
    if tracked_changes > 0 {
        let kept = ctx.replayed
            || ctx.reader_options.track_changes == weavon_core::TrackChanges::AllChanges;
        ctx.items.push(InventoryItem {
            kind: "tracked-changes".to_owned(),
            source: Some(main_part.to_owned()),
            state: if kept {
                InventoryState::Kept
            } else {
                InventoryState::Lost
            },
            count: u32::try_from(tracked_changes).unwrap_or(u32::MAX),
            detail: if kept {
                "tracked changes preserved".to_owned()
            } else {
                "tracked changes stripped without --track-changes=all".to_owned()
            },
        });
    }
    Ok(())
}

#[cfg(feature = "format-office")]
fn inspect_docx_headers_footers(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    parts: &DocxParts,
    accounted: &mut HashSet<String>,
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    for name in names {
        let is_header = parts.headers.contains(name)
            || (name.starts_with("word/header") && name.ends_with(".xml"));
        let is_footer = parts.footers.contains(name)
            || (name.starts_with("word/footer") && name.ends_with(".xml"));
        if !is_header && !is_footer {
            continue;
        }
        accounted.insert(name.clone());
        let kind = if is_header { "header" } else { "footer" };
        let Ok(Some(part_bytes)) = archive.read(name) else {
            continue;
        };
        let xml = String::from_utf8_lossy(&part_bytes);
        let text = extract_word_text(&xml, check)?;
        let has_media = xml_has_drawing_or_blip(&xml, check)?;
        if text.trim().is_empty() && !has_media {
            continue;
        }
        let preserved = (ctx.replayed && ctx.view.has_zip_entry(name))
            || (!text.trim().is_empty() && ctx.view.contains_source_text(&text));
        if preserved {
            ctx.items.push(InventoryItem {
                kind: kind.to_owned(),
                source: Some(name.clone()),
                state: InventoryState::Kept,
                count: 1,
                detail: format!("{kind} content verified in written output"),
            });
        } else if !text.trim().is_empty() {
            let excerpt = preview(&text);
            ctx.items.push(InventoryItem {
                kind: kind.to_owned(),
                source: Some(name.clone()),
                state: InventoryState::Lost,
                count: 1,
                detail: format!("{kind} text absent from written output: {excerpt}"),
            });
            let code = if is_header {
                "office-header-lost"
            } else {
                "office-footer-lost"
            };
            ctx.extra_events.push(
                LossEvent::new(
                    code,
                    LossSeverity::Dropped,
                    LossCategory::Element,
                    LossOrigin::Reader,
                    format!("{kind} in {name} is absent from the written output ({excerpt})"),
                )
                .with_subject(name.clone()),
            );
        } else {
            ctx.items.push(InventoryItem {
                kind: kind.to_owned(),
                source: Some(name.clone()),
                state: InventoryState::NotChecked,
                count: 1,
                detail: format!(
                    "{kind} graphics in {name} were not verified in the written output"
                ),
            });
        }
    }
    Ok(())
}

#[cfg(feature = "format-office")]
fn inspect_docx_comments(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    comments_part: &str,
    accounted: &mut HashSet<String>,
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    if !names.iter().any(|n| n == comments_part) {
        return Ok(());
    }
    accounted.insert(comments_part.to_owned());
    let Ok(Some(part_bytes)) = archive.read(comments_part) else {
        return Ok(());
    };
    let xml = String::from_utf8_lossy(&part_bytes);
    let mut count = 0usize;
    walk_xml(&xml, check, &mut |event| {
        if let XmlEvent::Start(tag, _) = event
            && tag.ns == NsKind::Word
            && tag.local == "comment"
        {
            count += 1;
        }
    })?;
    if count == 0 {
        return Ok(());
    }
    let comment_text = extract_word_text(&xml, check)?;
    let kept = (ctx.replayed && ctx.view.has_zip_entry(comments_part))
        || (ctx.reader_options.track_changes == weavon_core::TrackChanges::AllChanges
            && (comment_text.trim().is_empty() || ctx.view.contains_source_text(&comment_text)));
    ctx.items.push(InventoryItem {
        kind: "comments".to_owned(),
        source: Some(comments_part.to_owned()),
        state: if kept {
            InventoryState::Kept
        } else {
            InventoryState::Lost
        },
        count: u32::try_from(count).unwrap_or(u32::MAX),
        detail: if kept {
            "comments verified in written output".to_owned()
        } else {
            format!("{count} comment(s) in {comments_part} are absent from the written output")
        },
    });
    let already_reported = ctx
        .existing_events
        .iter()
        .any(|e| e.code == "office-comment-dropped");
    if !kept && !already_reported {
        ctx.extra_events.push(
            LossEvent::new(
                "office-comment-dropped",
                LossSeverity::Dropped,
                LossCategory::Comment,
                LossOrigin::Reader,
                format!("{count} comment(s) in {comments_part} are absent from the written output"),
            )
            .with_subject(comments_part.to_owned())
            .with_count(u32::try_from(count).unwrap_or(u32::MAX)),
        );
    }
    Ok(())
}

#[cfg(feature = "format-office")]
fn inspect_docx_notes(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    parts: &DocxParts,
    accounted: &mut HashSet<String>,
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    for (part_name, elem_local, kind_name) in [
        (parts.footnotes.as_str(), "footnote", "footnotes"),
        (parts.endnotes.as_str(), "endnote", "endnotes"),
    ] {
        if !names.iter().any(|n| n == part_name) {
            continue;
        }
        accounted.insert(part_name.to_owned());
        let Ok(Some(part_bytes)) = archive.read(part_name) else {
            continue;
        };
        let xml = String::from_utf8_lossy(&part_bytes);
        let (count, note_text) = extract_docx_notes(&xml, elem_local, check)?;
        if count == 0 {
            continue;
        }
        let note_flattened = ctx
            .existing_events
            .iter()
            .any(|e| e.code == "note-flattened");
        let kept = (ctx.replayed && ctx.view.has_zip_entry(part_name))
            || note_text.trim().is_empty()
            || ctx.view.contains_source_text(&note_text);
        let state = if !kept {
            InventoryState::Lost
        } else if note_flattened {
            InventoryState::Changed
        } else {
            InventoryState::Kept
        };
        ctx.items.push(InventoryItem {
            kind: kind_name.to_owned(),
            source: Some(part_name.to_owned()),
            state,
            count: u32::try_from(count).unwrap_or(u32::MAX),
            detail: match state {
                InventoryState::Kept => format!("{count} {kind_name} verified in written output"),
                InventoryState::Changed => {
                    format!("{count} {kind_name} flattened in written output")
                }
                _ => format!("{kind_name} in {part_name} absent from written output"),
            },
        });
        if state == InventoryState::Lost {
            ctx.extra_events.push(
                LossEvent::new(
                    "office-note-lost",
                    LossSeverity::Dropped,
                    LossCategory::Note,
                    LossOrigin::Reader,
                    format!("{kind_name} in {part_name} are absent from the written output"),
                )
                .with_subject(part_name.to_owned())
                .with_count(u32::try_from(count).unwrap_or(u32::MAX)),
            );
        }
    }
    Ok(())
}

#[cfg(feature = "format-office")]
fn inspect_docx_remaining(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    accounted: &mut HashSet<String>,
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    let media_count = names
        .iter()
        .filter(|n| n.starts_with("word/media/"))
        .count();
    if media_count > 0 {
        for n in names.iter().filter(|n| n.starts_with("word/media/")) {
            accounted.insert(n.clone());
        }
        let media_dropped = ctx
            .existing_events
            .iter()
            .any(|e| matches!(e.code.as_str(), "image-dropped" | "media-missing"));
        ctx.items.push(InventoryItem {
            kind: "media".to_owned(),
            source: Some("word/media".to_owned()),
            state: if media_dropped && !ctx.replayed {
                InventoryState::Lost
            } else {
                InventoryState::Kept
            },
            count: u32::try_from(media_count).unwrap_or(u32::MAX),
            detail: if media_dropped && !ctx.replayed {
                "embedded media dropped by target format".to_owned()
            } else {
                "embedded media accounted for".to_owned()
            },
        });
    }

    if names.iter().any(|n| n == "docProps/custom.xml") {
        accounted.insert("docProps/custom.xml".to_owned());
        if let Ok(Some(part_bytes)) = archive.read("docProps/custom.xml") {
            let xml = String::from_utf8_lossy(&part_bytes);
            let mut props = 0usize;
            walk_xml(&xml, check, &mut |event| {
                if let XmlEvent::Start(tag, _) = event
                    && tag.local == "property"
                {
                    props += 1;
                }
            })?;
            if props > 0 {
                let state = if ctx.replayed && ctx.view.has_zip_entry("docProps/custom.xml") {
                    InventoryState::Kept
                } else {
                    InventoryState::NotChecked
                };
                ctx.items.push(InventoryItem {
                    kind: "custom-properties".to_owned(),
                    source: Some("docProps/custom.xml".to_owned()),
                    state,
                    count: u32::try_from(props).unwrap_or(u32::MAX),
                    detail: if state == InventoryState::Kept {
                        "custom properties preserved in replayed package".to_owned()
                    } else {
                        "custom document properties were not verified in the written output"
                            .to_owned()
                    },
                });
            }
        }
    }

    for name in names {
        if accounted.contains(name) || is_docx_plumbing_part(name) {
            continue;
        }
        let preserved = ctx.replayed && ctx.view.has_zip_entry(name);
        ctx.items.push(InventoryItem {
            kind: "opc-part".to_owned(),
            source: Some(name.clone()),
            state: if preserved {
                InventoryState::Kept
            } else {
                InventoryState::NotChecked
            },
            count: 1,
            detail: if preserved {
                "package part preserved in replayed output".to_owned()
            } else {
                format!("package part {name} was not verified in the written output")
            },
        });
    }
    Ok(())
}

#[cfg(not(feature = "format-office"))]
pub(super) fn inspect_docx(_: &SourceInput<'_>, _: &mut InspectCtx<'_>) -> Result<()> {
    Ok(())
}

#[cfg(feature = "format-office")]
fn extract_word_text_filtered(
    xml: &str,
    track_changes: Option<weavon_core::TrackChanges>,
    check: Check<'_>,
) -> Result<String> {
    let mut out = String::new();
    walk_xml(xml, check, &mut |event| match event {
        XmlEvent::Start(tag, _) => {
            if tag.ns == NsKind::Word && matches!(tag.local, "p" | "br" | "cr" | "tab" | "tc") {
                out.push(' ');
            }
        }
        XmlEvent::Text(ancestors, text) => {
            let Some(&(ns, local)) = ancestors.last() else {
                return;
            };
            if let Some(mode) = track_changes {
                match mode {
                    weavon_core::TrackChanges::AcceptChanges => {
                        if ancestors
                            .iter()
                            .any(|&(ans, alocal)| ans == NsKind::Word && alocal == "del")
                        {
                            return;
                        }
                    }
                    weavon_core::TrackChanges::RejectChanges => {
                        if ancestors
                            .iter()
                            .any(|&(ans, alocal)| ans == NsKind::Word && alocal == "ins")
                        {
                            return;
                        }
                    }
                    weavon_core::TrackChanges::AllChanges => {}
                }
            }
            if (ns == NsKind::Word && matches!(local, "t" | "delText"))
                || (ns == NsKind::Math && local == "t")
                || (ns == NsKind::Drawing && local == "t")
            {
                decode_xml_text(text, &mut out);
            }
        }
    })?;
    Ok(out)
}

#[cfg(feature = "format-office")]
fn extract_word_text(xml: &str, check: Check<'_>) -> Result<String> {
    extract_word_text_filtered(xml, None, check)
}

#[cfg(feature = "format-office")]
fn is_docx_plumbing_part(name: &str) -> bool {
    name.ends_with('/')
        || name == "[Content_Types].xml"
        || name == "_rels/.rels"
        || name.ends_with(".rels")
        || name == "word/styles.xml"
        || name == "word/stylesWithEffects.xml"
        || name == "word/numbering.xml"
        || name == "word/settings.xml"
        || name == "word/webSettings.xml"
        || name == "word/fontTable.xml"
        || name.starts_with("word/theme/")
        || name == "docProps/core.xml"
        || name == "docProps/app.xml"
        || name.starts_with("docProps/thumbnail.")
}

#[cfg(feature = "format-office")]
fn xml_has_drawing_or_blip(xml: &str, check: Check<'_>) -> Result<bool> {
    let mut found = false;
    walk_xml(xml, check, &mut |event| {
        if let XmlEvent::Start(tag, _) = event
            && ((tag.ns == NsKind::Word && tag.local == "drawing")
                || (tag.ns == NsKind::Drawing && tag.local == "blip")
                || (tag.ns == NsKind::Vml && tag.local == "imagedata"))
        {
            found = true;
        }
    })?;
    Ok(found)
}

#[cfg(feature = "format-office")]
fn extract_docx_notes(xml: &str, elem_local: &str, check: Check<'_>) -> Result<(usize, String)> {
    let mut count = 0usize;
    let mut text_out = String::new();
    let mut skip_note_depth = 0usize;
    walk_xml(xml, check, &mut |event| match event {
        XmlEvent::Start(tag, ancestors) => {
            let in_note = ancestors
                .iter()
                .any(|&(ns, local)| ns == NsKind::Word && local == elem_local);
            if !in_note {
                skip_note_depth = 0;
            }
            if tag.ns == NsKind::Word && tag.local == elem_local {
                let is_sep = matches!(
                    tag.attr_or_unqualified(NsKind::Word, "type"),
                    Some("separator" | "continuationSeparator" | "continuationNotice")
                );
                if is_sep {
                    skip_note_depth = ancestors.len() + 1;
                } else {
                    count += 1;
                    skip_note_depth = 0;
                }
            } else if tag.ns == NsKind::Word && matches!(tag.local, "p" | "br" | "tab") {
                text_out.push(' ');
            }
        }
        XmlEvent::Text(ancestors, text) => {
            if skip_note_depth > 0 && ancestors.len() >= skip_note_depth {
                return;
            }
            let in_note = ancestors
                .iter()
                .any(|&(ns, local)| ns == NsKind::Word && local == elem_local);
            if !in_note {
                return;
            }
            if let Some(&(ns, local)) = ancestors.last()
                && ((ns == NsKind::Word && local == "t") || (ns == NsKind::Math && local == "t"))
            {
                decode_xml_text(text, &mut text_out);
            }
        }
    })?;
    Ok((count, text_out))
}

#[cfg(feature = "format-office")]
#[derive(Default)]
struct PptxScan {
    visible_slides: u32,
    visible_text: String,
    hidden_slides: u32,
    hidden_text: String,
    note_slides: u32,
    note_text: String,
    comment_count: u32,
}

#[cfg(feature = "format-office")]
fn scan_pptx_parts(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    accounted: &mut HashSet<String>,
    check: Check<'_>,
) -> Result<PptxScan> {
    let mut scan = PptxScan::default();
    for name in names {
        if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
            accounted.insert(name.clone());
            let Ok(Some(bytes)) = archive.read(name) else {
                continue;
            };
            let xml = String::from_utf8_lossy(&bytes);
            let mut hidden = false;
            let mut slide_text = String::new();
            walk_xml(&xml, check, &mut |event| match event {
                XmlEvent::Start(tag, _) => {
                    if tag.ns == NsKind::Presentation && tag.local == "sld" {
                        hidden = matches!(tag.attr_unqualified("show"), Some("0" | "false"));
                    } else if tag.ns == NsKind::Drawing && matches!(tag.local, "p" | "br") {
                        slide_text.push(' ');
                    }
                }
                XmlEvent::Text(ancestors, text) => {
                    if matches!(ancestors.last(), Some(&(NsKind::Drawing, "t"))) {
                        decode_xml_text(text, &mut slide_text);
                    }
                }
            })?;
            if hidden {
                scan.hidden_slides += 1;
                scan.hidden_text.push_str(&slide_text);
                scan.hidden_text.push(' ');
            } else {
                scan.visible_slides += 1;
                scan.visible_text.push_str(&slide_text);
                scan.visible_text.push(' ');
            }
        } else if name.starts_with("ppt/notesSlides/notesSlide") && name.ends_with(".xml") {
            accounted.insert(name.clone());
            let Ok(Some(bytes)) = archive.read(name) else {
                continue;
            };
            let xml = String::from_utf8_lossy(&bytes);
            let mut text = String::new();
            walk_xml(&xml, check, &mut |event| match event {
                XmlEvent::Start(tag, _) => {
                    if tag.ns == NsKind::Drawing && matches!(tag.local, "p" | "br") {
                        text.push(' ');
                    }
                }
                XmlEvent::Text(ancestors, t) => {
                    if matches!(ancestors.last(), Some(&(NsKind::Drawing, "t"))) {
                        decode_xml_text(t, &mut text);
                    }
                }
            })?;
            if !text.trim().is_empty() {
                scan.note_slides += 1;
                scan.note_text.push_str(&text);
                scan.note_text.push(' ');
            }
        } else if name.starts_with("ppt/comments/") && name.ends_with(".xml") {
            accounted.insert(name.clone());
            if let Ok(Some(bytes)) = archive.read(name) {
                let xml = String::from_utf8_lossy(&bytes);
                walk_xml(&xml, check, &mut |event| {
                    if let XmlEvent::Start(tag, _) = event
                        && tag.ns == NsKind::Presentation
                        && tag.local == "cm"
                    {
                        scan.comment_count += 1;
                    }
                })?;
            }
        }
    }
    Ok(scan)
}

#[cfg(feature = "format-office")]
pub(super) fn inspect_pptx(source: &SourceInput<'_>, ctx: &mut InspectCtx<'_>) -> Result<()> {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let Ok(mut archive) = Archive::open(
        source.bytes,
        ArchiveLimits::from_limits(&ctx.context.limits),
    ) else {
        return Ok(());
    };
    let check = || ctx.context.check_deadline();
    let mut names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    names.sort();

    let include_hidden = ctx.replayed
        || ctx
            .reader_options
            .extensions
            .contains(weavon_core::Extension::XHidden);
    let include_notes = ctx.replayed
        || ctx
            .reader_options
            .extensions
            .contains(weavon_core::Extension::XNotes);
    let mut accounted: HashSet<String> = HashSet::new();
    let scan = scan_pptx_parts(&mut archive, &names, &mut accounted, &check)?;

    if scan.visible_slides > 0 {
        let kept = ctx.replayed
            || scan.visible_text.trim().is_empty()
            || ctx.view.contains_source_text(&scan.visible_text);
        ctx.items.push(InventoryItem {
            kind: "slides".to_owned(),
            source: Some("ppt/slides".to_owned()),
            state: if kept {
                InventoryState::Kept
            } else {
                InventoryState::Lost
            },
            count: scan.visible_slides,
            detail: if kept {
                "visible slide text verified in written output".to_owned()
            } else {
                "visible slide text absent from written output".to_owned()
            },
        });
        if !kept {
            ctx.extra_events.push(LossEvent::new(
                "source-body-lost",
                LossSeverity::Dropped,
                LossCategory::Element,
                LossOrigin::Reader,
                "visible slide text is absent from the written output",
            ));
        }
    }
    if scan.hidden_slides > 0 {
        let state = if !include_hidden {
            InventoryState::OmittedOnPurpose
        } else if ctx.replayed
            || scan.hidden_text.trim().is_empty()
            || ctx.view.contains_source_text(&scan.hidden_text)
        {
            InventoryState::Kept
        } else {
            InventoryState::Lost
        };
        ctx.items.push(InventoryItem {
            kind: "hidden-slides".to_owned(),
            source: Some("ppt/slides".to_owned()),
            state,
            count: scan.hidden_slides,
            detail: match state {
                InventoryState::OmittedOnPurpose => {
                    "hidden slides excluded by default (enable +x_hidden to export)".to_owned()
                }
                InventoryState::Kept => "hidden slides verified in written output".to_owned(),
                _ => "hidden slides absent from written output".to_owned(),
            },
        });
    }
    if scan.note_slides > 0 {
        let state = if !include_notes {
            InventoryState::OmittedOnPurpose
        } else if ctx.replayed || ctx.view.contains_source_text(&scan.note_text) {
            InventoryState::Kept
        } else {
            InventoryState::Lost
        };
        ctx.items.push(InventoryItem {
            kind: "speaker-notes".to_owned(),
            source: Some("ppt/notesSlides".to_owned()),
            state,
            count: scan.note_slides,
            detail: match state {
                InventoryState::OmittedOnPurpose => {
                    "speaker notes excluded by default (enable +x_notes to export)".to_owned()
                }
                InventoryState::Kept => "speaker notes verified in written output".to_owned(),
                _ => "speaker notes absent from written output".to_owned(),
            },
        });
    }
    if scan.comment_count > 0 {
        ctx.items.push(InventoryItem {
            kind: "comments".to_owned(),
            source: Some("ppt/comments".to_owned()),
            state: if ctx.replayed {
                InventoryState::Kept
            } else {
                InventoryState::Lost
            },
            count: scan.comment_count,
            detail: if ctx.replayed {
                "slide comments preserved in replayed package".to_owned()
            } else {
                "slide comments are not in the written output".to_owned()
            },
        });
    }
    for name in &names {
        if accounted.contains(name) || is_pptx_plumbing_part(name) {
            continue;
        }
        let preserved = ctx.replayed && ctx.view.has_zip_entry(name);
        ctx.items.push(InventoryItem {
            kind: "opc-part".to_owned(),
            source: Some(name.clone()),
            state: if preserved {
                InventoryState::Kept
            } else {
                InventoryState::NotChecked
            },
            count: 1,
            detail: if preserved {
                "package part preserved in replayed output".to_owned()
            } else {
                format!("package part {name} was not verified in the written output")
            },
        });
    }
    Ok(())
}

#[cfg(not(feature = "format-office"))]
pub(super) fn inspect_pptx(_: &SourceInput<'_>, _: &mut InspectCtx<'_>) -> Result<()> {
    Ok(())
}

#[cfg(feature = "format-office")]
fn is_pptx_plumbing_part(name: &str) -> bool {
    name.ends_with('/')
        || name == "[Content_Types].xml"
        || name == "_rels/.rels"
        || name.ends_with(".rels")
        || name == "ppt/presentation.xml"
        || name == "ppt/presProps.xml"
        || name == "ppt/viewProps.xml"
        || name == "ppt/tableStyles.xml"
        || name.starts_with("ppt/slideLayouts/")
        || name.starts_with("ppt/slideMasters/")
        || name.starts_with("ppt/notesMasters/")
        || name.starts_with("ppt/handoutMasters/")
        || name.starts_with("ppt/theme/")
        || name.starts_with("ppt/media/")
        || name == "docProps/core.xml"
        || name == "docProps/app.xml"
        || name.starts_with("docProps/thumbnail.")
}

#[cfg(feature = "format-office")]
pub(super) fn inspect_xlsx(source: &SourceInput<'_>, ctx: &mut InspectCtx<'_>) -> Result<()> {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let Ok(mut archive) = Archive::open(
        source.bytes,
        ArchiveLimits::from_limits(&ctx.context.limits),
    ) else {
        return Ok(());
    };
    let check = || ctx.context.check_deadline();
    let mut names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    names.sort();

    let mut sheet_count = 0u32;
    let mut sheet_text = String::new();
    if let Ok(Some(shared)) = archive.read("xl/sharedStrings.xml") {
        let xml = String::from_utf8_lossy(&shared);
        extract_xml_visible_text(&xml, &check, &mut sheet_text)?;
        sheet_text.push(' ');
    }
    for name in &names {
        if name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml") {
            sheet_count += 1;
            if let Ok(Some(bytes)) = archive.read(name) {
                let xml = String::from_utf8_lossy(&bytes);
                extract_xml_visible_text(&xml, &check, &mut sheet_text)?;
                sheet_text.push(' ');
            }
        }
    }
    if sheet_count > 0 {
        let kept = ctx.replayed
            || sheet_text.trim().is_empty()
            || ctx.view.contains_source_text(&sheet_text);
        ctx.items.push(InventoryItem {
            kind: "worksheets".to_owned(),
            source: Some("xl/worksheets".to_owned()),
            state: if kept {
                InventoryState::Kept
            } else {
                InventoryState::Lost
            },
            count: sheet_count,
            detail: if kept {
                "worksheet text verified in written output".to_owned()
            } else {
                "worksheet text absent from written output".to_owned()
            },
        });
        if !kept {
            ctx.extra_events.push(LossEvent::new(
                "source-body-lost",
                LossSeverity::Dropped,
                LossCategory::Element,
                LossOrigin::Reader,
                "worksheet text is absent from the written output",
            ));
        }
    }
    for name in &names {
        let known = name.ends_with('/')
            || name == "[Content_Types].xml"
            || name == "_rels/.rels"
            || name.ends_with(".rels")
            || name == "xl/workbook.xml"
            || name == "xl/sharedStrings.xml"
            || name == "xl/styles.xml"
            || name == "xl/calcChain.xml"
            || name.starts_with("xl/worksheets/")
            || name.starts_with("xl/theme/")
            || name == "docProps/core.xml"
            || name == "docProps/app.xml";
        if known {
            continue;
        }
        let preserved = ctx.replayed && ctx.view.has_zip_entry(name);
        ctx.items.push(InventoryItem {
            kind: "opc-part".to_owned(),
            source: Some(name.clone()),
            state: if preserved {
                InventoryState::Kept
            } else {
                InventoryState::NotChecked
            },
            count: 1,
            detail: format!("package part {name} was not verified in the written output"),
        });
    }
    Ok(())
}

#[cfg(not(feature = "format-office"))]
pub(super) fn inspect_xlsx(_: &SourceInput<'_>, _: &mut InspectCtx<'_>) -> Result<()> {
    Ok(())
}

#[cfg(feature = "format-office")]
pub(super) fn inspect_odt(source: &SourceInput<'_>, ctx: &mut InspectCtx<'_>) -> Result<()> {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let Ok(mut archive) = Archive::open(
        source.bytes,
        ArchiveLimits::from_limits(&ctx.context.limits),
    ) else {
        return Ok(());
    };
    let check = || ctx.context.check_deadline();
    let mut names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    names.sort();

    if let Ok(Some(bytes)) = archive.read("content.xml") {
        let xml = String::from_utf8_lossy(&bytes);
        let mut body_text = String::new();
        extract_xml_visible_text(&xml, &check, &mut body_text)?;
        let kept = ctx.replayed
            || body_text.trim().is_empty()
            || ctx.view.contains_source_text(&body_text);
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: Some("content.xml".to_owned()),
            state: if kept {
                InventoryState::Kept
            } else {
                InventoryState::Lost
            },
            count: 1,
            detail: if kept {
                "ODT body text verified in written output".to_owned()
            } else {
                "ODT body text absent from written output".to_owned()
            },
        });
    }
    if let Ok(Some(bytes)) = archive.read("styles.xml") {
        let xml = String::from_utf8_lossy(&bytes);
        let mut header_text = String::new();
        let mut footer_text = String::new();
        walk_xml(&xml, &check, &mut |event| {
            let XmlEvent::Text(ancestors, text) = event else {
                return;
            };
            let in_header = ancestors
                .iter()
                .any(|&(ns, l)| ns == NsKind::OdfStyle && (l == "header" || l == "header-left"));
            let in_footer = ancestors
                .iter()
                .any(|&(ns, l)| ns == NsKind::OdfStyle && (l == "footer" || l == "footer-left"));
            if in_header {
                decode_xml_text(text, &mut header_text);
                header_text.push(' ');
            } else if in_footer {
                decode_xml_text(text, &mut footer_text);
                footer_text.push(' ');
            }
        })?;
        for (kind, code, text) in [
            ("header", "office-header-lost", header_text),
            ("footer", "office-footer-lost", footer_text),
        ] {
            if text.trim().is_empty() {
                continue;
            }
            let kept = ctx.replayed || ctx.view.contains_source_text(&text);
            ctx.items.push(InventoryItem {
                kind: kind.to_owned(),
                source: Some("styles.xml".to_owned()),
                state: if kept {
                    InventoryState::Kept
                } else {
                    InventoryState::Lost
                },
                count: 1,
                detail: if kept {
                    format!("ODT {kind} verified in written output")
                } else {
                    format!(
                        "ODT {kind} text absent from written output: {}",
                        preview(&text)
                    )
                },
            });
            if !kept {
                ctx.extra_events.push(
                    LossEvent::new(
                        code,
                        LossSeverity::Dropped,
                        LossCategory::Element,
                        LossOrigin::Reader,
                        format!("ODT {kind} in styles.xml is absent from the written output"),
                    )
                    .with_subject("styles.xml"),
                );
            }
        }
    }
    for name in &names {
        let known = name.ends_with('/')
            || matches!(
                name.as_str(),
                "mimetype"
                    | "content.xml"
                    | "styles.xml"
                    | "meta.xml"
                    | "settings.xml"
                    | "manifest.rdf"
            )
            || name.starts_with("META-INF/")
            || name.starts_with("Pictures/")
            || name.starts_with("Thumbnails/")
            || name.starts_with("Configurations2/");
        if known {
            continue;
        }
        ctx.items.push(InventoryItem {
            kind: "archive-part".to_owned(),
            source: Some(name.clone()),
            state: InventoryState::NotChecked,
            count: 1,
            detail: format!("archive part {name} was not verified in the written output"),
        });
    }
    Ok(())
}

#[cfg(not(feature = "format-office"))]
pub(super) fn inspect_odt(_: &SourceInput<'_>, _: &mut InspectCtx<'_>) -> Result<()> {
    Ok(())
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
pub(super) fn inspect_epub(source: &SourceInput<'_>, ctx: &mut InspectCtx<'_>) -> Result<()> {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let Ok(mut archive) = Archive::open(
        source.bytes,
        ArchiveLimits::from_limits(&ctx.context.limits),
    ) else {
        return Ok(());
    };
    let check = || ctx.context.check_deadline();
    let mut names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    names.sort();
    let mut chapter_text = String::new();
    let mut chapters = 0u32;
    for name in &names {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".xhtml") || lower.ends_with(".html") || lower.ends_with(".htm") {
            chapters += 1;
            if let Ok(Some(bytes)) = archive.read(name) {
                let text = strip_markup_and_decode(&String::from_utf8_lossy(&bytes));
                chapter_text.push_str(&text);
                chapter_text.push(' ');
            }
            check()?;
        }
    }
    if chapters > 0 {
        let kept = chapter_text.trim().is_empty() || ctx.view.contains_source_text(&chapter_text);
        ctx.items.push(InventoryItem {
            kind: "body".to_owned(),
            source: Some(source.name.to_owned()),
            state: if kept {
                InventoryState::Kept
            } else {
                InventoryState::Lost
            },
            count: chapters,
            detail: if kept {
                "EPUB chapter text verified in written output".to_owned()
            } else {
                "EPUB chapter text absent from written output".to_owned()
            },
        });
        if !kept {
            ctx.extra_events.push(LossEvent::new(
                "source-body-lost",
                LossSeverity::Dropped,
                LossCategory::Element,
                LossOrigin::Reader,
                "EPUB body text is absent from the written output",
            ));
        }
    }
    Ok(())
}

#[cfg(not(any(feature = "format-office", feature = "format-html")))]
pub(super) fn inspect_epub(_: &SourceInput<'_>, _: &mut InspectCtx<'_>) -> Result<()> {
    Ok(())
}

#[cfg(feature = "format-office")]
fn rels_path_for(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

#[cfg(feature = "format-office")]
fn resolve_rel_path(base_dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_owned();
    }
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').collect()
    };
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}
