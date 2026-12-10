//! `weavon lint`: document checks (ADR 34 item 9).

use std::collections::{BTreeSet, HashSet};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use weavon::ast::SortCold as _;

use weavon::lint::{
    LintOptions, collect_document_ids, is_known_rule, lint_document, parse_error_line_col,
    render_lint_sarif,
};
use weavon::{
    ByteSpan, Context, Diagnostic, DiagnosticFormat, FileId, Host as _, Result, Severity,
    SourceMap, WEAVON_VERSION, render_human, render_json,
};

use super::args::{Arg, Args};
use super::document::{
    LoadOptions, Loaded, is_stdin, load_bytes, native_context, read_bytes, write_output,
};

const KNOWN: &str = "from diagnostics disable no-check-files fail-on config no-config help";

/// Maximum sibling book chapters scanned for cross-chapter target resolution.
const MAX_BOOK_CHAPTERS: usize = 256;

/// Maximum cumulative bytes read from sibling book chapters during lint.
const MAX_SIBLING_CHAPTER_BYTES: usize = 32 << 20;

/// The lowest severity that gives exit code 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailOn {
    Error,
    Warning,
    Never,
}

impl FailOn {
    fn fails(self, diagnostic: &Diagnostic) -> bool {
        match self {
            FailOn::Error => diagnostic.severity == Severity::Error,
            FailOn::Warning => matches!(diagnostic.severity, Severity::Error | Severity::Warning),
            FailOn::Never => false,
        }
    }
}

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("lint", KNOWN, arguments);
    let mut from = None;
    let mut format = DiagnosticFormat::Human;
    let mut disabled = BTreeSet::new();
    let mut check_files = true;
    let mut fail_on = FailOn::Warning;
    let mut config_path = None;
    let mut no_config = false;
    let mut inputs = Vec::new();
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name, value) => match name.as_str() {
                "-f" | "--from" => from = Some(args.value(&name, value)?),
                "--config" => config_path = Some(args.value(&name, value)?),
                "--no-config" => {
                    args.flag(&name, value)?;
                    no_config = true;
                }
                "--diagnostics" => {
                    let value = args.value(&name, value)?;
                    format = DiagnosticFormat::parse(&value).ok_or_else(|| {
                        crate::opt_err_fmt(format_args!(
                            "weavon lint: unknown --diagnostics value '{value}'. The values are human, json and sarif."
                        ))
                    })?;
                }
                "--disable" => {
                    let rules = args.value(&name, value)?;
                    for rule in rules
                        .split(',')
                        .map(str::trim)
                        .filter(|rule| !rule.is_empty())
                    {
                        let code = rule.to_ascii_uppercase();
                        if !is_known_rule(&code) {
                            return Err(crate::opt_err_fmt(format_args!(
                                "weavon lint: unknown rule '{rule}' in --disable. Known rules are W001..W010."
                            )));
                        }
                        disabled.insert(code);
                    }
                }
                "--no-check-files" => {
                    args.flag(&name, value)?;
                    check_files = false;
                }
                "--fail-on" => {
                    let value = args.value(&name, value)?;
                    fail_on = match value.as_str() {
                        "error" => FailOn::Error,
                        "warning" => FailOn::Warning,
                        "never" => FailOn::Never,
                        _ => {
                            return Err(crate::opt_err_fmt(format_args!(
                                "weavon lint: unknown --fail-on value '{value}'. The values are error, warning and never."
                            )));
                        }
                    };
                }
                _ => return Err(args.unknown(&name)),
            },
            Arg::Positional(path) => inputs.push(path),
        }
    }
    if inputs.is_empty() {
        inputs.push("-".to_owned());
    }
    let mut prepared = Vec::with_capacity(inputs.len());
    for input in &inputs {
        let mut context = native_context();
        // Suppress raw reader warnings (such as Duplicate identifier) on stderr
        // because lint emits structured diagnostics in human/json/sarif form.
        context.set_show_messages(false);
        // The readers record the source span of each node, so that each
        // finding has the exact range of its node.
        context.set_track_source_spans(true);
        let load_options = LoadOptions {
            from: from.clone(),
            ..LoadOptions::default()
        };
        let bytes = read_bytes(Some(input), &mut context)?;
        let file_name = if is_stdin(Some(input)) {
            ""
        } else {
            input.as_str()
        };
        match load_bytes(&bytes, file_name, &load_options, &mut context) {
            Ok(loaded) => {
                let ids = collect_document_ids(&loaded.doc);
                prepared.push(PreparedInput::Loaded {
                    input: input.clone(),
                    loaded: Box::new(loaded),
                    context: Box::new(context),
                    ids,
                });
            }
            Err(err @ weavon::Error::Parse(_)) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                prepared.push(PreparedInput::ParseError {
                    input: input.clone(),
                    text,
                    message: err.to_string(),
                });
            }
            Err(err) => return Err(err),
        }
    }

    let book_targets = if no_config {
        BTreeSet::new()
    } else {
        collect_book_chapter_targets(config_path.as_deref(), from.as_deref(), &inputs)?
    };

    let mut sources = SourceMap::new();
    let mut findings = Vec::new();
    for idx in 0..prepared.len() {
        let mut known_targets = book_targets.clone();
        for (other_idx, item) in prepared.iter().enumerate() {
            if other_idx != idx
                && let PreparedInput::Loaded { ids, .. } = item
            {
                known_targets.extend(ids.iter().cloned());
            }
        }
        match &mut prepared[idx] {
            PreparedInput::Loaded {
                input,
                loaded,
                context,
                ..
            } => {
                let options = LintOptions {
                    base_dir: parent_dir(input),
                    check_local_files: check_files,
                    known_citations: None,
                    known_targets,
                    disabled_rules: disabled.clone(),
                };
                let diagnostics =
                    lint_document(&loaded.doc, loaded.text.as_deref(), &options, context);
                let file = loaded.text.as_ref().map(|text| {
                    let name = if input == "-" { "<stdin>" } else { input };
                    sources.add_file(name, text.as_str())
                });
                findings.extend(diagnostics.into_iter().map(|mut diagnostic| {
                    move_spans(&mut diagnostic, file);
                    diagnostic
                }));
            }
            PreparedInput::ParseError {
                input,
                text,
                message,
            } => {
                let name = if input == "-" { "<stdin>" } else { input };
                let file = sources.add_file(name, text.as_str());
                let mut diagnostic = Diagnostic::error("E_PARSE", message.clone());
                if let Some(span) = span_from_error_message(message, text, file) {
                    diagnostic = diagnostic.with_span(span);
                }
                findings.push(diagnostic);
            }
        }
    }
    // Sort findings deterministically by (file, start byte / line+col, end byte, code).
    findings.sort_cold_by(|a, b| {
        let loc_a = a
            .primary
            .map(|span| (span.file.0, span.start, span.end))
            .unwrap_or((u32::MAX, u32::MAX, u32::MAX));
        let loc_b = b
            .primary
            .map(|span| (span.file.0, span.start, span.end))
            .unwrap_or((u32::MAX, u32::MAX, u32::MAX));
        loc_a
            .cmp(&loc_b)
            .then_with(|| a.code.as_str().cmp(b.code.as_str()))
    });
    let text = match format {
        DiagnosticFormat::Human => {
            render_human(&findings, &sources, std::io::stdout().is_terminal())
        }
        DiagnosticFormat::Json => render_json(&findings, &sources),
        DiagnosticFormat::Sarif => render_lint_sarif(&findings, &sources, WEAVON_VERSION),
    };
    write_output(None, text.as_bytes())?;
    Ok(i32::from(
        findings.iter().any(|finding| fail_on.fails(finding)),
    ))
}

/// Moves the spans of a diagnostic from the file of its own run to the
/// file of the combined map. A binary input has no file, so its spans go.
fn move_spans(diagnostic: &mut Diagnostic, file: Option<FileId>) {
    let place = |span: ByteSpan| file.map(|file| ByteSpan::new(file, span.start, span.end));
    diagnostic.primary = diagnostic.primary.and_then(place);
    diagnostic
        .secondary
        .retain_mut(|labeled| match place(labeled.span) {
            Some(span) => {
                labeled.span = span;
                true
            }
            None => false,
        });
}

fn span_from_error_message(message: &str, text: &str, file: FileId) -> Option<ByteSpan> {
    let (line, col) = parse_error_line_col(message)?;
    let target_line = line.saturating_sub(1) as usize;
    let target_col = col.saturating_sub(1) as usize;
    let mut offset = 0usize;
    for (idx, raw_line) in text.split_inclusive('\n').enumerate() {
        if idx == target_line {
            let line_body = raw_line.trim_end_matches(['\r', '\n']);
            let col_byte = line_body
                .char_indices()
                .nth(target_col)
                .map_or(line_body.len(), |(b, _)| b);
            let start = offset + col_byte;
            let end = line_body[col_byte..]
                .chars()
                .next()
                .map_or(start, |c| start + c.len_utf8());
            return Some(ByteSpan::new(
                file,
                u32::try_from(start).ok()?,
                u32::try_from(end).ok()?,
            ));
        }
        offset += raw_line.len();
    }
    let eof = u32::try_from(offset).ok()?;
    Some(ByteSpan::new(file, eof, eof))
}

fn parent_dir(input: &str) -> Option<String> {
    if input == "-" {
        return None;
    }
    Some(match input.rfind(['/', '\\']) {
        Some(0) => "/".to_owned(),
        Some(end) => input[..end].to_owned(),
        None => ".".to_owned(),
    })
}

enum PreparedInput {
    Loaded {
        input: String,
        loaded: Box<Loaded>,
        context: Box<Context>,
        ids: BTreeSet<String>,
    },
    ParseError {
        input: String,
        text: String,
        message: String,
    },
}

/// Strips extensions that read external files or rewrite cross-references so
/// sibling chapter target discovery stays bounded and side-effect free.
fn safe_sibling_format(spec: &str) -> String {
    let stripped = weavon::config::strip_charts(&weavon::config::strip_include(spec));
    let start = stripped.find(['+', '-']).unwrap_or(stripped.len());
    let mut out = stripped[..start].to_owned();
    let mut rest = &stripped[start..];
    while let Some(sign) = rest.chars().next() {
        let tail = &rest[1..];
        let end = tail.find(['+', '-']).unwrap_or(tail.len());
        let (name, next) = tail.split_at(end);
        rest = next;
        if !(sign == '+' && name.eq_ignore_ascii_case("x_crossref")) {
            out.push(sign);
            out.push_str(name);
        }
    }
    out
}

/// Discovers sibling book chapters declared in `weavon.yaml` (or `--config`)
/// and collects their element identifiers for cross-chapter reference checks.
///
/// Strictly confines reads to regular files inside the project root and bounds
/// both chapter count and cumulative bytes read.
fn collect_book_chapter_targets(
    explicit_config: Option<&str>,
    from: Option<&str>,
    inputs: &[String],
) -> Result<BTreeSet<String>> {
    let file_inputs: Vec<String> = inputs
        .iter()
        .filter(|path| !is_stdin(Some(path.as_str())))
        .cloned()
        .collect();
    if file_inputs.is_empty() && explicit_config.is_none() {
        return Ok(BTreeSet::new());
    }
    let native = crate::native::NativeSettings {
        config: explicit_config.map(str::to_owned),
        ..Default::default()
    };
    let mut host = weavon::NativeHost;
    let loaded_config =
        match crate::native::config::load(&native, false, &file_inputs, None, &mut host) {
            Ok(cfg) => cfg,
            Err(err) if explicit_config.is_some() => return Err(err),
            Err(_) => return Ok(BTreeSet::new()),
        };
    let Some(crate::native::config::Loaded { config, .. }) = loaded_config else {
        return Ok(BTreeSet::new());
    };
    if config.chapters.is_empty() {
        return Ok(BTreeSet::new());
    }
    let project_dir = config
        .config_path
        .as_deref()
        .map(crate::native::config::parent_folder)
        .unwrap_or_else(|| ".".to_owned());
    let Ok(canonical_project_root) = std::fs::canonicalize(&project_dir) else {
        return Ok(BTreeSet::new());
    };

    let mut seen_canonical: HashSet<PathBuf> = file_inputs
        .iter()
        .filter_map(|path| std::fs::canonicalize(path).ok())
        .collect();

    let sibling_load = LoadOptions {
        from: from.map(safe_sibling_format),
        ..LoadOptions::default()
    };
    let mut targets = BTreeSet::new();
    let mut remaining_bytes = MAX_SIBLING_CHAPTER_BYTES;

    for chapter in config.chapters.iter().take(MAX_BOOK_CHAPTERS) {
        if remaining_bytes == 0 {
            break;
        }
        let Ok(canonical) = std::fs::canonicalize(Path::new(chapter)) else {
            continue;
        };
        if !canonical.starts_with(&canonical_project_root) {
            continue;
        }
        if !seen_canonical.insert(canonical.clone()) {
            continue;
        }
        let mut context = native_context();
        context.set_show_messages(false);
        let per_file_limit = usize::try_from(context.limits.max_input_size)
            .unwrap_or(remaining_bytes)
            .min(remaining_bytes);
        let canonical_str = canonical.to_string_lossy();
        let Ok(bytes) = host.read_regular_file(&canonical_str, Some(per_file_limit)) else {
            continue;
        };
        remaining_bytes = remaining_bytes.saturating_sub(bytes.len());
        if let Ok(loaded) = load_bytes(&bytes, chapter, &sibling_load, &mut context) {
            targets.extend(collect_document_ids(&loaded.doc));
        }
    }
    Ok(targets)
}
