//! The rules of this command are in ADR 0001 rules 17 and 18 (docs/adr/0001-commands.md).

pub(crate) mod preflight;

mod evidence;

use std::borrow::Cow;

use crate::CliResult;
use weavon::ast::json::JsonWriter;
use weavon::audit::{LossReport, LossSeverity};
use weavon::lint::render_lint_sarif;
use weavon::shared::IntoText;
use weavon::shield::{ShieldFinding, ShieldInput, ShieldOptions, ShieldSeverity, scan};
use weavon::{
    ByteSpan, CompatMode, Diagnostic, DiagnosticFormat, Error, FileId, FormatId, Result, Severity,
    SourceMap, Verbosity, WEAVON_VERSION, render_human, render_json,
};

use super::args::{Arg, Args};
use super::document::{
    is_stdin, native_context, read_bytes, refuse_output_over_input, write_output,
};
use super::lint::{self, Lint};
use crate::convert::RunHooks;
use crate::settings::{Settings, VarValue};

const KNOWN: &str = "from to checks preflight overlay contact-sheet evidence signing-key verify-key format diagnostics fail-on sandbox data-dir variable metadata help";

const LINT: u8 = 1;
const AUDIT: u8 = 2;
const FONTS: u8 = 4;
const PDF: u8 = 8;
const INJECTION: u8 = 16;
const CHECKS: [(&str, u8); 5] = [
    ("lint", LINT),
    ("audit", AUDIT),
    ("fonts", FONTS),
    ("pdf", PDF),
    ("injection", INJECTION),
];

const ERROR: u8 = 1;
const WARNING: u8 = 2;
const NOTE: u8 = 4;
const DROPPED: u8 = 8;
const DEGRADED: u8 = 16;
const FLATTENED: u8 = 32;

const FAIL_ON: [(&str, u8); 6] = [
    ("error", ERROR),
    ("warning", ERROR | WARNING),
    ("dropped", DROPPED),
    ("degraded", DROPPED | DEGRADED),
    ("any", u8::MAX),
    ("never", 0),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FailOn(u8);

impl FailOn {
    pub(super) const ERROR: FailOn = FailOn(ERROR);
    pub(super) const WARNING: FailOn = FailOn(ERROR | WARNING);
    pub(super) const DROPPED: FailOn = FailOn(DROPPED);

    pub(super) fn parse(command: &str, value: &str) -> CliResult<FailOn> {
        let never_alone = value == "never" || value.split(',').all(|item| item != "never");
        bits(&FAIL_ON, value)
            .filter(|_| never_alone)
            .map(FailOn)
            .ok_or_else(|| {
                crate::opt_err_fmt(format_args!(
                    "weavon {command}: unknown --fail-on value '{value}'. Give a comma list of error, warning, dropped, degraded and any, or never alone."
                ))
            }).map_err(Into::into)
    }

    fn severity(diagnostic: &Diagnostic) -> u8 {
        match diagnostic.severity {
            Severity::Error => ERROR,
            Severity::Warning => WARNING,
            Severity::Info | Severity::Hint => NOTE,
        }
    }

    fn fails(self, report: &Report) -> bool {
        let diagnostics = report
            .diagnostics
            .iter()
            .flat_map(|(diagnostics, _)| diagnostics)
            .map(Self::severity);
        let events = report
            .loss
            .iter()
            .flat_map(|loss| &loss.events)
            .map(|event| match event.severity {
                LossSeverity::Dropped => DROPPED,
                LossSeverity::Degraded => DEGRADED,
                LossSeverity::Flattened => FLATTENED,
            });
        diagnostics.chain(events).any(|kind| self.0 & kind != 0)
    }
}

pub(crate) struct Report {
    pub(super) diagnostics: Option<(Vec<Diagnostic>, SourceMap)>,
    pub(super) loss: Option<LossReport>,
}

impl Report {
    pub(super) fn write(&self, format: DiagnosticFormat, fail_on: FailOn) -> Result<i32> {
        let findings = self
            .diagnostics
            .as_ref()
            .map(|(diagnostics, sources)| match format {
                DiagnosticFormat::Human => render_human(
                    diagnostics,
                    sources,
                    crate::terminal::stdout_surface().styled(),
                ),
                DiagnosticFormat::Json => render_json(diagnostics, sources),
                DiagnosticFormat::Sarif => render_lint_sarif(diagnostics, sources, WEAVON_VERSION),
            });
        let audit = self
            .loss
            .as_ref()
            .map(|loss| loss.render(format, false, WEAVON_VERSION));
        let text = match (findings, audit) {
            (Some(findings), Some(audit)) => match format {
                DiagnosticFormat::Human if findings.is_empty() => audit,
                DiagnosticFormat::Human => weavon::ast::join_text!(findings, "\n", audit),
                DiagnosticFormat::Json => {
                    let mut json = JsonWriter::new();
                    json.object(|out| self.fields(out));
                    weavon::ast::join_text!(json.into_string(), "\n")
                }
                DiagnosticFormat::Sarif => both_runs(&findings, &audit),
            },
            (findings, audit) => findings.or(audit).unwrap_or_default(),
        };
        write_output(None, text.as_bytes())?;
        Ok(i32::from(fail_on.fails(self)))
    }

    /// Writes the findings and the loss report as the fields of one object.
    fn fields(&self, out: &mut JsonWriter) {
        let findings = self
            .diagnostics
            .as_ref()
            .map(|(diagnostics, sources)| render_json(diagnostics, sources));
        out.field_raw("findings", findings.as_deref().unwrap_or("[]").trim_end());
        if let Some(loss) = &self.loss {
            let audit = loss.render(DiagnosticFormat::Json, false, WEAVON_VERSION);
            out.field_raw("audit", audit.trim_end());
        }
    }
}

/// Adds the run of the SARIF document `audit` to the document `findings`. The
/// run of the audit gets its own category, because code scanning refuses two
/// runs of one tool with the same category.
fn both_runs(findings: &str, audit: &str) -> String {
    let first = findings.trim_end().strip_suffix("]}").unwrap_or(findings);
    let (_, second) = audit.split_once("\"runs\":[{").unwrap_or_default();
    weavon::ast::join_text!(
        first,
        ",{\"automationDetails\":{\"id\":\"audit/\"},",
        second
    )
}

fn option_error(text: String) -> Error {
    Error::Option(text.into_text())
}

fn bits(table: &[(&str, u8)], value: &str) -> Option<u8> {
    value.split(',').try_fold(0, |bits, item| {
        table
            .iter()
            .find(|(name, _)| *name == item)
            .map(|(_, more)| bits | more)
    })
}

fn parse_checks(value: &str) -> CliResult<u8> {
    bits(&CHECKS, value)
        .ok_or_else(|| {
            option_error(weavon::ast::join_text!(
                "weavon check: unknown --checks value '",
                value,
                "'. Give a comma list of lint, audit, fonts, pdf and injection."
            ))
        })
        .map_err(Into::into)
}

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("check", KNOWN, arguments);
    let mut settings = Settings::default();
    let mut format = DiagnosticFormat::Human;
    let mut fail_on = FailOn::ERROR;
    let mut fail_on_set = false;
    let mut checks = None;
    let mut preflight = false;
    let mut overlay = None;
    let mut input = None;
    let mut bundle = None;
    let mut signing_key = None;
    let mut verify_key = None;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name, value) => weavon::ast::match_name! { name,
                "-f" | "--from" => settings.from = Some(args.value(name, value)?),
                "-t" | "--to" => settings.to = Some(args.value(name, value)?),
                "--preflight" => {
                    args.flag(name, value)?;
                    preflight = true;
                },
                "--overlay" => overlay = Some(args.value(name, value)?),
                "--contact-sheet" => {
                    args.flag(name, value)?;
                    settings.native.contact_sheet = true;
                },
                "--evidence" => bundle = Some(evidence::bundle(args.text(name, value)?)?),
                "--signing-key" => signing_key = Some(args.text(name, value)?),
                "--verify-key" => verify_key = Some(args.text(name, value)?),
                "--checks" => checks = Some(parse_checks(args.text(name, value)?)?),
                "--format" | "--diagnostics" => {
                    let value = args.text(name, value)?;
                    format = DiagnosticFormat::parse(value).ok_or_else(|| {
                        option_error(weavon::ast::join_text!(
                            "weavon check: unknown ", name, " value '", value,
                            "'. The values are human, json and sarif."
                        ))
                    })?;
                },
                "--fail-on" => {
                    fail_on = FailOn::parse("check", args.text(name, value)?)?;
                    fail_on_set = true;
                },
                "--sandbox" => {
                    args.flag(name, value)?;
                    settings.sandbox = true;
                },
                "--data-dir" => {
                    settings.data_dir = Some(args.value(name, value)?);
                },
                "-V" | "--variable" | "-M" | "--metadata" => {
                    let raw = args.text(name, value)?;
                    let (key, value) = raw
                        .split_once('=')
                        .or_else(|| raw.split_once(':'))
                        .unwrap_or((raw, "true"));
                    if matches!(name, "-V" | "--variable") {
                        settings.variables.push((key.to_owned(), VarValue::Text(value.to_owned())));
                    } else {
                        settings.metadata.push((key.to_owned(), weavon::ast::MetaValue::MetaString(value.into_text())));
                    }
                },
                _ => return Err(args.unknown(name)),
            },
            Arg::Positional(path) => {
                if input.is_some() {
                    return Err(args.extra(&path));
                }
                input = Some(path);
            }
        }
    }

    if !preflight && (overlay.is_some() || settings.native.contact_sheet) {
        return Err(option_error(
            "--overlay and --contact-sheet need --preflight.".to_owned(),
        ));
    }
    if preflight && (checks.is_some() || bundle.is_some()) {
        return Err(option_error(
            "Use --preflight without --checks or --evidence.".to_owned(),
        ));
    }
    let check_flags = checks.is_some()
        || settings.from.is_some()
        || settings.to.is_some()
        || fail_on_set
        || settings.sandbox
        || settings.data_dir.is_some()
        || !settings.variables.is_empty()
        || !settings.metadata.is_empty();
    if signing_key.is_some() && (bundle.is_none() || (input.is_none() && !check_flags)) {
        return Err(crate::opt_err(
            "--signing-key needs --evidence BUNDLE FILE.",
        ));
    }
    if let (Some(path), None) = (bundle, &input)
        && !check_flags
        && signing_key.is_none()
    {
        return evidence::verify(path, verify_key, format);
    }
    if verify_key.is_some() {
        return Err(crate::opt_err(
            "Use --verify-key with --evidence BUNDLE without an input file.",
        ));
    }
    let input = input.unwrap_or_else(|| "-".to_owned());
    if preflight {
        return preflight::check(settings, input, format, fail_on, overlay);
    }
    let stdin = is_stdin(Some(&input));
    let pdf_input = !stdin
        && input
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"));
    let checks = checks.unwrap_or(if pdf_input { PDF } else { FONTS });
    let to_pdf = *settings.to.get_or_insert_with(|| "pdf".to_owned()) == FormatId::Pdf;
    let converts = checks & (AUDIT | FONTS) != 0 || checks & PDF != 0 && !pdf_input;
    if checks & PDF != 0 && !pdf_input && !to_pdf {
        return Err(option_error(
            "weavon check: --checks pdf needs a PDF input or --to pdf.".to_owned(),
        ));
    }
    let readers = [checks & LINT != 0, converts, checks & INJECTION != 0];
    if stdin && readers.into_iter().filter(|reads| *reads).count() > 1 {
        return Err(option_error(
            "weavon check: these checks read standard input more than one time. Give the document as FILE.".to_owned(),
        ));
    }

    if let Some(path) = signing_key
        && !stdin
        && crate::convert::same_file(input.as_ref(), path.as_ref())
    {
        return Err(crate::opt_err("The signing key cannot be the input file."));
    }
    let snapshot = bundle
        .is_some()
        .then(|| evidence::snapshot(&input))
        .transpose()?;
    let (mut diagnostics, mut sources) = if checks & LINT != 0 {
        lint::findings(
            Lint::of_check(settings.from.clone(), input.clone(), settings.sandbox),
            snapshot.as_deref(),
        )?
    } else {
        (Vec::new(), SourceMap::new())
    };
    if checks & AUDIT != 0 {
        settings.native.loss_report = Some(format);
    }
    let from_format = settings.from.clone();
    let conversion = if converts {
        convert(settings, input.clone(), snapshot.clone())?
    } else {
        Conversion::default()
    };
    if checks & FONTS != 0 {
        diagnostics.extend(conversion.diagnostics.into_iter().map(|mut diagnostic| {
            diagnostic.primary = None;
            diagnostic
        }));
    }
    let read = || -> Result<Cow<'_, [u8]>> {
        match &snapshot {
            Some(bytes) => Ok(Cow::Borrowed(bytes)),
            None => read_bytes(Some(&input), &mut native_context()).map(Cow::Owned),
        }
    };
    if checks & PDF != 0 {
        let bytes = match conversion.output {
            Some(bytes) if !pdf_input => Cow::Owned(bytes),
            _ => read()?,
        };
        diagnostics.extend(pdf_findings(&bytes));
    }
    if checks & INJECTION != 0 {
        Report::injection(
            read()?.into_owned(),
            (!stdin).then_some(input.as_str()),
            injection_format(from_format.as_deref(), converts)?,
            &mut sources,
            &mut diagnostics,
        );
    }
    let report = Report {
        diagnostics: (checks & !AUDIT != 0).then_some((diagnostics, sources)),
        loss: conversion.loss,
    };
    if let (Some(path), Some(bytes)) = (bundle, snapshot) {
        evidence::write(path, signing_key, &input, &bytes, &report)?;
    }
    report.write(format, fail_on)
}

/// The format of `--from` for the injection check. A conversion reports an
/// unknown name itself.
fn injection_format(from: Option<&str>, converts: bool) -> Result<Option<FormatId>> {
    let Some(raw) = from else {
        return Ok(None);
    };
    let parsed = FormatId::from_name(weavon::FormatSpec::parse(raw).name.as_str());
    if parsed.is_none() && !converts {
        return Err(option_error(format!(
            "weavon check: unknown --from format '{raw}'."
        )));
    }
    Ok(parsed)
}

impl Report {
    pub(crate) fn injection(
        bytes: Vec<u8>,
        source: Option<&str>,
        format: Option<FormatId>,
        sources: &mut SourceMap,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut shield = ShieldInput::new(&bytes);
        shield.source_name = source;
        shield.format = format;
        let name = source.unwrap_or("<stdin>");
        let file = sources.add_file(name, String::from_utf8_lossy(&bytes));
        let report = scan(&shield, &ShieldOptions::default());
        diagnostics.extend(
            report
                .findings()
                .iter()
                .map(|finding| shield_diagnostic(finding, file)),
        );
    }
}

fn shield_diagnostic(finding: &ShieldFinding, file: FileId) -> Diagnostic {
    let mut diagnostic = finding.check_diagnostic(match finding.severity {
        ShieldSeverity::High => Severity::Error,
        ShieldSeverity::Medium => Severity::Warning,
        ShieldSeverity::Low => Severity::Info,
    });
    diagnostic.primary = finding.byte_span.and_then(|(start, end)| {
        Some(ByteSpan::new(
            file,
            u32::try_from(start).ok()?,
            u32::try_from(end).ok()?,
        ))
    });
    diagnostic
}

fn pdf_findings(bytes: &[u8]) -> Vec<Diagnostic> {
    let mut findings = Vec::new();
    for standard in [
        weavon_pdf::ComplianceStandard::PdfA2u,
        weavon_pdf::ComplianceStandard::PdfUa1,
    ] {
        let report = weavon_pdf::check_pdf_compliance(bytes, standard);
        for check in report.checks.iter().filter(|check| !check.passed) {
            let parse = check.id.starts_with("pdf.");
            findings.push(Diagnostic::new(
                weavon::ast::join_text!("W_PDF_CHECK_", check.id.to_ascii_uppercase()),
                if parse {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                format!("{} ({}): {}", standard.as_str(), check.id, check.message),
            ));
            if parse {
                return findings;
            }
        }
    }
    findings
}

#[derive(Default)]
pub(super) struct Conversion {
    sources: SourceMap,
    diagnostics: Vec<Diagnostic>,
    output: Option<Vec<u8>>,
    pub(super) loss: Option<LossReport>,
}

pub(super) fn convert(
    mut settings: Settings,
    input: String,
    preloaded: Option<Vec<u8>>,
) -> CliResult<Conversion> {
    settings.native.mode = CompatMode::Native;
    settings.output_file = Some("-".to_owned());
    settings.verbosity = Verbosity::Error;
    if settings.to.as_ref().is_some_and(|to| *to == FormatId::Pdf) {
        settings.pdf_engine = Some(weavon_pdf::EMBEDDED_ENGINE.to_owned());
    }
    let wants_loss = settings.native.loss_report.is_some();
    let thread = std::thread::Builder::new()
        .stack_size(crate::CONVERSION_STACK_BYTES)
        .spawn(move || -> Result<Conversion> {
            let mut sources = SourceMap::new();
            let mut output = None;
            let mut diagnostics = Vec::new();
            let mut loss = None;
            let hooks = RunHooks {
                preloaded,
                output: Some(&mut output),
                diagnostics: Some((&mut diagnostics, &mut sources)),
                loss_report: wants_loss.then_some(&mut loss),
                ..RunHooks::default()
            };
            crate::convert::run_with(settings, vec![input], hooks)?;
            Ok(Conversion {
                sources,
                diagnostics,
                output,
                loss: wants_loss.then(|| loss.unwrap_or_default()),
            })
        })
        .map_err(|error| {
            Error::ShouldNeverHappen(
                weavon::ast::join_text!("The check thread: ", error).into_text(),
            )
        })?;
    thread
        .join()
        .unwrap_or_else(|_| {
            Err(Error::ShouldNeverHappen(
                "The check thread stopped.".into_text(),
            ))
        })
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_finding_keeps_its_rule_snippet_fix_and_place() {
        let text = "Hi \u{E0072}\u{E0075}\u{E006E} there.\n";
        let report = scan(
            &ShieldInput::new(text.as_bytes()).with_format(FormatId::Plain),
            &ShieldOptions::default(),
        );
        let finding = report
            .findings()
            .iter()
            .find(|finding| finding.rule_id == "SHIELD-UNI-TAG")
            .expect("a tag finding");
        let diagnostic = shield_diagnostic(finding, FileId(3));
        assert_eq!(diagnostic.code, "W_SHIELD_HIDDEN_CHANNEL");
        assert_eq!(diagnostic.severity, Severity::Error);
        assert!(
            diagnostic
                .message
                .ends_with(" The rule SHIELD-UNI-TAG found decoded tag text \"run\"."),
            "{}",
            diagnostic.message
        );
        assert_eq!(diagnostic.help.as_deref(), Some(finding.fix.as_str()));
        assert_eq!(diagnostic.primary, Some(ByteSpan::new(FileId(3), 3, 15)));
    }
}
