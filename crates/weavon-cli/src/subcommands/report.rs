//! Local-only anonymized bug report shrinker (`weavon report`).

#![forbid(unsafe_code)]

use std::path::Path;
use std::time::{Duration, Instant};

use weavon::ast::json::JsonWriter;
use weavon::ast::{Block, Inline, Meta, Pandoc};
use weavon::error::ErrorRecord;
use weavon::memory::MemoryLimit;
use weavon::redact::{RedactOptions, RedactProfile, redact_document_with_tokens};
use weavon::{CompatMode, FormatId, MediaBag, formats};
use weavon_archive::zip::FlateCodec;
use weavon_report_shrink::{
    FaultOracle, FaultPredicate, Format, Fuel, InvocationContext, MAX_INPUT, MAX_TRIALS,
    RedactVerifier, Redactions, ShrinkError, shrink,
};

use crate::Result;
use crate::memory::child::{PROBE_MAX_FORMAT_NAME, ReportProbeSpec, run_report_probe};
use crate::staged::{StagedFile, TEMPORARY, replaced_permissions};

use super::args::{Arg, Args};
use super::document::refuse_output_over_input;

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const DEFAULT_ATTEMPT_TIMEOUT_SECS: u64 = 5;
const DEFAULT_MEMORY_MIB: u64 = 256;
const DECODED_BUDGET: usize = 256 << 20;
const DEPTH_BUDGET: usize = 96;

/// Independent privacy verifier backed by `weavon::redact::redact_document_with_tokens`.
#[derive(Debug, Clone)]
pub struct CliRedactVerifier {
    options: RedactOptions,
}

impl Default for CliRedactVerifier {
    fn default() -> Self {
        Self::new()
    }
}

impl CliRedactVerifier {
    /// Builds a verifier configured with [`RedactProfile::All`] and metadata scrubbing.
    pub fn new() -> Self {
        Self {
            options: RedactOptions {
                profile: RedactProfile::All,
                scrub_metadata: true,
                ..RedactOptions::default()
            },
        }
    }
}

impl RedactVerifier for CliRedactVerifier {
    fn scan(&mut self, decoded: &str) -> core::result::Result<Redactions, ShrinkError> {
        let mut doc = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Plain(vec![Inline::Str(weavon::shared::text_from(
                decoded,
            ))])],
        };
        let mut media = MediaBag::default();
        let outcome = redact_document_with_tokens(&mut doc, &mut media, &self.options)
            .map_err(|_| ShrinkError::Unsafe)?;
        let category_replacements: usize = outcome.report.counts.values().copied().sum();
        let count = category_replacements
            .saturating_add(outcome.report.metadata_keys.len())
            .saturating_add(outcome.report.exif_images)
            .saturating_add(outcome.report.other_scrubbed_images)
            .saturating_add(outcome.report.skipped_images)
            .saturating_add(outcome.report.comments);
        let matched_tokens = outcome
            .redacted_tokens
            .len()
            .saturating_add(outcome.removed_metadata_values.len());
        drop(doc);
        drop(media);
        drop(outcome);
        Ok(Redactions {
            count,
            matched_tokens,
        })
    }
}

struct CliFaultOracle<'a> {
    spec: ReportProbeSpec<'a>,
    deadline: Instant,
}

impl FaultOracle for CliFaultOracle<'_> {
    fn run(&mut self, candidate: &[u8]) -> FaultPredicate {
        run_report_probe(&self.spec, candidate, self.deadline)
    }

    fn expired(&mut self) -> bool {
        crate::termination::interrupted() || Instant::now() >= self.deadline
    }
}

fn invocation_context() -> InvocationContext {
    let nested_mcp = std::env::var_os("WEAVON_MCP_CONTEXT").is_some_and(|v| !v.is_empty())
        || std::env::var_os("WEAVON_WORKER_CHANNEL").is_some_and(|v| !v.is_empty());
    if nested_mcp {
        InvocationContext::McpNested
    } else {
        InvocationContext::LocalCli
    }
}

fn format_from_id(id: FormatId) -> Option<Format> {
    match id {
        FormatId::Markdown
        | FormatId::Gfm
        | FormatId::Commonmark
        | FormatId::CommonmarkX
        | FormatId::Obsidian
        | FormatId::MarkdownStrict
        | FormatId::MarkdownPhpextra
        | FormatId::MarkdownGithub
        | FormatId::MarkdownMmd => Some(Format::Markdown),
        FormatId::Latex => Some(Format::Latex),
        FormatId::Html | FormatId::Html4 | FormatId::Html5 => Some(Format::Html),
        FormatId::Plain => Some(Format::Plain),
        FormatId::Json => Some(Format::Json),
        FormatId::Csv => Some(Format::Csv),
        FormatId::Docx => Some(Format::Docx),
        FormatId::Xlsx => Some(Format::Xlsx),
        FormatId::Pptx => Some(Format::Pptx),
        FormatId::Pdf => Some(Format::Pdf),
        _ => None,
    }
}

fn parse_format_name(name: &str) -> Option<Format> {
    let base = name.split(['+', '-']).next().unwrap_or(name);
    let lower = base.to_ascii_lowercase();
    if let Some(id) = FormatId::from_name(&lower) {
        return format_from_id(id);
    }
    match lower.as_str() {
        "md" | "mkd" | "mdown" => Some(Format::Markdown),
        "tex" | "ltx" => Some(Format::Latex),
        "htm" | "xhtml" => Some(Format::Html),
        "txt" | "text" => Some(Format::Plain),
        _ => None,
    }
}

fn format_from_path(path: &str) -> Option<Format> {
    Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(parse_format_name)
}

fn refusal_message(error: ShrinkError) -> &'static str {
    match error {
        ShrinkError::LocalOnly => cold!("weavon report is local CLI only and cannot run over MCP."),
        ShrinkError::NeedsPrivateText => {
            cold!("The failure did not reproduce after synthetic rebuild without private text.")
        }
        ShrinkError::Unsafe => {
            cold!("Privacy or container verification refused to publish the report archive.")
        }
        ShrinkError::Limit => cold!("The reduction hit an input, memory, trial, or time limit."),
        ShrinkError::NotReproducible => {
            cold!("The input did not reproduce one consistent failure signature.")
        }
    }
}

#[cold]
#[inline(never)]
fn emit_refusal(error: ShrinkError, json: crate::JsonMode) -> i32 {
    let message = refusal_message(error);
    if json.enabled() {
        let record = ErrorRecord::new(error.code(), message, None);
        crate::report::write_record(&record);
    } else {
        let _ = crate::stderr::text(&say!("weavon report: {}: {}\n", error.code(), message));
    }
    i32::from(error.exit_code())
}

struct ReportArgs<'a> {
    input: Option<&'a str>,
    output: &'a str,
    format: Format,
    from_name: &'a str,
    to_name: &'a str,
    target_format: Format,
    standalone: bool,
    max_trials: usize,
    timeout_secs: u64,
    memory_limit: MemoryLimit,
    replaced: Option<std::fs::Permissions>,
}

fn parse_report_args(arguments: &[String]) -> Result<ReportArgs<'_>> {
    let mut args = Args::new("report", arguments);
    let (mut input, mut output, mut from, mut to) = (None, None, None, None);
    let mut standalone = false;
    let mut max_trials = MAX_TRIALS;
    let mut timeout_secs = DEFAULT_TIMEOUT_SECS;
    let mut memory_limit = MemoryLimit::from_bytes(DEFAULT_MEMORY_MIB << 20);

    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            Arg::Option(name) => weavon::ast::match_name! { name,
                "-o" | "--output" => output = Some(args.text()?),
                "-f" | "--from" => from = Some(args.text()?),
                "-t" | "--to" => to = Some(args.text()?),
                "-s" | "--standalone" => {
                    args.flag()?;
                    standalone = true;
                },
                "--max-trials" => {
                    let count = args.number()?;
                    if count == 0 || count > MAX_TRIALS {
                        return Err(opt_err!(
                            "weavon report: --max-trials must be between 1 and {}.",
                            display: MAX_TRIALS
                        ));
                    }
                    max_trials = count;
                },
                "--timeout" => {
                    let secs = args.number()? as u64;
                    if secs == 0 {
                        return Err(opt_err!("weavon report: --timeout must be 1 or more."));
                    }
                    if Instant::now()
                        .checked_add(Duration::from_secs(secs))
                        .is_none()
                    {
                        return Err(opt_err!("weavon report: --timeout is too large."));
                    }
                    timeout_secs = secs;
                },
                "--max-memory" => {
                    let text = args.text()?;
                    memory_limit = MemoryLimit::parse_mib(text)
                        .map_err(|msg| opt_err!("weavon report: {}", msg))?;
                },
                _ => return Err(args.unknown()),
            },
        }
    }

    let input = input.ok_or_else(|| opt_err!("Specify an input file for weavon report."))?;
    if input == "-" {
        return Err(opt_err!(
            "weavon report requires a local file path, not stdin."
        ));
    }
    let output = output.ok_or_else(|| opt_err!("Specify an output ZIP path with -o FILE."))?;
    if output == "-" {
        return Err(opt_err!(
            "weavon report requires a local ZIP file path for -o."
        ));
    }
    if from.is_some_and(|spec| spec.len() > PROBE_MAX_FORMAT_NAME) {
        return Err(opt_err!("weavon report: --from format name is too long."));
    }
    let format = match from {
        Some(spec) => parse_format_name(spec)
            .ok_or_else(|| opt_err!("weavon report does not support input format '{}'.", spec))?,
        None => match format_from_path(input) {
            Some(fmt) => fmt,
            None => match std::fs::symlink_metadata(input) {
                Err(err) => return Err(crate::native::hints::native_io_error(input, &err).into()),
                Ok(meta) if meta.file_type().is_symlink() => {
                    let err =
                        std::io::Error::new(std::io::ErrorKind::InvalidInput, "symbolic link");
                    return Err(crate::native::hints::native_io_error(input, &err).into());
                }
                Ok(meta) if meta.is_dir() => {
                    let err = std::io::Error::from(std::io::ErrorKind::IsADirectory);
                    return Err(crate::native::hints::native_io_error(input, &err).into());
                }
                Ok(_) => {
                    return Err(opt_err!(
                        "Specify --from FORMAT because the input extension is not recognized."
                    ));
                }
            },
        },
    };
    let to_name = to.unwrap_or("html");
    if to_name.len() > PROBE_MAX_FORMAT_NAME {
        return Err(opt_err!("weavon report: --to format name is too long."));
    }
    let to_spec = formats::format_spec_with_mode(to_name, CompatMode::Native);
    if to_spec.name != FormatId::Pdf
        && formats::writer_with_mode(&to_spec.name, CompatMode::Native).is_none()
    {
        return Err(opt_err!("Unknown output format '{}'.", to_name));
    }
    let target_format = parse_format_name(to_name).unwrap_or(Format::Html);

    refuse_output_over_input(input, Some(output))?;
    let replaced = replaced_permissions(Path::new(output), "-o takes")?;

    Ok(ReportArgs {
        input: Some(input),
        output,
        format,
        from_name: from.unwrap_or(""),
        to_name,
        target_format,
        standalone,
        max_trials,
        timeout_secs,
        memory_limit,
        replaced,
    })
}

#[cold]
#[inline(never)]
pub(super) fn run(arguments: &[String], json: crate::JsonMode) -> Result<i32> {
    let context = invocation_context();
    let cfg = if context == InvocationContext::LocalCli {
        parse_report_args(arguments)?
    } else {
        ReportArgs {
            input: None,
            output: "",
            format: Format::Plain,
            from_name: "",
            to_name: "html",
            target_format: Format::Html,
            standalone: false,
            max_trials: MAX_TRIALS,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            memory_limit: MemoryLimit::from_bytes(DEFAULT_MEMORY_MIB << 20),
            replaced: None,
        }
    };

    let deadline = Instant::now()
        .checked_add(Duration::from_secs(cfg.timeout_secs))
        .ok_or_else(|| opt_err!("weavon report: --timeout is too large."))?;
    let attempt_timeout = Duration::from_secs(DEFAULT_ATTEMPT_TIMEOUT_SECS.min(cfg.timeout_secs));
    let mut oracle = CliFaultOracle {
        spec: ReportProbeSpec {
            input_format: cfg.format,
            target_format: cfg.target_format,
            from_name: cfg.from_name,
            to_name: cfg.to_name,
            compat: CompatMode::Native,
            standalone: cfg.standalone,
            memory_limit: cfg.memory_limit,
            attempt_timeout,
        },
        deadline,
    };
    let step_budget = usize::try_from(16_u64 << 30).unwrap_or(usize::MAX);
    let mut fuel = Fuel::new(DECODED_BUDGET, step_budget, DEPTH_BUDGET);
    let mut codec = FlateCodec::default();
    let mut verifier = CliRedactVerifier::new();

    let mut open_io_err: Option<std::io::Error> = None;
    let open = || -> core::result::Result<Vec<u8>, ShrinkError> {
        let Some(input) = cfg.input else {
            return Err(ShrinkError::LocalOnly);
        };
        let bytes = weavon::read_regular_nofollow_file(Path::new(input), Some(MAX_INPUT)).map_err(
            |err| {
                if err.kind() == std::io::ErrorKind::FileTooLarge {
                    ShrinkError::Limit
                } else {
                    open_io_err = Some(err);
                    ShrinkError::Unsafe
                }
            },
        )?;
        if bytes.len() > MAX_INPUT {
            return Err(ShrinkError::Limit);
        }
        Ok(bytes)
    };

    let bundle = match shrink(
        context,
        cfg.format,
        open,
        cfg.max_trials,
        &mut fuel,
        &mut codec,
        &mut oracle,
        &mut verifier,
    ) {
        Ok(bundle) => bundle,
        Err(ShrinkError::Unsafe) => {
            if let (Some(input), Some(io_err)) = (cfg.input, open_io_err) {
                return Err(crate::native::hints::native_io_error(input, &io_err).into());
            }
            return Ok(emit_refusal(ShrinkError::Unsafe, json));
        }
        Err(err) => return Ok(emit_refusal(err, json)),
    };

    let trials = bundle.trials();
    let bytes = bundle.into_bytes();
    let mut staged = StagedFile::write(TEMPORARY, Path::new(cfg.output), cfg.replaced, &bytes)?;
    staged.publish()?;

    if json == crate::JsonMode::Output {
        let mut writer = JsonWriter::new();
        writer.object(|w| {
            w.field_str("schema", "weavon.report")
                .field_str("schema_version", "1.0")
                .field_str("status", "written")
                .field_str("format", cfg.format.extension())
                .field_usize("zip_bytes", bytes.len())
                .field_usize("trials", trials)
                .field_bool("privacy_verified", true);
        });
        let mut out = writer.into_string();
        out.push('\n');
        crate::write_stdout(out.as_bytes())?;
    }
    Ok(0)
}
