use std::ops::Range;

use weavon_ast::SortCold as _;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::xml_scan::{self, Attributes, Kind, Scanner};

use super::super::error::{DocxEditError, EditResult};
use super::super::index::Package;
use super::super::output::{concat_parts, push_parts};
use super::super::scan::WordPrefix;
use super::comments::carry_missing_namespaces;
use super::inspect::{HyperlinkTarget, RelLookup, find_attr, local};
use super::plan::tokenize;

#[derive(Debug, Clone)]
pub(super) enum InlineAtom {
    Text {
        rpr_xml: String,
        rpr_key: String,
        text: String,
    },
    Tab {
        rpr_xml: String,
        rpr_key: String,
    },
    Br {
        rpr_xml: String,
        rpr_key: String,
        raw_tag: String,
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
            (Self::Tab { rpr_key: a, .. }, Self::Tab { rpr_key: b, .. }) => a == b,
            (
                Self::Br {
                    rpr_key: a_k,
                    raw_tag: a_t,
                    ..
                },
                Self::Br {
                    rpr_key: b_k,
                    raw_tag: b_t,
                    ..
                },
            ) => a_k == b_k && a_t == b_t,
            (Self::Math { key: a, .. }, Self::Math { key: b, .. })
            | (Self::Hyperlink { key: a, .. }, Self::Hyperlink { key: b, .. })
            | (Self::SimpleField { key: a, .. }, Self::SimpleField { key: b, .. }) => a == b,
            (Self::Image { digest: a, .. }, Self::Image { digest: b, .. }) => a == b,
            (Self::Bookmark { raw_xml: a }, Self::Bookmark { raw_xml: b }) => a == b,
            _ => false,
        }
    }
}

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
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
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
                    let loc = local(qname);
                    if matches!(loc, "bookmarkStart" | "bookmarkEnd" | "proofErr") {
                        atoms.push(InlineAtom::Bookmark {
                            raw_xml: inner_xml[start..end].to_owned(),
                        });
                    } else if loc == "fldSimple" {
                        let raw = &inner_xml[start..end];
                        atoms.push(InlineAtom::SimpleField {
                            open_tag: raw.to_owned(),
                            close_tag: String::new(),
                            inner_xml: String::new(),
                            key: canonical_fragment_digest(raw),
                        });
                    } else if loc == "r" {
                        continue;
                    } else {
                        return Err(DocxEditError::verify_owned(
                            Some(part_path),
                            concat_parts(&[
                                "Cannot patch Word comparison: unsupported inline element ",
                                loc,
                            ]),
                        ));
                    }
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let full = &inner_xml[elem_start..end];
                    match elem_local {
                        "r" => parse_run_atoms(part_path, full, rels, pkg, word_level, &mut atoms)?,
                        "oMath" | "oMathPara" => {
                            let key = canonical_fragment_digest(full);
                            atoms.push(InlineAtom::Math {
                                raw_xml: full.to_owned(),
                                key,
                            });
                        }
                        "hyperlink" => {
                            let open = &inner_xml[elem_start..elem_open_end];
                            let inner = &inner_xml[elem_open_end..start];
                            let close = &inner_xml[start..end];
                            atoms.push(parse_hyperlink_atom(
                                part_path, elem_start, open, inner, close, rels,
                            )?);
                        }
                        "fldSimple" => {
                            let open = &inner_xml[elem_start..elem_open_end];
                            let inner = &inner_xml[elem_open_end..start];
                            let close = &inner_xml[start..end];
                            let key = canonical_fragment_digest(full);
                            atoms.push(InlineAtom::SimpleField {
                                open_tag: open.to_owned(),
                                close_tag: close.to_owned(),
                                inner_xml: inner.to_owned(),
                                key,
                            });
                        }
                        "bookmarkStart" | "bookmarkEnd" | "proofErr" => {
                            atoms.push(InlineAtom::Bookmark {
                                raw_xml: full.to_owned(),
                            });
                        }
                        other => {
                            return Err(DocxEditError::verify_owned(
                                Some(part_path),
                                concat_parts(&[
                                    "Cannot patch Word comparison: unsupported inline element ",
                                    other,
                                ]),
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(atoms)
}

fn parse_hyperlink_atom(
    part_path: &str,
    elem_start: usize,
    open: &str,
    inner: &str,
    close: &str,
    rels: &RelLookup,
) -> EditResult<InlineAtom> {
    let mut open_scan = Scanner::new(open.as_bytes());
    let tok = open_scan
        .read()
        .map_err(|e| DocxEditError::malformed(part_path, elem_start, e.message()))?;
    let obody = open.get(tok.body.clone()).unwrap_or_default();
    let (qname, _) = xml_scan::split_name(obody);
    let rid_found = find_attr(obody, tok.body.start, qname.len(), "id");
    let rid = rid_found.as_ref().map(|(v, _)| *v);
    let rid_val_range = rid_found.map(|(_, r)| r);
    let anchor = find_attr(obody, tok.body.start, qname.len(), "anchor").map(|(v, _)| v.to_owned());
    let (resolved, external) = rid
        .and_then(|id| rels.hyperlink_target(part_path, id))
        .map_or((None, false), |(t, ext)| (Some(t), ext));
    let target = HyperlinkTarget {
        target: resolved,
        external,
        anchor,
    };
    let mut key_buf = String::from("link:");
    if let Some(t) = &target.target {
        key_buf.push_str(if target.external { "ext:" } else { "int:" });
        key_buf.push_str(t);
    }
    if let Some(a) = &target.anchor {
        key_buf.push('#');
        key_buf.push_str(a);
    }
    key_buf.push('\0');
    key_buf.push_str(&canonical_fragment_digest(inner).to_string());
    Ok(InlineAtom::Hyperlink {
        open_tag: open.to_owned(),
        close_tag: close.to_owned(),
        rid_val_range,
        target,
        inner_xml: inner.to_owned(),
        key: Sha256Digest::of(key_buf.as_bytes()),
    })
}

fn parse_run_atoms(
    part_path: &str,
    run_xml: &str,
    rels: &RelLookup,
    pkg: &mut Package<'_>,
    word_level: bool,
    out: &mut Vec<InlineAtom>,
) -> EditResult<()> {
    let mut scanner = Scanner::new(run_xml.as_bytes());
    let mut depth = 0usize;
    let mut rpr_start: Option<usize> = None;
    let mut rpr_xml = String::new();
    let mut rpr_key = String::new();
    let mut in_t = false;
    let mut t_buf = String::new();
    let mut has_drawing = false;
    let mut blip: Option<(Range<usize>, String)> = None;
    let mut has_non_drawing_content = false;

    let push_text_tokens = |text: &str, rpr_xml: &str, rpr_key: &str, out: &mut Vec<InlineAtom>| {
        if text.is_empty() {
            return;
        }
        if !word_level {
            out.push(InlineAtom::Text {
                rpr_xml: rpr_xml.to_owned(),
                rpr_key: rpr_key.to_owned(),
                text: text.to_owned(),
            });
            return;
        }
        for span in tokenize(text) {
            out.push(InlineAtom::Text {
                rpr_xml: rpr_xml.to_owned(),
                rpr_key: rpr_key.to_owned(),
                text: text[span].to_owned(),
            });
        }
    };

    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(part_path, start, e.message()))?;
        let end = scanner.position();
        let body = run_xml.get(token.body.clone()).unwrap_or_default();
        let body_start = token.body.start;
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 1 {
                    match loc {
                        "rPr" => rpr_start = Some(start),
                        "t" => {
                            in_t = true;
                            t_buf.clear();
                            has_non_drawing_content = true;
                        }
                        "drawing" => has_drawing = true,
                        other => {
                            return Err(DocxEditError::verify_owned(
                                Some(part_path),
                                concat_parts(&[
                                    "Cannot patch Word comparison: unsupported run element ",
                                    other,
                                ]),
                            ));
                        }
                    }
                } else if has_drawing
                    && loc == "blip"
                    && let Some((embed, range)) = find_attr(body, body_start, qname.len(), "embed")
                {
                    blip = Some((range, embed.to_owned()));
                }
                depth += 1;
            }
            Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                let loc = local(qname);
                if depth == 1 {
                    match loc {
                        "rPr" => {
                            rpr_xml = run_xml[start..end].to_owned();
                            rpr_key = canonical_fragment_digest(&rpr_xml).to_string();
                        }
                        "t" => has_non_drawing_content = true,
                        "tab" => {
                            has_non_drawing_content = true;
                            out.push(InlineAtom::Tab {
                                rpr_xml: rpr_xml.clone(),
                                rpr_key: rpr_key.clone(),
                            });
                        }
                        "br" | "cr" => {
                            has_non_drawing_content = true;
                            out.push(InlineAtom::Br {
                                rpr_xml: rpr_xml.clone(),
                                rpr_key: rpr_key.clone(),
                                raw_tag: run_xml[start..end].to_owned(),
                            });
                        }
                        other => {
                            return Err(DocxEditError::verify_owned(
                                Some(part_path),
                                concat_parts(&[
                                    "Cannot patch Word comparison: unsupported run element ",
                                    other,
                                ]),
                            ));
                        }
                    }
                } else if has_drawing
                    && loc == "blip"
                    && let Some((embed, range)) = find_attr(body, body_start, qname.len(), "embed")
                {
                    blip = Some((range, embed.to_owned()));
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 1 {
                    if let Some(rs) = rpr_start.take() {
                        rpr_xml = run_xml[rs..end].to_owned();
                        rpr_key = canonical_fragment_digest(&rpr_xml).to_string();
                    } else if in_t {
                        in_t = false;
                        push_text_tokens(&t_buf, &rpr_xml, &rpr_key, out);
                        t_buf.clear();
                    }
                }
            }
            Kind::Text | Kind::CData if in_t => t_buf.push_str(body),
            Kind::Reference if in_t => {
                if let Some(ch) = decode_xml_ref(body) {
                    t_buf.push(ch);
                }
            }
            _ => {}
        }
    }

    if has_drawing {
        if has_non_drawing_content {
            return Err(DocxEditError::verify_owned(
                Some(part_path),
                "Cannot patch Word comparison: mixed text and drawing run".to_owned(),
            ));
        }
        let Some((embed_val_range, rid)) = blip else {
            return Err(DocxEditError::verify_owned(
                Some(part_path),
                "Cannot patch Word comparison: drawing without image relationship".to_owned(),
            ));
        };
        let Some(target_path) = rels.internal_path(part_path, &rid) else {
            return Err(DocxEditError::verify_owned(
                Some(part_path),
                "Cannot patch Word comparison: unresolved drawing image".to_owned(),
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
    }
    Ok(())
}

fn decode_xml_ref(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "apos" => Some('\''),
        "quot" => Some('"'),
        _ => {
            let num = name.strip_prefix('#')?;
            let (digits, radix) = match num.strip_prefix('x') {
                Some(hex) => (hex, 16),
                None => (num, 10),
            };
            u32::from_str_radix(digits, radix)
                .ok()
                .and_then(char::from_u32)
        }
    }
}

fn canonical_fragment_digest(xml: &str) -> Sha256Digest {
    let mut out = String::with_capacity(xml.len());
    let mut scanner = Scanner::new(xml.as_bytes());
    while let Ok(token) = scanner.read() {
        let body = xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start | Kind::Empty => {
                let (qname, _) = xml_scan::split_name(body);
                out.push('<');
                out.push_str(local(qname));
                let mut attrs = Attributes::new(body, qname.len());
                let mut pairs: Vec<(&str, &str)> = Vec::new();
                while let Ok(Some(attr)) = attrs.read() {
                    if attr.name == "xmlns" || attr.name.starts_with("xmlns:") {
                        continue;
                    }
                    let al = local(attr.name);
                    if al == "space" && attr.name == "xml:space" {
                        continue;
                    }
                    if al.starts_with("rsid") || al == "paraId" || al == "textId" {
                        continue;
                    }
                    pairs.push((al, attr.value));
                }
                pairs.sort_cold();
                for (k, v) in pairs {
                    out.push(' ');
                    out.push_str(k);
                    out.push('=');
                    out.push_str(v);
                }
                out.push('>');
            }
            Kind::End => out.push_str("</>"),
            Kind::Text | Kind::Reference | Kind::CData => out.push_str(body),
            _ => {}
        }
    }
    Sha256Digest::of(out.as_bytes())
}

pub(super) fn to_deleted_runs(path: &str, xml: &str) -> EditResult<String> {
    let mut scanner = Scanner::new(xml.as_bytes());
    let mut math_depth = 0usize;
    let mut out = String::with_capacity(xml.len() + 16);
    let mut cursor = 0usize;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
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

fn split_leading_fld_data<'a>(
    path: &str,
    inner_xml: &'a str,
) -> EditResult<(Option<&'a str>, &'a str)> {
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut data_start: Option<usize> = None;
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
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

#[allow(
    clippy::too_many_arguments,
    reason = "converts a simple field into complex field runs inside a tracked revision"
)]
pub(super) fn append_tracked_simple_field(
    path: &str,
    open_tag: &str,
    inner_xml: &str,
    convert_to_del_text: bool,
    word: &WordPrefix,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
    run_batch: &mut String,
) -> EditResult<()> {
    let mut open_scan = Scanner::new(open_tag.as_bytes());
    let tok = open_scan
        .read()
        .map_err(|e| DocxEditError::malformed(path, 0, e.message()))?;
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
    if let Some(lock) = fld_lock {
        push_parts(run_batch, &[" ", p, "fldLock=\"", lock, "\""]);
    }
    if let Some(d) = dirty {
        push_parts(run_batch, &[" ", p, "dirty=\"", d, "\""]);
    }
    if let Some(data_xml) = fld_data {
        let carried = carry_missing_namespaces(path, data_xml, new_bindings, old_bindings)?;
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
    if instr_raw.contains("]]>") {
        run_batch.push_str(&instr_raw.replace("]]>", "]]&gt;"));
    } else {
        run_batch.push_str(instr_raw);
    }
    push_parts(run_batch, &["</", p, instr_elem, "></", p, "r>"]);

    if !result_xml.trim().is_empty() {
        push_parts(
            run_batch,
            &[
                "<",
                p,
                "r><",
                p,
                "fldChar ",
                p,
                "fldCharType=\"separate\"/></",
                p,
                "r>",
            ],
        );
        append_tracked_field_inner(
            path,
            result_xml,
            convert_to_del_text,
            word,
            new_bindings,
            old_bindings,
            run_batch,
        )?;
    }

    push_parts(
        run_batch,
        &[
            "<",
            p,
            "r><",
            p,
            "fldChar ",
            p,
            "fldCharType=\"end\"/></",
            p,
            "r>",
        ],
    );
    Ok(())
}

fn append_tracked_field_inner(
    path: &str,
    inner_xml: &str,
    convert_to_del_text: bool,
    word: &WordPrefix,
    new_bindings: &[(&str, &str)],
    old_bindings: &[(&str, &str)],
    run_batch: &mut String,
) -> EditResult<()> {
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_open_end = 0usize;
    let mut elem_local = "";

    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|e| DocxEditError::malformed(path, start, e.message()))?;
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
                    let loc = local(qname);
                    let raw = &inner_xml[start..end];
                    if loc == "fldSimple" {
                        append_tracked_simple_field(
                            path,
                            raw,
                            "",
                            convert_to_del_text,
                            word,
                            new_bindings,
                            old_bindings,
                            run_batch,
                        )?;
                    } else if loc == "hyperlink" {
                        return Err(DocxEditError::verify_owned(
                            Some(path),
                            "Cannot patch Word comparison: simple field contains a hyperlink inside a tracked revision".to_owned(),
                        ));
                    } else if loc == "fldData" {
                        return Err(DocxEditError::verify_owned(
                            Some(path),
                            "Cannot patch Word comparison: simple field contains misplaced or duplicate field data".to_owned(),
                        ));
                    } else {
                        let carried =
                            carry_missing_namespaces(path, raw, new_bindings, old_bindings)?;
                        run_batch.push_str(&carried);
                    }
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if elem_local == "fldSimple" {
                        append_tracked_simple_field(
                            path,
                            &inner_xml[elem_start..elem_open_end],
                            &inner_xml[elem_open_end..start],
                            convert_to_del_text,
                            word,
                            new_bindings,
                            old_bindings,
                            run_batch,
                        )?;
                    } else if elem_local == "hyperlink" {
                        return Err(DocxEditError::verify_owned(
                            Some(path),
                            "Cannot patch Word comparison: simple field contains a hyperlink inside a tracked revision".to_owned(),
                        ));
                    } else if elem_local == "fldData" {
                        return Err(DocxEditError::verify_owned(
                            Some(path),
                            "Cannot patch Word comparison: simple field contains misplaced or duplicate field data".to_owned(),
                        ));
                    } else {
                        let raw = &inner_xml[elem_start..end];
                        let carried =
                            carry_missing_namespaces(path, raw, new_bindings, old_bindings)?;
                        let transformed = if convert_to_del_text {
                            to_deleted_runs(path, &carried)?
                        } else {
                            carried
                        };
                        run_batch.push_str(&transformed);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}
