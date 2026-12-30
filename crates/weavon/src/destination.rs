//! Local checks for the destination of an output file.
mod wiring;

use weavon_ast::json::JsonWriter;
use weavon_for::{DestinationPack, DocumentFacts, PackBacking, Status, builtin_pack, evaluate};
#[cfg(any(feature = "format-html", feature = "format-office"))]
use weavon_for_inspect::{ExtractedFactSet, FileKind, Limits, inspect_docx_parts, inspect_pdf};
#[cfg(not(any(feature = "format-html", feature = "format-office")))]
use weavon_for_inspect::{ExtractedFactSet, Limits, inspect_document};

/// A policy in the compiled destination registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Destination(&'static str);

/// Result of checking one staged file.
pub struct Check {
    /// Machine-readable report.
    pub json: String,
    /// Predicate exit status.
    pub status: i32,
}

impl Destination {
    /// Accepts a registered identifier. No file or URL is opened.
    pub fn parse(id: &str) -> Option<Self> {
        builtin_pack(id).map(|pack| Self(pack.id))
    }

    /// Measures the supplied bytes. Missing facts stay unknown.
    pub fn check(self, name: &str, bytes: &[u8]) -> Result<Check, String> {
        let pack: &DestinationPack<'_> = builtin_pack(self.0).ok_or("Unknown destination")?;
        let facts = match pack.backing {
            PackBacking::UpstreamValidator { .. } => DocumentFacts::new(name),
            PackBacking::SpecOnly { .. } => match inspect_staged(bytes) {
                Some(measured) => {
                    wiring::document_facts(pack, &[(name, measured)]).map_err(|e| e.to_string())?
                }
                None => DocumentFacts::new(name),
            },
        };
        let report = evaluate(pack, &facts).map_err(|e| e.to_string())?;
        let status = match report.status {
            Status::Pass | Status::PassWithWarnings => 0,
            Status::Fail => 1,
            Status::Incomplete => 2,
        };
        Ok(Check {
            json: report.to_json(),
            status,
        })
    }
}

#[cfg(any(feature = "format-html", feature = "format-office"))]
fn inspect_staged(bytes: &[u8]) -> Option<ExtractedFactSet> {
    let limits = Limits::default();
    if bytes.starts_with(b"PK") {
        let mut archive = weavon_archive::zip::Archive::open(
            bytes,
            weavon_archive::zip::ArchiveLimits::default(),
        )
        .ok()?;
        let names: Vec<String> = archive
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut parts = Vec::with_capacity(names.len());
        for (idx, name) in names.into_iter().enumerate() {
            let data = archive.read_index(idx).ok()?;
            parts.push((name, data));
        }
        let mut facts = inspect_docx_parts(
            parts.iter().map(|(n, d)| (n.as_str(), d.as_slice())),
            limits,
        )
        .ok()?;
        facts.byte_len = Some(bytes.len() as u64);
        return Some(ExtractedFactSet::from_docx(&facts, FileKind::Document));
    }
    let head = bytes.get(..bytes.len().min(1024)).unwrap_or(bytes);
    if head.windows(5).any(|w| w == b"%PDF-") {
        return inspect_pdf(bytes, limits)
            .ok()
            .map(|facts| ExtractedFactSet::from_pdf(&facts, FileKind::Document));
    }
    None
}

#[cfg(not(any(feature = "format-html", feature = "format-office")))]
fn inspect_staged(bytes: &[u8]) -> Option<ExtractedFactSet> {
    inspect_document(bytes, Limits::default()).ok()
}

fn is_html_input(name: &str, bytes: &[u8]) -> bool {
    let ext = name.rsplit('.').next().unwrap_or_default();
    if matches!(
        crate::FormatId::from_name(&ext.to_ascii_lowercase()),
        Some(crate::FormatId::Html)
    ) || ext.eq_ignore_ascii_case("htm")
        || ext.eq_ignore_ascii_case("xhtml")
    {
        return true;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if !trimmed.starts_with('<') {
        return false;
    }
    let lower = trimmed
        .get(..trimmed.len().min(512))
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    lower.starts_with("<!doctype html")
        || lower.contains("<html")
        || lower.contains("<body")
        || lower.contains("<math")
        || lower.contains("<p>")
        || lower.contains("<p ")
        || lower.contains("<div")
        || lower.contains("<h1")
        || lower.contains("<img")
        || lower.contains("<table")
}

fn html_attr_value<'a>(attrs: &'a str, wanted: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let key = &attrs[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
                let quote = bytes[i];
                i += 1;
                let val_start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                let val = &attrs[val_start..i];
                if i < bytes.len() {
                    i += 1;
                }
                Some(val)
            } else {
                let val_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                Some(&attrs[val_start..i])
            }
        } else {
            None
        };
        if key.eq_ignore_ascii_case(wanted) {
            return value;
        }
    }
    None
}

fn check_html_access(bytes: &[u8]) -> Check {
    let Ok(text) = std::str::from_utf8(bytes) else {
        let mut w = JsonWriter::new();
        w.object(|w| {
            w.field_str("standard", "html-access");
            w.field_bool("passed", false);
            w.field("checks", |w| {
                w.array(|w| {
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("id", "html.utf8");
                            w.field_bool("passed", false);
                            w.field_str("message", "The HTML file is not valid UTF-8.");
                        });
                    });
                });
            });
        });
        return Check {
            json: w.into_string(),
            status: 1,
        };
    };

    let mut has_html_tag = false;
    let mut html_has_lang = false;
    let mut has_head_tag = false;
    let mut has_nonempty_title = false;
    let mut math_total = 0usize;
    let mut math_missing_label = 0usize;
    let mut math_open = 0isize;
    let mut img_total = 0usize;
    let mut img_missing_alt = 0usize;

    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        if rest.starts_with("!--") {
            let Some(end) = rest.find("-->") else {
                break;
            };
            rest = &rest[end + 3..];
            continue;
        }
        let mut quote = None;
        let mut tag_end = None;
        for (idx, b) in rest.bytes().enumerate() {
            match (quote, b) {
                (Some(q), c) if q == c => quote = None,
                (None, b'"' | b'\'') => quote = Some(b),
                (None, b'>') => {
                    tag_end = Some(idx);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = tag_end else {
            break;
        };
        let tag = rest[..end].trim();
        rest = &rest[end + 1..];
        if tag.is_empty() || tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        if let Some(closing) = tag.strip_prefix('/') {
            let name = closing.split_whitespace().next().unwrap_or_default();
            if name.eq_ignore_ascii_case("math") {
                math_open -= 1;
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let body = tag.strip_suffix('/').unwrap_or(tag);
        let name_end = body
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(body.len());
        let name = &body[..name_end];
        let attrs = &body[name_end..];
        if name.eq_ignore_ascii_case(crate::FormatId::Html.as_str()) {
            has_html_tag = true;
            html_has_lang |= html_attr_value(attrs, "lang").is_some_and(|v| !v.trim().is_empty());
        } else if name.eq_ignore_ascii_case("head") {
            has_head_tag = true;
        } else if name.eq_ignore_ascii_case("title") {
            if let Some(close) = rest.to_ascii_lowercase().find("</title>")
                && !rest[..close].trim().is_empty()
            {
                has_nonempty_title = true;
            }
        } else if name.eq_ignore_ascii_case("math") {
            math_total += 1;
            if !self_closing {
                math_open += 1;
            }
            if html_attr_value(attrs, "aria-label").is_none_or(|v| v.trim().is_empty()) {
                math_missing_label += 1;
            }
        } else if name.eq_ignore_ascii_case("img") {
            img_total += 1;
            if html_attr_value(attrs, "alt").is_none() {
                img_missing_alt += 1;
            }
        }
    }

    let math_ok = math_missing_label == 0 && math_open == 0;
    let img_ok = img_missing_alt == 0;
    let lang_ok = !has_html_tag || html_has_lang;
    let title_ok = !has_head_tag || has_nonempty_title;
    let passed = math_ok && img_ok && lang_ok && title_ok;

    let checks: [(&str, bool, String); 4] = [
        (
            "html.math_label",
            math_ok,
            if math_total == 0 {
                "No MathML equations present.".to_owned()
            } else if math_ok {
                format!("All {math_total} MathML equations carry non-empty aria-label text.")
            } else if math_missing_label > 0 {
                format!("{math_missing_label} of {math_total} MathML equations lack aria-label.")
            } else {
                "Unbalanced <math> element.".to_owned()
            },
        ),
        (
            "html.img_alt",
            img_ok,
            if img_total == 0 {
                "No images present.".to_owned()
            } else if img_ok {
                format!("All {img_total} images carry an alt attribute.")
            } else {
                format!("{img_missing_alt} of {img_total} images lack an alt attribute.")
            },
        ),
        (
            "html.lang",
            lang_ok,
            if !has_html_tag {
                "HTML fragment has no root <html> element.".to_owned()
            } else if lang_ok {
                "Document root declares a non-empty lang attribute.".to_owned()
            } else {
                "Root <html> element lacks a non-empty lang attribute.".to_owned()
            },
        ),
        (
            "html.title",
            title_ok,
            if !has_head_tag {
                "HTML fragment has no <head> element.".to_owned()
            } else if title_ok {
                "Document head contains a non-empty <title>.".to_owned()
            } else {
                "Document <head> lacks a non-empty <title>.".to_owned()
            },
        ),
    ];

    let mut w = JsonWriter::new();
    w.object(|w| {
        w.field_str("standard", "html-access");
        w.field_bool("passed", passed);
        w.field("checks", |w| {
            w.array(|w| {
                for (id, ok, message) in &checks {
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("id", id);
                            w.field_bool("passed", *ok);
                            w.field_str("message", message);
                        });
                    });
                }
            });
        });
    });
    Check {
        json: w.into_string(),
        status: i32::from(!passed),
    }
}

/// Read-only accessibility validation for PDF (PDF/UA-1) and accessible HTML outputs.
pub fn check_access(name: &str, bytes: &[u8]) -> Result<Check, String> {
    if bytes.starts_with(b"%PDF-") {
        #[cfg(feature = "reader-pdf")]
        {
            let report =
                weavon_pdf::check_pdf_compliance(bytes, weavon_pdf::ComplianceStandard::PdfUa1);
            return Ok(Check {
                json: report.format_json(),
                status: i32::from(!report.passed),
            });
        }
        #[cfg(not(feature = "reader-pdf"))]
        {
            return Err("PDF accessibility checks require the reader-pdf feature.".to_owned());
        }
    }
    if is_html_input(name, bytes) {
        return Ok(check_html_access(bytes));
    }
    Err("check access supports PDF and HTML files.".to_owned())
}
