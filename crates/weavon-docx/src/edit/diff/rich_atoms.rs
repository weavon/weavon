use std::ops::Range;

use weavon_archive::xml::escape_xml_attr;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::Package;
use super::super::output::{push_parts, push_xml_text_preserve_cr};
use super::super::scan::WordPrefix;
use super::comments::carry_missing_namespaces;
use super::inspect::{
    HyperlinkTarget, NsPair, RelLookup, append_hyperlink_target, append_std_tag, decode_xml_attr,
    find_attr, local, parse_hyperlink_target, patch_err_cold, patch_err_parts, push_digest_hex,
    push_xml_ref, read_token,
};
use super::plan::tokenize;

#[derive(Debug, Clone)]
pub(super) enum InlineAtom {
    Text {
        rpr_xml: String,
        rpr_key: Sha256Digest,
        text: String,
    },
    Leaf {
        rpr_xml: String,
        rpr_key: Sha256Digest,
        raw_tag: String,
        key: Sha256Digest,
    },
    Math {
        raw_xml: String,
        key: Sha256Digest,
    },
    Hyperlink {
        open_tag: String,
        close_tag: String,
        rid_val_range: Option<Range<usize>>,
        target: HyperlinkTarget,
        inner_xml: String,
        key: Sha256Digest,
    },
    SimpleField {
        open_tag: String,
        close_tag: String,
        inner_xml: String,
        key: Sha256Digest,
    },
    Image {
        raw_xml: String,
        embed_val_range: Range<usize>,
        target_path: String,
        digest: Sha256Digest,
    },
    Bookmark {
        raw_xml: String,
    },
}

impl InlineAtom {
    pub(super) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Text {
                    rpr_key: a_k,
                    text: a_t,
                    ..
                },
                Self::Text {
                    rpr_key: b_k,
                    text: b_t,
                    ..
                },
            ) => a_k == b_k && a_t == b_t,
            (
                Self::Leaf {
                    rpr_key: a_k,
                    key: a_key,
                    ..
                },
                Self::Leaf {
                    rpr_key: b_k,
                    key: b_key,
                    ..
                },
            ) => a_k == b_k && a_key == b_key,
            (Self::Math { key: a, .. }, Self::Math { key: b, .. })
            | (Self::Hyperlink { key: a, .. }, Self::Hyperlink { key: b, .. })
            | (Self::SimpleField { key: a, .. }, Self::SimpleField { key: b, .. }) => a == b,
            (Self::Image { digest: a, .. }, Self::Image { digest: b, .. }) => a == b,
            (Self::Bookmark { raw_xml: a }, Self::Bookmark { raw_xml: b }) => a == b,
            _ => false,
        }
    }
}

#[inline(never)]
pub(super) fn parse_inline_atoms(
    part_path: &str,
    inner_xml: &str,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
    word_level: bool,
) -> EditResult<Vec<InlineAtom>> {
    let mut atoms = Vec::new();
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_open_end = 0usize;
    let mut elem_local = "";
    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, part_path)?;
        let end = scanner.position();
        let body = inner_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    elem_start = start;
                    elem_open_end = end;
                    elem_local = local(qname);
                }
                depth += 1;
            }
            Kind::Empty if depth == 0 => {
                let (qname, _) = xml_scan::split_name(body);
                let raw = &inner_xml[start..end];
                push_top_atom(
                    part_path,
                    local(qname),
                    (raw, raw, "", ""),
                    rels,
                    pkg,
                    word_level,
                    &mut atoms,
                )?;
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    push_top_atom(
                        part_path,
                        elem_local,
                        (
                            &inner_xml[elem_start..end],
                            &inner_xml[elem_start..elem_open_end],
                            &inner_xml[elem_open_end..start],
                            &inner_xml[start..end],
                        ),
                        rels,
                        pkg,
                        word_level,
                        &mut atoms,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(atoms)
}

#[inline(never)]
fn push_top_atom(
    part_path: &str,
    loc: &str,
    xml: (&str, &str, &str, &str),
    rels: &RelLookup,
    pkg: &mut Package<'_>,
    word_level: bool,
    atoms: &mut Vec<InlineAtom>,
) -> EditResult<()> {
    let (full, open, inner, close) = xml;
    let is_paired = !close.is_empty();
    match loc {
        "r" if is_paired => parse_run_atoms(part_path, full, rels, pkg, word_level, atoms)?,
        "r" => {}
        "oMath" | "oMathPara" if is_paired => atoms.push(InlineAtom::Math {
            raw_xml: full.to_owned(),
            key: canonical_fragment_digest(full),
        }),
        "hyperlink" if is_paired => {
            atoms.push(parse_hyperlink_atom(part_path, open, inner, close, rels)?);
        }
        "fldSimple" => atoms.push(InlineAtom::SimpleField {
            open_tag: open.to_owned(),
            close_tag: close.to_owned(),
            inner_xml: inner.to_owned(),
            key: canonical_fragment_digest(full),
        }),
        "bookmarkStart" | "bookmarkEnd" | "proofErr" => atoms.push(InlineAtom::Bookmark {
            raw_xml: full.to_owned(),
        }),
        other => {
            return Err(patch_err_parts(
                part_path,
                &[
                    crate::cold::get(crate::cold::DIFF_UNSUPPORTED_INLINE),
                    " ",
                    other,
                ],
            ));
        }
    }
    Ok(())
}

fn parse_hyperlink_atom(
    part_path: &str,
    open: &str,
    inner: &str,
    close: &str,
    rels: &RelLookup,
) -> EditResult<InlineAtom> {
    let mut open_scan = Scanner::new(open.as_bytes());
    let tok = read_token(&mut open_scan, part_path)?;
    let obody = open.get(tok.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(obody);
    let (rid_val_range, target) =
        parse_hyperlink_target(part_path, obody, tok.body.start, qname.len(), rels);
    let mut key_buf = String::from("link:");
    append_hyperlink_target(&mut key_buf, &target);
    key_buf.push('\0');
    push_digest_hex(&mut key_buf, &canonical_fragment_digest(inner));
    Ok(InlineAtom::Hyperlink {
        open_tag: open.to_owned(),
        close_tag: close.to_owned(),
        rid_val_range,
        target,
        inner_xml: inner.to_owned(),
        key: Sha256Digest::of(key_buf.as_bytes()),
    })
}

pub(super) enum ParsedRun<'a> {
    Plain {
        rpr_xml: String,
        rpr_key: Sha256Digest,
        parts: Vec<(bool, String)>,
    },
    CommentRef(String),
    Drawing {
        has_other: bool,
        blip: Option<(Range<usize>, String)>,
    },
    Unsupported(&'a str),
    NonEmptyLeaf,
}

#[inline(never)]
pub(super) fn parse_run_common<'a>(part_path: &str, run_xml: &'a str) -> EditResult<ParsedRun<'a>> {
    let mut scanner = Scanner::new(run_xml.as_bytes());
    let mut depth = 0usize;
    let mut rpr_start: Option<usize> = None;
    let mut rpr_xml = String::new();
    let mut rpr_key = Sha256Digest::of(b"");
    let mut in_t = false;
    let mut t_buf = String::new();
    let mut leaf_open: Option<usize> = None;
    let mut has_drawing = false;
    let mut blip: Option<(Range<usize>, String)> = None;
    let mut has_non_drawing = false;
    let mut only_ref: Option<String> = None;
    let mut has_non_ref = false;
    let mut unsupported: Option<&'a str> = None;
    let mut non_empty_leaf = false;
    let mut parts: Vec<(bool, String)> = Vec::new();

    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, part_path)?;
        let end = scanner.position();
        let body = run_xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let is_start = token.kind == Kind::Start;
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if leaf_open.is_some() {
                    if unsupported.is_none() {
                        unsupported = Some(loc);
                    }
                } else if depth == 1 {
                    match loc {
                        "rPr" => {
                            if is_start {
                                rpr_start = Some(start);
                            } else {
                                rpr_xml = run_xml[start..end].to_owned();
                                rpr_key = canonical_fragment_digest(&rpr_xml);
                            }
                        }
                        "commentReference" => {
                            if let Some((raw_id, _)) =
                                find_attr(body, body_start, qname.len(), "id")
                                && only_ref.is_none()
                            {
                                only_ref = Some(decode_xml_attr(raw_id).into_owned());
                            } else {
                                has_non_ref = true;
                            }
                            if unsupported.is_none() {
                                unsupported = Some(loc);
                            }
                        }
                        "t" => {
                            has_non_drawing = true;
                            has_non_ref = true;
                            if is_start {
                                in_t = true;
                                t_buf.clear();
                            }
                        }
                        "tab" | "br" | "cr" => {
                            has_non_drawing = true;
                            has_non_ref = true;
                            if is_start {
                                leaf_open = Some(start);
                            } else {
                                parts.push((false, run_xml[start..end].to_owned()));
                            }
                        }
                        "drawing" if is_start => {
                            has_drawing = true;
                            has_non_ref = true;
                        }
                        other => {
                            has_non_drawing = true;
                            has_non_ref = true;
                            if unsupported.is_none() {
                                unsupported = Some(other);
                            }
                        }
                    }
                } else if has_drawing
                    && loc == "blip"
                    && let Some((embed, range)) = find_attr(body, body_start, qname.len(), "embed")
                {
                    blip = Some((range, decode_xml_attr(embed).into_owned()));
                }
                if is_start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1 {
                    if let Some(rs) = rpr_start.take() {
                        rpr_xml = run_xml[rs..end].to_owned();
                        rpr_key = canonical_fragment_digest(&rpr_xml);
                    } else if in_t {
                        in_t = false;
                        if !t_buf.is_empty() {
                            parts.push((true, std::mem::take(&mut t_buf)));
                        }
                    } else if let Some(ls) = leaf_open.take() {
                        parts.push((false, run_xml[ls..end].to_owned()));
                    }
                }
            }
            Kind::Text | Kind::CData if in_t => t_buf.push_str(&xml_scan::normalize_text(body)),
            Kind::Reference if in_t => push_xml_ref(&mut t_buf, body),
            Kind::Text | Kind::CData if leaf_open.is_some() && !body.is_empty() => {
                non_empty_leaf = true;
            }
            Kind::Reference if leaf_open.is_some() => non_empty_leaf = true,
            _ => {}
        }
    }

    if !has_non_ref && let Some(id) = only_ref {
        return Ok(ParsedRun::CommentRef(id));
    }
    if let Some(loc) = unsupported {
        return Ok(ParsedRun::Unsupported(loc));
    }
    if non_empty_leaf {
        return Ok(ParsedRun::NonEmptyLeaf);
    }
    if has_drawing {
        return Ok(ParsedRun::Drawing {
            has_other: has_non_drawing,
            blip,
        });
    }
    Ok(ParsedRun::Plain {
        rpr_xml,
        rpr_key,
        parts,
    })
}

#[inline(never)]
fn parse_run_atoms(
    part_path: &str,
    run_xml: &str,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
    word_level: bool,
    out: &mut Vec<InlineAtom>,
) -> EditResult<()> {
    let parsed = parse_run_common(part_path, run_xml)?;
    match parsed {
        ParsedRun::Plain {
            rpr_xml,
            rpr_key,
            parts,
        } => {
            for (is_text, val) in parts {
                if is_text {
                    if !word_level {
                        out.push(InlineAtom::Text {
                            rpr_xml: rpr_xml.clone(),
                            rpr_key,
                            text: val,
                        });
                    } else {
                        for span in tokenize(&val) {
                            out.push(InlineAtom::Text {
                                rpr_xml: rpr_xml.clone(),
                                rpr_key,
                                text: val[span].to_owned(),
                            });
                        }
                    }
                } else {
                    let key = canonical_fragment_digest(&val);
                    out.push(InlineAtom::Leaf {
                        rpr_xml: rpr_xml.clone(),
                        rpr_key,
                        raw_tag: val,
                        key,
                    });
                }
            }
            Ok(())
        }
        ParsedRun::Drawing { has_other, blip } => {
            if has_other {
                return Err(patch_err_cold(
                    part_path,
                    crate::cold::DIFF_MIXED_TEXT_DRAWING,
                ));
            }
            let Some((embed_val_range, rid)) = blip else {
                return Err(patch_err_cold(part_path, crate::cold::DIFF_DRAWING_NO_REL));
            };
            let Some(target_path) = rels.internal_path(part_path, &rid) else {
                return Err(patch_err_cold(
                    part_path,
                    crate::cold::DIFF_DRAWING_UNRESOLVED,
                ));
            };
            let img_bytes = pkg
                .read_entry(&target_path)?
                .ok_or_else(|| DocxEditError::missing_part(&target_path))?;
            let digest = Sha256Digest::of(&img_bytes);
            out.push(InlineAtom::Image {
                raw_xml: run_xml.to_owned(),
                embed_val_range,
                target_path,
                digest,
            });
            Ok(())
        }
        ParsedRun::CommentRef(_) | ParsedRun::Unsupported(_) => {
            let loc = match parsed {
                ParsedRun::Unsupported(l) => l,
                _ => "commentReference",
            };
            Err(patch_err_parts(
                part_path,
                &[
                    crate::cold::get(crate::cold::DIFF_UNSUPPORTED_RUN),
                    " ",
                    loc,
                ],
            ))
        }
        ParsedRun::NonEmptyLeaf => Err(patch_err_cold(part_path, crate::cold::DIFF_NON_EMPTY_LEAF)),
    }
}

#[inline(never)]
pub(super) fn canonical_xml_digest(
    part_path: &str,
    xml: &str,
    mut resolve: Option<(&RelLookup, &mut Package<'_>)>,
) -> EditResult<Sha256Digest> {
    let mut out = String::with_capacity(xml.len());
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut depth = 0usize;
    let mut skip_depth: Option<usize> = None;
    loop {
        let token = if resolve.is_some() {
            read_token(&mut scanner, part_path)?
        } else {
            match scanner.read() {
                Ok(t) => t,
                Err(_) => break,
            }
        };
        let body = xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let is_start = token.kind == Kind::Start;
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if resolve.is_some()
                    && skip_depth.is_none()
                    && matches!(loc, "bookmarkStart" | "bookmarkEnd" | "proofErr")
                {
                    if is_start {
                        skip_depth = Some(depth);
                    }
                } else if skip_depth.is_none() {
                    if loc == "hyperlink"
                        && let Some((rels, _)) = resolve.as_ref()
                    {
                        let (_, target) =
                            parse_hyperlink_target(part_path, body, body_start, qname.len(), rels);
                        out.push_str("<hyperlink ");
                        append_hyperlink_target(&mut out, &target);
                        out.push('>');
                        if !is_start {
                            out.push_str("</hyperlink>");
                        }
                    } else if loc == "blip"
                        && let Some((rels, pkg)) = resolve.as_mut()
                    {
                        out.push_str("<blip:");
                        if let Some((embed, _)) = find_attr(body, body_start, qname.len(), "embed")
                            && let Some(target) =
                                rels.internal_path(part_path, decode_xml_attr(embed).as_ref())
                            && let Some(bytes) = pkg.read_entry(&target)?
                        {
                            push_digest_hex(&mut out, &Sha256Digest::of(&bytes));
                        }
                        out.push('>');
                        if !is_start {
                            out.push_str("</blip>");
                        }
                    } else {
                        append_std_tag(&mut out, loc, body, qname.len(), is_start);
                    }
                }
                if is_start {
                    depth += 1;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if skip_depth == Some(depth) {
                    skip_depth = None;
                } else if skip_depth.is_none() {
                    let loc = local(xml_scan::end_name(body));
                    push_parts(&mut out, &["</", loc, ">"]);
                }
            }
            Kind::Text | Kind::CData if skip_depth.is_none() => {
                out.push_str(&xml_scan::normalize_text(body));
            }
            Kind::Reference if skip_depth.is_none() => push_xml_ref(&mut out, body),
            _ => {}
        }
    }
    Ok(Sha256Digest::of(out.as_bytes()))
}

pub(super) fn canonical_fragment_digest(xml: &str) -> Sha256Digest {
    canonical_xml_digest("", xml, None).unwrap_or_else(|_| Sha256Digest::of(b""))
}

pub(super) fn to_deleted_runs(path: &str, xml: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut math_depth = 0usize;
    let mut out = String::with_capacity(xml.len() + 16);
    let mut cursor = 0usize;
    loop {
        let token = read_token(&mut scanner, path)?;
        let body = xml.get(token.body.clone()).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if matches!(loc, "oMath" | "oMathPara") && token.kind == Kind::Start {
                    math_depth += 1;
                    continue;
                }
                if math_depth == 0
                    && let Some(new_local) = deleted_run_local(loc)
                {
                    let prefix_len = qname.len() - loc.len();
                    let name_start = token.body.start;
                    let local_start = name_start + prefix_len;
                    out.push_str(&xml[cursor..local_start]);
                    out.push_str(new_local);
                    cursor = name_start + qname.len();
                }
            }
            Kind::End => {
                let qname = xml_scan::end_name(body);
                let loc = local(qname);
                if matches!(loc, "oMath" | "oMathPara") {
                    math_depth = math_depth.saturating_sub(1);
                    continue;
                }
                if math_depth == 0
                    && let Some(new_local) = deleted_run_local(loc)
                {
                    let prefix_len = qname.len() - loc.len();
                    let name_offset = body.find(qname).unwrap_or(0);
                    let local_start = token.body.start + name_offset + prefix_len;
                    out.push_str(&xml[cursor..local_start]);
                    out.push_str(new_local);
                    cursor = local_start + loc.len();
                }
            }
            _ => {}
        }
    }
    out.push_str(&xml[cursor..]);
    Ok(out)
}

fn deleted_run_local(loc: &str) -> Option<&'static str> {
    match loc {
        "t" => Some("delText"),
        "instrText" => Some("delInstrText"),
        _ => None,
    }
}

pub(super) fn split_leading_fld_data<'a>(
    path: &str,
    inner_xml: &'a str,
) -> EditResult<(Option<&'a str>, &'a str)> {
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut data_start: Option<usize> = None;
    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, path)?;
        let end = scanner.position();
        let body = inner_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => return Ok((None, inner_xml)),
            Kind::Comment => {}
            Kind::Text if data_start.is_none() => {
                if !body.trim().is_empty() {
                    return Ok((None, inner_xml));
                }
            }
            Kind::Empty if data_start.is_none() => {
                let (qname, _) = xml_scan::split_name(body);
                if local(qname) == "fldData" {
                    return Ok((Some(&inner_xml[start..end]), &inner_xml[end..]));
                }
                return Ok((None, inner_xml));
            }
            Kind::Start => {
                if data_start.is_none() {
                    let (qname, _) = xml_scan::split_name(body);
                    if local(qname) != "fldData" {
                        return Ok((None, inner_xml));
                    }
                    data_start = Some(start);
                }
                depth += 1;
            }
            Kind::End if data_start.is_some() => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let Some(ds) = data_start else {
                        return Ok((None, inner_xml));
                    };
                    return Ok((Some(&inner_xml[ds..end]), &inner_xml[end..]));
                }
            }
            _ => {}
        }
    }
}

#[inline(never)]
pub(super) fn append_tracked_simple_field(
    path: &str,
    open_tag: &str,
    inner_xml: &str,
    convert_to_del_text: bool,
    word: &WordPrefix,
    ns: NsPair<'_>,
    run_batch: &mut String,
) -> EditResult<()> {
    let mut open_scan = Scanner::new(open_tag.as_bytes());
    let tok = read_token(&mut open_scan, path)?;
    let body = open_tag.get(tok.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(body);
    let instr_raw = find_attr(body, tok.body.start, qname.len(), "instr")
        .map(|(v, _)| v)
        .unwrap_or_default();
    let fld_lock = find_attr(body, tok.body.start, qname.len(), "fldLock").map(|(v, _)| v);
    let dirty = find_attr(body, tok.body.start, qname.len(), "dirty").map(|(v, _)| v);
    let p = word.prefix.as_str();
    let (fld_data, result_xml) = split_leading_fld_data(path, inner_xml)?;

    push_parts(
        run_batch,
        &["<", p, "r><", p, "fldChar ", p, "fldCharType=\"begin\""],
    );
    for (attr_name, val) in [("fldLock", fld_lock), ("dirty", dirty)] {
        if let Some(raw) = val {
            let decoded = decode_xml_attr(raw);
            push_parts(run_batch, &[" ", p, attr_name, "=\""]);
            escape_xml_attr(decoded.as_ref(), run_batch);
            run_batch.push('"');
        }
    }
    if let Some(data_xml) = fld_data {
        let carried = carry_missing_namespaces(path, data_xml, ns.0, ns.1)?;
        push_parts(run_batch, &[">", &carried, "</", p, "fldChar></", p, "r>"]);
    } else {
        push_parts(run_batch, &["/><", "/", p, "r>"]);
    }

    let instr_elem = if convert_to_del_text {
        "delInstrText"
    } else {
        "instrText"
    };
    push_parts(
        run_batch,
        &["<", p, "r><", p, instr_elem, " xml:space=\"preserve\">"],
    );
    let instr_decoded = decode_xml_attr(instr_raw);
    push_xml_text_preserve_cr(instr_decoded.as_ref(), run_batch);
    push_parts(run_batch, &["</", p, instr_elem, "></", p, "r>"]);

    if !result_xml.trim().is_empty() {
        push_fld_char_empty(p, "separate", run_batch);
        append_tracked_field_inner(
            &TrackedFieldCtx {
                path,
                convert_to_del_text,
                word,
                ns,
            },
            result_xml,
            run_batch,
        )?;
    }

    push_fld_char_empty(p, "end", run_batch);
    Ok(())
}

fn push_fld_char_empty(p: &str, kind: &str, out: &mut String) {
    push_parts(
        out,
        &[
            "<",
            p,
            "r><",
            p,
            "fldChar ",
            p,
            "fldCharType=\"",
            kind,
            "\"/></",
            p,
            "r>",
        ],
    );
}

fn append_tracked_field_inner(
    ctx: &TrackedFieldCtx<'_>,
    inner_xml: &str,
    run_batch: &mut String,
) -> EditResult<()> {
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_open_end = 0usize;
    let mut elem_local = "";

    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, ctx.path)?;
        let end = scanner.position();
        let body = inner_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    elem_start = start;
                    elem_open_end = end;
                    elem_local = local(qname);
                }
                depth += 1;
            }
            Kind::Empty => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    let raw = &inner_xml[start..end];
                    append_tracked_field_child(ctx, local(qname), raw, raw, "", false, run_batch)?;
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    append_tracked_field_child(
                        ctx,
                        elem_local,
                        &inner_xml[elem_start..end],
                        &inner_xml[elem_start..elem_open_end],
                        &inner_xml[elem_open_end..start],
                        true,
                        run_batch,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

struct TrackedFieldCtx<'a> {
    path: &'a str,
    convert_to_del_text: bool,
    word: &'a WordPrefix,
    ns: NsPair<'a>,
}

#[inline(never)]
fn append_tracked_field_child(
    ctx: &TrackedFieldCtx<'_>,
    loc: &str,
    full_xml: &str,
    open_tag: &str,
    inner: &str,
    is_paired: bool,
    run_batch: &mut String,
) -> EditResult<()> {
    match loc {
        "fldSimple" => append_tracked_simple_field(
            ctx.path,
            open_tag,
            inner,
            ctx.convert_to_del_text,
            ctx.word,
            ctx.ns,
            run_batch,
        ),
        "hyperlink" => Err(patch_err_cold(ctx.path, crate::cold::DIFF_FIELD_HYPERLINK)),
        "fldData" => Err(patch_err_cold(ctx.path, crate::cold::DIFF_FIELD_DATA_BAD)),
        _ => {
            let carried = carry_missing_namespaces(ctx.path, full_xml, ctx.ns.0, ctx.ns.1)?;
            if is_paired && ctx.convert_to_del_text {
                run_batch.push_str(&to_deleted_runs(ctx.path, &carried)?);
            } else {
                run_batch.push_str(&carried);
            }
            Ok(())
        }
    }
}
