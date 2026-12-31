//! `weavon check --pdfx` and `weavon check --facturx`.

use crate::Result;
use crate::lists::{CollectVec as _, PushAll as _};
use std::fmt::Display;

use weavon::ast::json::JsonWriter;
use weavon::byte_source::SliceSource;
use weavon::{Diagnostic, Severity};
use weavon_cos::{
    CheckFinding, CheckSeverity, CosDoc, ObjRef, PdfXProfile, PdfXRuleId, check_facturx,
    check_pdfx_source,
};

use super::Detail;
use super::pdf_file::{failed, limits};
use super::signatures::write_place;
use crate::terminal::line_text;

pub(super) enum Profile {
    OfFile,
    /// One profile, or the editions of one profile with the newest one last.
    Named(Vec<PdfXProfile>),
}

impl Profile {
    #[cold]
    #[inline(never)]
    pub(super) fn parse(value: Option<&str>) -> Result<Self> {
        let Some(value) = value else {
            return Ok(Self::OfFile);
        };
        let short = |name: &str| {
            let name = name.to_ascii_lowercase().replace(['-', ':', '/'], "");
            let name = name.strip_prefix("pdf").unwrap_or(&name);
            name.strip_prefix('x').unwrap_or(name).to_owned()
        };
        let start = short(value);
        let mut found = PdfXProfile::ALL.to_vec();
        found.retain(|profile| !start.is_empty() && short(profile.name()).starts_with(&start));
        if found.is_empty() {
            return Err(opt_err!(
                "weavon check: unknown --pdfx profile '{}'. The profiles are x-1a:2001, x-1a:2003, x-3:2002, x-3:2003, x-4 and x-6.",
                value
            ));
        }
        Ok(Self::Named(found))
    }
}

/// Checks `file` against the profile that its metadata names. When the
/// metadata does not name `wanted`, the check uses the newest edition.
#[cold]
#[inline(never)]
pub(super) fn pdfx(
    file: &[u8],
    wanted: &Profile,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Detail> {
    let source = SliceSource(file);
    let mut report = None;
    let profiles = match wanted {
        Profile::OfFile => &PdfXProfile::ALL[..],
        Profile::Named(profiles) => profiles,
    };
    for &profile in profiles {
        let found = check_pdfx_source(&source, limits(), profile).map_err(failed)?;
        let has = |rule| found.findings.iter().any(|finding| finding.rule == rule);
        let is_encrypted = has(PdfXRuleId::Encryption);
        let is_of_file = !is_encrypted && !has(PdfXRuleId::Identification);
        let is_named = is_of_file || matches!(wanted, Profile::Named(_));
        if is_named || is_encrypted {
            report = Some((is_named.then(|| profile.name()), found));
        }
        if is_of_file || is_encrypted && !is_named {
            break;
        }
    }
    let Some((profile, report)) = report else {
        diagnostics.push(Diagnostic::new(
            "W_PDFX_IDENTIFICATION",
            Severity::Error,
            cold!("The metadata of the PDF file names no PDF/X profile. Name the profile that you want, for example --pdfx=x-4."),
        ));
        return Ok(Detail {
            name: "pdfx",
            json: "{\"profile\":null,\"conforming\":false,\"findings\":[]}".to_owned(),
            text: String::new(),
        });
    };
    let name = profile.unwrap_or("PDF/X");
    let rows = rows(&report.findings);
    let fields = [("profile", profile)];
    diagnostics.push_all(rows.iter().map(|row| diagnostic(name, row)));
    Ok(detail("pdfx", &fields, name, &rows))
}

#[cold]
#[inline(never)]
pub(super) fn facturx(file: &[u8], diagnostics: &mut Vec<Diagnostic>) -> Result<Detail> {
    let source = SliceSource(file);
    let doc = CosDoc::open(&source, limits()).map_err(failed)?;
    let report = check_facturx(&doc).map_err(failed)?;
    let (level, file_name) = (report.level.as_deref(), report.file_name.as_deref());
    let mut title = "Factur-X".to_owned();
    for part in [level, file_name].into_iter().flatten() {
        title.push(' ');
        title.push_str(&line_text(part));
    }
    let rows = rows(&report.findings);
    let fields = [("file_name", file_name), ("level", level)];
    diagnostics.push_all(rows.iter().map(|row| diagnostic("Factur-X", row)));
    Ok(detail("facturx", &fields, &title, &rows))
}

struct Row<'a> {
    rule: String,
    is_error: bool,
    page: Option<usize>,
    object: Option<ObjRef>,
    message: &'a str,
}

fn rows<R: Display>(findings: &[CheckFinding<R>]) -> Vec<Row<'_>> {
    findings
        .iter()
        .map(|finding| Row {
            rule: finding.rule.to_string(),
            is_error: finding.severity == CheckSeverity::Error,
            page: finding.page,
            object: finding.object,
            message: &finding.message,
        })
        .collect_vec()
}

#[inline(never)]
fn detail(
    name: &'static str,
    fields: &[(&str, Option<&str>)],
    title: &str,
    rows: &[Row<'_>],
) -> Detail {
    let errors = rows.iter().filter(|row| row.is_error).count();
    let result = match errors {
        0 => "conforms".to_owned(),
        1 => cold!("does not conform (1 error)").to_owned(),
        count => say!("does not conform ({} errors)", display: count),
    };
    let mut json = JsonWriter::new();
    json.object(|out| {
        for (field, value) in fields {
            out.field_opt_str(field, *value);
        }
        out.field_bool("conforming", errors == 0)
            .field("findings", |out| {
                out.array(|out| {
                    for row in rows {
                        out.item(|out| write_row(out, row));
                    }
                });
            });
    });
    Detail {
        name,
        json: json.into_string(),
        text: weavon_data::concat4(title, ": ", &result, "\n"),
    }
}

#[inline(never)]
fn diagnostic(name: &str, row: &Row<'_>) -> Diagnostic {
    let rule = &row.rule;
    let severity = if row.is_error {
        Severity::Error
    } else {
        Severity::Warning
    };
    let mut at = String::new();
    if let Some(page) = row.page {
        at.push_str(", page ");
        at.push_str(&page.to_string());
    }
    if let Some(object) = row.object {
        at.push_str(", object ");
        at.push_str(&object.num.to_string());
    }
    let msg = line_text(row.message);
    Diagnostic::new(
        weavon_data::concat2("W_", &rule.to_ascii_uppercase().replace('.', "_")),
        severity,
        say!(
            "{} ({}{}): {}",
            name,
            rule.as_str(),
            at.as_str(),
            msg.as_str()
        ),
    )
}

#[inline(never)]
fn write_row(out: &mut JsonWriter, row: &Row<'_>) {
    out.object(|out| {
        let severity = if row.is_error { "error" } else { "warning" };
        out.field_str("rule", &row.rule)
            .field_str("severity", severity)
            .field_str("message", row.message);
        write_place(out, row.page, row.object);
    });
}
