use super::graphics::image_file;
use super::*;
use weavon_ast::join_text;
use weavon_core::byte_source::SliceSource;
use weavon_core::shared::nfc;
use weavon_cos::{CosDoc, CosError, CosLimits, PdfAudit, audit_text};

/// Extracted text, metadata, annotations, structure-tree strings, and embedded
/// images from a PDF, used by `weavon redact --verify` to audit that zero
/// sensitive tokens or forbidden metadata survive in any PDF layer.
#[derive(Debug, Default)]
pub struct PdfAuditSurface {
    /// Total number of pages in the PDF.
    pub page_count: usize,
    /// Per-page extracted text layers `(1-based page, text)`, including artifact runs.
    pub page_texts: Vec<(usize, String)>,
    /// Per-page and Form XObject decoded text operands (never raw PDF operator keywords).
    pub raw_stream_texts: Vec<(usize, String)>,
    /// `/ActualText` entries `(location, value)` from content streams, `/Properties`, and structure tree.
    pub actual_texts: Vec<(String, String)>,
    /// `/Alt` and `/E` entries `(location, value)` from content streams, `/Properties`, and structure tree.
    pub alt_texts: Vec<(String, String)>,
    /// `/Info` dictionary string entries `(key, value)`.
    pub info_entries: Vec<(String, String)>,
    /// Raw XMP metadata XML from Catalog `/Metadata`, if present.
    pub xmp_metadata: Option<String>,
    /// Each other XMP metadata stream `(location, xml)`, such as the metadata of a page.
    pub extra_xmp: Vec<(String, String)>,
    /// Link annotation `/URI` and `/Contents` entries `(location, value)`.
    pub link_uris: Vec<(String, String)>,
    /// Embedded JPEG files `(location, bytes)` found in each image stream and inline image.
    pub embedded_jpegs: Vec<(String, Vec<u8>)>,
    /// Each text of the file that [`weavon_cos::audit_text`] finds, such as the strings, the names,
    /// the comments, the scripts, the XFA form and the attached files.
    pub hidden_texts: Vec<String>,
    /// Non-empty whenever any part of the PDF audit was truncated, undecodable, or hit a budget/limit.
    pub incomplete_reasons: Vec<String>,
}

pub(super) fn join_interpreted_runs(runs: &[TextRun]) -> String {
    let mut out = String::new();
    let mut prev: Option<&TextRun> = None;
    for run in runs {
        if let Some(p) = prev {
            let size = p.font_size.max(run.font_size).max(1.0);
            let same_line = (p.y - run.y).abs() <= 0.35 * size;
            if !same_line {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
            } else {
                let gap = run.x - p.end_x;
                if gap > 0.18 * size
                    && !out.ends_with(char::is_whitespace)
                    && !run.text.starts_with(char::is_whitespace)
                {
                    out.push(' ');
                }
            }
        }
        out.push_str(&run.text);
        prev = Some(run);
    }
    out
}

pub(super) fn collect_marked_dict_strings(
    doc: &mut Document<'_>,
    dict: &Dict,
    loc_prefix: &str,
    surface: &mut PdfAuditSurface,
) {
    if let Ok(Object::Str(raw)) = doc.lookup(dict, "ActualText") {
        let text = text_string(&raw);
        if !text.is_empty() {
            surface
                .actual_texts
                .push((join_text!(loc_prefix, ":ActualText"), text));
        }
    }
    if let Ok(Object::Str(raw)) = doc.lookup(dict, "Alt") {
        let text = text_string(&raw);
        if !text.is_empty() {
            surface
                .alt_texts
                .push((join_text!(loc_prefix, ":Alt"), text));
        }
    }
    if let Ok(Object::Str(raw)) = doc.lookup(dict, "E") {
        let text = text_string(&raw);
        if !text.is_empty() {
            surface.alt_texts.push((join_text!(loc_prefix, ":E"), text));
        }
    }
}

/// Scans a decoded content stream (page or Form XObject) and extracts ONLY decoded
/// text operands (`Tj`, `TJ`, `'`, `"`) and `/ActualText`/`/Alt`/`/E` property
/// dictionary strings — never raw PDF operator keywords such as `BT`, `ET`, or `Tf`.
pub(super) fn scan_audit_content_stream(
    doc: &mut Document<'_>,
    stream: &[u8],
    loc_prefix: &str,
    surface: &mut PdfAuditSurface,
) -> String {
    let mut text_out = String::new();
    let max_depth = doc.max_depth();
    let mut parser = Parser::new(stream, 0, max_depth);
    parser.lexer.max_tokens = MAX_CONTENT_TOKENS;
    let mut operands: Vec<Object> = Vec::new();
    let mut in_inline_dict = false;

    loop {
        let token = match parser.lexer.next() {
            Ok(Some(tok)) => tok,
            Ok(None) => break,
            Err(err) => {
                surface.incomplete_reasons.push(say!(
                    "{}: content stream tokenization failed or exceeded limit: {}",
                    loc_prefix,
                    err
                ));
                break;
            }
        };
        if in_inline_dict {
            if matches!(token, Token::Keyword(b"ID")) {
                in_inline_dict = false;
                skip_inline_image_data(&mut parser.lexer);
            }
            continue;
        }
        let Token::Keyword(op) = token else {
            match parser.object_from(token, 0) {
                Ok(obj) => {
                    if operands.len() < 256 {
                        operands.push(obj);
                    }
                }
                Err(err) => {
                    surface.incomplete_reasons.push(say!(
                        "{}: content stream operand parse failed: {}",
                        loc_prefix,
                        err
                    ));
                    break;
                }
            }
            continue;
        };
        match op {
            b"BI" => {
                in_inline_dict = true;
            }
            b"Tj" => {
                if let Some(bytes) = operands.last().and_then(Object::as_bytes) {
                    text_out.push_str(&text_string(bytes));
                }
            }
            b"'" | b"\"" => {
                if !text_out.is_empty() && !text_out.ends_with('\n') {
                    text_out.push('\n');
                }
                if let Some(bytes) = operands.last().and_then(Object::as_bytes) {
                    text_out.push_str(&text_string(bytes));
                }
            }
            b"TJ" => {
                if let Some(items) = operands.last().and_then(Object::as_array) {
                    for item in items.iter() {
                        match item {
                            Object::Str(bytes) => text_out.push_str(&text_string(bytes)),
                            other => {
                                if let Some(adj) = other.as_f64()
                                    && adj < -180.0
                                    && !text_out.is_empty()
                                    && !text_out.ends_with(char::is_whitespace)
                                {
                                    text_out.push(' ');
                                }
                            }
                        }
                    }
                }
            }
            b"Td" | b"TD" | b"Tm" | b"T*" | b"ET" => {
                if !text_out.is_empty() && !text_out.ends_with('\n') {
                    text_out.push('\n');
                }
            }
            b"BDC" | b"DP" => {
                if let Some(Object::Dict(dict)) = operands.get(1) {
                    collect_marked_dict_strings(doc, dict, loc_prefix, surface);
                }
            }
            _ => {}
        }
        operands.clear();
    }
    text_out
}

#[expect(
    clippy::too_many_arguments,
    reason = "recursive resource walk tracks document, page number, cycle/depth guards, and audit surface"
)]
pub(super) fn audit_resources_recursive(
    doc: &mut Document<'_>,
    resources: &Dict,
    page_num: usize,
    loc_prefix: &str,
    depth: usize,
    nodes_seen: &mut usize,
    visited_xobjects: &mut HashSet<u32>,
    visited_properties: &mut HashSet<u32>,
    surface: &mut PdfAuditSurface,
) {
    *nodes_seen += 1;
    if *nodes_seen > MAX_RESOURCE_NODES {
        surface.incomplete_reasons.push(say!(
            "{}: resource audit exceeded {}-node limit",
            loc_prefix,
            MAX_RESOURCE_NODES
        ));
        return;
    }
    if depth > MAX_XOBJECT_DEPTH {
        surface.incomplete_reasons.push(say!(
            "{}: Form XObject recursion exceeded {}-level limit",
            loc_prefix,
            MAX_XOBJECT_DEPTH
        ));
        return;
    }

    // 1. Inspect `/Properties` for `/ActualText`, `/Alt`, and `/E` marked-content dictionaries.
    match doc.lookup(resources, "Properties") {
        Ok(Object::Dict(props)) => {
            for (prop_name, prop_val) in props.iter() {
                if let Some(id) = prop_val.ref_id()
                    && !visited_properties.insert(id)
                {
                    continue;
                }
                match doc.resolve(prop_val) {
                    Ok(Object::Dict(prop_dict)) => {
                        let prop_loc = join_text!(loc_prefix, ":prop-", prop_name);
                        collect_marked_dict_strings(doc, &prop_dict, &prop_loc, surface);
                    }
                    Ok(_) => {}
                    Err(err) => surface.incomplete_reasons.push(say!(
                        "{}:prop-{}: could not resolve property dict: {}",
                        loc_prefix,
                        prop_name,
                        err
                    )),
                }
            }
        }
        Ok(_) => {}
        Err(err) => surface.incomplete_reasons.push(say!(
            "{}: could not resolve /Properties: {}",
            loc_prefix,
            err
        )),
    }

    // 2. Inspect `/XObject` for embedded JPEGs, image XMP metadata, and nested Form XObjects.
    match doc.lookup(resources, "XObject") {
        Ok(Object::Dict(xobj_dict)) => {
            for (name, val) in xobj_dict.iter() {
                if let Some(id) = val.ref_id()
                    && !visited_xobjects.insert(id)
                {
                    continue;
                }
                let xobj_loc = join_text!(loc_prefix, ":xobj-", name);
                let resolved = match doc.resolve(val) {
                    Ok(obj) => obj,
                    Err(err) => {
                        surface.incomplete_reasons.push(say!(
                            "{}: could not resolve XObject: {}",
                            xobj_loc,
                            err
                        ));
                        continue;
                    }
                };
                let Object::Stream(stream) = resolved else {
                    continue;
                };
                let subtype = doc
                    .lookup(&stream.dict, "Subtype")
                    .ok()
                    .and_then(|o| o.as_name().map(str::to_owned));
                match subtype.as_deref() {
                    Some("Image") => {
                        match image_file(doc, &stream, "DCTDecode") {
                            Some(Ok(jpeg)) => surface
                                .embedded_jpegs
                                .push((join_text!(loc_prefix, ":image-", name), jpeg)),
                            Some(Err(reason)) => surface.incomplete_reasons.push(say!(
                                "{}: the JPEG data does not decode: {}",
                                xobj_loc,
                                reason
                            )),
                            None => {}
                        }
                        extract_stream_xmp(
                            doc,
                            &stream.dict,
                            &join_text!(xobj_loc, ":xmp"),
                            surface,
                        );
                    }
                    Some("Form") => {
                        extract_stream_xmp(
                            doc,
                            &stream.dict,
                            &join_text!(xobj_loc, ":xmp"),
                            surface,
                        );
                        match doc.data(&stream, ": Form XObject stream ") {
                            Ok(form_bytes) => {
                                let form_text =
                                    scan_audit_content_stream(doc, &form_bytes, &xobj_loc, surface);
                                if !form_text.trim().is_empty() {
                                    surface.raw_stream_texts.push((page_num, form_text));
                                }
                            }
                            Err(reason) => surface
                                .incomplete_reasons
                                .push([xobj_loc.as_str(), &reason].concat()),
                        }
                        match doc.lookup(&stream.dict, "Resources") {
                            Ok(Object::Dict(sub_res)) => {
                                audit_resources_recursive(
                                    doc,
                                    &sub_res,
                                    page_num,
                                    &xobj_loc,
                                    depth + 1,
                                    nodes_seen,
                                    visited_xobjects,
                                    visited_properties,
                                    surface,
                                );
                            }
                            Ok(_) => {}
                            Err(err) => surface.incomplete_reasons.push(say!(
                                "{}: could not resolve Form /Resources: {}",
                                xobj_loc,
                                err
                            )),
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(_) => {}
        Err(err) => surface.incomplete_reasons.push(say!(
            "{}: could not resolve /XObject: {}",
            loc_prefix,
            err
        )),
    }
}

/// Returns the number of pages of a PDF.
pub fn pdf_page_count(bytes: &[u8]) -> Result<usize> {
    let context = Context::pure();
    Ok(Document::open(bytes, &context, &Password::default())?
        .pages()?
        .len())
}

/// Extracts all inspectable text, metadata, structure-tree, annotation, and
/// embedded JPEG surfaces from a PDF byte buffer for redaction verification.
pub fn extract_pdf_audit_surface(bytes: &[u8]) -> Result<PdfAuditSurface> {
    let context = Context::pure();
    let mut doc = Document::open(bytes, &context, &Password::default())?;
    let catalog = doc.catalog()?;
    let pages = doc.pages()?;
    let mut surface = PdfAuditSurface {
        page_count: pages.len(),
        ..PdfAuditSurface::default()
    };

    // Inspect Catalog `/Metadata` XMP stream and fail closed if present but undecodable.
    match doc.lookup(&catalog, "Metadata") {
        Ok(Object::Null) => {}
        Ok(Object::Stream(stream)) => match doc.data(&stream, "pdf:xmp: catalog /Metadata ") {
            Ok(decoded) => match decode_xmp_text(&decoded) {
                Some(xml) => surface.xmp_metadata = Some(xml),
                None => surface.incomplete_reasons.push(say!(
                    "pdf:xmp: catalog /Metadata stream is not valid UTF-8 or UTF-16"
                )),
            },
            Err(reason) => surface.incomplete_reasons.push(reason),
        },
        Ok(_) => {}
        Err(err) => surface.incomplete_reasons.push(say!(
            "pdf:xmp: could not resolve catalog /Metadata: {}",
            err
        )),
    }

    if let Some(info) = doc.info()? {
        for (key, val) in info.iter() {
            if let Ok(Object::Str(raw)) = doc.resolve(val) {
                let text = text_string(&raw);
                if !text.is_empty() {
                    surface.info_entries.push((key.clone(), text));
                }
            }
        }
    }

    let mut cache = ResourceCache::default();
    let mut budget = Budget::new(&context);
    let mut visited_xobjects: HashSet<u32> = HashSet::new();
    let mut visited_properties: HashSet<u32> = HashSet::new();
    let mut resource_nodes = 0usize;

    for (idx, page) in pages.iter().enumerate() {
        let page_num = idx + 1;
        let page_prefix = join_text!("pdf:page-", page_num);
        let interpreted = content::interpret(&mut doc, &mut cache, &mut budget, page)?;
        if interpreted.skipped_streams > 0 {
            surface.incomplete_reasons.push(say!(
                "{}: content interpreter skipped {} undecodable stream(s)",
                page_prefix,
                interpreted.skipped_streams
            ));
        }
        if interpreted.truncated {
            surface.incomplete_reasons.push(say!(
                "{}: content interpreter was truncated by page work limit",
                page_prefix
            ));
        }
        if budget.exhausted {
            surface.incomplete_reasons.push(say!(
                "{}: document content audit budget was exhausted",
                page_prefix
            ));
        }
        let page_text = join_interpreted_runs(&interpreted.runs);
        surface.page_texts.push((page_num, page_text));

        match page_content_bytes(&mut doc, page) {
            Ok(raw_stream) => {
                let decoded_operands =
                    scan_audit_content_stream(&mut doc, &raw_stream, &page_prefix, &mut surface);
                if !decoded_operands.trim().is_empty() {
                    surface.raw_stream_texts.push((page_num, decoded_operands));
                }
            }
            Err(reason) => {
                surface
                    .incomplete_reasons
                    .push(join_text!(page_prefix, ": ", reason));
            }
        }

        if let Ok(annots_obj) = doc.lookup(&page.dict, "Annots")
            && let Some(annots) = annots_obj.as_array()
        {
            for (aidx, annot) in annots.iter().enumerate() {
                let Ok(resolved) = doc.resolve(annot) else {
                    surface.incomplete_reasons.push(say!(
                        "{}:annot-{}: could not resolve annotation",
                        page_prefix,
                        aidx + 1
                    ));
                    continue;
                };
                let Some(dict) = resolved.as_dict() else {
                    continue;
                };
                if let Ok(Object::Str(raw)) = doc.lookup(dict, "Contents") {
                    let text = text_string(&raw);
                    if !text.is_empty() {
                        surface
                            .link_uris
                            .push((format!("{page_prefix}:annot-{}:Contents", aidx + 1), text));
                    }
                }
                if let Ok(act_obj) = doc.lookup(dict, "A")
                    && let Some(act) = act_obj.as_dict()
                    && let Ok(Object::Str(raw)) = doc.lookup(act, "URI")
                {
                    let uri = text_string(&raw);
                    if !uri.is_empty() {
                        surface
                            .link_uris
                            .push((format!("{page_prefix}:annot-{}:URI", aidx + 1), uri));
                    }
                }
            }
        }

        audit_resources_recursive(
            &mut doc,
            &page.resources,
            page_num,
            &page_prefix,
            0,
            &mut resource_nodes,
            &mut visited_xobjects,
            &mut visited_properties,
            &mut surface,
        );
    }

    // Walk structure tree for /ActualText, /Alt, and /E.
    if let Ok(root_obj) = doc.lookup(&catalog, "StructTreeRoot")
        && let Some(root) = root_obj.as_dict()
    {
        let mut visited: HashSet<u32> = HashSet::new();
        let mut nodes = 0usize;
        let mut stack: Vec<Object> = root.get("K").cloned().into_iter().collect();
        while let Some(item) = stack.pop() {
            nodes += 1;
            if nodes > MAX_STRUCT_NODES {
                surface.incomplete_reasons.push(say!(
                    "pdf:struct: structure tree traversal exceeded {}-node limit",
                    MAX_STRUCT_NODES
                ));
                break;
            }
            if let Some(id) = item.ref_id()
                && !visited.insert(id)
            {
                continue;
            }
            let resolved = match doc.resolve(&item) {
                Ok(obj) => obj,
                Err(err) => {
                    surface.incomplete_reasons.push(say!(
                        "pdf:struct: could not resolve structure tree node: {}",
                        err
                    ));
                    continue;
                }
            };
            match resolved {
                Object::Array(kids) => {
                    for kid in kids.iter().rev() {
                        stack.push(kid.clone());
                    }
                }
                Object::Dict(dict) => {
                    let tag = dict
                        .get("S")
                        .and_then(Object::as_name)
                        .unwrap_or("StructElem");
                    collect_marked_dict_strings(
                        &mut doc,
                        &dict,
                        &join_text!("pdf:struct:", tag),
                        &mut surface,
                    );
                    if let Some(k) = dict.get("K") {
                        stack.push(k.clone());
                    }
                }
                _ => {}
            }
        }
    }

    add_hidden(&mut surface, bytes);
    append_normalized_audit_shadows(&mut surface);
    Ok(surface)
}

fn append_normalized_audit_shadows(surface: &mut PdfAuditSurface) {
    let mut seen: HashSet<String> = surface.hidden_texts.iter().cloned().collect();
    let mut shadows = Vec::new();
    let mut inspect = |text: &str| {
        if let Some(normalized) = normalize_audit_text(text)
            && !normalized.is_empty()
            && seen.insert(normalized.clone())
        {
            shadows.push(normalized);
        }
    };
    for (_, text) in &surface.page_texts {
        inspect(text);
    }
    for (_, text) in &surface.raw_stream_texts {
        inspect(text);
    }
    for (_, text) in &surface.actual_texts {
        inspect(text);
    }
    for (_, text) in &surface.alt_texts {
        inspect(text);
    }
    for (_, text) in &surface.info_entries {
        inspect(text);
    }
    for (_, text) in &surface.link_uris {
        inspect(text);
    }
    for text in &surface.hidden_texts {
        inspect(text);
    }
    surface.hidden_texts.extend(shadows);
}

fn normalize_audit_text(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut stage = String::with_capacity(text.len());
    let mut changed = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\u{001B}' {
            let mut len = 0;
            while len < 4
                && chars
                    .get(i + 1 + len)
                    .is_some_and(char::is_ascii_alphabetic)
            {
                len += 1;
            }
            if len >= 2 && chars.get(i + 1 + len) == Some(&'\u{001B}') {
                i += len + 2;
                changed = true;
                continue;
            }
        }
        if matches!(
            c,
            '\u{00AD}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'
        ) {
            i += 1;
            changed = true;
            continue;
        }
        if matches!(c, '-' | '\u{2010}') {
            let mut j = i + 1;
            while chars.get(j).is_some_and(|&ws| matches!(ws, ' ' | '\t')) {
                j += 1;
            }
            if let Some(&nl) = chars.get(j)
                && matches!(nl, '\r' | '\n')
            {
                j += 1;
                if nl == '\r' && chars.get(j) == Some(&'\n') {
                    j += 1;
                }
                while chars.get(j).is_some_and(|&ws| matches!(ws, ' ' | '\t')) {
                    j += 1;
                }
                let stem = stage.rsplit(char::is_whitespace).next().unwrap_or("");
                let after: String = chars[j..]
                    .iter()
                    .copied()
                    .take_while(|ch| !ch.is_whitespace())
                    .take(64)
                    .collect();
                if weavon_cos::should_dehyphenate_line_break(stem, &after) {
                    i = j;
                    changed = true;
                    continue;
                }
            }
        }
        i += 1;
        match c {
            '\u{FB00}' => {
                stage.push_str("ff");
                changed = true;
            }
            '\u{FB01}' => {
                stage.push_str("fi");
                changed = true;
            }
            '\u{FB02}' => {
                stage.push_str("fl");
                changed = true;
            }
            '\u{FB03}' => {
                stage.push_str("ffi");
                changed = true;
            }
            '\u{FB04}' => {
                stage.push_str("ffl");
                changed = true;
            }
            '\u{FB05}' | '\u{FB06}' => {
                stage.push_str("st");
                changed = true;
            }
            '\u{0132}' => {
                stage.push_str("IJ");
                changed = true;
            }
            '\u{0133}' => {
                stage.push_str("ij");
                changed = true;
            }
            '\u{FF01}'..='\u{FF5E}' => {
                stage.push(char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c));
                changed = true;
            }
            '\u{2018}' | '\u{2019}' | '\u{201B}' | '\u{02BC}' => {
                stage.push('\'');
                changed = true;
            }
            '\u{201C}' | '\u{201D}' => {
                stage.push('"');
                changed = true;
            }
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2212}' => {
                stage.push('-');
                changed = true;
            }
            _ => stage.push(c),
        }
    }
    let composed = nfc(&stage);
    if !changed && composed.as_ref() == text {
        return None;
    }
    Some(composed.into_owned())
}

fn hidden_audit(bytes: &[u8]) -> std::result::Result<PdfAudit, CosError> {
    let source = SliceSource(bytes);
    audit_text(&CosDoc::open(&source, CosLimits::default())?)
}

fn add_hidden(surface: &mut PdfAuditSurface, bytes: &[u8]) {
    let audit = match hidden_audit(bytes) {
        Ok(audit) => audit,
        Err(error) => {
            return surface.incomplete_reasons.push(say!(
                "pdf:hidden: the objects of the file could not be read: {}",
                error
            ));
        }
    };
    let known: HashSet<&[u8]> = surface
        .embedded_jpegs
        .iter()
        .map(|(_, jpeg)| jpeg.as_slice())
        .collect();
    let new: Vec<_> = audit
        .jpegs
        .into_iter()
        .filter(|(_, jpeg)| !known.contains(jpeg.as_slice()))
        .map(|(r, jpeg)| (join_text!("pdf:object-", r.num, ":image"), jpeg))
        .collect();
    surface.embedded_jpegs.extend(new);
    let known = surface.extra_xmp.iter().map(|(_, xml)| xml);
    let mut known: HashSet<String> = known.chain(&surface.xmp_metadata).cloned().collect();
    for (r, packet) in audit.packets {
        let location = join_text!("pdf:object-", r.num, ":xmp");
        let Some(xml) = decode_xmp_text(&packet) else {
            let reason = say!("{}: the metadata is not valid UTF-8 or UTF-16", location);
            surface.incomplete_reasons.push(reason);
            continue;
        };
        if !xml.is_empty() && known.insert(xml.clone()) {
            surface.extra_xmp.push((location, xml));
        }
    }
    let text = audit.text;
    surface.hidden_texts = text.texts;
    for (objects, reason) in [
        (text.unchecked, cold!("does not decode or parse")),
        (
            text.binary_files,
            cold!("is an attached file that is not text, so its content is not checked"),
        ),
    ] {
        for r in objects {
            let reason = say!("pdf:hidden: object {} {}", r.num, reason);
            surface.incomplete_reasons.push(reason);
        }
    }
}
