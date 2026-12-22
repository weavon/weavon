//! `weavon check --pdfx` and `weavon check --facturx`.

use std::fmt::Display;

use weavon::ast::json::JsonWriter;
use weavon::byte_source::SliceSource;
use weavon::{Diagnostic, Result, Severity};
use weavon_cos::{
    CheckFinding, CheckSeverity, CosDoc, PdfXProfile, PdfXRuleId, check_facturx, check_pdfx_source,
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
            return Err(crate::opt_err_fmt(format_args!(
                "weavon check: unknown --pdfx profile '{value}'. The profiles are x-1a:2001, x-1a:2003, x-3:2002, x-3:2003, x-4 and x-6."
            )));
        }
        Ok(Self::Named(found))
    }
}

/// Checks `file` against the profile that its metadata names. When the
/// metadata does not name `wanted`, the check uses the newest edition.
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
        // The check does not read the metadata of an encrypted file.
        let is_encrypted = has(PdfXRuleId::Encryption);
        let is_of_file = !is_encrypted && !has(PdfXRuleId::Identification);
        let is_named = is_of_file || matches!(wanted, Profile::Named(_));
        if is_named || is_encrypted {
            report = Some((is_named.then(|| profile.name()), found));
        }
        if is_of_file {
            break;
        }
    }
    let Some((profile, report)) = report else {
        diagnostics.push(Diagnostic::new(
            "W_PDFX_IDENTIFICATION",
            Severity::Error,
            "The metadata of the PDF file names no PDF/X profile. Name the profile that you want, for example --pdfx=x-4.",
        ));
        return Ok(Detail {
            name: "pdfx",
            json: "{\"profile\":null,\"conforming\":false,\"findings\":[]}".to_owned(),
            text: String::new(),
        });
    };
    let name = profile.unwrap_or("PDF/X");
    diagnostics.extend(
        report
            .findings
            .iter()
            .map(|finding| diagnostic(name, finding)),
    );
    let mut json = JsonWriter::new();
    json.object(|out| {
        out.field_opt_str("profile", profile)
            .field_bool("conforming", report.is_conforming());
        findings(out, &report.findings);
    });
    Ok(Detail {
        name: "pdfx",
        json: json.into_string(),
        text: summary(name, &report.findings),
    })
}

pub(super) fn facturx(file: &[u8], diagnostics: &mut Vec<Diagnostic>) -> Result<Detail> {
    let source = SliceSource(file);
    let doc = CosDoc::open(&source, limits()).map_err(failed)?;
    let report = check_facturx(&doc).map_err(failed)?;
    diagnostics.extend(
        report
            .findings
            .iter()
            .map(|finding| diagnostic("Factur-X", finding)),
    );
    let mut json = JsonWriter::new();
    json.object(|out| {
        out.field_opt_str("file_name", report.file_name.as_deref())
            .field_opt_str("level", report.level.as_deref())
            .field_bool("conforming", report.is_conforming());
        findings(out, &report.findings);
    });
    let mut name = "Factur-X".to_owned();
    for part in [&report.level, &report.file_name].into_iter().flatten() {
        name.push(' ');
        name.push_str(&line_text(part));
    }
    Ok(Detail {
        name: "facturx",
        json: json.into_string(),
        text: summary(&name, &report.findings),
    })
}

fn summary<R>(name: &str, findings: &[CheckFinding<R>]) -> String {
    let is_error = |finding: &&CheckFinding<R>| finding.severity == CheckSeverity::Error;
    let result = match findings.iter().filter(is_error).count() {
        0 => "conforms".to_owned(),
        1 => "does not conform (1 error)".to_owned(),
        count => format!("does not conform ({count} errors)"),
    };
    format!("{name}: {result}\n")
}

fn diagnostic<R: Display>(name: &str, finding: &CheckFinding<R>) -> Diagnostic {
    let rule = finding.rule.to_string();
    let severity = match finding.severity {
        CheckSeverity::Error => Severity::Error,
        _ => Severity::Warning,
    };
    let mut at = String::new();
    if let Some(page) = finding.page {
        at.push_str(&format!(", page {page}"));
    }
    if let Some(object) = finding.object {
        at.push_str(&format!(", object {}", object.num));
    }
    Diagnostic::new(
        weavon_data::concat2("W_", &rule.to_ascii_uppercase().replace('.', "_")),
        severity,
        format!("{name} ({rule}{at}): {}", line_text(&finding.message)),
    )
}

fn findings<R: Display>(out: &mut JsonWriter, findings: &[CheckFinding<R>]) {
    out.field("findings", |out| {
        out.array(|out| {
            for finding in findings {
                out.item(|out| {
                    out.object(|out| {
                        let severity = match finding.severity {
                            CheckSeverity::Error => "error",
                            _ => "warning",
                        };
                        out.field_str("rule", &finding.rule.to_string())
                            .field_str("severity", severity)
                            .field_str("message", &finding.message);
                        write_place(out, finding.page, finding.object);
                    });
                });
            }
        });
    });
}
