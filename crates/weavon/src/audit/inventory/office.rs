//! Independent ZIP/OPC source inventory for DOCX, PPTX, XLSX, ODT, and EPUB.

use weavon_core::{Context, FormatId, Result};

use super::super::SourceInput;
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::super::xml_ns::{Check, NsKind, XmlEvent, decode_xml_text, walk_xml};
#[cfg(feature = "format-office")]
use super::super::xml_ns::{
    REL_COMMENTS, REL_ENDNOTES, REL_FOOTER, REL_FOOTNOTES, REL_HEADER, REL_MAIN, rel_part,
    resolve_docx_rels,
};
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::super::{InventoryState, LossCategory};
use super::InspectCtx;
#[cfg(feature = "format-office")]
use super::{DETAIL_EXCLUDED, DETAIL_NOT_VERIFIED, DETAIL_VERIFIED, detail_text};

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
fn cap_u32(n: usize) -> u32 {
    n.min(u32::MAX as usize) as u32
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
#[derive(Default)]
struct XmlScan {
    text: String,
    #[cfg(feature = "format-office")]
    tracked_changes: usize,
    #[cfg(feature = "format-office")]
    comments: usize,
    #[cfg(feature = "format-office")]
    notes: usize,
    #[cfg(feature = "format-office")]
    has_media: bool,
    #[cfg(feature = "format-office")]
    hidden_slide: bool,
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
fn read_scan(
    archive: &mut weavon_archive::zip::Archive<'_>,
    name: &str,
    mode: u8,
    check: Check<'_>,
) -> Result<Option<XmlScan>> {
    let Some(xml) = read_utf8(archive, name) else {
        return Ok(None);
    };
    scan_xml(&xml, mode, check).map(Some)
}

/// `mode`: 0 = all, 1 = Word footnotes, 2 = Word endnotes, 3 = ODF headers,
/// 4 = ODF footers, 5 = skip `w:del`, 6 = skip `w:ins`.
#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
fn scan_xml(xml: &str, mode: u8, check: Check<'_>) -> Result<XmlScan> {
    let mut out = XmlScan::default();
    let note_local = match mode {
        1 => Some("footnote"),
        2 => Some("endnote"),
        _ => None,
    };
    walk_xml(xml, check, &mut |event| match event {
        XmlEvent::Start(tag) => {
            #[cfg(feature = "format-office")]
            if let Some(nt) = note_local
                && tag.ns == NsKind::Word
                && tag.local == nt
                && tag.attr_or_unqualified(NsKind::Word, "type").is_none()
            {
                out.notes += 1;
            }
            if weavon_ast::is_name!(tag.local, "p" | "br" | "cr" | "tab" | "tr" | "tc" | "li") {
                out.text.push(' ');
            }
            #[cfg(feature = "format-office")]
            match (tag.ns, tag.local) {
                (NsKind::Word, l)
                    if weavon_ast::is_name!(l, "ins" | "del" | "moveFrom" | "moveTo") =>
                {
                    out.tracked_changes += 1;
                }
                (NsKind::Word, "comment") | (NsKind::Presentation, "cm") => out.comments += 1,
                (NsKind::Word, "drawing")
                | (NsKind::Drawing, "blip")
                | (NsKind::Vml, "imagedata") => out.has_media = true,
                (NsKind::Presentation, "sld") => {
                    out.hidden_slide = matches!(tag.attr_unqualified("show"), Some("0" | "false"));
                }
                _ => {}
            }
        }
        XmlEvent::Text(ancestors, text) => {
            let Some(&(ns, local, _)) = ancestors.last() else {
                return;
            };
            let odf_want = match mode {
                3 => Some("header"),
                4 => Some("footer"),
                _ => None,
            };
            let mut in_odf = false;
            let mut in_note = note_local.is_none();
            for &(ans, l, _) in ancestors {
                if let Some(want) = odf_want {
                    if ans == NsKind::OdfStyle && l.starts_with(want) {
                        in_odf = true;
                    }
                    continue;
                }
                if Some(l) == note_local && ans == NsKind::Word {
                    in_note = true;
                }
                if (ans == NsKind::Word
                    && ((mode == 5 && l == "del")
                        || (mode == 6 && l == "ins")
                        || weavon_ast::is_name!(l, "instrText" | "delInstrText" | "fldSimple")))
                    || matches!(l, "script" | "style")
                {
                    return;
                }
            }
            if odf_want.is_some() {
                if in_odf {
                    decode_xml_text(text, &mut out.text);
                    out.text.push(' ');
                }
                return;
            }
            if !in_note {
                return;
            }
            let keep = match ns {
                NsKind::Word => matches!(local, "t" | "delText"),
                NsKind::Math | NsKind::Drawing => local == "t",
                NsKind::Spreadsheet => matches!(local, "t" | "v"),
                NsKind::OdfText => weavon_ast::is_name!(local, "p" | "h" | "span" | "a" | "s"),
                NsKind::Xhtml | NsKind::None => true,
                _ => false,
            };
            if keep {
                decode_xml_text(text, &mut out.text);
            }
        }
    })?;
    Ok(out)
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
fn ends_ci(name: &str, suf: &str) -> bool {
    let (nb, sb) = (name.as_bytes(), suf.as_bytes());
    nb.len() >= sb.len() && nb[nb.len() - sb.len()..].eq_ignore_ascii_case(sb)
}

/// `mode`: 0 = any readable zip output XML/HTML, 1 = XLSX sheets/strings, 2 = EPUB HTML/XHTML.
#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
fn collect_zip_xml(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    mode: u8,
    check: Check<'_>,
) -> Result<(u32, String)> {
    let mut count = 0u32;
    let mut out = String::new();
    for name in names {
        let want = if mode == 1 {
            name == "xl/sharedStrings.xml"
                || (name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml"))
        } else {
            let html = ends_ci(name, ".xhtml") || ends_ci(name, ".html") || ends_ci(name, ".htm");
            if mode == 2 {
                html
            } else {
                (html || ends_ci(name, ".xml"))
                    && !ends_ci(name, ".rels")
                    && !name.eq_ignore_ascii_case("[Content_Types].xml")
            }
        };
        if want && let Some(scan) = read_scan(archive, name, 0, check)? {
            count += 1;
            out.push_str(&scan.text);
            out.push(' ');
        }
    }
    Ok((count, out))
}

#[cfg(any(feature = "format-office", feature = "format-html"))]
#[cold]
#[inline(never)]
pub(super) fn extract_zip_output_text(
    bytes: &[u8],
    entries: &mut Vec<String>,
    context: &Context,
) -> Result<String> {
    let Some((mut archive, names)) = open_zip_sorted(bytes, context) else {
        return Ok(String::new());
    };
    entries.extend(names.iter().cloned());
    #[cfg(not(test))]
    let check = context;
    #[cfg(test)]
    let check_fn = || context.check_deadline();
    #[cfg(test)]
    let check: Check<'_> = &check_fn;
    Ok(collect_zip_xml(&mut archive, &names, 0, check)?.1)
}

#[cfg(not(any(feature = "format-office", feature = "format-html")))]
pub(super) fn extract_zip_output_text(
    _: &[u8],
    _: &mut Vec<String>,
    _: &Context,
) -> Result<String> {
    Ok(String::new())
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
            let (count, text) = collect_zip_xml(&mut archive, &names, 1, check)?;
            if count > 0 {
                ctx.record_text_part(
                    "worksheets",
                    Some("xl/worksheets"),
                    count,
                    &text,
                    "source-body-lost",
                );
            }
            unverified = Some((PLUMB_XLSX, "opc-part"));
        }
        #[cfg(feature = "format-office")]
        FormatId::Odt => {
            inspect_odt(&mut archive, &names, check, ctx)?;
            unverified = Some((PLUMB_ODT, "archive-part"));
        }
        FormatId::Epub | FormatId::Epub2 | FormatId::Epub3 => {
            let (chapters, text) = collect_zip_xml(&mut archive, &names, 2, check)?;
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
fn inspect_docx(
    archive: &mut weavon_archive::zip::Archive<'_>,
    names: &[String],
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<Vec<(u8, String)>> {
    let rels = resolve_docx_rels(&mut |n| read_utf8(archive, n), check)?;
    let main = rel_part(&rels, REL_MAIN, "word/document.xml");

    let main_mode = match ctx.track_changes {
        weavon_core::TrackChanges::AcceptChanges => 5,
        weavon_core::TrackChanges::RejectChanges => 6,
        weavon_core::TrackChanges::AllChanges => 0,
    };
    if let Some(scan) = read_scan(archive, main, main_mode, check)? {
        ctx.record_text_part("body", Some(main), 1, &scan.text, "source-body-lost");
        if scan.tracked_changes > 0 {
            let count = cap_u32(scan.tracked_changes);
            if ctx.replayed {
                ctx.record_checked("tracked-changes", Some(main), count, true, None);
            } else if ctx.track_changes == weavon_core::TrackChanges::AllChanges {
                let text_kept =
                    scan.text.trim().is_empty() || ctx.view.contains_source_text(&scan.text);
                if text_kept && ctx.has_event("attributes-flattened") {
                    ctx.push_item(
                        "tracked-changes",
                        Some(main),
                        InventoryState::Changed,
                        count,
                        detail_text(DETAIL_VERIFIED),
                    );
                } else {
                    let ev = (!ctx.has_event("office-tracked-change-dropped"))
                        .then_some(("office-tracked-change-dropped", LossCategory::TrackedChange));
                    ctx.record_checked("tracked-changes", Some(main), count, text_kept, ev);
                }
            } else {
                ctx.record_checked("tracked-changes", Some(main), count, false, None);
            }
        }
    }

    let mut media_count = 0usize;
    for name in names {
        if name.starts_with("word/media/") {
            media_count += 1;
            continue;
        }
        let is_header = is_docx_hf(&rels, REL_HEADER, name, "word/header");
        let is_footer = is_docx_hf(&rels, REL_FOOTER, name, "word/footer");
        if !is_header && !is_footer {
            continue;
        }
        let Some(scan) = read_scan(archive, name, 0, check)? else {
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
    if let Some(scan) = read_scan(archive, comments, 0, check)?
        && scan.comments > 0
    {
        let kept = (ctx.replayed && ctx.view.has_zip_entry(comments))
            || (ctx.track_changes == weavon_core::TrackChanges::AllChanges
                && ctx.part_kept(comments, &scan.text));
        let ev = (!ctx.has_event("office-comment-dropped"))
            .then_some(("office-comment-dropped", LossCategory::Comment));
        ctx.record_checked("comments", Some(comments), cap_u32(scan.comments), kept, ev);
    }

    inspect_docx_notes(
        archive,
        &rels,
        REL_FOOTNOTES,
        "word/footnotes.xml",
        1,
        "footnotes",
        check,
        ctx,
    )?;
    inspect_docx_notes(
        archive,
        &rels,
        REL_ENDNOTES,
        "word/endnotes.xml",
        2,
        "endnotes",
        check,
        ctx,
    )?;

    if media_count > 0 {
        let kept =
            ctx.replayed || (!ctx.has_event("image-dropped") && !ctx.has_event("media-missing"));
        ctx.record_checked(
            "media",
            Some("word/media"),
            cap_u32(media_count),
            kept,
            None,
        );
    }

    Ok(rels)
}

#[cfg(feature = "format-office")]
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments, reason = "internal docx note helper")]
fn inspect_docx_notes(
    archive: &mut weavon_archive::zip::Archive<'_>,
    rels: &[(u8, String)],
    tag: u8,
    default: &str,
    mode: u8,
    kind: &str,
    check: Check<'_>,
    ctx: &mut InspectCtx<'_>,
) -> Result<()> {
    let part_name = rel_part(rels, tag, default);
    let Some(scan) = read_scan(archive, part_name, mode, check)? else {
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
        let kept = ctx.replayed || text.trim().is_empty() || ctx.view.contains_source_text(text);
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
        let Some(scan) = read_scan(archive, name, 0, check)? else {
            continue;
        };
        if comm {
            cm_n = cm_n.saturating_add(cap_u32(scan.comments));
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
    if let Some(scan) = read_scan(archive, "content.xml", 0, check)? {
        ctx.record_text_part(
            "body",
            Some("content.xml"),
            1,
            &scan.text,
            "source-body-lost",
        );
    }
    if let Some(xml) = read_utf8(archive, "styles.xml") {
        let h_text = scan_xml(&xml, 3, check)?.text;
        if !h_text.trim().is_empty() {
            ctx.record_text_part(
                "header",
                Some("styles.xml"),
                1,
                &h_text,
                "office-header-lost",
            );
        }
        let f_text = scan_xml(&xml, 4, check)?.text;
        if !f_text.trim().is_empty() {
            ctx.record_text_part(
                "footer",
                Some("styles.xml"),
                1,
                &f_text,
                "office-footer-lost",
            );
        }
    }
    Ok(())
}
