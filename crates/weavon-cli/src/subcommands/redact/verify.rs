//! The check that a redacted output keeps no sensitive text.

use super::markup::{
    collect_xml_dom_text_and_attrs, collect_xmp_dom_text_and_attrs, decode_html_and_xml_entities,
    extract_markup_text_and_attrs, extract_xml_comments, unescape_markdown_punctuation,
    unwrap_cdata_markers, walk_xml_elements,
};
use super::*;
use weavon::ast::slicing::SliceExt as _;

/// Structured result of an independent post-write redaction verification pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationReport {
    /// Target format that was verified (e.g. `pdf`, `docx`, `markdown`, `html`).
    pub format: String,
    /// `true` iff zero sensitive tokens or forbidden metadata/revision leaks survived.
    pub passed: bool,
    /// Verification layers executed.
    pub checks: Vec<String>,
    /// Exact leak locations and categories found (never echoes sensitive text).
    pub leaks: Vec<RedactionLeak>,
}

impl VerificationReport {
    /// Formats a human-readable verification summary.
    pub fn format_human(&self) -> String {
        let mut out = String::new();
        let status = if self.passed { "PASS" } else { "FAIL" };
        out.push_str(&say!(
            "Verification: {} (format: {}, {} leak(s), {} check(s))\n",
            display: status,
            self.format,
            self.leaks.len(),
            self.checks.len()
        ));
        for leak in &self.leaks {
            let _ = writeln!(
                out,
                "  - [{}] {}: {}",
                leak.category, leak.location, leak.detail
            );
        }
        out
    }
}

/// Independently re-reads and verifies written output bytes against the active
/// [`RedactOptions`], redacted literal tokens, stripped metadata values,
/// Word revision/comment/metadata rules, PDF text/stream/ActualText/Alt/Info/XMP/URI
/// surfaces, and embedded image metadata chunks.
pub fn verify_redacted_output(
    written_bytes: &[u8],
    format: &str,
    options: &RedactOptions,
    redacted_tokens: &[String],
    removed_metadata: &[String],
) -> weavon::Result<VerificationReport> {
    let mut verifier = RedactionVerifier::new(options, redacted_tokens, removed_metadata)?;
    let mut leaks = Vec::new();
    let mut checks = Vec::new();

    if format == FormatId::Pdf || written_bytes.starts_with(b"%PDF-") {
        verify_pdf(written_bytes, &mut verifier, &mut checks, &mut leaks)?;
    } else if matches!(
        FormatId::from_name(format),
        Some(FormatId::Docx | FormatId::Epub | FormatId::Odt)
    ) || written_bytes.starts_with(b"PK\x03\x04")
    {
        verify_zip_container(
            written_bytes,
            format,
            &mut verifier,
            &mut checks,
            &mut leaks,
        )?;
    } else {
        verify_text_output(
            written_bytes,
            format,
            &mut verifier,
            &mut checks,
            &mut leaks,
        );
    }

    let passed = leaks.is_empty() && !verifier.budget_exceeded();
    Ok(VerificationReport {
        format: format.to_owned(),
        passed,
        checks,
        leaks,
    })
}

fn verify_pdf(
    bytes: &[u8],
    verifier: &mut RedactionVerifier,
    checks: &mut Vec<String>,
    leaks: &mut Vec<RedactionLeak>,
) -> Result<()> {
    push_check(checks, "pdf", ".reader_ast");
    let mut ctx = Context::pure();
    let doc = weavon_pdf::read_pdf(bytes, &ReaderOptions::default(), &mut ctx)?;
    for diag in ctx.diagnostics() {
        if diag.code == weavon_pdf::STREAM_SKIPPED_DIAGNOSTIC_CODE
            || diag.code == weavon_pdf::PAGE_TRUNCATED_DIAGNOSTIC_CODE
        {
            push_leak(
                leaks,
                "pdf:reader_ast",
                "AUDIT_INCOMPLETE",
                diag.message.clone(),
            );
        }
    }
    let ast_text = weavon::shared::stringify_blocks(&doc.blocks);
    verifier.scan_text("pdf:reader_ast", &ast_text, leaks);

    push_check(checks, "pdf", ".audit_surface");
    let surface = weavon_pdf::extract_pdf_audit_surface(bytes)?;
    for reason in &surface.incomplete_reasons {
        push_leak(leaks, "pdf:audit", "AUDIT_INCOMPLETE", reason.clone());
    }
    for (kind, texts) in [
        (":text", &surface.page_texts),
        (":stream", &surface.raw_stream_texts),
    ] {
        for (page, text) in texts {
            let loc = weavon_data::concat3("pdf:page-", &page.to_string(), kind);
            verifier.scan_text(&loc, text, leaks);
        }
    }
    let values = [
        &surface.actual_texts,
        &surface.alt_texts,
        &surface.link_uris,
    ];
    for (loc, val) in values.into_iter().flatten() {
        verifier.scan_text(loc, val, leaks);
    }
    for (key, val) in &surface.info_entries {
        let loc = weavon_data::concat2("pdf:info:/", key);
        verifier.scan_metadata_text(&loc, val, leaks);
        if verifier.scrubs_metadata()
            && weavon::ast::is_name!(key.as_str(), "Title" | "Author" | "Subject" | "Keywords")
            && !val.trim().is_empty()
        {
            push_leak(
                leaks,
                &loc,
                "PDF_METADATA",
                say!(
                    "PDF /Info /{} must be empty when metadata scrubbing is enabled.",
                    key
                ),
            );
        }
    }
    if let Some(xmp) = &surface.xmp_metadata {
        scan_xmp_metadata("pdf:xmp", xmp, verifier, leaks);
    }
    for (loc, xmp) in &surface.extra_xmp {
        scan_xmp_metadata(loc, xmp, verifier, leaks);
    }
    push_check(checks, "pdf", ".hidden_text");
    for text in &surface.hidden_texts {
        verifier.scan_text("pdf:hidden", text, leaks);
    }
    push_check(checks, "pdf", ".embedded_images");
    for (loc, img_bytes) in &surface.embedded_jpegs {
        image_leaks(loc, img_bytes, leaks);
    }
    Ok(())
}

fn image_leaks(location: &str, bytes: &[u8], leaks: &mut Vec<RedactionLeak>) {
    if scrub_image_metadata(bytes).is_none() {
        push_unchecked_image(location, leaks);
    }
    metadata_leaks(location, bytes, leaks);
}

fn push_unchecked_image(location: &str, leaks: &mut Vec<RedactionLeak>) {
    let detail = cold!("redact cannot check this image. Convert the image to PNG or JPEG.");
    push_leak(leaks, location, "AUDIT_INCOMPLETE", detail.to_owned());
}

fn metadata_leaks(location: &str, bytes: &[u8], leaks: &mut Vec<RedactionLeak>) {
    for detail in image_metadata_leaks(bytes) {
        push_leak(leaks, location, "IMAGE_METADATA", detail);
    }
}

#[inline(never)]
fn push_check(checks: &mut Vec<String>, format: &str, name: &str) {
    checks.push(weavon_data::concat2(format, name));
}

#[inline(never)]
fn push_leak(leaks: &mut Vec<RedactionLeak>, location: &str, category: &str, detail: String) {
    leaks.push(RedactionLeak {
        location: location.to_owned(),
        category: category.to_owned(),
        detail,
    });
}

fn scan_xmp_metadata(
    loc: &str,
    xmp: &str,
    verifier: &mut RedactionVerifier,
    leaks: &mut Vec<RedactionLeak>,
) {
    let start = leaks.len();
    let decoded = decode_html_and_xml_entities(&unwrap_cdata_markers(xmp));
    verifier.scan_metadata_text(loc, &decoded, leaks);
    for comment in extract_xml_comments(xmp) {
        verifier.scan_metadata_text(&weavon_data::concat2(loc, ":comment"), &comment, leaks);
    }
    if let Ok(doc) = xml::parse(xmp, &XmlLimits::default(), XmlOptions::default()) {
        let break_text = collect_xml_dom_text_and_attrs(&doc.root);
        verifier.scan_metadata_text(loc, &break_text, leaks);
        let inline_text = collect_xmp_dom_text_and_attrs(&doc.root);
        if inline_text != break_text {
            verifier.scan_metadata_text(loc, &inline_text, leaks);
        }
        if verifier.scrubs_metadata() {
            for name in ["creator", "title"] {
                let mut present = false;
                walk_xml_elements(&doc.root, |elem| {
                    if is_ns_element(elem, &[DC_NS], Some("dc"), &[name])
                        && !elem.all_text().trim().is_empty()
                    {
                        present = true;
                    }
                });
                if present {
                    push_leak(
                        leaks,
                        &weavon_data::concat3(loc, ":dc:", name),
                        "PDF_METADATA",
                        say!("XMP <dc:{}> survived despite metadata scrubbing.", name),
                    );
                }
            }
        }
    } else {
        push_leak(
            leaks,
            loc,
            "AUDIT_INCOMPLETE",
            cold!("XMP metadata XML could not be parsed cleanly during verification.").to_owned(),
        );
    }
    let mut unique = Vec::with_capacity(leaks.len().saturating_sub(start));
    for leak in leaks.drain(start..) {
        if !unique.contains(&leak) {
            unique.push(leak);
        }
    }
    leaks.extend(unique);
}

fn verify_zip_container(
    bytes: &[u8],
    format: &str,
    verifier: &mut RedactionVerifier,
    checks: &mut Vec<String>,
    leaks: &mut Vec<RedactionLeak>,
) -> Result<()> {
    push_check(checks, format, ".zip_parts");
    let failure = say!("Cannot re-open written {} archive", format);
    let mut archive = open_package(bytes, &failure)?;
    let names = part_names(&archive);
    let is_docx = format == FormatId::Docx
        || names
            .iter()
            .any(|n| n.eq_ignore_ascii_case("word/document.xml"));
    if is_docx {
        push_check(checks, "docx", ".revisions_and_comments");
        push_check(checks, "docx", ".docprops_metadata");
    }
    push_check(checks, format, ".embedded_images");

    let xml_limits = XmlLimits::default();
    let xml_options = XmlOptions {
        html_entities: true,
        extra_entities: None,
    };

    for name in names {
        if name.ends_with('/') {
            continue;
        }
        let Some(data) = read_part(&mut archive, format, &name)? else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let extension = lower.rfind('.').map_or("", |dot| &lower[dot..]);
        let is_image = weavon::ast::is_name!(extension, ".jpg" | ".jpeg" | ".png" | ".gif")
            || has_jpeg_png_or_gif_signature(&data)
            || ((lower.contains("media/") || lower.starts_with("pictures/"))
                && extension != ".svg");
        if is_image {
            image_leaks(&weavon_data::concat3(format, ":", &name), &data, leaks);
            continue;
        }
        let is_xml_part = weavon::ast::is_name!(
            extension,
            ".xml" | ".rdf" | ".rels" | ".xhtml" | ".opf" | ".ncx" | ".svg"
        );
        let is_html_part = weavon::ast::is_name!(extension, ".html" | ".htm");
        let is_text_part = is_xml_part
            || is_html_part
            || weavon::ast::is_name!(extension, ".txt" | ".css" | ".json")
            || name == "mimetype";
        let loc = weavon_data::concat3(format, ":", &name);
        if !is_text_part {
            push_leak(
                leaks,
                &loc,
                "AUDIT_INCOMPLETE",
                cold!("Cannot check the contents of this archive entry.").to_owned(),
            );
            continue;
        }
        let Some(text) = decode_xml_bytes(&data) else {
            push_leak(
                leaks,
                &loc,
                "AUDIT_INCOMPLETE",
                cold!("Archive text/XML entry could not be decoded as UTF-8 or UTF-16.").to_owned(),
            );
            continue;
        };
        let decoded = decode_html_and_xml_entities(&unwrap_cdata_markers(&text));
        data_image_leaks(&decoded, &loc, 0, Some(verifier), leaks);
        let is_meta_part = lower.starts_with("docprops/") || name == "meta.xml";
        let scan_surface = |verifier: &mut RedactionVerifier,
                            loc: &str,
                            content: &str,
                            leaks: &mut Vec<RedactionLeak>| {
            if is_meta_part {
                verifier.scan_metadata_text(loc, content, leaks);
            } else {
                verifier.scan_text(loc, content, leaks);
            }
        };

        for comment in extract_xml_comments(&text) {
            let decoded_comment = decode_html_and_xml_entities(&comment);
            scan_surface(
                verifier,
                &weavon_data::concat2(&loc, ":comment"),
                &decoded_comment,
                leaks,
            );
        }

        if is_xml_part {
            match xml::parse(&text, &xml_limits, xml_options) {
                Ok(doc) => {
                    if is_docx {
                        docx_part_leaks(&doc.root, &lower, &loc, verifier.scrubs_metadata(), leaks);
                    }
                    let plain = collect_xml_dom_text_and_attrs(&doc.root);
                    scan_surface(verifier, &loc, &plain, leaks);
                }
                Err(err) => {
                    push_leak(
                        leaks,
                        &loc,
                        "AUDIT_INCOMPLETE",
                        say!("XML part failed bounded parse during verification: {}", display: err),
                    );
                    let fallback = extract_markup_text_and_attrs(&text);
                    scan_surface(verifier, &loc, &fallback, leaks);
                }
            }
        } else if is_html_part {
            let plain = extract_markup_text_and_attrs(&text);
            scan_surface(verifier, &loc, &plain, leaks);
        } else {
            scan_surface(verifier, &loc, &text, leaks);
            if decoded != text {
                scan_surface(verifier, &loc, &decoded, leaks);
            }
        }
    }
    Ok(())
}

/// Finds the revisions, the comments and the metadata in a DOCX XML part
/// that the scrub removes. Each element name gives one leak.
fn docx_part_leaks(
    root: &XmlElement,
    name: &str,
    loc: &str,
    scrubs_metadata: bool,
    leaks: &mut Vec<RedactionLeak>,
) {
    let mut seen: HashSet<String> = HashSet::new();
    walk_xml_elements(root, |elem| {
        let (category, before, part) = if is_wml_element(elem, WML_FORBIDDEN_REVISIONS) {
            ("DOCX_REVISION", cold!("Revision element <"), "DOCX XML")
        } else if is_wml_element(elem, WML_FORBIDDEN_COMMENTS) {
            ("DOCX_COMMENT", "Word comment element <", "DOCX XML")
        } else if scrubs_metadata
            && (name == "docprops/core.xml" && is_core_metadata(elem)
                || name == "docprops/app.xml" && is_app_metadata(elem))
            && !elem.all_text().trim().is_empty()
        {
            ("DOCX_METADATA", "Non-empty <", name)
        } else {
            return;
        };
        let local = elem.name.local.as_str();
        if !seen.insert(local.to_owned()) {
            return;
        }
        let location = match category {
            "DOCX_METADATA" => &weavon_data::concat3(loc, ":", local),
            _ => loc,
        };
        let start = say!("{}{}> survived in ", before, local);
        push_leak(
            leaks,
            location,
            category,
            weavon_data::concat3(&start, part, "."),
        );
    });
}

fn verify_text_output(
    bytes: &[u8],
    format: &str,
    verifier: &mut RedactionVerifier,
    checks: &mut Vec<String>,
    leaks: &mut Vec<RedactionLeak>,
) {
    push_check(checks, format, ".text_scan");
    push_check(checks, format, ".embedded_data_uris");
    let text =
        decode_xml_bytes(bytes).unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned());
    text_leaks(&text, format, format, 0, verifier, leaks);
}

fn text_leaks(
    text: &str,
    format: &str,
    name: &str,
    depth: usize,
    verifier: &mut RedactionVerifier,
    leaks: &mut Vec<RedactionLeak>,
) {
    let loc = weavon_data::concat2(name, ":output");
    verifier.scan_text(&loc, text, leaks);

    let decoded = decode_html_and_xml_entities(&unwrap_cdata_markers(text));
    if decoded != text {
        verifier.scan_text(&weavon_data::concat2(&loc, ":decoded"), &decoded, leaks);
    }

    let is_markup = matches!(
        FormatId::from_name(format),
        Some(
            FormatId::Html
                | FormatId::Html4
                | FormatId::Html5
                | FormatId::Xml
                | FormatId::Docbook
                | FormatId::Docbook4
                | FormatId::Docbook5
                | FormatId::Jats
                | FormatId::Tei
                | FormatId::Icml
                | FormatId::Opendocument
                | FormatId::Fb2
        )
    ) || format == "xhtml";
    if is_markup {
        let markup_plain = extract_markup_text_and_attrs(text);
        verifier.scan_text(&weavon_data::concat2(&loc, ":markup"), &markup_plain, leaks);
        for comment in extract_xml_comments(text) {
            let decoded_comment = decode_html_and_xml_entities(&comment);
            verifier.scan_text(
                &weavon_data::concat2(&loc, ":comment"),
                &decoded_comment,
                leaks,
            );
        }
    } else if matches!(
        FormatId::from_name(format),
        Some(
            FormatId::Markdown
                | FormatId::Commonmark
                | FormatId::CommonmarkX
                | FormatId::Gfm
                | FormatId::LlmMarkdown
        )
    ) {
        let unescaped = unescape_markdown_punctuation(text);
        if unescaped != text {
            verifier.scan_text(&weavon_data::concat2(&loc, ":unescaped"), &unescaped, leaks);
        }
    }

    data_image_leaks(&decoded, name, depth, Some(verifier), leaks);
}

/// Without a `verifier`, checks only the images and not the text of an SVG
/// image.
fn data_image_leaks(
    decoded_text: &str,
    name: &str,
    depth: usize,
    mut verifier: Option<&mut RedactionVerifier>,
    leaks: &mut Vec<RedactionLeak>,
) {
    let mut cursor = 0usize;
    let mut index = 0usize;
    while let Some(data) = next_data_uri(decoded_text, cursor) {
        cursor = data.end;
        index += 1;
        let location = weavon::ast::join_text!(name, ":data-uri-", index);
        let Some(bytes) = data.bytes else {
            if data.names_image || data.too_large {
                push_unchecked_image(&location, leaks);
            }
            continue;
        };
        match svg_text_without_drawing(&bytes).filter(|_| depth < MAX_SVG_DEPTH) {
            Some(svg) => {
                metadata_leaks(&location, &bytes, leaks);
                match verifier.as_deref_mut() {
                    Some(verifier) => {
                        text_leaks(&svg, "xml", &location, depth + 1, verifier, leaks);
                    }
                    None => {
                        let decoded = decode_html_and_xml_entities(&unwrap_cdata_markers(&svg));
                        data_image_leaks(&decoded, &location, depth + 1, None, leaks);
                    }
                }
            }
            None if data.names_image
                || has_jpeg_png_or_gif_signature(&bytes)
                || image_size_and_mime(&bytes, None).1.is_some()
                || is_ico_heif_or_jxl(&bytes) =>
            {
                image_leaks(&location, &bytes, leaks);
            }
            None => {}
        }
    }
}

const HEIF_BRANDS: [[u8; 4]; 12] = [
    *b"avif", *b"avis", *b"mif1", *b"msf1", *b"heic", *b"heix", *b"heim", *b"heis", *b"hevc",
    *b"hevx", *b"hevm", *b"hevs",
];

fn is_ico_heif_or_jxl(bytes: &[u8]) -> bool {
    match bytes {
        // The 16-bit numbers 0, 1 and 2 also start this way, so one entry of
        // the directory must name data after the directory.
        [0, 0, 1 | 2, 0, low, high, entries @ ..] => {
            let count = usize::from(u16::from_le_bytes([*low, *high]));
            let data = 6 + 16 * count..=bytes.len();
            let mut entries = entries.as_chunks().0.iter().take(count);
            entries.any(|&[.., a, b, c, d]: &[u8; 16]| {
                data.contains(&(u32::from_le_bytes([a, b, c, d]) as usize))
            })
        }
        [a, b, c, d, b'f', b't', b'y', b'p', brands @ ..] => {
            let size = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
            let brands = bytes.get(8..size).unwrap_or(brands).as_chunks().0;
            brands.iter().any(|brand| HEIF_BRANDS.contains(brand))
        }
        _ => bytes.starts_with(b"\xff\x0a") || bytes.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n"),
    }
}

pub(super) fn has_unchecked_data_image(svg: &[u8]) -> bool {
    let Some(text) = decode_xml_bytes(svg) else {
        return true;
    };
    let mut leaks = Vec::new();
    let decoded = decode_html_and_xml_entities(&unwrap_cdata_markers(&text));
    data_image_leaks(&decoded, "", 0, None, &mut leaks);
    !leaks.is_empty()
}

const MAX_SVG_DEPTH: usize = 4;

const MAX_DATA_URI_BYTES: u64 = 32 << 20;

struct DataUri {
    names_image: bool,
    too_large: bool,
    /// `None` when the URI does not decode.
    bytes: Option<Vec<u8>>,
    end: usize,
}

fn next_data_uri(text: &str, from: usize) -> Option<DataUri> {
    for (colon, _) in text.at(from..).match_indices(':') {
        let colon = from + colon;
        let start = colon.saturating_sub("data".len()).max(from);
        let kind = text.at(colon + 1..).trim_start().as_bytes();
        let starts = |bytes: &[u8], name: &[u8]| {
            (bytes.get(..name.len())).is_some_and(|start| start.eq_ignore_ascii_case(name))
        };
        if !starts(text.as_bytes().at(start..), b"data:") {
            continue;
        }
        let (before, tail) = text.split_at(start);
        let until = |stop: &dyn Fn(char) -> bool| {
            let uri = tail.at(..tail.find(stop).unwrap_or(tail.len()));
            uri.trim_end_matches('\\')
        };
        let word = until(&|c| c.is_whitespace() || "\"')><".contains(c));
        let before = before.trim_end();
        let is_list = attribute_name(before.trim_end_matches(['"', '\'', '\\']))
            .as_bytes()
            .last_chunk()
            .is_some_and(|name: &[u8; 6]| name.eq_ignore_ascii_case(b"srcset"));
        let uri = match before.chars().next_back() {
            Some(quote @ ('"' | '\'')) => until(&|c| c == quote || is_list && c.is_whitespace()),
            _ => word,
        };
        if uri.contains(',') {
            let bytes = decode_data_uri_as_browser(uri, MAX_DATA_URI_BYTES).map(|(_, bytes)| bytes);
            return Some(DataUri {
                names_image: starts(kind, b"image/"),
                too_large: uri.len() as u64 > MAX_DATA_URI_BYTES,
                bytes,
                end: start + word.len(),
            });
        }
    }
    None
}

fn attribute_name(before_value: &str) -> &str {
    let tag = (before_value.trim_end().strip_suffix('=')).unwrap_or_default();
    let name = tag.trim_end().rsplit(char::is_whitespace).next();
    name.unwrap_or_default()
}

fn svg_text_without_drawing(bytes: &[u8]) -> Option<String> {
    let svg = decode_xml_bytes(bytes)?;
    let doc = xml::parse(&svg, &XmlLimits::default(), XmlOptions::default()).ok()?;
    (doc.root.name.local == "svg").then(|| without_drawing_data(&svg))
}

/// The SVG path `M 1.5.3.2` is not an IP address.
fn without_drawing_data(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len());
    let mut before = "";
    for part in svg.split_inclusive(['"', '\'']) {
        let draws = weavon::ast::is_name!(
            attribute_name(before.trim_end_matches(['"', '\''])),
            "d" | "points"
                | "viewBox"
                | "stroke-dasharray"
                | "transform"
                | "gradientTransform"
                | "patternTransform"
        );
        let has_words = || {
            part.split(|c: char| !c.is_alphabetic()).any(|word| {
                word.len() > 1
                    && !weavon::ast::is_name!(
                        word,
                        "translate" | "scale" | "rotate" | "matrix" | "skewX" | "skewY"
                    )
            })
        };
        out.push_str(if draws && !has_words() {
            part.trim_start_matches(|c| !matches!(c, '"' | '\''))
        } else {
            part
        });
        before = part;
    }
    out
}
