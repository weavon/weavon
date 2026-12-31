//! Independent ZIP/OPC source inventory for DOCX, PPTX, XLSX, ODT, and EPUB.

use weavon_core::{Context, FormatId, Result};

use super::super::SourceInput;
use super::super::xml_ns::{Check, NsKind, XmlEvent, decode_xml_text, walk_xml};
#[cfg(feature = "format-office")]
use super::super::xml_ns::{
    REL_COMMENTS, REL_ENDNOTES, REL_FOOTER, REL_FOOTNOTES, REL_HEADER, REL_MAIN, rel_part,
    resolve_docx_rels,
};
#[cfg(any(feature = "format-office", feature = "format-html"))]
use super::super::{InventoryState, LossCategory};
use super::InspectCtx;
use super::TextScan;
#[cfg(feature = "format-office")]
use super::{DETAIL_EXCLUDED, DETAIL_NOT_VERIFIED, DETAIL_VERIFIED, cap_u32, detail_text};

#[derive(Default)]
pub(super) struct ZipOutput {
    pub(super) text: String,
    pub(super) links: Vec<String>,
    pub(super) image_count: usize,
    pub(super) math_count: usize,
    pub(super) table_count: usize,
    pub(super) tracked_change_markers: usize,
    pub(super) comment_markers: usize,
    pub(super) attr_values: Vec<String>,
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

#[derive(Default)]
struct XmlScan {
    text: String,
    meta_text: String,
    tracked_changes: usize,
    comments: usize,
    #[cfg(feature = "format-office")]
    notes: usize,
    #[cfg(feature = "format-office")]
    has_media: bool,
    #[cfg(feature = "format-office")]
    hidden_slide: bool,
    math_count: usize,
    table_count: usize,
    image_count: usize,
    links: Vec<String>,
    revision_attrs: Vec<String>,
    comment_attrs: Vec<String>,
}

#[cold]
#[inline(never)]
fn push_html_attr_keys(tag: &super::super::xml_ns::StartTag<'_, '_>, out: &mut Vec<String>) {
    for key in "data-author\0author\0data-date\0date".split('\0') {
        push_decoded_attr(tag.attr_ci(key), out);
    }
}

#[cold]
#[inline(never)]
fn push_decoded_attr(raw: Option<&str>, out: &mut Vec<String>) {
    if let Some(val) = raw
        && !val.trim().is_empty()
    {
        let mut decoded = String::new();
        decode_xml_text(val, &mut decoded);
        out.push(decoded);
    }
}

#[cold]
#[inline(never)]
pub(super) fn scan_html_text(html: &str, context: &Context) -> Result<TextScan> {
    #[cfg(not(test))]
    let check = context;
    #[cfg(test)]
    let check_fn = || context.check_deadline();
    #[cfg(test)]
    let check: Check<'_> = &check_fn;
    let x = scan_xml(html, 0, check)?;
    Ok(TextScan {
        body_text: x.text,
        meta_text: x.meta_text,
        links: x.links,
        image_count: x.image_count,
        math_count: x.math_count,
        math_text: String::new(),
        table_count: x.table_count,
        tracked_change_markers: x.tracked_changes,
        comment_markers: x.comments,
        attr_values: x.revision_attrs,
    })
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
/// 4 = ODF footers, 5 = skip `w:del`, 6 = skip `w:ins`, 7 = metadata part.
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
            if matches!(tag.ns, NsKind::Xhtml | NsKind::None)
                || weavon_ast::is_name!(
                    tag.local,
                    "p" | "br" | "cr" | "tab" | "tr" | "tc" | "li" | "c" | "row" | "si"
                )
            {
                out.text.push(' ');
            }
            match (tag.ns, tag.local) {
                (NsKind::Word, l)
                    if weavon_ast::is_name!(l, "ins" | "del" | "moveFrom" | "moveTo") =>
                {
                    out.tracked_changes += 1;
                    push_decoded_attr(
                        tag.attr_or_unqualified(NsKind::Word, "author"),
                        &mut out.revision_attrs,
                    );
                    push_decoded_attr(
                        tag.attr_or_unqualified(NsKind::Word, "date"),
                        &mut out.revision_attrs,
                    );
                }
                (NsKind::Word, "comment") => {
                    out.comments += 1;
                    push_decoded_attr(
                        tag.attr_or_unqualified(NsKind::Word, "author"),
                        &mut out.comment_attrs,
                    );
                    push_decoded_attr(
                        tag.attr_or_unqualified(NsKind::Word, "date"),
                        &mut out.comment_attrs,
                    );
                }
                (NsKind::Presentation, "cm") | (NsKind::OdfOffice, "annotation") => {
                    out.comments += 1;
                }
                (NsKind::OdfText, "changed-region") => {
                    out.tracked_changes += 1;
                }
                (NsKind::Math, "oMath") => out.math_count += 1,
                (_, l) if l.eq_ignore_ascii_case("math") => out.math_count += 1,
                (NsKind::Word, "tbl") | (NsKind::OdfTable, "table") | (NsKind::Drawing, "tbl") => {
                    out.table_count += 1
                }
                (NsKind::Word, "drawing")
                | (NsKind::Drawing, "blip")
                | (NsKind::Vml, "imagedata") => {
                    #[cfg(feature = "format-office")]
                    {
                        out.has_media = true;
                    }
                }
                (NsKind::Presentation, "sld") => {
                    #[cfg(feature = "format-office")]
                    {
                        out.hidden_slide =
                            matches!(tag.attr_unqualified("show"), Some("0" | "false"));
                    }
                }
                (NsKind::OdfText, "a") => {
                    push_decoded_attr(tag.attr_ci("href"), &mut out.links);
                }
                (NsKind::Xhtml | NsKind::None, l) => {
                    if l.eq_ignore_ascii_case("img") || l.eq_ignore_ascii_case("svg") {
                        out.image_count += 1;
                        if let Some(alt) = tag.attr_ci("alt") {
                            out.text.push(' ');
                            decode_xml_text(alt, &mut out.text);
                            out.text.push(' ');
                        }
                    } else if l.eq_ignore_ascii_case("a") {
                        push_decoded_attr(tag.attr_ci("href"), &mut out.links);
                    } else if l.eq_ignore_ascii_case("table") {
                        out.table_count += 1;
                    } else if l.eq_ignore_ascii_case("ins") || l.eq_ignore_ascii_case("del") {
                        out.tracked_changes += 1;
                        push_html_attr_keys(&tag, &mut out.revision_attrs);
                    } else if l.eq_ignore_ascii_case("meta") {
                        if tag
                            .attr_ci("name")
                            .is_some_and(|n| n.eq_ignore_ascii_case("author"))
                            && let Some(c) = tag.attr_ci("content")
                        {
                            decode_xml_text(c, &mut out.meta_text);
                            out.meta_text.push(' ');
                        }
                    } else if l.eq_ignore_ascii_case("span") || l.eq_ignore_ascii_case("div") {
                        if let Some(class) = tag.attr_ci("class") {
                            for word in class.split_ascii_whitespace() {
                                if word == "math" {
                                    out.math_count += 1;
                                } else if word == "insertion" || word == "deletion" {
                                    out.tracked_changes += 1;
                                } else if word == "comment-start" {
                                    out.comments += 1;
                                }
                            }
                        }
                        push_html_attr_keys(&tag, &mut out.revision_attrs);
                    }
                }
                _ => {}
            }
        }
        XmlEvent::Text(ancestors, text) => {
            let (ns, local) = ancestors
                .last()
                .map_or((NsKind::None, ""), |&(ns, l, _)| (ns, l));
            if mode == 7 {
                if matches!(local, "title" | "creator" | "subject" | "description") {
                    decode_xml_text(text, &mut out.text);
                    out.text.push(' ');
                }
                return;
            }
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
                    || l.eq_ignore_ascii_case("script")
                    || l.eq_ignore_ascii_case("style")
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
                NsKind::Other => matches!(local, "mi" | "mn" | "mtext"),
                _ => false,
            };
            if keep {
                if ns == NsKind::Other {
                    out.text.push(' ');
                }
                decode_xml_text(text, &mut out.text);
                if matches!(ns, NsKind::Xhtml | NsKind::None) {
                    out.text.push(' ');
                }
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
        let mode = if meta { 7 } else { 0 };
        if let Some(scan) = read_scan(&mut archive, name, mode, check)? {
            out.text.push_str(&scan.text);
            out.text.push(' ');
            out.links.extend(scan.links);
            out.image_count += scan.image_count;
            out.math_count += scan.math_count;
            out.table_count += scan.table_count;
            out.tracked_change_markers += scan.tracked_changes;
            out.comment_markers += scan.comments;
            out.attr_values.extend(scan.revision_attrs);
            out.attr_values.extend(scan.comment_attrs);
        }
    }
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
                    && let Some(scan) = read_scan(&mut archive, name, 0, check)?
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
    count: u32,
    ok: (bool, bool),
    attrs: &[String],
    drop: (&str, LossCategory),
    ctx: &mut InspectCtx<'_>,
) {
    let (kind, part) = target;
    let (text_ok, markers_ok) = ok;
    let (drop_code, drop_cat) = drop;
    let attrs_ok = attrs.iter().all(|val| ctx.view.has_attr_value(val));
    if text_ok && markers_ok && attrs_ok {
        ctx.record_checked(kind, Some(part), count, true, None);
    } else if text_ok && ctx.has_event("attributes-flattened") {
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
        weavon_core::TrackChanges::AcceptChanges => 5,
        weavon_core::TrackChanges::RejectChanges => 6,
        weavon_core::TrackChanges::AllChanges => 0,
    };
    if let Some(scan) = read_scan(archive, main, main_mode, check)? {
        let body_kept = ctx.record_text_part("body", Some(main), 1, &scan.text, "source-body-lost");
        if scan.tracked_changes > 0 {
            let count = cap_u32(scan.tracked_changes);
            if ctx.replayed {
                ctx.record_checked("tracked-changes", Some(main), count, true, None);
            } else if ctx.track_changes == weavon_core::TrackChanges::AllChanges {
                record_docx_annotation(
                    ("tracked-changes", main),
                    count,
                    (
                        body_kept,
                        ctx.view.tracked_change_markers >= scan.tracked_changes,
                    ),
                    &scan.revision_attrs,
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
        let count = cap_u32(scan.comments);
        if ctx.replayed && ctx.view.has_zip_entry(comments) {
            ctx.record_checked("comments", Some(comments), count, true, None);
        } else if ctx.track_changes == weavon_core::TrackChanges::AllChanges {
            let text_ok = ctx.part_kept(comments, &scan.text);
            record_docx_annotation(
                ("comments", comments),
                count,
                (text_ok, ctx.view.comment_markers >= scan.comments),
                &scan.comment_attrs,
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
        (REL_FOOTNOTES, "word/footnotes.xml", 1, "footnotes"),
        check,
        ctx,
    )?;
    inspect_docx_notes(
        archive,
        &rels,
        (REL_ENDNOTES, "word/endnotes.xml", 2, "endnotes"),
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
        for mode in 3..=4u8 {
            let (kind, code) = if mode == 3 {
                ("header", "office-header-lost")
            } else {
                ("footer", "office-footer-lost")
            };
            let text = scan_xml(&xml, mode, check)?.text;
            if !text.trim().is_empty() {
                ctx.record_text_part(kind, Some("styles.xml"), 1, &text, code);
            }
        }
    }
    Ok(())
}
