//! The check that a redacted output keeps no sensitive text.

use super::markup::{
    collect_xml_dom_text_and_attrs, decode_html_and_xml_entities, extract_markup_text_and_attrs,
    extract_xml_comments, unescape_markdown_punctuation, unwrap_cdata_markers, walk_xml_elements,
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
        let _ = writeln!(
            out,
            "Verification: {status} (format: {}, {} leak(s), {} check(s))",
            self.format,
            self.leaks.len(),
            self.checks.len()
        );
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
) -> Result<VerificationReport> {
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
    checks.push("pdf.reader_ast".to_owned());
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

    checks.push("pdf.audit_surface".to_owned());
    let surface = weavon_pdf::extract_pdf_audit_surface(bytes)?;
    for reason in &surface.incomplete_reasons {
        push_leak(leaks, "pdf:audit", "AUDIT_INCOMPLETE", reason.clone());
    }
    for (page, text) in &surface.page_texts {
        verifier.scan_text(
            &weavon::ast::join_text!("pdf:page-", page, ":text"),
            text,
            leaks,
        );
    }
    for (page, stream) in &surface.raw_stream_texts {
        verifier.scan_text(
            &weavon::ast::join_text!("pdf:page-", page, ":stream"),
            stream,
            leaks,
        );
    }
    for (loc, val) in &surface.actual_texts {
        verifier.scan_text(loc, val, leaks);
    }
    for (loc, val) in &surface.alt_texts {
        verifier.scan_text(loc, val, leaks);
    }
    for (loc, val) in &surface.link_uris {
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
                weavon::ast::join_text!(
                    "PDF /Info /",
                    key,
                    " must be empty when metadata scrubbing is enabled."
                ),
            );
        }
    }
    if let Some(xmp) = &surface.xmp_metadata {
        scan_xmp_metadata("pdf:xmp", xmp, true, verifier, leaks);
    }
    for (loc, xmp) in &surface.extra_xmp {
        scan_xmp_metadata(loc, xmp, false, verifier, leaks);
    }
    checks.push("pdf.embedded_images".to_owned());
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
    let detail = "redact cannot check this image. Convert the image to PNG or JPEG.";
    push_leak(leaks, location, "AUDIT_INCOMPLETE", detail.to_owned());
}

fn metadata_leaks(location: &str, bytes: &[u8], leaks: &mut Vec<RedactionLeak>) {
    for detail in image_metadata_leaks(bytes) {
        push_leak(leaks, location, "IMAGE_METADATA", detail);
    }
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
    check_creator_scrubbed: bool,
    verifier: &mut RedactionVerifier,
    leaks: &mut Vec<RedactionLeak>,
) {
    let decoded = decode_html_and_xml_entities(&unwrap_cdata_markers(xmp));
    verifier.scan_metadata_text(loc, &decoded, leaks);
    for comment in extract_xml_comments(xmp) {
        verifier.scan_metadata_text(&weavon_data::concat2(loc, ":comment"), &comment, leaks);
    }
    if let Ok(doc) = xml::parse(xmp, &XmlLimits::default(), XmlOptions::default()) {
        let dom_text = collect_xml_dom_text_and_attrs(&doc.root);
        verifier.scan_metadata_text(loc, &dom_text, leaks);
        if check_creator_scrubbed && verifier.scrubs_metadata() {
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
                        weavon_data::concat3(
                            "XMP <dc:",
                            name,
                            "> survived despite metadata scrubbing.",
                        ),
                    );
                }
            }
        }
    } else {
        push_leak(
            leaks,
            loc,
            "AUDIT_INCOMPLETE",
            "XMP metadata XML could not be parsed cleanly during verification.".to_owned(),
        );
    }
}

fn verify_zip_container(
    bytes: &[u8],
    format: &str,
    verifier: &mut RedactionVerifier,
    checks: &mut Vec<String>,
    leaks: &mut Vec<RedactionLeak>,
) -> Result<()> {
    checks.push(weavon_data::concat2(format, ".zip_parts"));
    let mut archive = Archive::open(bytes, ArchiveLimits::default()).map_err(|err| {
        crate::app_err_fmt(format_args!(
            "Cannot re-open written {format} archive: {err}"
        ))
    })?;
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let is_docx = format == FormatId::Docx || names.iter().any(|n| n == "word/document.xml");
    if is_docx {
        checks.push("docx.revisions_and_comments".to_owned());
        checks.push("docx.docprops_metadata".to_owned());
    }
    checks.push(weavon_data::concat2(format, ".embedded_images"));

    let xml_limits = XmlLimits::default();
    let xml_options = XmlOptions {
        html_entities: true,
        extra_entities: None,
    };

    for name in names {
        let Some(data) = archive.read(&name).map_err(|err| {
            crate::app_err_fmt(format_args!("Cannot read {format} entry {name}: {err}"))
        })?
        else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let is_image = lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".png")
            || lower.ends_with(".gif")
            || data.starts_with(b"\xff\xd8")
            || data.starts_with(b"\x89PNG\r\n\x1a\n")
            || data.starts_with(b"GIF")
            || ((lower.contains("media/") || lower.starts_with("pictures/"))
                && !lower.ends_with(".svg"));
        if is_image {
            image_leaks(&weavon_data::concat3(format, ":", &name), &data, leaks);
            continue;
        }
        let is_xml_part = lower.ends_with(".xml")
            || lower.ends_with(".rels")
            || lower.ends_with(".xhtml")
            || lower.ends_with(".opf")
            || lower.ends_with(".ncx")
            || lower.ends_with(".svg");
        let is_text_part = is_xml_part
            || lower.ends_with(".html")
            || lower.ends_with(".htm")
            || lower.ends_with(".txt")
            || lower.ends_with(".css")
            || lower.ends_with(".json")
            || name == "mimetype";
        if !is_text_part {
            continue;
        }
        let loc = weavon_data::concat3(format, ":", &name);
        let Some(text) = decode_xml_bytes(&data) else {
            push_leak(
                leaks,
                &loc,
                "AUDIT_INCOMPLETE",
                "Archive text/XML entry could not be decoded as UTF-8 or UTF-16.".to_owned(),
            );
            continue;
        };
        let is_meta_part = name.starts_with("docProps/") || name == "meta.xml";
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
                        docx_part_leaks(&doc.root, &name, &loc, verifier.scrubs_metadata(), leaks);
                    }
                    let plain = collect_xml_dom_text_and_attrs(&doc.root);
                    scan_surface(verifier, &loc, &plain, leaks);
                }
                Err(err) => {
                    push_leak(
                        leaks,
                        &loc,
                        "AUDIT_INCOMPLETE",
                        weavon::ast::join_text!(
                            "XML part failed bounded parse during verification: ",
                            err
                        ),
                    );
                    let fallback = extract_markup_text_and_attrs(&text);
                    scan_surface(verifier, &loc, &fallback, leaks);
                }
            }
        } else if lower.ends_with(".html") || lower.ends_with(".htm") {
            let plain = extract_markup_text_and_attrs(&text);
            scan_surface(verifier, &loc, &plain, leaks);
        } else {
            scan_surface(verifier, &loc, &text, leaks);
            let decoded = decode_html_and_xml_entities(&unwrap_cdata_markers(&text));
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
            ("DOCX_REVISION", "Revision element <", "DOCX XML")
        } else if is_wml_element(elem, WML_FORBIDDEN_COMMENTS) {
            ("DOCX_COMMENT", "Word comment element <", "DOCX XML")
        } else if scrubs_metadata
            && (name == "docProps/core.xml" && is_core_metadata(elem)
                || name == "docProps/app.xml"
                    && is_ns_element(elem, &[EP_NS, EP_STRICT_NS], None, &["Company", "Manager"]))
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
        let start = weavon_data::concat3(before, local, "> survived in ");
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
    checks.push(weavon_data::concat2(format, ".text_scan"));
    checks.push(weavon_data::concat2(format, ".embedded_data_uris"));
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

    let mut cursor = 0usize;
    let mut index = 0usize;
    while let Some(image) = next_data_image(&decoded, cursor) {
        cursor = image.end;
        index += 1;
        let location = weavon::ast::join_text!(name, ":data-uri-", index);
        let Some(bytes) = image.bytes else {
            push_unchecked_image(&location, leaks);
            continue;
        };
        match svg_text_without_drawing(&bytes).filter(|_| depth < MAX_SVG_DEPTH) {
            Some(svg) => {
                metadata_leaks(&location, &bytes, leaks);
                text_leaks(&svg, "xml", &location, depth + 1, verifier, leaks);
            }
            None => image_leaks(&location, &bytes, leaks),
        }
    }
}

const MAX_SVG_DEPTH: usize = 4;

struct DataImage {
    /// `None` when the URI does not decode.
    bytes: Option<Vec<u8>>,
    end: usize,
}

fn next_data_image(text: &str, from: usize) -> Option<DataImage> {
    for (colon, _) in text.at(from..).match_indices(':') {
        let colon = from + colon;
        let start = colon.saturating_sub("data".len()).max(from);
        let kind = text.at(colon + 1..).trim_start().as_bytes();
        let starts = |bytes: &[u8], name: &[u8]| {
            (bytes.get(..name.len())).is_some_and(|start| start.eq_ignore_ascii_case(name))
        };
        if !starts(text.as_bytes().at(start..), b"data:") || !starts(kind, b"image/") {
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
            return Some(DataImage {
                bytes: decode_data_uri_as_browser(uri, 32 << 20).map(|(_, bytes)| bytes),
                end: start + word.len(),
            });
        }
    }
    None
}

/// Returns `srcset` for `<img srcset = `, or empty text when `tag` does not
/// end with an equals sign.
fn attribute_name(tag: &str) -> &str {
    let tag = tag.trim_end().strip_suffix('=').unwrap_or_default();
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
