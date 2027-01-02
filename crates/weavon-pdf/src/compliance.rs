//! Built-in structural compliance validation for PDF/A-2 (ISO 19005-2) and
//! PDF/UA-1 (ISO 14289-1), plus PDF redaction audit extraction.
//!
//! All parsing uses the counted COS cursor and the reader stream decoder
//! so hostile or malformed PDFs cannot cause unbounded memory or CPU use.

use std::collections::HashSet;
use std::rc::Rc;
use weavon_archive::gather::Put as _;

use weavon_ast::json::JsonWriter;
use weavon_core::{Context, Password, Result};
use weavon_cos::{
    Token,
    read::{Counted, ReadFault},
};

use crate::reader::budget::Budget;
use crate::reader::cmap;
use crate::reader::content::{self, ResourceCache, TextRun};
use crate::reader::document::{Document, Page};
use crate::reader::parser::{Dict, Object, Stream, read_error};
use crate::reader::text::text_string;

mod audit;
mod catalog;
mod color;
mod figures;
mod fonts;
mod graphics;
mod private_use;
mod structure;
mod tables;
mod xmp;

pub use audit::{PdfAuditSurface, extract_pdf_audit_surface, pdf_page_count};
pub(crate) use catalog::is_language;
use catalog::{
    check_annotations, check_archive_lang, check_archive_mark_info, check_catalog_lang,
    check_mark_info, check_no_forbidden_actions, check_page_tabs, check_tagged_annotations,
    check_viewer_preferences,
};
use color::check_output_intents;
use figures::{check_figure_alt, has_non_empty_pdf_string};
use fonts::check_fonts;
use graphics::check_graphics;
use structure::{
    RoleMap, check_archive_content, check_archive_structure, check_balanced_marked_content,
    check_contents_lists, check_heading_hierarchy, check_struct_tree_root, page_content_bytes,
};
use tables::check_table_regularity;
use xmp::{
    check_pdfa_xmp, check_pdfua_xmp, check_xmp_title, decode_xmp_text, extract_stream_xmp,
    extract_xmp,
};

/// Maximum number of structure-tree nodes traversed during compliance checks.
pub(crate) const MAX_STRUCT_NODES: usize = 100_000;

/// Maximum number of tokens in one content stream that a check reads.
pub(crate) const MAX_CONTENT_TOKENS: usize = 2_000_000;

/// Maximum number of action/outline nodes visited when checking forbidden actions.
const MAX_ACTION_NODES: usize = 200_000;

/// Maximum number of resource/XObject dictionaries traversed for font or audit inspection.
const MAX_RESOURCE_NODES: usize = 10_000;

/// Maximum number of object tokens for the page tree and one check together.
const MAX_CHECK_TOKENS: usize = 5 << 20;

/// Maximum number of objects that one check names in its message.
const MAX_LISTED: usize = 8;

/// Maximum nesting depth of Form XObject recursion during compliance and audit walks.
const MAX_XOBJECT_DEPTH: usize = 16;

/// Target PDF compliance standard(s) for [`check_pdf_compliance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComplianceStandard {
    /// PDF/A-2b (ISO 19005-2, Level B).
    PdfA2b,
    /// PDF/A-2u (ISO 19005-2, Level U).
    PdfA2u,
    /// PDF/UA-1 (ISO 14289-1).
    PdfUa1,
    /// Both PDF/A-2u and PDF/UA-1.
    All,
}

impl ComplianceStandard {
    /// The schema name in the JSON report.
    pub const fn schema(self) -> &'static str {
        match self {
            Self::PdfUa1 => "weavon.check.access",
            Self::PdfA2b | Self::PdfA2u => "weavon.check.archive",
            Self::All => "weavon.check",
        }
    }

    /// Parses a compliance standard selector: `pdfa-2b`, `a-2b`, `pdfa-2u`, `a-2u`,
    /// `pdfa`, `pdfua-1`, `ua-1`, `pdfua`, or `all`.
    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.trim().to_ascii_lowercase();
        let compact: String = lower
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | '/' | ' '))
            .collect();
        weavon_ast::match_name! { compact.as_str(),
            "pdfa2b" | "a2b" => Some(Self::PdfA2b),
            "pdfa2u" | "a2u" | "pdfa" => Some(Self::PdfA2u),
            "pdfua1" | "ua1" | "pdfua" => Some(Self::PdfUa1),
            "all" | "both" => Some(Self::All),
            _ => None,
        }
    }

    /// Returns the canonical CLI name (`pdfa-2b`, `pdfa-2u`, `pdfua-1`, or `all`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PdfA2b => "pdfa-2b",
            Self::PdfA2u => "pdfa-2u",
            Self::PdfUa1 => "pdfua-1",
            Self::All => "all",
        }
    }
}

/// Result of one individual structural compliance check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComplianceCheck {
    /// Stable check identifier (for example `pdfa.output_intents` or `pdfua.lang`).
    pub id: String,
    /// Standard the check belongs to (`pdfa-2b`, `pdfa-2u`, `pdfa-2a` or `pdfua-1`).
    pub standard: &'static str,
    /// `true` when the PDF satisfies this requirement.
    pub passed: bool,
    /// Human-readable summary of what passed or failed.
    pub message: String,
}

/// Structured result of [`check_pdf_compliance`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComplianceReport {
    /// Standard(s) checked.
    pub standard: ComplianceStandard,
    /// `true` iff every check in [`Self::checks`] passed.
    pub passed: bool,
    /// Individual check outcomes in deterministic order.
    pub checks: Vec<ComplianceCheck>,
}

impl ComplianceReport {
    /// Formats the report as human-readable text.
    pub fn format_human(&self) -> String {
        human_report(self.standard.as_str(), self.passed, &self.checks)
    }

    /// Formats the report as a JSON object string.
    pub fn format_json(&self) -> String {
        let schema = self.standard.schema();
        json_report(
            Some(schema),
            self.standard.as_str(),
            self.passed,
            &self.checks,
        )
    }
}

/// Formats the checks of `standard` as human-readable text.
pub fn human_report(standard: &str, passed: bool, checks: &[ComplianceCheck]) -> String {
    let status = if passed { "PASS" } else { "FAIL" };
    let passed_count = checks.iter().filter(|c| c.passed).count();
    let mut out = say!(
        "PDF compliance check ({}): {} ({}/{} checks passed)
",
        standard,
        status,
        passed_count,
        checks.len()
    );
    for check in checks {
        let mark = if check.passed { "PASS" } else { "FAIL" };
        out.push_str(&say!(
            "  [{}] {} ({}): {}
",
            mark,
            check.id,
            check.standard,
            check.message
        ));
    }
    out
}

/// Formats the checks of `standard` as a JSON object string.
pub fn json_report(
    schema: Option<&str>,
    standard: &str,
    passed: bool,
    checks: &[ComplianceCheck],
) -> String {
    let mut out = JsonWriter::pretty(2);
    out.object(|w| {
        if let Some(schema) = schema {
            w.field_str("schema", schema);
            w.field_str("schema_version", "1.0");
        }
        w.field_str("standard", standard);
        w.field_bool("passed", passed);
        w.field("checks", |w| {
            w.array(|w| {
                for check in checks {
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("id", &check.id);
                            w.field_str("standard", check.standard);
                            w.field_bool("passed", check.passed);
                            w.field_str("message", &check.message);
                        });
                    });
                }
            });
        });
    });
    let mut text = out.into_string();
    text.push('\n');
    text
}

/// Reads for the checks. An object that cannot be read is null.
impl Document<'_> {
    #[inline(never)]
    fn value(&mut self, object: &Object) -> Object {
        self.resolve(object).unwrap_or(Object::Null)
    }

    #[inline(never)]
    fn entry(&mut self, dict: &Dict, key: &str) -> Object {
        self.lookup(dict, key).unwrap_or(Object::Null)
    }

    #[inline(never)]
    fn entry_dict(&mut self, dict: &Dict, key: &str) -> Option<Rc<Dict>> {
        self.entry(dict, key).shared_dict().cloned()
    }

    #[inline(never)]
    fn has_name(&mut self, dict: &Dict, key: &str, name: &str) -> bool {
        self.entry(dict, key).as_name() == Some(name)
    }

    #[inline(never)]
    fn is_true(&mut self, dict: &Dict, key: &str) -> bool {
        matches!(self.entry(dict, key), Object::Bool(true))
    }

    /// The decoded data. The error starts with `what`.
    #[inline(never)]
    fn data(&mut self, stream: &Stream, what: &str) -> std::result::Result<Vec<u8>, String> {
        let (problem, reason) = match self.decode_stream(stream) {
            Ok(Ok(data)) => return Ok(data),
            Ok(Err(reason)) => ("decode failed: ", reason),
            Err(error) => ("budget error: ", error.to_string()),
        };
        Err([what, problem, &reason].concat())
    }
}

#[inline(never)]
fn list(names: &mut Vec<String>, name: String) {
    if names.len() < MAX_LISTED {
        names.push(name);
    }
}

#[inline(never)]
fn shown(names: &[String], separator: &str) -> String {
    names.get(..6).unwrap_or(names).join(separator)
}

/// Whether a check passes, and why.
type Verdict = (bool, String);

struct Checks {
    standard: &'static str,
    list: Vec<ComplianceCheck>,
}

impl Checks {
    #[inline(never)]
    fn push(&mut self, id: &str, (passed, message): Verdict) {
        self.list.put(ComplianceCheck {
            id: id.to_owned(),
            standard: self.standard,
            passed,
            message,
        });
    }
}

/// Validates PDF bytes against PDF/A-2u, PDF/UA-1, or both.
///
/// Never panics on malformed, truncated, or encrypted input; parse failures
/// are recorded as failed checks in the returned [`ComplianceReport`].
pub fn check_pdf_compliance(bytes: &[u8], standard: ComplianceStandard) -> ComplianceReport {
    report(bytes, standard, &Context::pure())
}

pub(crate) fn check_pdf_compliance_in(
    bytes: &[u8],
    standard: ComplianceStandard,
    context: &Context,
) -> Result<ComplianceReport> {
    let report = report(bytes, standard, context);
    context.check_deadline().map(|()| report)
}

/// Validates PDF bytes against PDF/A-2a (ISO 19005-2, level A). The checks are
/// the checks of PDF/A-2u and the checks that only level A has. The `standard`
/// of each check is `pdfa-2a`. The file passes when each check passes.
///
/// PDF/UA-1 has stricter structure rules than level A. Level A permits a file
/// with no `/Lang` or an empty `/Lang`, an empty structure tree,
/// `/Suspects true`, a role for an unused structure type, and content with no
/// tag. So the `pdfua.` checks of [`ComplianceStandard::All`] do not settle a
/// claim of level A.
///
/// Never panics on malformed, truncated, or encrypted input. A parse failure is
/// a failed check.
pub fn check_pdfa_2a(bytes: &[u8]) -> Vec<ComplianceCheck> {
    run_checks(bytes, Some(ArchiveLevel::A), false, &Context::pure())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArchiveLevel {
    B,
    U,
    A,
}

impl ArchiveLevel {
    fn label(self) -> &'static str {
        match self {
            Self::B => "pdfa-2b",
            Self::U => "pdfa-2u",
            Self::A => "pdfa-2a",
        }
    }

    /// The values of `pdfaid:conformance` that claim this level or a level
    /// that contains it.
    fn conformances(self) -> &'static [&'static str] {
        match self {
            Self::B => &["B", "U", "A"],
            Self::U => &["U", "A"],
            Self::A => &["A"],
        }
    }
}

fn report(bytes: &[u8], standard: ComplianceStandard, context: &Context) -> ComplianceReport {
    let (level, run_ua1) = match standard {
        ComplianceStandard::PdfA2b => (Some(ArchiveLevel::B), false),
        ComplianceStandard::PdfA2u => (Some(ArchiveLevel::U), false),
        ComplianceStandard::PdfUa1 => (None, true),
        ComplianceStandard::All => (Some(ArchiveLevel::U), true),
    };
    let checks = run_checks(bytes, level, run_ua1, context);
    ComplianceReport {
        standard,
        passed: checks.iter().all(|check| check.passed),
        checks,
    }
}

const UA_LABEL: &str = "pdfua-1";

type DocumentCheck = fn(&mut Document<'_>, &Dict, &[Page]) -> Verdict;

fn run_checks(
    bytes: &[u8],
    level: Option<ArchiveLevel>,
    run_ua1: bool,
    context: &Context,
) -> Vec<ComplianceCheck> {
    let mut checks = Checks {
        standard: level.map_or(UA_LABEL, ArchiveLevel::label),
        list: Vec::new(),
    };
    if level.is_some() {
        checks.push("pdfa.header", check_header_and_binary_comment(bytes));
    }
    match Document::open_raw(bytes, context) {
        Ok(mut doc) => check_document(&mut checks, &mut doc, level, run_ua1),
        Err(err) => {
            let message = say!("PDF structure could not be parsed: {}", err);
            checks.push("pdf.parse", (false, message));
        }
    }
    checks.list
}

fn check_document(
    checks: &mut Checks,
    doc: &mut Document<'_>,
    level: Option<ArchiveLevel>,
    run_ua1: bool,
) {
    doc.part_tokens = MAX_CHECK_TOKENS;
    doc.start_part();

    let encrypted = doc.is_encrypted();
    if level.is_some() {
        let message = if encrypted {
            note!("Trailer contains /Encrypt; PDF/A-2 forbids encryption.")
        } else {
            note!("No /Encrypt dictionary present.")
        };
        checks.push("pdfa.no_encryption", (!encrypted, message.into()));
        checks.push("pdfa.trailer_id", check_trailer_id(doc));
    }

    if encrypted {
        push_encrypted_checks(checks, level, run_ua1);
        return;
    }

    let catalog = match doc.catalog() {
        Ok(catalog) => catalog,
        Err(err) => {
            let message = say!("Document catalog is invalid: {}", err);
            checks.push("pdf.catalog", (false, message));
            return;
        }
    };

    let pages = match doc.pages() {
        Ok(pages) => pages,
        Err(err) => {
            let message = say!("Page tree is invalid: {}", err);
            checks.push("pdf.pages", (false, message));
            return;
        }
    };

    doc.part_tokens = doc.tokens_left;
    doc.start_part();
    let xmp = extract_xmp(doc, &catalog);
    let fonts = (level.is_some() || run_ua1).then(|| check_fonts(doc, &pages));

    if let Some(level) = level {
        checks.push("pdfa.xmp_metadata", check_pdfa_xmp(&xmp, level));
        doc.start_part();
        checks.push(
            "pdfa.output_intents",
            check_output_intents(doc, &catalog, &pages),
        );
        if let Some([embedded, to_unicode]) = fonts.clone() {
            checks.push("pdfa.fonts_embedded", embedded);
            if level != ArchiveLevel::B {
                checks.push("pdfa.fonts_to_unicode", to_unicode);
            }
        }
        let last = if level == ArchiveLevel::A {
            LEVEL_A_CHECKS.len()
        } else {
            0
        };
        for (id, check) in LEVEL_B_IDS
            .split(' ')
            .zip(LEVEL_B_CHECKS)
            .chain(LEVEL_A_IDS.split(' ').zip(LEVEL_A_CHECKS).take(last))
        {
            doc.start_part();
            checks.push(id, check(doc, &catalog, &pages));
        }
    }

    if run_ua1 {
        let standard = std::mem::replace(&mut checks.standard, UA_LABEL);
        if let Err(err) = run_pdfua_checks(checks, doc, &catalog, &pages, &xmp, fonts) {
            let message = say!("The PDF/UA-1 checks stopped: {}", err);
            checks.push("pdfua.stopped", (false, message));
        }
        checks.standard = standard;
    }

    if doc.limited {
        let message = say!("A limit stopped a part of the work, so the checks are not complete.");
        checks.push("pdf.limits", (false, message));
    }
}

#[inline(never)]
fn push_encrypted_checks(checks: &mut Checks, level: Option<ArchiveLevel>, run_ua1: bool) {
    if let Some(level) = level {
        let level_a = LEVEL_A_IDS.split(' ').filter(|_| level == ArchiveLevel::A);
        let ids = "pdfa.xmp_metadata pdfa.output_intents pdfa.fonts_embedded pdfa.fonts_to_unicode"
            .split(' ');
        let level_b = LEVEL_B_IDS.split(' ');
        for id in ids.chain(level_b).chain(level_a) {
            if id == "pdfa.fonts_to_unicode" && level == ArchiveLevel::B {
                continue;
            }
            checks.push(id, (false, say!("Skipped because the PDF is encrypted.")));
        }
    }
    if run_ua1 {
        let message = say!("PDF is encrypted and cannot be validated for PDF/UA-1.");
        checks.standard = UA_LABEL;
        checks.push("pdfua.no_encryption", (false, message));
    }
}

const LEVEL_B_IDS: &str = "pdfa.no_forbidden_actions pdfa.annotations pdfa.graphics";
const LEVEL_B_CHECKS: [DocumentCheck; 3] = [
    check_no_forbidden_actions,
    check_annotations,
    check_graphics,
];

const LEVEL_A_IDS: &str = "pdfa.mark_info pdfa.struct_tree_root pdfa.lang pdfa.marked_content";
const LEVEL_A_CHECKS: [DocumentCheck; 4] = [
    check_archive_mark_info,
    check_archive_structure,
    check_archive_lang,
    check_archive_content,
];

const UA_IDS: &str = "\
pdfua.struct_tree_root \
pdfua.heading_hierarchy \
pdfua.table_regularity \
pdfua.contents_list \
pdfua.figure_alt \
pdfua.link_annotations \
pdfua.page_tabs \
pdfua.balanced_marked_content";
const UA_CHECKS: [DocumentCheck; 8] = [
    check_struct_tree_root,
    check_heading_hierarchy,
    check_table_regularity,
    check_contents_lists,
    check_figure_alt,
    check_tagged_annotations,
    check_page_tabs,
    check_balanced_marked_content,
];

#[inline(never)]
fn run_pdfua_checks(
    checks: &mut Checks,
    doc: &mut Document<'_>,
    catalog: &Dict,
    pages: &[Page],
    xmp: &xmp::Packet,
    fonts: Option<[Verdict; 2]>,
) -> Result<()> {
    checks.push("pdfua.xmp_metadata", check_pdfua_xmp(xmp));
    checks.push("pdfua.mark_info", check_mark_info(doc, catalog));
    checks.push(
        "pdfua.viewer_preferences",
        check_viewer_preferences(doc, catalog),
    );
    checks.push("pdfua.lang", check_catalog_lang(doc, catalog));
    checks.push("pdfua.xmp_title", check_xmp_title(xmp));
    if let Some([embedded, to_unicode]) = fonts {
        checks.push("pdfua.fonts_embedded", embedded);
        checks.push("pdfua.fonts_to_unicode", to_unicode);
    }
    for (id, check) in UA_IDS.split(' ').zip(UA_CHECKS) {
        doc.check_deadline()?;
        doc.start_part();
        checks.push(id, check(doc, catalog, pages));
    }
    Ok(())
}

fn check_header_and_binary_comment(bytes: &[u8]) -> Verdict {
    let valid_version = bytes.len() >= 8
        && bytes.starts_with(b"%PDF-1.")
        && matches!(bytes[7], b'4'..=b'7')
        && bytes.get(8).is_some_and(|&b| b == b'\n' || b == b'\r');
    if !valid_version {
        let preview = std::str::from_utf8(&bytes[..bytes.len().min(12)]).unwrap_or("<binary>");
        return (
            false,
            say!(
                "Expected %PDF-1.4 through %PDF-1.7 header at byte 0, found '{}'.",
                preview
            ),
        );
    }
    let version = std::str::from_utf8(&bytes[..8]).unwrap_or("%PDF-1.x");
    let Some(nl) = bytes[..bytes.len().min(64)]
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
    else {
        return (false, say!("Missing newline after {} header.", version));
    };
    let mut pos = nl;
    while matches!(bytes.get(pos), Some(b'\n' | b'\r')) {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'%') {
        return (
            false,
            say!(
                "Missing binary comment line (%...) immediately after {} header.",
                version
            ),
        );
    }
    let line_end = bytes[pos..bytes.len().min(pos + 64)]
        .iter()
        .position(|&b| b == b'\n' || b == b'\r')
        .map_or(bytes.len().min(pos + 64), |rel| pos + rel);
    let high_bytes = bytes
        .get(pos + 1..line_end)
        .unwrap_or_default()
        .iter()
        .filter(|&&b| b >= 0x80)
        .count();
    if high_bytes < 4 {
        return (
            false,
            say!(
                "Binary comment line has only {} high-bit byte(s); PDF/A-2u requires at least 4 bytes >= 0x80.",
                high_bytes
            ),
        );
    }
    (
        true,
        say!("Header is {} followed by a 4-byte binary comment.", version),
    )
}

#[inline(never)]
fn check_trailer_id(doc: &mut Document<'_>) -> Verdict {
    let Some(id_obj) = doc.trailer.get("ID").cloned() else {
        return (false, say!("Trailer is missing required /ID array."));
    };
    let resolved = match doc.resolve(&id_obj) {
        Ok(obj) => obj,
        Err(err) => {
            return (false, say!("Trailer /ID could not be resolved: {}", err));
        }
    };
    let Some(items) = resolved.as_array() else {
        return (false, say!("Trailer /ID is not an array."));
    };
    if items.len() != 2 {
        return (
            false,
            say!("Trailer /ID has {} element(s); expected 2.", items.len()),
        );
    }
    for (idx, item) in items.iter().enumerate() {
        let Ok(val) = doc.resolve(item) else {
            return (false, say!("Trailer /ID[{}] could not be resolved.", idx));
        };
        if val.as_bytes().is_none_or(|b| b.is_empty()) {
            return (
                false,
                say!("Trailer /ID[{}] is not a non-empty byte string.", idx),
            );
        }
    }
    (true, say!("Trailer contains a valid 2-element /ID array."))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::xmp::parse_xmp;
    use super::*;
    use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Target};
    use weavon_core::Context;

    use crate::{EmbeddedPdfOptions, PdfStandard, write_embedded_pdf};

    fn sample_doc() -> Pandoc {
        let mut meta = Meta::default();
        meta.0.insert(
            "title".into(),
            MetaValue::MetaString("Compliance Test Document".into()),
        );
        meta.0
            .insert("lang".into(), MetaValue::MetaString("en-US".into()));
        Pandoc {
            meta,
            blocks: vec![
                Block::header(1, Attr::default(), vec![Inline::Str("Introduction".into())]),
                Block::Para(vec![
                    Inline::Str("Visit ".into()),
                    Inline::link(
                        Attr::default(),
                        vec![Inline::Str("Weavon".into())],
                        Target::new("https://weavon.org", ""),
                    ),
                    Inline::Str(" for details.".into()),
                ]),
            ],
        }
    }

    fn build_minimal_pdf(objects: &[&str], trailer_extra: &str, binary_comment: bool) -> Vec<u8> {
        let mut pdf = b"%PDF-1.7\n".to_vec();
        if binary_comment {
            pdf.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");
        }
        let mut offsets = Vec::new();
        for (idx, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", idx + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R{trailer_extra} >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    #[test]
    fn selective_read_rewinds_and_keeps_stream_parameters_after_a_large_array() {
        let body = format!(
            "<< /Unused [{}] \
            /Filter [/Crypt 1 /Fl] /DP << /Predictor 99 >> \
            /DecodeParms [null << /Predictor 12.5 >>] /Length 7 >>",
            "null ".repeat(1 << 17)
        );
        let bytes = build_minimal_pdf(&["<< /Type /Catalog >>", &body], "", false);
        let context = Context::pure();
        let mut doc = Document::open_raw(&bytes, &context).unwrap();
        let parts = doc.object_parts(2, 3).unwrap();
        let dict = parts.last().unwrap().as_dict().unwrap();
        assert!(!dict.contains_key("Unused"));
        assert_eq!(dict["Length"], Object::Int(7));
        let filters = doc.stream_filters(dict).unwrap();
        assert_eq!(filters.crypt.as_deref(), Some("Identity"));
        assert_eq!(filters.names, [Rc::<str>::from("Fl")]);
        assert_eq!(
            filters.parms[0].as_ref().unwrap()["Predictor"].as_i64(),
            Some(12)
        );
    }

    #[test]
    fn audit_skips_image_bytes_and_reports_the_first_broken_operand() {
        let pdf = build_minimal_pdf(&["<< /Type /Catalog >>"], "", false);
        let context = Context::pure();
        let mut doc = Document::open_raw(&pdf, &context).unwrap();
        let mut surface = PdfAuditSurface::default();
        let text = audit::scan_audit_content_stream(
            &mut doc,
            b"(A) Tj BI /W 1 /H 1 ID (hidden) Tj EI [(B) -200 (C)] TJ << /Foo [",
            "page",
            &mut surface,
        );
        assert_eq!(text, "AB C");
        assert_eq!(surface.incomplete_reasons.len(), 1);
        assert!(surface.incomplete_reasons[0].contains("unterminated array"));
    }

    #[test]
    fn a_cancel_stops_the_pdfua_checks_of_an_open_document() {
        let pdf = write_embedded_pdf(
            &sample_doc(),
            &EmbeddedPdfOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
        let token = weavon_core::CancelToken::new();
        let mut context = Context::pure();
        context.set_cancel_token(Some(token.clone()));
        let mut doc = Document::open_raw(&pdf, &context).unwrap();
        let catalog = doc.catalog().unwrap();
        let pages = doc.pages().unwrap();
        let mut checks = Checks {
            standard: UA_LABEL,
            list: Vec::new(),
        };
        let xmp = Err(String::new());
        let done = run_pdfua_checks(&mut checks, &mut doc, &catalog, &pages, &xmp, None);
        assert!(done.is_ok());
        let has_figures = |checks: &Checks| checks.list.iter().any(|c| c.id == "pdfua.figure_alt");
        assert!(has_figures(&checks));

        token.cancel();
        checks.list.clear();
        let stopped = run_pdfua_checks(&mut checks, &mut doc, &catalog, &pages, &xmp, None);
        assert!(matches!(stopped, Err(weavon_core::Error::Cancelled)));
        assert!(!has_figures(&checks));
    }

    #[test]
    fn weavon_default_pdf_passes_both_pdfa_2u_and_pdfua_1() {
        let doc = sample_doc();
        let mut ctx = Context::pure();
        let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();

        let report = check_pdf_compliance(&pdf, ComplianceStandard::All);
        assert!(
            report.passed,
            "Expected Weavon default PDF to pass All:\n{}",
            report.format_human()
        );
        assert!(report.format_json().contains("\"passed\": true"));
    }

    #[test]
    fn weavon_pdfa_only_and_pdfua_only_pass_their_standards() {
        let doc = sample_doc();

        let mut ctx_a = Context::pure();
        let opts_a = EmbeddedPdfOptions {
            standards: Some(vec![PdfStandard::A2u]),
            ..EmbeddedPdfOptions::default()
        };
        let pdf_a = write_embedded_pdf(&doc, &opts_a, &mut ctx_a).unwrap();
        let rep_a = check_pdf_compliance(&pdf_a, ComplianceStandard::PdfA2u);
        assert!(rep_a.passed, "{}", rep_a.format_human());
        let rep_a_ua = check_pdf_compliance(&pdf_a, ComplianceStandard::PdfUa1);
        assert!(
            !rep_a_ua.passed,
            "PDF/A-only PDF should fail pdfua.xmp_metadata"
        );
        assert!(
            rep_a_ua
                .checks
                .iter()
                .any(|c| c.id == "pdfua.xmp_metadata" && !c.passed)
        );

        let mut ctx_u = Context::pure();
        let opts_u = EmbeddedPdfOptions {
            standards: Some(vec![PdfStandard::Ua1]),
            ..EmbeddedPdfOptions::default()
        };
        let pdf_u = write_embedded_pdf(&doc, &opts_u, &mut ctx_u).unwrap();
        let rep_u = check_pdf_compliance(&pdf_u, ComplianceStandard::PdfUa1);
        assert!(rep_u.passed, "{}", rep_u.format_human());
        let rep_u_a = check_pdf_compliance(&pdf_u, ComplianceStandard::PdfA2u);
        assert!(
            !rep_u_a.passed,
            "PDF/UA-only PDF should fail PDF/A-2u OutputIntents and XMP"
        );
        assert!(
            rep_u_a
                .checks
                .iter()
                .any(|c| c.id == "pdfa.output_intents" && !c.passed)
        );
    }

    #[test]
    fn synthetic_non_compliant_pdfs_fail_specific_checks() {
        // 1. Missing /Lang, missing /OutputIntents, unembedded Helvetica font, missing /ToUnicode,
        //    missing /MarkInfo, missing /ViewerPreferences, unbalanced BDC, Figure without /Alt,
        //    Link without /Contents & /StructParent, JavaScript OpenAction!
        let content = "/P <</MCID 0>> BDC BT /F1 12 Tf (Hello) Tj ET"; // unclosed BDC!
        let content_obj = format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /OpenAction << /S /JavaScript /JS (app.alert(1)) >> /StructTreeRoot 7 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R /Annots [6 0 R] >>",
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
                &content_obj,
                "<< /Type /Annot /Subtype /Link /Rect [0 0 50 20] /A << /S /URI /URI (https://example.com) >> >>",
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [8 0 R] >>",
                "<< /Type /StructElem /S /Figure /P 7 0 R >>",
            ],
            "",
            false,
        );

        let report = check_pdf_compliance(&pdf, ComplianceStandard::All);
        assert!(!report.passed);
        let failed: HashSet<&str> = report
            .checks
            .iter()
            .filter(|c| !c.passed)
            .map(|c| c.id.as_str())
            .collect();
        for expected_fail in [
            "pdfa.header",
            "pdfa.trailer_id",
            "pdfa.xmp_metadata",
            "pdfa.output_intents",
            "pdfa.fonts_embedded",
            "pdfa.fonts_to_unicode",
            "pdfa.no_forbidden_actions",
            "pdfua.xmp_metadata",
            "pdfua.mark_info",
            "pdfua.viewer_preferences",
            "pdfua.lang",
            "pdfua.xmp_title",
            "pdfua.figure_alt",
            "pdfua.link_annotations",
            "pdfua.balanced_marked_content",
        ] {
            assert!(
                failed.contains(expected_fail),
                "Expected check {expected_fail} to fail. Failed set: {failed:?}\n{}",
                report.format_human()
            );
        }

        // 2. Encrypted PDF fails pdfa.no_encryption cleanly.
        let encrypted = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [] /Count 0 >>",
            ],
            " /Encrypt << /Filter /Standard /V 2 /R 3 >> /ID [<01> <01>]",
            true,
        );
        let enc_report = check_pdf_compliance(&encrypted, ComplianceStandard::PdfA2u);
        assert!(!enc_report.passed);
        assert!(
            enc_report
                .checks
                .iter()
                .any(|c| c.id == "pdfa.no_encryption" && !c.passed)
        );
    }

    #[test]
    fn the_font_checks_read_the_appearances_of_the_annotations() {
        for normal in ["5 0 R", "<< /On 5 0 R /Off 6 0 R >>"] {
            let widget = format!(
                "<< /Type /Annot /Subtype /Widget /Rect [0 0 50 20] /AP << /N {normal} >> >>"
            );
            let pdf = build_minimal_pdf(
                &[
                    "<< /Type /Catalog /Pages 2 0 R >>",
                    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>",
                    &widget,
                    "<< /Type /XObject /Subtype /Form /BBox [0 0 50 20] /Resources << /Font << /F1 7 0 R >> >> /Length 0 >>\nstream\n\nendstream",
                    "<< /Type /XObject /Subtype /Form /BBox [0 0 50 20] /Length 0 >>\nstream\n\nendstream",
                    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
                ],
                "",
                true,
            );
            let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
            let fonts = report
                .checks
                .iter()
                .find(|check| check.id == "pdfa.fonts_embedded")
                .unwrap();
            assert!(
                !fonts.passed && fonts.message.contains("Helvetica"),
                "{normal} {fonts:?}"
            );
        }
    }

    #[test]
    fn the_marked_content_check_reads_the_forms_that_a_page_draws() {
        for (content, tagged) in [
            ("/P << /MCID 0 >> BDC 0 0 9 9 re f EMC", true),
            ("/Artifact BMC 0 0 9 9 re f EMC /Fm1 Do", true),
            ("0 0 9 9 re f", false),
            ("/P << /MCID 0 >> BDC 0 0 9 9 re f", false),
        ] {
            let form = format!(
                "<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << /XObject << /Fm1 5 0 R >> >> /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            );
            let pdf = build_minimal_pdf(
                &[
                    "<< /Type /Catalog /Pages 2 0 R >>",
                    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm1 5 0 R >> >> /Contents 4 0 R >>",
                    "<< /Length 7 >>\nstream\n/Fm1 Do\nendstream",
                    &form,
                ],
                "",
                true,
            );
            let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
            let marks = report
                .checks
                .iter()
                .find(|check| check.id == "pdfua.balanced_marked_content")
                .unwrap();
            assert_eq!(marks.passed, tagged, "{content}: {}", marks.message);
        }
    }

    #[test]
    fn stamped_pdf_stays_pdfa_2u_and_pdfua_1_compliant() {
        let doc = sample_doc();
        let mut ctx = Context::pure();
        let opts = EmbeddedPdfOptions {
            watermark: Some("CONFIDENTIAL".into()),
            bates: Some("CASE-000001".into()),
            ..EmbeddedPdfOptions::default()
        };
        let pdf = write_embedded_pdf(&doc, &opts, &mut ctx).unwrap();
        let report = check_pdf_compliance(&pdf, ComplianceStandard::All);
        assert!(
            report.passed,
            "Stamped PDF with watermark + Bates must pass PDF/A-2u and PDF/UA-1:\n{}",
            report.format_human()
        );
    }

    #[test]
    fn pdfa_accepts_1_4_and_standard_encoding_and_rejects_bad_icc_cmyk_actions_and_bogus_tounicode()
    {
        // 1. %PDF-1.4 with binary comment passes pdfa.header, simple font with WinAnsiEncoding passes pdfa.fonts_to_unicode,
        //    non-ICC OutputIntent fails pdfa.output_intents, /ResetForm fails pdfa.no_forbidden_actions.
        let mut pdf = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let bogus_icc = "not an icc profile";
        let bogus_icc_obj = format!(
            "<< /Length {} /N 3 >>\nstream\n{bogus_icc}\nendstream",
            bogus_icc.len()
        );
        let bogus_tu = "this is not a cmap";
        let bogus_tu_obj = format!(
            "<< /Length {} >>\nstream\n{bogus_tu}\nendstream",
            bogus_tu.len()
        );
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 /DestOutputProfile 5 0 R >>] /OpenAction << /S /ResetForm >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R /F2 6 0 R >> >> >>",
            "<< /Type /Font /Subtype /Type1 /BaseFont /SimpleWinAnsi /Encoding /WinAnsiEncoding >>",
            &bogus_icc_obj,
            "<< /Type /Font /Subtype /Type0 /BaseFont /BogusCMap /ToUnicode 7 0 R >>",
            &bogus_tu_obj,
        ];
        let mut offsets = Vec::new();
        for (idx, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", idx + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R /ID [<01> <01>] >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );

        let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfA2u);
        let by_id: HashMap<&str, &ComplianceCheck> =
            report.checks.iter().map(|c| (c.id.as_str(), c)).collect();
        assert!(
            by_id["pdfa.header"].passed,
            "PDF 1.4 with binary comment must pass pdfa.header: {}",
            by_id["pdfa.header"].message
        );
        assert!(
            !by_id["pdfa.output_intents"].passed,
            "bogus ICC bytes must fail pdfa.output_intents"
        );
        assert!(
            !by_id["pdfa.no_forbidden_actions"].passed,
            "/ResetForm must fail pdfa.no_forbidden_actions"
        );
        assert!(
            !by_id["pdfa.fonts_to_unicode"].passed
                && by_id["pdfa.fonts_to_unicode"].message.contains("BogusCMap")
                && !by_id["pdfa.fonts_to_unicode"]
                    .message
                    .contains("SimpleWinAnsi"),
            "SimpleWinAnsi should be permitted while BogusCMap fails: {}",
            by_id["pdfa.fonts_to_unicode"].message
        );

        // 2. Valid sRGB ICC profile + DeviceCMYK operator fails pdfa.output_intents.
        let icc = weavon_data::fonts::srgb_v2_icc();
        let mut cmyk_pdf = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offs = Vec::new();
        let cmyk_stream = b"0 0 0 1 k 10 10 20 20 re f";
        let add_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, id: usize, body: &[u8]| {
            offs.push(buf.len());
            buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            buf.extend_from_slice(body);
            buf.extend_from_slice(b"\nendobj\n");
        };
        add_obj(
            &mut cmyk_pdf,
            &mut offs,
            1,
            b"<< /Type /Catalog /Pages 2 0 R /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 /DestOutputProfile 5 0 R >>] >>",
        );
        add_obj(
            &mut cmyk_pdf,
            &mut offs,
            2,
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        );
        add_obj(
            &mut cmyk_pdf,
            &mut offs,
            3,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        );
        let mut s4 = format!("<< /Length {} >>\nstream\n", cmyk_stream.len()).into_bytes();
        s4.extend_from_slice(cmyk_stream);
        s4.extend_from_slice(b"\nendstream");
        add_obj(&mut cmyk_pdf, &mut offs, 4, &s4);
        let mut s5 = format!("<< /Length {} /N 3 >>\nstream\n", icc.len()).into_bytes();
        s5.extend_from_slice(icc);
        s5.extend_from_slice(b"\nendstream");
        add_obj(&mut cmyk_pdf, &mut offs, 5, &s5);
        let xref = cmyk_pdf.len();
        cmyk_pdf.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
        for off in offs {
            cmyk_pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        cmyk_pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size 6 /Root 1 0 R /ID [<01> <01>] >>\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let cmyk_rep = check_pdf_compliance(&cmyk_pdf, ComplianceStandard::PdfA2u);
        assert!(
            cmyk_rep.checks.iter().any(|c| c.id == "pdfa.output_intents"
                && !c.passed
                && c.message.contains("DeviceCMYK")),
            "DeviceCMYK with sRGB OutputIntent must fail: {}",
            cmyk_rep.format_human()
        );
    }

    #[test]
    fn pdfua_requires_tabs_s_and_tagged_painting_operators() {
        // Balanced BDC/EMC, PLUS untagged `BT (leak) Tj ET`, PLUS `/Annots` without `/Tabs /S`.
        let content = "/P <</MCID 0>> BDC EMC BT /F1 12 Tf (Untagged) Tj ET";
        let content_obj = format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        );
        let pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Annots [5 0 R] >>",
                &content_obj,
                "<< /Type /Annot /Subtype /Link /Rect [0 0 50 20] /Contents (Link) /StructParent 1 >>",
            ],
            "",
            true,
        );
        let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.id == "pdfua.page_tabs" && !c.passed),
            "annotated page without /Tabs /S must fail pdfua.page_tabs: {}",
            report.format_human()
        );
        assert!(
            report
                .checks
                .iter()
                .any(|c| c.id == "pdfua.balanced_marked_content"
                    && !c.passed
                    && c.message.contains("untagged")),
            "untagged Tj outside BDC/EMC must fail pdfua.balanced_marked_content: {}",
            report.format_human()
        );
    }

    #[test]
    fn audit_surface_walks_properties_form_xobjects_nested_jpegs_joins_split_runs_and_ignores_operators()
     {
        let page_stream = "/Span /MC0 BDC BT /F1 12 Tf [(Split) -5 (Secret77)] TJ ET EMC /Fm1 Do";
        let page_obj = format!(
            "<< /Length {} >>\nstream\n{page_stream}\nendstream",
            page_stream.len()
        );
        let form_stream = "BT /F1 12 Tf (FormSecret88) Tj ET /Im1 Do";
        let form_obj = format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources << /XObject << /Im1 7 0 R >> >> /Length {} >>\nstream\n{form_stream}\nendstream",
            form_stream.len()
        );
        let jpeg_stub = "\u{00FF}\u{00D8}\u{00FF}\u{00D9}";
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        let add = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, id: usize, body: &[u8]| {
            offs.push(buf.len());
            buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            buf.extend_from_slice(body);
            buf.extend_from_slice(b"\nendobj\n");
        };
        add(&mut pdf, &mut offs, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
        add(
            &mut pdf,
            &mut offs,
            2,
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        );
        add(
            &mut pdf,
            &mut offs,
            3,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Properties << /MC0 5 0 R >> /XObject << /Fm1 6 0 R >> >> /Contents 4 0 R >>",
        );
        add(&mut pdf, &mut offs, 4, page_obj.as_bytes());
        add(&mut pdf, &mut offs, 5, b"<< /ActualText (PropSecret99) >>");
        add(&mut pdf, &mut offs, 6, form_obj.as_bytes());
        let mut img = b"<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Filter /DCTDecode /Length 4 >>\nstream\n".to_vec();
        img.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xD9]);
        img.extend_from_slice(b"\nendstream");
        let _ = jpeg_stub;
        add(&mut pdf, &mut offs, 7, &img);
        let xref = pdf.len();
        pdf.extend_from_slice(b"xref\n0 8\n0000000000 65535 f \n");
        for off in offs {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!("trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );

        let surface = extract_pdf_audit_surface(&pdf).unwrap();
        assert!(
            surface.incomplete_reasons.is_empty(),
            "{:?}",
            surface.incomplete_reasons
        );
        assert!(
            surface
                .actual_texts
                .iter()
                .any(|(_, v)| v == "PropSecret99"),
            "expected /Properties /ActualText: {:?}",
            surface.actual_texts
        );
        assert!(
            surface
                .raw_stream_texts
                .iter()
                .any(|(_, s)| s.contains("SplitSecret77")),
            "expected joined TJ token SplitSecret77: {:?}",
            surface.raw_stream_texts
        );
        assert!(
            surface
                .raw_stream_texts
                .iter()
                .any(|(_, s)| s.contains("FormSecret88")),
            "expected Form XObject text FormSecret88: {:?}",
            surface.raw_stream_texts
        );
        assert!(
            surface
                .raw_stream_texts
                .iter()
                .all(|(_, s)| !s.contains("BT") && !s.contains("Tf")),
            "raw PDF operator names must not pollute raw_stream_texts: {:?}",
            surface.raw_stream_texts
        );
        assert_eq!(
            surface.embedded_jpegs.len(),
            1,
            "nested JPEG inside Form XObject must be discovered"
        );

        // Undecodable content stream must populate incomplete_reasons (fail closed).
        let bad_stream = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
                "<< /Filter /FlateDecode /Length 4 >>\nstream\nXXXX\nendstream",
            ],
            "",
            true,
        );
        let bad_surface = extract_pdf_audit_surface(&bad_stream).unwrap();
        assert!(
            !bad_surface.incomplete_reasons.is_empty(),
            "undecodable content stream must record incomplete_reasons"
        );
    }

    #[test]
    fn pdf_reader_and_audit_surface_expand_ligatures_and_unicode_equivalents() {
        let cmap = "begincmap 1 begincodespacerange <00><FF> endcodespacerange \
            5 beginbfchar\n<41><0047>\n<42><0072>\n<43><0069>\n<44><FB03>\n<45><006E>\n\
            endbfchar endcmap";
        let lig_stream = "BT /F2 12 Tf 72 700 Td (ABCDE) Tj ET";
        let lig_obj = format!(
            "<< /Length {} >>\nstream\n{lig_stream}\nendstream",
            lig_stream.len()
        );
        let lig_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F2 5 0 R >> >> >>",
                &lig_obj,
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Differences [65 /G /r /i /x /n] >> /ToUnicode 6 0 R >>",
                &format!("<< /Length {} >>\nstream\n{cmap}\nendstream", cmap.len()),
            ],
            "",
            true,
        );
        let mut ctx = Context::pure();
        let doc = crate::read_pdf(&lig_pdf, &weavon_core::ReaderOptions::default(), &mut ctx)
            .expect("read ligature PDF");
        let ast_text = weavon_core::shared::stringify_blocks(&doc.blocks);
        assert!(
            ast_text.contains("Griffin"),
            "read_pdf must expand U+FB03 ligature to Griffin, got {ast_text:?}"
        );
        let surface = extract_pdf_audit_surface(&lig_pdf).unwrap();
        assert!(
            surface
                .page_texts
                .iter()
                .any(|(_, t)| t.contains("Griffin")),
            "audit surface page_texts must expand U+FB03 ligature: {:?}",
            surface.page_texts
        );

        let f3_cmap = "begincmap 1 begincodespacerange <00><FF> endcodespacerange \
            7 beginbfchar\n\
            <41><004F>\n<42><2019>\n<43><004E>\n<44><00AD>\n<45><2013>\n<46><00DF>\n<47><0065>\n\
            endbfchar endcmap";
        let f3_stream = "BT /F2 12 Tf 72 700 Td (ABCD EFG) Tj ET";
        let f3_obj = format!(
            "<< /Length {} >>\nstream\n{f3_stream}\nendstream",
            f3_stream.len()
        );
        let f3_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F2 5 0 R >> >> >>",
                &f3_obj,
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>",
                &format!(
                    "<< /Length {} >>\nstream\n{f3_cmap}\nendstream",
                    f3_cmap.len()
                ),
            ],
            "",
            true,
        );
        let f3_surface = extract_pdf_audit_surface(&f3_pdf).unwrap();
        assert!(
            f3_surface
                .hidden_texts
                .iter()
                .any(|t| t.contains("O'N") && t.contains("-\u{00DF}e")),
            "audit surface hidden_texts must expose normalized Unicode forms: {:?}",
            f3_surface.hidden_texts
        );
    }

    #[test]
    fn audit_surface_preserves_case_sensitive_sharp_s_and_compound_hyphens() {
        let make_pdf = |ops: &str| {
            let stream = format!("<< /Length {} >>\nstream\n{ops}\nendstream", ops.len());
            build_minimal_pdf(
                &[
                    "<< /Type /Catalog /Pages 2 0 R >>",
                    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
                    &stream,
                    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
                ],
                "",
                true,
            )
        };
        let sizes_surface =
            extract_pdf_audit_surface(&make_pdf("BT /F1 12 Tf 20 160 Td (Ma\\337e) Tj ET"))
                .unwrap();
        assert!(
            !sizes_surface
                .hidden_texts
                .iter()
                .any(|t| t.contains("Masse")),
            "audit surface must not fabricate 'Masse' from 'Maße': {:?}",
            sizes_surface.hidden_texts
        );

        let compound_surface = extract_pdf_audit_surface(&make_pdf(
            "BT /F1 12 Tf 14 TL 20 160 Td (well-) Tj T* (known) Tj ET",
        ))
        .unwrap();
        assert!(
            !compound_surface
                .hidden_texts
                .iter()
                .any(|t| t.contains("wellknown")),
            "audit surface must not collapse compound 'well-known' to 'wellknown': {:?}",
            compound_surface.hidden_texts
        );

        let range_surface = extract_pdf_audit_surface(&make_pdf(
            "BT /F1 12 Tf 14 TL 20 160 Td (2024-) Tj T* (2025) Tj ET",
        ))
        .unwrap();
        assert!(
            !range_surface
                .hidden_texts
                .iter()
                .any(|t| t.contains("20242025")),
            "audit surface must not collapse numeric range '2024-2025' to '20242025': {:?}",
            range_surface.hidden_texts
        );
    }

    fn with_invalid_heading_tag(mut pdf: Vec<u8>, from: &[u8; 6], to: &[u8; 6]) -> Vec<u8> {
        let at = pdf.windows(6).position(|window| window == from).unwrap();
        pdf[at..at + 6].copy_from_slice(to);
        pdf
    }

    #[test]
    fn pdfua_rejects_skipped_headings_and_untagged_or_altless_images_and_supports_a2b_and_a2u_title()
     {
        // 1. Standard parser accepts both short and long forms.
        for (raw, expected) in [
            ("a-2u", ComplianceStandard::PdfA2u),
            ("pdfa-2u", ComplianceStandard::PdfA2u),
            ("a-2b", ComplianceStandard::PdfA2b),
            ("pdfa-2b", ComplianceStandard::PdfA2b),
            ("ua-1", ComplianceStandard::PdfUa1),
            ("pdfua-1", ComplianceStandard::PdfUa1),
        ] {
            assert_eq!(ComplianceStandard::parse(raw), Some(expected), "{raw}");
        }

        // 2. A skipped heading level (H1 -> H3) fails pdfua.heading_hierarchy.
        let skipped_doc = Pandoc {
            meta: sample_doc().meta,
            blocks: vec![
                Block::header(1, Attr::default(), vec![Inline::Str("Top".into())]),
                Block::header(2, Attr::default(), vec![Inline::Str("Skipped H3".into())]),
            ],
        };
        let mut ctx = Context::pure();
        let skipped_pdf =
            write_embedded_pdf(&skipped_doc, &EmbeddedPdfOptions::default(), &mut ctx).unwrap();
        let skipped_pdf = with_invalid_heading_tag(skipped_pdf, b"/S /H2", b"/S /H3");
        let ua_rep = check_pdf_compliance(&skipped_pdf, ComplianceStandard::PdfUa1);
        assert!(!ua_rep.passed, "{}", ua_rep.format_human());
        assert!(
            ua_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.heading_hierarchy"
                    && !c.passed
                    && c.message.contains("H1 -> H3")),
            "{}",
            ua_rep.format_human()
        );
        let all_rep = check_pdf_compliance(&skipped_pdf, ComplianceStandard::All);
        assert!(!all_rep.passed);

        // 3. Visible content image without /Alt fails pdfua.figure_alt (cannot bypass as /Artifact).
        let tiny_jpeg = include_bytes!("../tests/fixtures/rgb.jpg");
        let img_doc = Pandoc {
            meta: sample_doc().meta,
            blocks: vec![Block::Para(vec![Inline::image(
                Attr::default(),
                Vec::new(),
                Target::new("pic.jpg", ""),
            )])],
        };
        let mut img_ctx = Context::pure();
        img_ctx.media.insert(
            "pic.jpg",
            weavon_core::MediaItem {
                mime_type: "image/jpeg".into(),
                contents: tiny_jpeg.to_vec(),
            },
        );
        let img_pdf =
            write_embedded_pdf(&img_doc, &EmbeddedPdfOptions::default(), &mut img_ctx).unwrap();
        let fig_rep = check_pdf_compliance(&img_pdf, ComplianceStandard::PdfUa1);
        assert!(!fig_rep.passed, "{}", fig_rep.format_human());
        assert!(
            fig_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.figure_alt" && !c.passed),
            "image without alt must fail pdfua.figure_alt:\n{}",
            fig_rep.format_human()
        );

        // 4. Synthetic PDF drawing /Subtype /Image inside /P (outside /Figure) also fails pdfua.figure_alt.
        let untagged_img_stream = "/P <</MCID 0>> BDC q 50 0 0 50 10 10 cm /Im1 Do Q EMC";
        let untagged_img_obj = format!(
            "<< /Length {} >>\nstream\n{untagged_img_stream}\nendstream",
            untagged_img_stream.len()
        );
        let synth_untagged = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>",
                &untagged_img_obj,
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream",
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [7 0 R] >>",
                "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K [0] >>",
            ],
            "",
            true,
        );
        let synth_rep = check_pdf_compliance(&synth_untagged, ComplianceStandard::PdfUa1);
        assert!(
            synth_rep.checks.iter().any(|c| c.id == "pdfua.figure_alt"
                && !c.passed
                && c.message.contains("lack a /Figure")),
            "{}",
            synth_rep.format_human()
        );

        // 5. --pdf-standard=a-2u preserves <dc:title> even without explicit YAML title.
        let no_meta_doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::header(
                1,
                Attr::default(),
                vec![Inline::Str("Heading Title".into())],
            )],
        };
        let mut a2u_ctx = Context::pure();
        let a2u_pdf = write_embedded_pdf(
            &no_meta_doc,
            &EmbeddedPdfOptions {
                standards: Some(vec![PdfStandard::A2u]),
                ..EmbeddedPdfOptions::default()
            },
            &mut a2u_ctx,
        )
        .unwrap();
        let a2u_ua = check_pdf_compliance(&a2u_pdf, ComplianceStandard::PdfUa1);
        assert!(
            a2u_ua
                .checks
                .iter()
                .any(|c| c.id == "pdfua.xmp_title" && c.passed),
            "a-2u must preserve dc:title:\n{}",
            a2u_ua.format_human()
        );

        // 6. --pdf-standard=a-2b passes PdfA2b and fails PdfA2u.
        let mut a2b_ctx = Context::pure();
        let a2b_pdf = write_embedded_pdf(
            &sample_doc(),
            &EmbeddedPdfOptions {
                standards: Some(vec![PdfStandard::A2b]),
                ..EmbeddedPdfOptions::default()
            },
            &mut a2b_ctx,
        )
        .unwrap();
        let rep_2b = check_pdf_compliance(&a2b_pdf, ComplianceStandard::PdfA2b);
        assert!(rep_2b.passed, "{}", rep_2b.format_human());
        let rep_2u = check_pdf_compliance(&a2b_pdf, ComplianceStandard::PdfA2u);
        assert!(!rep_2u.passed, "a-2b PDF must fail PdfA2u check");
    }

    #[test]
    fn pdfua1_hardening_rejects_unembedded_fonts_h2_first_form_reuse_unreferenced_figure_and_commented_xmp()
     {
        // 1. PDF/UA-1 must check embedded fonts and /ToUnicode even without PdfA2u.
        let metadata = packet(
            "",
            "<pdfuaid:part>1</pdfuaid:part><dc:title><rdf:Alt><rdf:li>T</rdf:li></rdf:Alt></dc:title>",
        );
        let metadata = format!(
            "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{metadata}\nendstream",
            metadata.len()
        );
        let unembedded_font_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /MarkInfo << /Marked true >> /ViewerPreferences << /DisplayDocTitle true >> /Lang (en) /Metadata 5 0 R /StructTreeRoot 6 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Tabs /S /Resources << /Font << /F1 7 0 R >> >> /Contents 4 0 R >>",
                "<< /Length 34 >>\nstream\n/P <</MCID 0>> BDC BT /F1 11 Tf (Hi) Tj ET EMC\nendstream",
                &metadata,
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [8 0 R] >>",
                "<< /Type /Font /Subtype /Type1 /BaseFont /CustomUnembedded >>",
                "<< /Type /StructElem /S /P /P 6 0 R /Pg 3 0 R /K [0] >>",
            ],
            "",
            true,
        );
        let ua_font_rep = check_pdf_compliance(&unembedded_font_pdf, ComplianceStandard::PdfUa1);
        assert!(!ua_font_rep.passed, "{}", ua_font_rep.format_human());
        assert!(
            ua_font_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.fonts_embedded" && !c.passed),
            "unembedded font must fail pdfua.fonts_embedded:\n{}",
            ua_font_rep.format_human()
        );
        assert!(
            ua_font_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.fonts_to_unicode" && !c.passed),
            "missing /ToUnicode must fail pdfua.fonts_to_unicode:\n{}",
            ua_font_rep.format_human()
        );

        // Paired positive: default Weavon PDF passes both pdfua.fonts_embedded & pdfua.fonts_to_unicode.
        let mut ok_ctx = Context::pure();
        let ok_pdf =
            write_embedded_pdf(&sample_doc(), &EmbeddedPdfOptions::default(), &mut ok_ctx).unwrap();
        let ok_ua = check_pdf_compliance(&ok_pdf, ComplianceStandard::PdfUa1);
        assert!(
            ok_ua
                .checks
                .iter()
                .any(|c| c.id == "pdfua.fonts_embedded" && c.passed)
                && ok_ua
                    .checks
                    .iter()
                    .any(|c| c.id == "pdfua.fonts_to_unicode" && c.passed),
            "{}",
            ok_ua.format_human()
        );

        // 2. First heading H2 (or deeper, Matterhorn 14-002) must fail pdfua.heading_hierarchy.
        let h2_first_doc = Pandoc {
            meta: sample_doc().meta,
            blocks: vec![
                Block::header(2, Attr::default(), vec![Inline::Str("Starts at H2".into())]),
                Block::Para(vec![Inline::Str("Body.".into())]),
            ],
        };
        let mut h2_ctx = Context::pure();
        let h2_pdf =
            write_embedded_pdf(&h2_first_doc, &EmbeddedPdfOptions::default(), &mut h2_ctx).unwrap();
        let h2_pdf = with_invalid_heading_tag(h2_pdf, b"/S /H1", b"/S /H2");
        let h2_rep = check_pdf_compliance(&h2_pdf, ComplianceStandard::PdfUa1);
        assert!(
            h2_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.heading_hierarchy" && !c.passed),
            "first heading H2 must fail pdfua.heading_hierarchy:\n{}",
            h2_rep.format_human()
        );

        // Paired positive: H1 -> H2 passes.
        let h1_h2_doc = Pandoc {
            meta: sample_doc().meta,
            blocks: vec![
                Block::header(1, Attr::default(), vec![Inline::Str("Starts at H1".into())]),
                Block::header(2, Attr::default(), vec![Inline::Str("Subheading".into())]),
            ],
        };
        let mut h1_ctx = Context::pure();
        let h1_pdf =
            write_embedded_pdf(&h1_h2_doc, &EmbeddedPdfOptions::default(), &mut h1_ctx).unwrap();
        let h1_rep = check_pdf_compliance(&h1_pdf, ComplianceStandard::PdfUa1);
        assert!(
            h1_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.heading_hierarchy" && c.passed),
            "{}",
            h1_rep.format_human()
        );

        // 3. Form XObject reuse: tagged/artifact first, untagged second must still fail pdfua.figure_alt!
        let form_reuse_stream = "/Artifact BMC /Fm1 Do EMC /Fm1 Do";
        let form_reuse_obj = format!(
            "<< /Length {} >>\nstream\n{form_reuse_stream}\nendstream",
            form_reuse_stream.len()
        );
        let form_reuse_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm1 5 0 R >> >> /Contents 4 0 R >>",
                &form_reuse_obj,
                "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im1 6 0 R >> >> /Length 7 >>\nstream\n/Im1 Do\nendstream",
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream",
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [] >>",
            ],
            "",
            true,
        );
        let reuse_rep = check_pdf_compliance(&form_reuse_pdf, ComplianceStandard::PdfUa1);
        assert!(
            reuse_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.figure_alt" && !c.passed),
            "untagged reuse of Form XObject after artifact use must fail pdfua.figure_alt:\n{}",
            reuse_rep.format_human()
        );

        // Paired positive: both uses inside /Artifact pass pdfua.figure_alt.
        let both_art_stream = "/Artifact BMC /Fm1 Do EMC /Artifact BMC /Fm1 Do EMC";
        let both_art_obj = format!(
            "<< /Length {} >>\nstream\n{both_art_stream}\nendstream",
            both_art_stream.len()
        );
        let both_art_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm1 5 0 R >> >> /Contents 4 0 R >>",
                &both_art_obj,
                "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im1 6 0 R >> >> /Length 7 >>\nstream\n/Im1 Do\nendstream",
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream",
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [] >>",
            ],
            "",
            true,
        );
        let both_art_rep = check_pdf_compliance(&both_art_pdf, ComplianceStandard::PdfUa1);
        assert!(
            both_art_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.figure_alt" && c.passed),
            "{}",
            both_art_rep.format_human()
        );

        // 4. Unreferenced /Figure BMC and /Figure <</MCID 99>> BDC must fail pdfua.figure_alt.
        for fake_stream in [
            "/Figure BMC /Im1 Do EMC",
            "/Figure << /MCID 99 >> BDC /Im1 Do EMC",
        ] {
            let obj = format!(
                "<< /Length {} >>\nstream\n{fake_stream}\nendstream",
                fake_stream.len()
            );
            let pdf = build_minimal_pdf(
                &[
                    "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>",
                    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>",
                    &obj,
                    "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream",
                    "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [7 0 R] >>",
                    "<< /Type /StructElem /S /Figure /Alt (Real) /P 6 0 R /Pg 3 0 R /K [0] >>",
                ],
                "",
                true,
            );
            let rep = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
            assert!(
                rep.checks
                    .iter()
                    .any(|c| c.id == "pdfua.figure_alt" && !c.passed),
                "fake figure stream `{fake_stream}` must fail pdfua.figure_alt:\n{}",
                rep.format_human()
            );
        }

        // Paired positive: /Figure << /MCID 0 >> BDC referenced from /StructTreeRoot with /Alt passes.
        let good_fig_stream = "/Figure << /MCID 0 >> BDC /Im1 Do EMC";
        let good_fig_obj = format!(
            "<< /Length {} >>\nstream\n{good_fig_stream}\nendstream",
            good_fig_stream.len()
        );
        let good_fig_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 6 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Im1 5 0 R >> >> /Contents 4 0 R >>",
                &good_fig_obj,
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream",
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [7 0 R] >>",
                "<< /Type /StructElem /S /Figure /Alt (Real) /P 6 0 R /Pg 3 0 R /K [0] >>",
            ],
            "",
            true,
        );
        let good_fig_rep = check_pdf_compliance(&good_fig_pdf, ComplianceStandard::PdfUa1);
        assert!(
            good_fig_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.figure_alt" && c.passed),
            "{}",
            good_fig_rep.format_human()
        );

        // 5. XML comments in XMP must not spoof <dc:title> or <pdfuaid:part>.
        for bogus in [
            "<!-- <dc:title>Fake</dc:title> -->",
            "<dc:title><!-- Fake --></dc:title>",
            "<dc:title/>",
        ] {
            let (ok, msg) = check_xmp_title(&parse_xmp(&packet(" pdfuaid:part='1'", bogus)));
            assert!(!ok, "commented/empty XMP title must fail: {bogus} -> {msg}");
        }
        let commented = packet("", "<!-- <pdfuaid:part>1</pdfuaid:part> -->");
        let (comment_ua_ok, _) = check_pdfua_xmp(&parse_xmp(&commented));
        assert!(!comment_ua_ok, "commented pdfuaid:part must fail");

        // Paired positive: XML comment before real <dc:title> still passes.
        let real = "<!-- <dc:title>Fake</dc:title> --><dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Real &amp; Valid</rdf:li></rdf:Alt></dc:title>";
        let (real_ok, msg) = check_xmp_title(&parse_xmp(&packet("", real)));
        assert!(real_ok, "real dc:title after XML comment must pass");
        assert!(msg.contains("(Real & Valid)"), "{msg}");
    }

    fn packet(attributes: &str, properties: &str) -> String {
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
             xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description rdf:about=\"\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" \
             xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"{attributes}>{properties}</rdf:Description>\
             </rdf:RDF></x:xmpmeta>"
        )
    }

    #[test]
    fn xmp_reader_handles_utf8_bom_and_rejects_plain_text_false_positives() {
        let pdfa = packet(" pdfaid:part=\"2\" pdfaid:conformance=\"B\"", "");
        let pdfua = packet(" pdfuaid:part='1'", "");
        let begin = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>";
        for start in ["", "\u{feff}", begin, &format!("\u{feff}{begin}")] {
            let (pdfa_ok, pdfa_msg) =
                check_pdfa_xmp(&parse_xmp(&format!("{start}{pdfa}")), ArchiveLevel::B);
            assert!(pdfa_ok, "{start:?} PDF/A XMP must pass: {pdfa_msg}");
            let (pdfua_ok, pdfua_msg) = check_pdfua_xmp(&parse_xmp(&format!("{start}{pdfua}")));
            assert!(pdfua_ok, "{start:?} PDF/UA XMP must pass: {pdfua_msg}");
        }

        for not_xmp in [
            format!("caf\u{00e9}{pdfua}"),
            pdfua.replace(" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\"", ""),
            pdfua.replace("/pdfua/ns/id/", "/other/ns/id/"),
        ] {
            assert!(!check_pdfua_xmp(&parse_xmp(&not_xmp)).0, "{not_xmp}");
        }

        // Plain body text mentioning identification substrings outside XML attributes must fail.
        let text = packet(
            " dc:source=\"pdfuaid:part='1'\"",
            "<dc:description>Example pdfaid:part=\"2\" pdfaid:conformance=\"B\" pdfuaid:part=\"1\"</dc:description>",
        );
        let text = parse_xmp(&text);
        assert!(
            !check_pdfa_xmp(&text, ArchiveLevel::B).0,
            "plain text mentioning pdfaid attributes must not satisfy PDF/A check"
        );
        assert!(
            !check_pdfua_xmp(&text).0,
            "plain text or another attribute value mentioning pdfuaid:part must not satisfy PDF/UA check"
        );
    }

    #[test]
    fn pdfua_figure_alt_requires_form_xobject_stm_match_and_fails_closed_on_deep_forms() {
        // 1. Page struct element references page MCID 0 (no /Stm), while image sits inside Form
        // XObject 5 0 R under /Figure << /MCID 0 >> BDC. Page MCID 0 must not satisfy Form MCID 0.
        let form_stream = "/Figure << /MCID 0 >> BDC /Im1 Do EMC";
        let form_obj = format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im1 6 0 R >> >> /Length {} >>\nstream\n{form_stream}\nendstream",
            form_stream.len()
        );
        let mismatched_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm1 5 0 R >> >> /Contents 4 0 R >>",
                "<< /Length 7 >>\nstream\n/Fm1 Do\nendstream",
                &form_obj,
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream",
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [8 0 R] >>",
                "<< /Type /StructElem /S /Figure /Alt (Page only) /P 7 0 R /Pg 3 0 R /K [0] >>",
            ],
            "",
            true,
        );
        let mismatched_rep = check_pdf_compliance(&mismatched_pdf, ComplianceStandard::PdfUa1);
        assert!(
            mismatched_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.figure_alt" && !c.passed),
            "page-stream MCID 0 must not satisfy Form XObject MCID 0:\n{}",
            mismatched_rep.format_human()
        );

        // 2. Paired positive where /MCR explicitly binds /Stm 5 0 R passes pdfua.figure_alt.
        let matched_pdf = build_minimal_pdf(
            &[
                "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 7 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm1 5 0 R >> >> /Contents 4 0 R >>",
                "<< /Length 7 >>\nstream\n/Fm1 Do\nendstream",
                &form_obj,
                "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream",
                "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [8 0 R] >>",
                "<< /Type /StructElem /S /Figure /Alt (Form figure) /P 7 0 R /K [<< /Type /MCR /Pg 3 0 R /Stm 5 0 R /MCID 0 >>] >>",
            ],
            "",
            true,
        );
        let matched_rep = check_pdf_compliance(&matched_pdf, ComplianceStandard::PdfUa1);
        assert!(
            matched_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.figure_alt" && c.passed),
            "Form XObject /Figure MCID with matching /Stm must pass:\n{}",
            matched_rep.format_human()
        );

        // 3. Nested Form XObjects exceeding MAX_XOBJECT_DEPTH must fail closed.
        let depth_chain = MAX_XOBJECT_DEPTH + 2;
        let struct_root_id = 5 + depth_chain + 1;
        let mut objs: Vec<String> = Vec::new();
        objs.push(format!(
            "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot {struct_root_id} 0 R >>"
        ));
        objs.push("<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned());
        objs.push(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Fm0 5 0 R >> >> /Contents 4 0 R >>".to_owned(),
        );
        objs.push("<< /Length 7 >>\nstream\n/Fm0 Do\nendstream".to_owned());
        for level in 0..depth_chain {
            let next_id = 5 + level + 1;
            if level + 1 < depth_chain {
                let next_name = format!("Fm{}", level + 1);
                let body = format!("/{next_name} Do");
                objs.push(format!(
                    "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /{next_name} {next_id} 0 R >> >> /Length {} >>\nstream\n{body}\nendstream",
                    body.len()
                ));
            } else {
                objs.push(format!(
                    "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im1 {next_id} 0 R >> >> /Length 7 >>\nstream\n/Im1 Do\nendstream"
                ));
            }
        }
        objs.push(
            "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1 >>\nstream\n\x00\nendstream".to_owned(),
        );
        objs.push("<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [] >>".to_owned());
        let obj_refs: Vec<&str> = objs.iter().map(String::as_str).collect();
        let deep_pdf = build_minimal_pdf(&obj_refs, "", true);
        let deep_rep = check_pdf_compliance(&deep_pdf, ComplianceStandard::PdfUa1);
        assert!(
            deep_rep
                .checks
                .iter()
                .any(|c| c.id == "pdfua.figure_alt" && !c.passed),
            "Form XObject nesting past MAX_XOBJECT_DEPTH must fail closed:\n{}",
            deep_rep.format_human()
        );
    }
}
