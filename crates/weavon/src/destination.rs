//! Local checks for the destination of an output file.
mod wiring;

use weavon_ast::json::JsonWriter;
use weavon_for::{DestinationPack, DocumentFacts, PackBacking, Status, builtin_pack, evaluate};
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
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let iter_start = i;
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
            Some("")
        };
        if !key.is_empty() && key.eq_ignore_ascii_case(wanted) {
            return value;
        }
        if i == iter_start {
            i += 1;
        }
    }
    None
}

fn find_closing_tag(haystack: &str, tag: &str) -> Option<(usize, usize)> {
    let bytes = haystack.as_bytes();
    let tag_bytes = tag.as_bytes();
    let mut i = 0;
    while i + 2 + tag_bytes.len() <= bytes.len() {
        let rel = haystack[i..].find("</")?;
        let pos = i + rel;
        let name_start = pos + 2;
        let name_end = name_start + tag_bytes.len();
        if name_end <= bytes.len()
            && bytes[name_start..name_end].eq_ignore_ascii_case(tag_bytes)
            && bytes
                .get(name_end)
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
        {
            let mut end = name_end;
            while end < bytes.len() && bytes[end] != b'>' {
                end += 1;
            }
            let after = if end < bytes.len() { end + 1 } else { end };
            return Some((pos, after));
        }
        i = name_start;
    }
    None
}

#[derive(Default)]
struct HtmlAccessCounts {
    has_html_tag: bool,
    html_has_lang: bool,
    has_head_tag: bool,
    has_nonempty_title: bool,
    math_total: usize,
    math_missing_label: usize,
    math_open: isize,
    img_total: usize,
    img_missing_alt: usize,
}

fn is_blank_title_char(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{00AD}'
        )
}

fn is_blank_html_entity(entity: &str) -> bool {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .is_some_and(is_blank_title_char);
    }
    if let Some(dec) = entity.strip_prefix('#') {
        return dec
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .is_some_and(is_blank_title_char);
    }
    matches!(
        entity.to_ascii_lowercase().as_str(),
        "nbsp"
            | "ensp"
            | "emsp"
            | "thinsp"
            | "hairsp"
            | "numsp"
            | "puncsp"
            | "tab"
            | "newline"
            | "zerowidthspace"
            | "mediumspace"
            | "thickspace"
            | "verythinspace"
            | "negativethinspace"
            | "negativeverythinspace"
            | "negativemediumspace"
            | "negativethickspace"
            | "nonbreakingspace"
            | "shy"
    )
}

fn title_has_visible_text(raw: &str) -> bool {
    let mut rest = raw;
    while let Some(ch) = rest.chars().next() {
        if ch == '&'
            && let Some(semi) = rest[1..].find(';').filter(|&len| (1..=32).contains(&len))
        {
            let entity = &rest[1..1 + semi];
            if !is_blank_html_entity(entity) {
                return true;
            }
            rest = &rest[2 + semi..];
            continue;
        }
        if !is_blank_title_char(ch) {
            return true;
        }
        rest = &rest[ch.len_utf8()..];
    }
    false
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

    let mut counts = HtmlAccessCounts::default();
    let mut in_head = false;
    let mut svg_depth = 0usize;

    let mut rest = text;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(&first) = rest.as_bytes().first() else {
            break;
        };
        if !(first.is_ascii_alphabetic() || matches!(first, b'/' | b'!' | b'?')) {
            continue;
        }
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
                counts.math_open -= 1;
            } else if name.eq_ignore_ascii_case("head") {
                in_head = false;
            } else if name.eq_ignore_ascii_case("svg") {
                svg_depth = svg_depth.saturating_sub(1);
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let body = tag.strip_suffix('/').unwrap_or(tag);
        let name_end = body
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .unwrap_or(body.len());
        let name = &body[..name_end];
        let attrs = &body[name_end..];
        if name.eq_ignore_ascii_case(crate::FormatId::Html.as_str()) {
            counts.has_html_tag = true;
            counts.html_has_lang |=
                html_attr_value(attrs, "lang").is_some_and(|v| !v.trim().is_empty());
        } else if name.eq_ignore_ascii_case("head") {
            counts.has_head_tag = true;
            if !self_closing {
                in_head = true;
            }
        } else if name.eq_ignore_ascii_case("body") {
            in_head = false;
        } else if name.eq_ignore_ascii_case("svg") {
            if !self_closing {
                svg_depth += 1;
            }
        } else if name.eq_ignore_ascii_case("script") || name.eq_ignore_ascii_case("style") {
            if !self_closing {
                let raw_tag = if name.eq_ignore_ascii_case("script") {
                    "script"
                } else {
                    "style"
                };
                let Some((_, after)) = find_closing_tag(rest, raw_tag) else {
                    break;
                };
                rest = &rest[after..];
            }
        } else if name.eq_ignore_ascii_case("title") {
            if !self_closing {
                let Some((close, after)) = find_closing_tag(rest, "title") else {
                    break;
                };
                if in_head && svg_depth == 0 && title_has_visible_text(&rest[..close]) {
                    counts.has_nonempty_title = true;
                }
                rest = &rest[after..];
            }
        } else if name.eq_ignore_ascii_case("math") {
            counts.math_total += 1;
            if !self_closing {
                counts.math_open += 1;
            }
            if html_attr_value(attrs, "aria-label").is_none_or(|v| v.trim().is_empty()) {
                counts.math_missing_label += 1;
            }
        } else if name.eq_ignore_ascii_case("img") {
            counts.img_total += 1;
            if html_attr_value(attrs, "alt").is_none() {
                counts.img_missing_alt += 1;
            }
        }
    }

    format_html_access_report(&counts)
}

fn format_html_access_report(counts: &HtmlAccessCounts) -> Check {
    let math_ok = counts.math_missing_label == 0 && counts.math_open == 0;
    let img_ok = counts.img_missing_alt == 0;
    let lang_ok = !counts.has_html_tag || counts.html_has_lang;
    let title_ok = !counts.has_head_tag || counts.has_nonempty_title;
    let passed = math_ok && img_ok && lang_ok && title_ok;

    let checks: [(&str, bool, String); 4] = [
        (
            "html.math_label",
            math_ok,
            if counts.math_total == 0 {
                "No MathML equations present.".to_owned()
            } else if math_ok {
                format!(
                    "All {} MathML equations carry non-empty aria-label text.",
                    counts.math_total
                )
            } else if counts.math_missing_label > 0 {
                format!(
                    "{} of {} MathML equations lack aria-label.",
                    counts.math_missing_label, counts.math_total
                )
            } else {
                "Unbalanced <math> element.".to_owned()
            },
        ),
        (
            "html.img_alt",
            img_ok,
            if counts.img_total == 0 {
                "No images present.".to_owned()
            } else if img_ok {
                format!("All {} images carry an alt attribute.", counts.img_total)
            } else {
                format!(
                    "{} of {} images lack an alt attribute.",
                    counts.img_missing_alt, counts.img_total
                )
            },
        ),
        (
            "html.lang",
            lang_ok,
            if !counts.has_html_tag {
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
            if !counts.has_head_tag {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_access_handles_slashes_in_every_attribute_position() {
        for html in [
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><img src="a.png" / alt="x"></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><img / src="a.png" alt="x"></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><img src="a.png"/alt="x"></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><img src="a.png" alt="x"/></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><img src="a.png" alt=/x></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><img = "bad" src="a.png" alt="x"></body></html>"#,
        ] {
            let check = check_access("page.html", html.as_bytes()).expect("html access");
            assert_eq!(check.status, 0, "failed on {html}: {}", check.json);
        }
    }

    #[test]
    fn html_access_rejects_empty_head_title_even_with_svg_or_script_title() {
        for html in [
            r#"<!DOCTYPE html><html lang="en"><head><title></title></head><body><svg><title>Chart</title></svg></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>   </title><svg><title>Chart</title></svg></head><body></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><script>var t = "<title>Fake</title>";</script><title></title></head><body></body></html>"#,
        ] {
            let check = check_access("page.html", html.as_bytes()).expect("html access");
            assert_eq!(
                check.status, 1,
                "expected failure on {html}: {}",
                check.json
            );
            assert!(
                check.json.contains(r#""id":"html.title","passed":false"#),
                "{}",
                check.json
            );
        }
    }

    #[test]
    fn html_access_scans_many_svg_titles_linearly() {
        let mut html = String::from(
            r#"<!DOCTYPE html><html lang="en"><head><title>Chart</title></head><body><svg>"#,
        );
        for _ in 0..2_000 {
            html.push_str("<g><title>item</title><rect/></g>");
        }
        html.push_str("</svg></body></html>");
        let check = check_access("chart.html", html.as_bytes()).expect("html access");
        assert_eq!(check.status, 0, "{}", check.json);
    }

    #[test]
    fn html_access_ignores_non_tag_less_than_and_handles_boolean_alt_and_blank_title() {
        for missing_alt in [
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><p>5 < 6 "inch</p><img src="a"></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><p>a < b, don't</p><img src="a"></body></html>"#,
        ] {
            let check = check_access("page.html", missing_alt.as_bytes()).expect("html access");
            assert_eq!(
                check.status, 1,
                "expected missing alt failure on {missing_alt}: {}",
                check.json
            );
            assert!(
                check.json.contains(r#""id":"html.img_alt","passed":false"#),
                "{}",
                check.json
            );
        }

        let bool_alt = r#"<!DOCTYPE html><html lang="en"><head><title>T</title></head><body><img src="a.png" alt></body></html>"#;
        let check = check_access("page.html", bool_alt.as_bytes()).expect("html access");
        assert_eq!(check.status, 0, "boolean alt should pass: {}", check.json);

        for blank_title in [
            r#"<!DOCTYPE html><html lang="en"><head><title>&nbsp;</title></head><body></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title> &#160; &#xA0; </title></head><body></body></html>"#,
            r#"<!DOCTYPE html><html lang="en"><head><title>&#x200B;</title></head><body></body></html>"#,
        ] {
            let check = check_access("page.html", blank_title.as_bytes()).expect("html access");
            assert_eq!(
                check.status, 1,
                "expected blank title failure on {blank_title}: {}",
                check.json
            );
            assert!(
                check.json.contains(r#""id":"html.title","passed":false"#),
                "{}",
                check.json
            );
        }
    }
}
