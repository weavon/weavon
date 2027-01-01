//! Independent ZIP/OPC source inventory for DOCX, PPTX, XLSX, ODT, and EPUB.

use weavon_core::{Context, FormatId, Result};

use super::super::SourceInput;
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::super::xml_ns::{Check, XmlEvent, walk_xml};
#[cfg(feature = "format-office")]
use super::super::xml_ns::{
    REL_COMMENTS, REL_ENDNOTES, REL_FOOTER, REL_FOOTNOTES, REL_HEADER, REL_MAIN, rel_part,
    resolve_docx_rels,
};
#[cfg(feature = "format-office")]
use super::super::{InventoryState, LossCategory};
use super::InspectCtx;
use super::scan::MetaSlots;
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::scan::set_annotation_anchor;
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::xml::{
    MODE_ALL, MODE_EPUB_TITLE, MODE_META_PART, MODE_ZIP_BODY, XmlScan, push_decoded_attr, scan_xml,
};
#[cfg(feature = "format-office")]
use super::xml::{
    MODE_ODF_FOOTER, MODE_ODF_HEADER, MODE_SKIP_DEL, MODE_SKIP_INS, MODE_WORD_ENDNOTES,
    MODE_WORD_FOOTNOTES,
};
#[cfg(feature = "format-office")]
use super::{DETAIL_EXCLUDED, DETAIL_NOT_VERIFIED, DETAIL_VERIFIED, cap_u32, detail_text};

#[derive(Default)]
pub(super) struct ZipOutput {
    pub(super) text: String,
    pub(super) punct_blocks: Vec<String>,
    pub(super) meta: MetaSlots,
    pub(super) links: Vec<String>,
    pub(super) image_count: usize,
    pub(super) math_count: usize,
    pub(super) math_exprs: Vec<String>,
    pub(super) table_count: usize,
    pub(super) annotations: Vec<String>,
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
fn attach_comment_anchors(comments: &mut [String], ids: &[String], ranges: &[String]) {
    for (comment, cid) in comments.iter_mut().zip(ids) {
        if cid.is_empty() {
            continue;
        }
        if let Some(anchor) = ranges.iter().find_map(|entry| {
            let (rid, text) = entry.split_once('\x1e')?;
            (rid == cid).then_some(text)
        }) {
            set_annotation_anchor(comment, anchor);
        }
    }
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
pub(in crate::audit) fn open_zip_sorted<'a>(
    bytes: &'a [u8],
    context: &Context,
) -> Option<(weavon_archive::zip::Archive<'a>, Vec<String>)> {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_ast::SortCold as _;

    let archive = Archive::open(bytes, ArchiveLimits::from_limits(&context.limits)).ok()?;
    let mut names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    names.sort_cold();
    Some((archive, names))
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
pub(in crate::audit) fn read_utf8(
    archive: &mut weavon_archive::zip::Archive<'_>,
    name: &str,
) -> Option<String> {
    let bytes = archive.read(name).ok()??;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(feature = "format-office")]
const PLUMB_DOCX: usize = 29;
#[cfg(feature = "format-office")]
const PLUMB_PPTX: usize = 30;
#[cfg(feature = "format-office")]
const PLUMB_XLSX: usize = 31;
#[cfg(feature = "format-office")]
const PLUMB_ODT: usize = 32;

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
fn push_unverified_parts(
    names: &[String],
    docx_rels: Option<&[(u8, String)]>,
    plumbing_row: usize,
    kind: &str,
    ctx: &mut InspectCtx<'_>,
) {
    let line = weavon_data::cold::get(weavon_data::cold::AUDIT_RULES)
        .lines()
        .nth(plumbing_row)
        .unwrap_or_default();
    let (plumb_prefix, plumb_list) = line.split_once('\t').unwrap_or(("", ""));
    for name in names {
        let common = name.ends_with('/')
            || name.ends_with(".rels")
            || name == "[Content_Types].xml"
            || name
                .strip_prefix("docProps/")
                .is_some_and(|r| r == "core.xml" || r == "app.xml" || r.starts_with("thumbnail."));
        let in_plumb = name.strip_prefix(plumb_prefix).is_some_and(|rest| {
            plumb_list.split('\t').any(|p| {
                if p.ends_with('/') {
                    rest.starts_with(p)
                } else {
                    rest == p
                }
            })
        });
        let in_docx = docx_rels.is_some_and(|rels| {
            rels.iter().any(|(_, p)| p == name)
                || ((name.starts_with("word/header") || name.starts_with("word/footer"))
                    && name.ends_with(".xml"))
        });
        if common || in_plumb || in_docx {
            continue;
        }
        let preserved = ctx.replayed && ctx.view.has_zip_entry(name);
        ctx.push_item(
            kind,
            Some(name),
            if preserved {
                InventoryState::Kept
            } else {
                InventoryState::NotChecked
            },
            1,
            detail_text(if preserved {
                DETAIL_VERIFIED
            } else {
                DETAIL_NOT_VERIFIED
            }),
        );
    }
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
fn read_scan(
    archive: &mut weavon_archive::zip::Archive<'_>,
    name: &str,
    mode: u8,
    is_output: bool,
    check: Check<'_>,
) -> Result<Option<XmlScan>> {
    let Some(xml) = read_utf8(archive, name) else {
        return Ok(None);
    };
    scan_xml(&xml, mode, is_output, check).map(Some)
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
fn ends_ci(name: &str, suf: &str) -> bool {
    let (nb, sb) = (name.as_bytes(), suf.as_bytes());
    nb.len() >= sb.len() && nb[nb.len() - sb.len()..].eq_ignore_ascii_case(sb)
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
fn is_html_ext(name: &str) -> bool {
    ends_ci(name, ".xhtml") || ends_ci(name, ".html") || ends_ci(name, ".htm")
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
fn scan_external_rel_links(xml: &str, check: Check<'_>, out: &mut Vec<String>) -> Result<()> {
    walk_xml(xml, check, &mut |event| {
        if let XmlEvent::Start(tag) = event
            && tag.local == "Relationship"
            && tag
                .attr_unqualified("TargetMode")
                .is_some_and(|m| m.eq_ignore_ascii_case("External"))
        {
            push_decoded_attr(tag.attr_unqualified("Target"), out);
        }
    })
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
pub(super) fn extract_zip_output(
    bytes: &[u8],
    entries: &mut Vec<String>,
    context: &Context,
) -> Result<ZipOutput> {
    let mut out = ZipOutput::default();
    let Some((mut archive, names)) = open_zip_sorted(bytes, context) else {
        return Ok(out);
    };
    entries.extend(names.iter().cloned());
    #[cfg(not(test))]
    let check = context;
    #[cfg(test)]
    let check_fn = || context.check_deadline();
    #[cfg(test)]
    let check: Check<'_> = &check_fn;

    let mut pending_comments = Vec::new();
    let mut pending_comment_ids = Vec::new();
    let mut comment_ranges = Vec::new();
    for name in &names {
        if !name.ends_with('/')
            && (name.starts_with("word/media/")
                || name.starts_with("ppt/media/")
                || name.starts_with("Pictures/"))
        {
            out.image_count += 1;
            continue;
        }
        if ends_ci(name, ".rels") {
            if let Some(xml) = read_utf8(&mut archive, name) {
                scan_external_rel_links(&xml, check, &mut out.links)?;
            }
            continue;
        }
        if name.eq_ignore_ascii_case("[Content_Types].xml") {
            continue;
        }
        let html = is_html_ext(name);
        let meta = name == "docProps/core.xml" || name == "meta.xml" || ends_ci(name, ".opf");
        if !(html || ends_ci(name, ".xml") || meta) {
            continue;
        }
        let mode = if meta {
            MODE_META_PART
        } else if ends_ci(name, "title_page.xhtml") {
            MODE_EPUB_TITLE
        } else {
            MODE_ZIP_BODY
        };
        if let Some(mut scan) = read_scan(&mut archive, name, mode, true, check)? {
            out.text.push_str(&scan.text);
            out.text.push(' ');
            out.punct_blocks.append(&mut scan.punct_blocks);
            out.meta.extend_from(&scan.meta);
            out.links.extend(scan.links);
            out.image_count += scan.image_count;
            out.math_count += scan.math_count;
            out.math_exprs.append(&mut scan.math_exprs);
            out.table_count += scan.table_count;
            out.annotations.append(&mut scan.revisions);
            pending_comments.append(&mut scan.comments);
            pending_comment_ids.append(&mut scan.comment_ids);
            comment_ranges.append(&mut scan.comment_ranges);
        }
    }
    attach_comment_anchors(&mut pending_comments, &pending_comment_ids, &comment_ranges);
    out.annotations.append(&mut pending_comments);
    Ok(out)
}

#[cfg(not(any(feature = "format-office", feature = "format-html")))]
pub(super) fn extract_zip_output(_: &[u8], _: &mut Vec<String>, _: &Context) -> Result<ZipOutput> {
    Ok(ZipOutput::default())
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
pub(super) fn inspect_archive(
    source: &SourceInput<'_>,
    fmt: FormatId,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    let Some((mut archive, names)) = open_zip_sorted(source.bytes, ctx.context) else {
        return Ok(());
    };
    #[cfg(not(test))]
    let check = ctx.context;
    #[cfg(test)]
    let check_fn = || ctx.context.check_deadline();
    #[cfg(test)]
    let check: Check<'_> = &check_fn;
    #[cfg(feature = "format-office")]
    let mut docx_rels: Option<Vec<(u8, String)>> = None;
    #[cfg(feature = "format-office")]
    let mut unverified: Option<(usize, &str)> = None;

    match fmt {
        #[cfg(feature = "format-office")]
        FormatId::Docx => {
            docx_rels = Some(inspect_docx(&mut archive, &names, check, ctx)?);
            unverified = Some((PLUMB_DOCX, "opc-part"));
        }
        #[cfg(feature = "format-office")]
        FormatId::Pptx => {
            inspect_pptx(&mut archive, &names, check, ctx)?;
            unverified = Some((PLUMB_PPTX, "opc-part"));
        }
        #[cfg(feature = "format-office")]
        FormatId::Xlsx => {
            super::xlsx::inspect_xlsx(&mut archive, &names, check, ctx)?;
            unverified = Some((PLUMB_XLSX, "opc-part"));
        }
        #[cfg(feature = "format-office")]
        FormatId::Odt => {
            inspect_odt(&mut archive, &names, check, ctx)?;
            unverified = Some((PLUMB_ODT, "archive-part"));
        }
        FormatId::Epub | FormatId::Epub2 | FormatId::Epub3 => {
            let mut chapters = 0u32;
            let mut text = String::new();
            for name in &names {
                if is_html_ext(name)
                    && let Some(scan) = read_scan(&mut archive, name, MODE_ALL, false, check)?
                {
                    chapters += 1;
                    text.push_str(&scan.text);
                    text.push(' ');
                }
            }
            if chapters > 0 {
                ctx.record_text_part(
                    "body",
                    Some(source.name),
                    chapters,
                    &text,
                    "source-body-lost",
                );
            }
        }
        _ => {}
    }
    #[cfg(feature = "format-office")]
    if let Some((plumbing, kind)) = unverified {
        push_unverified_parts(&names, docx_rels.as_deref(), plumbing, kind, ctx);
    }
    Ok(())
}

#[cfg(not(any(feature = "format-office", feature = "format-html")))]
pub(super) fn inspect_archive(
    _: &SourceInput<'_>,
    _: FormatId,
    _: &mut InspectCtx<'_>,
) -> Result<()> {
    Ok(())
}

#[cfg(feature = "format-office")]
fn is_docx_hf(rels: &[(u8, String)], tag: u8, name: &str, prefix: &str) -> bool {
    rels.iter().any(|(t, p)| *t == tag && p == name)
        || (name.starts_with(prefix) && name.ends_with(".xml"))
}

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
fn record_docx_annotation(
    target: (&str, &str),
    text_ok: bool,
    markers: &[String],
    drop: (&str, LossCategory),
    ctx: &mut InspectCtx<'_>,
) {
    let (kind, part) = target;
    let count = cap_u32(markers.len());
    let (drop_code, drop_cat) = drop;
    let markers_ok = ctx.view.consume_annotations(markers);
    if text_ok && markers_ok {
        ctx.record_checked(kind, Some(part), count, true, None);
    } else if text_ok
        && ctx.has_event("attributes-flattened")
        && ctx.view.format != Some(FormatId::Docx)
    {
        ctx.push_item(
            kind,
            Some(part),
            InventoryState::Changed,
            count,
            detail_text(DETAIL_VERIFIED),
        );
    } else {
        let ev = (!ctx.has_event(drop_code)).then_some((drop_code, drop_cat));
        ctx.record_checked(kind, Some(part), count, false, ev);
    }
}

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
fn inspect_docx(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<Vec<(u8, String)>> {
    let rels = resolve_docx_rels(&mut |n| read_utf8(archive, n), check)?;
    let main = rel_part(&rels, REL_MAIN, "word/document.xml");

    let main_mode = match ctx.track_changes {
        weavon_core::TrackChanges::AcceptChanges => MODE_SKIP_DEL,
        weavon_core::TrackChanges::RejectChanges => MODE_SKIP_INS,
        weavon_core::TrackChanges::AllChanges => MODE_ALL,
    };
    let mut doc_comment_ranges = Vec::new();
    if let Some(scan) = read_scan(archive, main, main_mode, false, check)? {
        let body_kept = ctx.record_text_part("body", Some(main), 1, &scan.text, "source-body-lost");
        if scan.math_count > 0 {
            ctx.record_math(
                Some(main),
                scan.math_count,
                &scan.math_exprs,
                &scan.text,
                &[],
            );
        }
        doc_comment_ranges = scan.comment_ranges;
        if !scan.revisions.is_empty() {
            let count = cap_u32(scan.revisions.len());
            if ctx.replayed {
                ctx.record_checked("tracked-changes", Some(main), count, true, None);
            } else if ctx.track_changes == weavon_core::TrackChanges::AllChanges {
                record_docx_annotation(
                    ("tracked-changes", main),
                    body_kept,
                    &scan.revisions,
                    ("office-tracked-change-dropped", LossCategory::TrackedChange),
                    ctx,
                );
            } else {
                ctx.record_checked("tracked-changes", Some(main), count, false, None);
            }
        }
    }

    let mut media_count = 0usize;
    for name in names {
        if name.starts_with("word/media/") && !name.ends_with('/') {
            media_count += 1;
            continue;
        }
        let is_header = is_docx_hf(&rels, REL_HEADER, name, "word/header");
        let is_footer = is_docx_hf(&rels, REL_FOOTER, name, "word/footer");
        if !is_header && !is_footer {
            continue;
        }
        let Some(scan) = read_scan(archive, name, MODE_ALL, false, check)? else {
            continue;
        };
        if scan.text.trim().is_empty() && !scan.has_media {
            continue;
        }
        let (kind, code) = if is_header {
            ("header", "office-header-lost")
        } else {
            ("footer", "office-footer-lost")
        };
        if scan.text.trim().is_empty() && !(ctx.replayed && ctx.view.has_zip_entry(name)) {
            ctx.push_item(
                kind,
                Some(name),
                InventoryState::NotChecked,
                1,
                detail_text(DETAIL_NOT_VERIFIED),
            );
        } else {
            let kept = ctx.part_kept(name, &scan.text);
            ctx.record_checked(
                kind,
                Some(name),
                1,
                kept,
                Some((code, LossCategory::Element)),
            );
        }
    }

    let comments = rel_part(&rels, REL_COMMENTS, "word/comments.xml");
    if let Some(mut scan) = read_scan(archive, comments, MODE_ALL, false, check)?
        && !scan.comments.is_empty()
    {
        attach_comment_anchors(&mut scan.comments, &scan.comment_ids, &doc_comment_ranges);
        let count = cap_u32(scan.comments.len());
        if ctx.replayed && ctx.view.has_zip_entry(comments) {
            ctx.record_checked("comments", Some(comments), count, true, None);
        } else if ctx.track_changes == weavon_core::TrackChanges::AllChanges {
            let text_ok = ctx.part_kept(comments, &scan.text);
            record_docx_annotation(
                ("comments", comments),
                text_ok,
                &scan.comments,
                ("office-comment-dropped", LossCategory::Comment),
                ctx,
            );
        } else {
            let ev = (!ctx.has_event("office-comment-dropped"))
                .then_some(("office-comment-dropped", LossCategory::Comment));
            ctx.record_checked("comments", Some(comments), count, false, ev);
        }
    }

    inspect_docx_notes(
        archive,
        &rels,
        (
            REL_FOOTNOTES,
            "word/footnotes.xml",
            MODE_WORD_FOOTNOTES,
            "footnotes",
        ),
        check,
        ctx,
    )?;
    inspect_docx_notes(
        archive,
        &rels,
        (
            REL_ENDNOTES,
            "word/endnotes.xml",
            MODE_WORD_ENDNOTES,
            "endnotes",
        ),
        check,
        ctx,
    )?;

    if media_count > 0 {
        ctx.record_media("media", Some("word/media"), media_count, ctx.replayed);
    }

    Ok(rels)
}

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
fn inspect_docx_notes(
    archive: &mut weavon_archive::zip::Archive<'_>,
    rels: &[(u8, String)],
    note: (u8, &str, u8, &str),
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    let (tag, default, mode, kind) = note;
    let part_name = rel_part(rels, tag, default);
    let Some(scan) = read_scan(archive, part_name, mode, false, check)? else {
        return Ok(());
    };
    if scan.notes == 0 {
        return Ok(());
    }
    let kept = ctx.part_kept(part_name, &scan.text);
    let count = cap_u32(scan.notes);
    if kept && ctx.has_event("note-flattened") {
        ctx.push_item(
            kind,
            Some(part_name),
            InventoryState::Changed,
            count,
            detail_text(DETAIL_VERIFIED),
        );
    } else {
        ctx.record_checked(
            kind,
            Some(part_name),
            count,
            kept,
            Some(("office-note-lost", LossCategory::Note)),
        );
    }
    Ok(())
}

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
fn record_pptx_optional(
    bucket: &(u32, String),
    kind: &str,
    source: &str,
    included: bool,
    ctx: &mut InspectCtx<'_>,
) {
    let (count, text) = bucket;
    if *count == 0 {
        return;
    }
    if !included {
        ctx.push_item(
            kind,
            Some(source),
            InventoryState::OmittedOnPurpose,
            *count,
            detail_text(DETAIL_EXCLUDED),
        );
    } else {
        let kept = ctx.replayed || ctx.view.consume_source_text(text);
        ctx.record_checked(kind, Some(source), *count, kept, None);
    }
}

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
fn inspect_pptx(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    let mut buckets: [(u32, String); 3] = Default::default();
    let mut cm_n = 0u32;

    for name in names {
        let Some(rest) = name.strip_prefix("ppt/") else {
            continue;
        };
        if !rest.ends_with(".xml") {
            continue;
        }
        let slide = rest.starts_with("slides/slide");
        let notes = rest.starts_with("notesSlides/notesSlide");
        let comm = rest.starts_with("comments/");
        if !slide && !notes && !comm {
            continue;
        }
        let Some(scan) = read_scan(archive, name, MODE_ALL, false, check)? else {
            continue;
        };
        if comm {
            cm_n = cm_n.saturating_add(cap_u32(scan.comments.len()));
        } else if slide || !scan.text.trim().is_empty() {
            let idx = if slide {
                usize::from(scan.hidden_slide)
            } else {
                2
            };
            buckets[idx].0 += 1;
            buckets[idx].1.push_str(&scan.text);
            buckets[idx].1.push(' ');
        }
    }

    if buckets[0].0 > 0 {
        ctx.record_text_part(
            "slides",
            Some("ppt/slides"),
            buckets[0].0,
            &buckets[0].1,
            "source-body-lost",
        );
    }
    record_pptx_optional(
        &buckets[1],
        "hidden-slides",
        "ppt/slides",
        ctx.replayed || ctx.include_hidden,
        ctx,
    );
    record_pptx_optional(
        &buckets[2],
        "speaker-notes",
        "ppt/notesSlides",
        ctx.replayed || ctx.include_notes,
        ctx,
    );
    if cm_n > 0 {
        ctx.record_checked("comments", Some("ppt/comments"), cm_n, ctx.replayed, None);
    }
    Ok(())
}

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
fn inspect_odt(
    archive: &mut weavon_archive::zip::Archive<'_>,
    _names: &[String],
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    if let Some(scan) = read_scan(archive, "content.xml", MODE_ALL, false, check)? {
        ctx.record_text_part(
            "body",
            Some("content.xml"),
            1,
            &scan.text,
            "source-body-lost",
        );
    }
    if let Some(xml) = read_utf8(archive, "styles.xml") {
        for mode in [MODE_ODF_HEADER, MODE_ODF_FOOTER] {
            let (kind, code) = if mode == MODE_ODF_HEADER {
                ("header", "office-header-lost")
            } else {
                ("footer", "office-footer-lost")
            };
            let text = scan_xml(&xml, mode, false, check)?.text;
            if !text.trim().is_empty() {
                ctx.record_text_part(kind, Some("styles.xml"), 1, &text, code);
            }
        }
    }
    Ok(())
}
