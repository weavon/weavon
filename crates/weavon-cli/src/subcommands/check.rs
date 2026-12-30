//! The rules of this command are in ADR 0001 rules 17 and 18 (docs/adr/0001-commands.md).

pub(crate) mod preflight;

#[cfg(feature = "pdf-edit")]
pub(super) use evidence::current_time;

mod citations;
mod evidence;
mod peers;
use peers::refusal;
pub(crate) mod invoice;
#[cfg(feature = "pdf-edit")]
mod pdf_file;
#[cfg(not(feature = "pdf-edit"))]
#[path = "check/no_pdf_file.rs"]
mod pdf_file;
#[cfg(feature = "pdf-edit")]
mod signatures;
#[cfg(feature = "pdf-edit")]
mod standards;
#[cfg(feature = "pdf-edit")]
pub(super) mod x509;

use super::Predicate;
use crate::BoxError;
use crate::Result;
use crate::lists::{CollectVec as _, PushAll as _};
use std::io::IsTerminal as _;

use self::citations::CitationCheck;
use self::pdf_file::PdfChecks;
use weavon::ast::json::JsonWriter;
use weavon::audit::{LossReport, LossSeverity};
use weavon::formats::is_lua_script;
use weavon::lint::render_lint_sarif;
use weavon::shared::IntoText;
use weavon::shield::{ShieldFinding, ShieldInput, ShieldOptions, ShieldSeverity, scan};
use weavon::{
    CompatMode, Diagnostic, DiagnosticFormat, Error, FileId, FormatId, FormatSpec, Severity,
    SourceMap, Verbosity, WEAVON_VERSION, render_human, render_json,
};

use super::args::{Arg, Args};
use super::document::{
    is_stdin, native_context, read_bytes, read_in_folder, read_input, refuse_output_over_input,
    refuse_outside_current_folder,
};
use super::lint::{self, Lint};
use crate::convert::RunHooks;
use crate::settings::{Settings, VarValue};

const LINT: u8 = 1;
const AUDIT: u8 = 2;
const FONTS: u8 = 4;
const PDF: u8 = 8;
const INJECTION: u8 = 16;
const GLYPHS: u8 = 32;
const CHECKS: [(&str, u8); 7] = [
    ("audit", AUDIT),
    ("fonts", FONTS),
    ("glyphs", GLYPHS),
    ("injection", INJECTION),
    ("lint", LINT),
    ("pdf", PDF),
    ("all", LINT | AUDIT | FONTS | PDF | INJECTION),
];

/// The names of the checks in `checks`, in alphabetical order.
fn check_names(checks: u8) -> Vec<&'static str> {
    CHECKS
        .iter()
        .filter(|(_, bit)| bit.count_ones() == 1 && checks & bit != 0)
        .map(|(name, _)| *name)
        .collect_vec()
}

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

    #[inline(never)]
    pub(super) fn parse(command: &str, value: &str) -> Result<FailOn> {
        let never_alone = value == "never" || value.split(',').all(|item| item != "never");
        bits(&FAIL_ON, value)
            .filter(|_| never_alone)
            .map(FailOn)
            .ok_or_else(|| {
                opt_err!("weavon {}: unknown --fail-on value '{}'. Give a comma list of error, warning, dropped, degraded and any, or never alone.", command, value)
            })
    }

    fn severity(diagnostic: &Diagnostic) -> u8 {
        match diagnostic.severity {
            Severity::Error => ERROR,
            Severity::Warning => WARNING,
            Severity::Info | Severity::Hint => NOTE,
        }
    }

    fn fails(self, report: &Report) -> bool {
        let mut kinds = 0;
        if let Some((diagnostics, _)) = &report.diagnostics {
            for diagnostic in diagnostics {
                kinds |= Self::severity(diagnostic);
            }
        }
        if let Some(loss) = &report.loss {
            for event in &loss.events {
                kinds |= match event.severity {
                    LossSeverity::Dropped => DROPPED,
                    LossSeverity::Degraded => DEGRADED,
                    LossSeverity::Flattened => FLATTENED,
                };
            }
        }
        self.0 & kinds != 0
    }
}

pub(crate) struct Report {
    pub(super) diagnostics: Option<(Vec<Diagnostic>, SourceMap)>,
    pub(super) loss: Option<LossReport>,
}

impl Report {
    pub(super) fn write(&self, format: DiagnosticFormat, fail_on: FailOn) -> Result<i32> {
        let status = Predicate::completed(fail_on.fails(self)).status();
        publish(format, status, &self.render(format))
    }

    fn render(&self, format: DiagnosticFormat) -> String {
        match (self.findings(format), self.audit(format)) {
            (Some(findings), Some(audit)) => both(format, &findings, &audit),
            (findings, audit) => findings.or(audit).unwrap_or_default(),
        }
    }

    fn findings(&self, format: DiagnosticFormat) -> Option<String> {
        let (diagnostics, sources) = self.diagnostics.as_ref()?;
        Some(match format {
            DiagnosticFormat::Human => render_human(
                diagnostics,
                sources,
                crate::terminal::stdout_surface().styled(),
            ),
            DiagnosticFormat::Json => render_json(diagnostics, sources),
            DiagnosticFormat::Sarif => render_lint_sarif(diagnostics, sources, WEAVON_VERSION),
        })
    }

    fn audit(&self, format: DiagnosticFormat) -> Option<String> {
        Some(self.loss.as_ref()?.render(format, false, WEAVON_VERSION))
    }
}

/// The result of a check that has more to tell than its findings.
struct Detail {
    /// The key in the JSON output.
    name: &'static str,
    json: String,
    /// The lines of the human output.
    text: String,
}

fn publish(format: DiagnosticFormat, status: i32, text: &str) -> Result<i32> {
    if status == 4 {
        let _ = crate::stderr::text(text);
    } else if format == DiagnosticFormat::Human {
        crate::write_exact_stdout(text.as_bytes())?;
    } else {
        crate::write_output(text.as_bytes())?;
    }
    Ok(status)
}

fn render_with_details(
    details: &[Detail],
    report: &Report,
    format: DiagnosticFormat,
    names: &[&str],
    structured: bool,
) -> String {
    match format {
        DiagnosticFormat::Json if structured || !details.is_empty() => {
            let mut json = JsonWriter::new();
            json.object(|out| {
                if structured {
                    out.field_str("schema", "weavon.check")
                        .field_str("schema_version", "1.0");
                }
                for (name, text) in [
                    ("findings", report.findings(format)),
                    ("audit", report.audit(format)),
                ] {
                    if let Some(text) = text {
                        out.field_raw(name, text.trim_ascii_end());
                    } else if structured {
                        out.field_raw(name, if name == "findings" { "[]" } else { "null" });
                    }
                }
                for detail in details {
                    out.field_raw(detail.name, &detail.json);
                }
            });
            weavon_data::concat2(&json.into_string(), "\n")
        }
        DiagnosticFormat::Human => {
            let mut text: String = details.iter().map(|detail| &*detail.text).collect();
            if let Some((diagnostics, _)) = &report.diagnostics
                && diagnostics.is_empty()
            {
                let audit = report.audit(format).unwrap_or_default();
                text.push_str(&say!(
                    "{}No findings (checked: {}).\n",
                    audit,
                    names.join(", ")
                ));
            } else {
                text.push_str(&report.render(format));
            }
            text
        }
        _ => report.render(format),
    }
}

/// Code scanning refuses two runs of one tool with the same category, so the
/// run of the audit gets its own category.
fn both(format: DiagnosticFormat, findings: &str, audit: &str) -> String {
    let (open, findings, between, audit, close) = match format {
        DiagnosticFormat::Human if findings.is_empty() => ("", "", "", audit, ""),
        DiagnosticFormat::Human => ("", findings, "\n", audit, ""),
        DiagnosticFormat::Json => (
            "{\"findings\":",
            findings.trim_ascii_end(),
            ",\"audit\":",
            audit.trim_ascii_end(),
            "}\n",
        ),
        DiagnosticFormat::Sarif => (
            "",
            findings
                .trim_ascii_end()
                .strip_suffix("]}")
                .unwrap_or(findings),
            ",{\"automationDetails\":{\"id\":\"audit/\"},",
            audit.split_once("\"runs\":[{").unwrap_or_default().1,
            "",
        ),
    };
    [open, findings, between, audit, close].concat()
}

fn option_error(text: String) -> BoxError {
    crate::opt_err(&text)
}

fn bits(table: &[(&str, u8)], value: &str) -> Option<u8> {
    value.split(',').try_fold(0, |bits, item| {
        table
            .iter()
            .find(|(name, _)| *name == item)
            .map(|(_, more)| bits | more)
    })
}

fn parse_checks(value: &str) -> Result<u8> {
    bits(&CHECKS, value).ok_or_else(|| {
        option_error(say!("weavon check: unknown --checks value '{}'. Give a comma list of lint, audit, fonts, pdf, injection and glyphs, or all.", value))
    })
}

struct Request<'a> {
    settings: Settings,
    format: DiagnosticFormat,
    fail_on: Option<FailOn>,
    checks: Option<u8>,
    standard: Option<weavon_pdf::ComplianceStandard>,
    pdf_checks: PdfChecks<'a>,
    citations: CitationCheck<'a>,
    preflight: bool,
    overlay: Option<&'a str>,
    inputs: Vec<&'a str>,
    bundle: Option<&'a str>,
    signing_key: Option<&'a str>,
    verify_key: Option<&'a str>,
}

#[inline(never)]
fn parse(arguments: &[String]) -> Result<Request<'_>> {
    let mut args = Args::new("check", arguments);
    let mut request = Request {
        settings: Settings::default(),
        format: DiagnosticFormat::Human,
        fail_on: None,
        checks: None,
        standard: None,
        pdf_checks: PdfChecks::default(),
        citations: CitationCheck::default(),
        preflight: false,
        overlay: None,
        inputs: Vec::new(),
        bundle: None,
        signing_key: None,
        verify_key: None,
    };
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name) => weavon::ast::match_name! { name,
                "-f" | "--from" => request.settings.from = Some(args.text()?.to_owned()),
                "-t" | "--to" => request.settings.to = Some(args.text()?.to_owned()),
                "--preflight" => {
                    args.flag()?;
                    request.preflight = true;
                },
                "--overlay" => request.overlay = Some(args.text()?),
                "--contact-sheet" => {
                    args.flag()?;
                    request.settings.native.contact_sheet = true;
                },
                "--evidence" => request.bundle = Some(evidence::bundle(args.text()?)?),
                "--signing-key" => request.signing_key = Some(args.text()?),
                "--verify-key" => request.verify_key = Some(args.text()?),
                "--checks" => {
                    let value=args.text()?;
                    request.standard=match value{
                        "access"=>Some(weavon_pdf::ComplianceStandard::PdfUa1),
                        "archive"=>Some(weavon_pdf::ComplianceStandard::PdfA2u),
                        _=>None,
                    };
                    request.checks=Some(if request.standard.is_some(){PDF}else{parse_checks(value)?});
                },
                "--format" | "--diagnostics" => {
                    let value = args.text()?;
                    request.format = DiagnosticFormat::parse(value).ok_or_else(|| {
                        option_error(say!("weavon check: unknown {} value '{}'. The values are human, json and sarif.", name, value))
                    })?;
                },
                "--fail-on" => {
                    request.fail_on = Some(FailOn::parse("check", args.text()?)?);
                },
                "--sandbox" => {
                    args.flag()?;
                    request.settings.sandbox = true;
                },
                "--data-dir" => {
                    request.settings.data_dir = Some(args.text()?.to_owned());
                },
                "-V" | "--variable" | "-M" | "--metadata" => {
                    push_value(&mut request.settings, name, args.text()?);
                },
                _ => {
                    if !request.pdf_checks.option(&mut args, name)?
                        && !request.citations.option(&mut args, name)?
                    {
                        return Err(args.unknown());
                    }
                },
            },
            Arg::Positional(path) => request.inputs.push(path),
        }
    }
    Ok(request)
}

#[inline(never)]
pub(crate) fn verify_evidence(arguments: &[String], json: crate::JsonMode) -> Result<i32> {
    let mut args = Args::new("verify evidence", arguments);
    let mut file = None;
    let mut pin = None;
    let mut format = if json == crate::JsonMode::Output {
        DiagnosticFormat::Json
    } else {
        DiagnosticFormat::Human
    };
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if file.is_none() => file = Some(path),
            Arg::Positional(extra) => return Err(args.extra(extra)),
            Arg::Option("--verify-key") if pin.is_none() => pin = Some(args.text()?),
            Arg::Option("--format") => {
                format = DiagnosticFormat::parse(args.text()?)
                    .ok_or_else(|| opt_err!("Give a valid format."))?
            }
            Arg::Option(_) => return Err(args.unknown()),
        }
    }
    evidence::verify(
        file.ok_or_else(|| opt_err!("Use weavon verify evidence OUT.zip."))?,
        pin,
        format,
    )
}

#[inline(never)]
pub(super) fn run_all(arguments: &[String], structured: bool) -> Result<i32> {
    if let [action, rest @ ..] = arguments
        && action == "invoice"
    {
        return invoice::check(rest, structured);
    }
    if arguments
        .iter()
        .take_while(|s| *s != "--")
        .any(|s| s == "--for" || s.starts_with("--for="))
    {
        return invoice::check(arguments, structured);
    }
    if let [action, rest @ ..] = arguments
        && action == "injection"
        && !rest.is_empty()
    {
        let mut args = vec!["--checks".to_owned(), "injection".to_owned()];
        args.extend_from_slice(rest);
        return run_all(&args, structured);
    }
    let mut request = parse(arguments)?;
    let mut inputs = std::mem::take(&mut request.inputs);
    if inputs.is_empty() && (request.bundle.is_some() || request.verify_key.is_some()) {
        return Err(opt_err!(
            "Give FILE with --evidence. To verify a bundle, use weavon verify evidence OUT.zip."
        ));
    }
    if inputs.is_empty() && std::io::stdin().is_terminal() {
        return Err(opt_err!(
            "Give a file to check or use - for standard input."
        ));
    }
    if inputs.is_empty() {
        inputs.push("-");
    }
    if inputs.len() > 1
        && (request.bundle.is_some()
            || request.overlay.is_some()
            || inputs.iter().filter(|p| **p == "-").count() > 1)
    {
        return Err(opt_err!(
            "Use one file with --evidence, --overlay or standard input."
        ));
    }
    let format = request.format;
    let mut first = Some(request);
    let mut omitted = false;
    let array = inputs.len() > 1 && format == DiagnosticFormat::Json;
    let mut output = if array {
        String::from("[")
    } else {
        String::new()
    };
    let mut status = 0;
    for (i, input) in inputs.into_iter().enumerate() {
        let request = match first.take() {
            Some(request) => request,
            None => parse(arguments)?,
        };
        let (code, text) = run_one(request, input, &mut omitted, structured)?;
        if array && i > 0 {
            output.push(',');
        }
        output.push_str(&text);
        status = status.max(code);
    }
    if array {
        output.push_str("]\n");
    }
    if omitted && status != 4 {
        super::document::note("Optical glyph checks omitted. Use --checks glyphs to include them.");
    }
    publish(format, status, &output)
}

impl Request<'_> {
    fn validate(&self) -> Result<Vec<&'static str>> {
        let own_checks = [self.pdf_checks.names()?, self.citations.names()?].concat();
        if !self.preflight && (self.overlay.is_some() || self.settings.native.contact_sheet) {
            return Err(opt_err!("--overlay and --contact-sheet need --preflight."));
        }
        if self.preflight
            && (self.checks.is_some() || self.bundle.is_some() || !own_checks.is_empty())
        {
            return Err(opt_err!(
                "Use --preflight without --checks or --evidence, and without another check."
            ));
        }
        if self.signing_key.is_some() && self.bundle.is_none() {
            return Err(opt_err!("--signing-key needs --evidence BUNDLE FILE."));
        }
        if self.verify_key.is_some() {
            return Err(opt_err!(
                "Use weavon verify evidence OUT.zip --verify-key FILE."
            ));
        }
        Ok(own_checks)
    }
}

fn run_one(
    request: Request<'_>,
    input: &str,
    omitted: &mut bool,
    structured: bool,
) -> Result<(i32, String)> {
    if request.settings.sandbox && request.checks.is_some_and(|checks| checks & GLYPHS != 0) {
        return refusal(
            &crate::companion::missing(
                weavon_companion_ipc::protocol::Peer::Proof,
                "Companions cannot run in the sandbox. ",
            ),
            Vec::new(),
            SourceMap::new(),
            request.format,
        );
    }
    crate::companion::pdf::Stages::scope(request.settings.sandbox, |stages| {
        run(request, input, stages, omitted, structured)
    })
}

fn check_input(input: &str, sandbox: bool, bundle: bool) -> Result<Vec<u8>> {
    let bytes = if is_stream_input(input) {
        read_stream_snapshot(input, sandbox)?
    } else if bundle {
        evidence::snapshot(input, sandbox)?
    } else {
        read_input(input, sandbox)?
    };
    if bytes.is_empty() {
        return Err(io_err!("The input is empty."));
    }
    Ok(bytes)
}

fn pdf_or_sniffed(bytes: &[u8], fallback: &'static str) -> String {
    if crate::companion::pdf::is_pdf_bytes(bytes) {
        FormatId::Pdf.as_str()
    } else {
        fallback
    }
    .to_owned()
}

fn check_pdf_standard(
    bytes: &[u8],
    pdf_input: bool,
    standard: weavon_pdf::ComplianceStandard,
    format: DiagnosticFormat,
) -> Result<(i32, String)> {
    if !pdf_input {
        return Err(opt_err!("Give a PDF file to check."));
    }
    let report = weavon_pdf::check_pdf_compliance(bytes, standard);
    let text = match format {
        DiagnosticFormat::Json => report.format_json(),
        DiagnosticFormat::Human => report.format_human(),
        DiagnosticFormat::Sarif => {
            return Err(opt_err!("Choose human or json for PDF compliance."));
        }
    };
    Ok((i32::from(!report.passed), text))
}

fn check_names_with(checks: u8, own_checks: Vec<&'static str>) -> Vec<&'static str> {
    let mut names = check_names(checks);
    for name in own_checks {
        names.insert(names.partition_point(|other| *other < name), name);
    }
    names
}

fn run(
    request: Request<'_>,
    input: &str,
    stages: &crate::companion::pdf::Stages,
    omitted: &mut bool,
    structured: bool,
) -> Result<(i32, String)> {
    let own_checks = request.validate()?;
    let Request {
        mut settings,
        format,
        fail_on: wanted_fail_on,
        checks,
        standard,
        pdf_checks,
        citations,
        preflight,
        overlay,
        inputs: _,
        bundle,
        signing_key,
        verify_key: _,
    } = request;
    let fail_on = wanted_fail_on.unwrap_or(FailOn::ERROR);

    if settings.sandbox {
        enforce_check_sandbox(&mut settings, input, signing_key, &pdf_checks, &citations)?;
    }
    let stdin = is_stdin(Some(input));
    let sandbox = settings.sandbox;
    let bytes = check_input(input, sandbox, bundle.is_some())?;
    if settings.from.is_none() {
        let sniffed = weavon::sniff_format(&bytes);
        if sniffed.format == FormatId::Pdf.as_str()
            || (sniffed.confidence == weavon::SniffConfidence::Fallback
                && crate::companion::pdf::sniffs_as_pdf(input, &bytes))
            || input
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
        {
            settings.from = Some(pdf_or_sniffed(&bytes, sniffed.format));
        }
    }
    let pdf_input = settings
        .from
        .as_deref()
        .is_some_and(|s| FormatSpec::parse(s).name == FormatId::Pdf);
    if let Some(standard) = standard {
        return check_pdf_standard(&bytes, pdf_input, standard, format);
    }
    if preflight {
        return preflight::check(
            settings,
            input.to_owned(),
            format,
            fail_on,
            overlay.map(str::to_owned),
            bytes,
        );
    }
    let checks = checks.unwrap_or(match (own_checks.is_empty(), pdf_input) {
        (false, _) => 0,
        (true, true) => PDF | INJECTION,
        (true, false) => FONTS | INJECTION,
    });
    *omitted |= pdf_input && checks & INJECTION != 0 && checks & GLYPHS == 0;
    if checks & GLYPHS != 0 && !pdf_input {
        return Err(opt_err!("Use --checks glyphs with a PDF file."));
    }
    let to_pdf = *settings.to.get_or_insert_with(|| "pdf".to_owned()) == FormatId::Pdf;
    let converts = checks & (AUDIT | FONTS) != 0 || checks & PDF != 0 && !pdf_input;
    if checks & PDF != 0 && !pdf_input && !to_pdf {
        return Err(opt_err!(
            "weavon check: --checks pdf needs a PDF input or --to pdf."
        ));
    }
    if let Some(path) = signing_key
        && !stdin
        && crate::convert::same_file(input.as_ref(), path.as_ref())
    {
        return Err(opt_err!("The signing key cannot be the input file."));
    }
    let from_format = settings.from.clone();
    let (mut diagnostics, mut sources) = if checks & LINT != 0 || citations.wanted {
        let lint = Lint::of_check(
            from_format.as_deref(),
            input.to_owned(),
            sandbox,
            citations.wanted,
        );
        lint::findings(lint, Some(&bytes))?
    } else {
        (Vec::new(), SourceMap::new())
    };
    if checks & AUDIT != 0 {
        settings.native.loss_report = Some(format);
    }
    if citations.wanted {
        citations.keep_findings(checks & LINT != 0, &mut diagnostics);
    }
    let mut details = Vec::new();
    let companion = peers::checks(
        stages,
        checks,
        pdf_input,
        &bytes,
        &mut diagnostics,
        &mut details,
    );
    let pdf_input_diagnostics = if checks & PDF != 0 && pdf_input {
        pdf_findings(&bytes)
    } else {
        Vec::new()
    };
    let mut injection_diagnostics = Vec::new();
    if checks & INJECTION != 0 {
        scan_injection(
            &bytes,
            (!stdin).then_some(input),
            injection_format(from_format.as_deref(), converts)?,
            &mut sources,
            &mut injection_diagnostics,
        );
    }
    let mut own_diagnostics = Vec::new();
    if !own_checks.is_empty() {
        pdf_checks.run(&bytes, sandbox, &mut details, &mut own_diagnostics)?;
        let from = from_format.as_deref();
        details.push_all(citations.run(&bytes, input, from, sandbox, &mut own_diagnostics)?);
    }
    let companion = match companion {
        Ok(_) if stages.refused() && checks & (INJECTION | GLYPHS) != 0 => {
            Err(crate::companion::missing(
                weavon_companion_ipc::protocol::Peer::Press,
                "/BrotliDecode. ",
            ))
        }
        other => other,
    };
    let (code, glyph_digest) = match companion {
        Ok(result) => result,
        Err(error) => {
            diagnostics.extend(pdf_input_diagnostics);
            diagnostics.extend(injection_diagnostics);
            diagnostics.extend(own_diagnostics);
            return refusal(&error, diagnostics, sources, format);
        }
    };
    let mut snapshot = Some(bytes);
    let conversion =
        run_check_conversion(converts, bundle.is_some(), settings, input, &mut snapshot)?;
    if checks & FONTS != 0 {
        for mut diagnostic in conversion.diagnostics {
            diagnostic.primary = None;
            diagnostics.push(diagnostic);
        }
    }
    if checks & PDF != 0 {
        if let Some(bytes) = conversion.output.as_deref().filter(|_| !pdf_input) {
            diagnostics.extend(pdf_findings(bytes));
        } else {
            diagnostics.extend(pdf_input_diagnostics);
        }
    }
    diagnostics.extend(injection_diagnostics);
    diagnostics.extend(own_diagnostics);
    let has_findings = checks & !AUDIT != 0 || !own_checks.is_empty();
    let report = Report {
        diagnostics: has_findings.then_some((diagnostics, sources)),
        loss: conversion.loss,
    };
    let names = check_names_with(checks, own_checks);
    if code == 0
        && let (Some(path), Some(bytes)) = (bundle, snapshot)
    {
        evidence::write(
            path,
            signing_key,
            sandbox,
            input,
            &bytes,
            &report,
            evidence::Checks {
                names: &names,
                glyph_digest: glyph_digest.as_deref(),
            },
        )?;
    }
    let status = Predicate::completed(fail_on.fails(&report)).status();
    Ok((
        code.max(status),
        render_with_details(&details, &report, format, &names, structured),
    ))
}

fn run_check_conversion(
    converts: bool,
    keep_snapshot: bool,
    settings: Settings,
    input: &str,
    snapshot: &mut Option<Vec<u8>>,
) -> Result<Conversion> {
    if !converts {
        return Ok(Conversion::default());
    }
    let preloaded = if keep_snapshot {
        snapshot.clone()
    } else {
        snapshot.take()
    };
    convert(settings, input.to_owned(), preloaded)
}

fn enforce_check_sandbox(
    settings: &mut Settings,
    input: &str,
    signing_key: Option<&str>,
    pdf_checks: &PdfChecks,
    citations: &CitationCheck,
) -> Result<()> {
    settings.native.current_folder_only = true;
    let fonts = crate::convert::caller_font_files(settings);
    let named = settings.data_dir.iter().chain(&fonts);
    named
        .map(String::as_str)
        .chain(Some(input).filter(|path| !is_stdin(Some(path))))
        .chain(signing_key)
        .chain(pdf_checks.trusted_file())
        .chain(citations.source_files())
        .try_for_each(refuse_outside_current_folder)?;
    for spec in [&settings.from, &settings.to].into_iter().flatten() {
        let name = FormatSpec::parse(spec).name;
        if is_lua_script(&name) {
            refuse_outside_current_folder(&name)?;
        }
    }
    settings
        .data_dir
        .get_or_insert_with(|| crate::NO_FOLDER.to_owned());
    Ok(())
}

fn push_value(settings: &mut Settings, name: &str, raw: &str) {
    let (key, value) = raw
        .split_once('=')
        .or_else(|| raw.split_once(':'))
        .unwrap_or((raw, "true"));
    if matches!(name, "-V" | "--variable") {
        settings
            .variables
            .push((key.to_owned(), VarValue::Text(value.to_owned())));
    } else {
        let value = weavon::ast::MetaValue::MetaString(value.into_text());
        settings.metadata.push((key.to_owned(), value));
    }
}

const MAX_STREAM_BYTES: usize = 64 << 20;

fn read_stream_snapshot(input: &str, sandbox: bool) -> Result<Vec<u8>> {
    if sandbox || is_stdin(Some(input)) {
        return evidence::snapshot(input, sandbox);
    }
    weavon::read_real_file_limited(input, MAX_STREAM_BYTES).map_err(|error| {
        if error.kind() == std::io::ErrorKind::FileTooLarge {
            io_err!(
                "{}: the input is larger than {} bytes",
                display: input,
                MAX_STREAM_BYTES
            )
        } else {
            crate::native::hints::native_io_error(input, &error).into()
        }
    })
}

fn is_stream_input(path: &str) -> bool {
    if is_stdin(Some(path)) {
        return true;
    }
    #[cfg(unix)]
    {
        std::fs::metadata(path).is_ok_and(|meta| !meta.file_type().is_file())
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// The format of `--from` for the injection check. A conversion reports an
/// unknown name itself.
fn injection_format(from: Option<&str>, converts: bool) -> Result<Option<FormatId>> {
    let Some(raw) = from else {
        return Ok(None);
    };
    let spec = weavon::formats::format_spec_with_mode(raw, CompatMode::Native);
    let name = spec.name.as_str();
    let parsed = FormatId::from_name(name);
    if parsed.is_none()
        && weavon::formats::reader_with_mode(name, CompatMode::Native).is_none()
        && !converts
    {
        return Err(option_error(say!(
            "weavon check: unknown --from format '{}'.",
            raw
        )));
    }
    Ok(parsed)
}

fn scan_injection(
    bytes: &[u8],
    source: Option<&str>,
    format: Option<FormatId>,
    sources: &mut SourceMap,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut shield = ShieldInput::new(bytes);
    shield.source_name = source;
    shield.format = format;
    let name = source.unwrap_or("<stdin>");
    let report = scan(&shield, &ShieldOptions::default());
    // Without a span, a large PDF needs no second copy in memory.
    let spans = report.findings().iter().any(|f| f.byte_span.is_some());
    let text = if spans { bytes } else { &[] };
    let file = sources.add_file(name, String::from_utf8_lossy(text));
    for finding in report.findings() {
        diagnostics.push(shield_diagnostic(finding, file));
    }
}

#[cfg(feature = "server")]
impl Report {
    pub(crate) fn injection(
        bytes: Vec<u8>,
        source: Option<&str>,
        format: Option<FormatId>,
        sources: &mut SourceMap,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        scan_injection(&bytes, source, format, sources, diagnostics);
    }
}

fn shield_diagnostic(finding: &ShieldFinding, file: FileId) -> Diagnostic {
    let mut diagnostic = finding.check_diagnostic(match finding.severity {
        ShieldSeverity::High => Severity::Error,
        ShieldSeverity::Medium => Severity::Warning,
        ShieldSeverity::Low => Severity::Info,
    });
    diagnostic.primary = finding.span_in(file);
    diagnostic
}

use weavon::pdf_tools::pdf_findings;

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
) -> Result<Conversion> {
    settings.native.mode = CompatMode::Native;
    settings.native.offline = crate::native::offline_from_env();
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
            Error::ShouldNeverHappen(say!("The check thread: {}", display: error).into_text())
        })?;
    thread.join().unwrap_or_else(|_| {
        Err(Error::ShouldNeverHappen(cold!("The check thread stopped.").into_text()).into())
    })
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
        let mut sources = SourceMap::new();
        sources.add_file("first", "");
        let file = sources.add_file("second", text);
        let diagnostic = shield_diagnostic(finding, file);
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
        assert_eq!(diagnostic.primary, Some(weavon::ByteSpan::new(file, 3, 15)));
    }
}
