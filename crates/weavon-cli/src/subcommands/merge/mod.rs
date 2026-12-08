//! `weavon merge`: data-driven batch document generation and mail merge.
//!
//! Renders one document per dataset row (CSV, TSV, JSON, YAML, or XLSX) from a
//! Mustache-style template, converts each rendered document in parallel using
//! `std::thread::scope`, and writes outputs atomically inside `--output-dir`.

#![forbid(unsafe_code)]

mod data;
mod template;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use weavon::ast::json::JsonWriter;
use weavon::ast::{MetaValue, Pandoc};
use weavon::cache::{BatchCache, CachedHost};
use weavon::crossref::{CrossrefOptions, chapters_from_meta, resolve_crossrefs};
use weavon::diagrams::{DiagramOptions, DiagramOutput, expand_diagrams};
use weavon::include::{IncludeOptions, expand_includes};
use weavon::{
    CompatMode, ConfiguredNativeHost, Context, Error, Extension, FormatSpec, NetworkPolicy,
    PureHost, Reader, ReaderOptions, Result, Source, SourceMap, Sources, WriterOptions,
    default_extensions, formats, sniff_format,
};
use weavon_templates::Val;

use super::args::{Arg, Args};
use super::batch::{output_extension, resolve_real_path, write_bytes_atomic};
use super::document::{note, write_output};
use crate::convert::{decode, format_from_extension, native_format_spec};
use data::{DataLoadOptions, MAX_DATA_FILE_BYTES, MergeRow, MergeValue, load_dataset};
use template::{CompiledTemplate, Escape, MAX_RENDERED_BYTES, RowContext};

/// Default maximum number of worker threads when `--jobs` is omitted.
const MAX_DEFAULT_JOBS: usize = 8;
/// Maximum byte length of a rendered `--filename` relative path.
const MAX_FILENAME_BYTES: usize = 4_096;

const OPTIONS: &str = "data data-format sheet range output-dir filename from to pdf-engine pdf-preset pdf-standard template css standalone strict jobs keep-going dry-run sandbox json";

/// Parsed CLI options for `weavon merge`.
#[derive(Debug, Default)]
struct MergeCli {
    template_path: Option<String>,
    data_path: Option<String>,
    data_format: Option<String>,
    sheet: Option<String>,
    range: Option<String>,
    output_dir: Option<String>,
    filename: Option<String>,
    from: Option<String>,
    to: Option<String>,
    pdf_engine: Option<String>,
    pdf_preset: Option<String>,
    pdf_standard: Option<String>,
    layout_template: Option<String>,
    css: Vec<String>,
    standalone: bool,
    strict: bool,
    jobs: Option<usize>,
    keep_going: bool,
    dry_run: bool,
    sandbox: bool,
    json: bool,
}

/// Pre-validated execution plan for one dataset row.
struct RowPlan {
    index: usize,
    relative: String,
    display_path: String,
    output_path: PathBuf,
    target_format: String,
    stem: String,
}

/// Planned row outcome before parallel rendering (`Failed` is only emitted
/// under `--keep-going` so valid rows still render).
enum PlannedRow {
    Ready(RowPlan),
    Failed {
        index: usize,
        relative: String,
        display_path: String,
        format: String,
        error: String,
    },
}

/// Outcome of rendering one dataset row.
#[derive(Debug)]
struct RowResult {
    index: usize,
    display_path: String,
    relative: String,
    format: String,
    bytes: usize,
    error: Option<String>,
}

/// Shared immutable inputs passed to worker threads.
struct RenderShared<'a> {
    template_name: &'a str,
    compiled_doc: &'a CompiledTemplate,
    defaults: Option<&'a MergeRow>,
    approved_output_root: &'a Path,
    from: Option<&'a str>,
    pdf_engine: &'a str,
    pdf_preset: Option<&'a str>,
    pdf_standard: Option<&'a str>,
    custom_layout_template: Option<&'a weavon_templates::Template>,
    css: &'a [String],
    standalone: bool,
    strict: bool,
    sandbox: bool,
    offline: bool,
    cache: &'a Arc<BatchCache>,
}

/// Sensitive metadata/variable keys that are never auto-populated from untrusted
/// dataset rows when `--sandbox` is active.
const SANDBOX_BLOCKED_ROW_KEYS: &str = "bibliography cjkmainfont csl css header-includes include-after-body include-before-body include-in-header mainfont monofont pdf-css pdf-max-pages reference-doc sansfont";

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let started = Instant::now();
    let cli = parse_args(arguments)?;

    let template_path = cli.template_path.as_deref().ok_or_else(|| {
        crate::opt_err("weavon merge: specify a TEMPLATE input file.\nTry weavon merge --help for more information.")
    })?;
    let data_path = cli.data_path.as_deref().ok_or_else(|| {
        crate::opt_err("weavon merge: specify a dataset with --data FILE.\nTry weavon merge --help for more information.")
    })?;
    let output_dir = cli.output_dir.as_deref().ok_or_else(|| {
        crate::opt_err("weavon merge: specify an output directory with --output-dir DIR.\nTry weavon merge --help for more information.")
    })?;

    let pdf_engine = cli
        .pdf_engine
        .as_deref()
        .unwrap_or(weavon_pdf::EMBEDDED_ENGINE);
    for css in &cli.css {
        if !css.starts_with("http://") && !css.starts_with("https://") && !Path::new(css).is_file()
        {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon merge: --css file '{css}' does not exist."
            )));
        }
    }

    // Load template and data upfront using bounded local reads.
    let mut load_ctx = Context::new(Box::new(ConfiguredNativeHost::new(NetworkPolicy::Disabled)));
    load_ctx.set_compat_mode(CompatMode::Native);
    load_ctx.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;

    let template_bytes = read_local_file(
        template_path,
        usize::try_from(load_ctx.limits.max_input_size).unwrap_or(usize::MAX),
        &mut load_ctx,
    )?;
    if template_bytes.contains(&0) {
        return Err(crate::parse_err_fmt(format_args!(
            "weavon merge: template '{template_path}' appears to be binary (contains NUL bytes)."
        )));
    }
    let template_source = decode(template_path, &template_bytes, &mut load_ctx)?;
    // `{{field}}` escapes the data for the format of the template, as the
    // reader of each row finds it. Validate explicit `--from` eagerly so
    // `--dry-run` also catches unknown readers and invalid extensions.
    let template_format = match cli.from.as_deref() {
        Some(spec) => {
            let parsed = parse_format_spec(spec)?;
            if formats::reader_with_mode(&parsed.name, CompatMode::Native).is_none() {
                return Err(crate::unknown_reader_err(&parsed.name));
            }
            parsed.extensions_with_mode(CompatMode::Native)?;
            parsed.name.to_string()
        }
        None => format_from_extension(template_path)
            .unwrap_or_else(|| sniff_format(template_source.as_bytes()).format)
            .to_owned(),
    };
    let compiled_doc = CompiledTemplate::compile(&template_source, template_path)?
        .with_escape(Escape::for_format(&template_format));

    let data_bytes = read_local_file(data_path, MAX_DATA_FILE_BYTES, &mut load_ctx)?;
    let data_opts = DataLoadOptions {
        format: cli.data_format.as_deref(),
        sheet: cli.sheet.as_deref(),
        range: cli.range.as_deref(),
    };
    let dataset = load_dataset(&data_bytes, data_path, &data_opts, &mut load_ctx)?;
    let rows = &dataset.rows;
    let defaults = dataset.defaults.as_ref();

    // Validate output directory path before any directory creation or file write.
    let out_path_raw = Path::new(output_dir);
    if let Ok(meta) = std::fs::metadata(out_path_raw)
        && !meta.is_dir()
    {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: --output-dir '{output_dir}' exists and is not a directory."
        )));
    }
    let approved_output_root = resolve_real_path(out_path_raw)
        .map_err(|err| weavon::error::io_error(output_dir, "canonicalize", &err))?;

    let mut protected_inputs = Vec::new();
    let input_sources = [template_path, data_path]
        .into_iter()
        .chain(cli.layout_template.as_deref())
        .chain(cli.css.iter().map(String::as_str));
    for src in input_sources {
        if src != "-"
            && !src.starts_with("http://")
            && !src.starts_with("https://")
            && let Ok(real) = resolve_real_path(Path::new(src))
            && !protected_inputs.contains(&real)
        {
            protected_inputs.push(real);
        }
    }

    // Validate explicit `--to` format and extensions early.
    let explicit_to = match cli.to.as_deref() {
        Some(raw) => {
            let spec = parse_format_spec(raw)?;
            validate_target_format(&spec.name, pdf_engine, cli.sandbox)?;
            if spec.name != "pdf" {
                spec.extensions_with_mode(CompatMode::Native)?;
            }
            Some(raw.to_owned())
        }
        None => None,
    };

    // Determine and compile the filename pattern.
    let filename_pattern = match cli.filename.as_deref() {
        Some(pattern) => {
            if pattern.trim().is_empty() {
                return Err(crate::opt_err(
                    "weavon merge: --filename pattern must not be empty.",
                ));
            }
            pattern.to_owned()
        }
        None => {
            let ext = match explicit_to.as_deref() {
                Some(raw) => {
                    let spec = parse_format_spec(raw)?;
                    if spec.name == "pdf" {
                        "pdf".to_owned()
                    } else {
                        output_extension(&spec.name).to_owned()
                    }
                }
                None => "html".to_owned(),
            };
            format!("row-{{{{@index}}}}.{ext}")
        }
    };
    let compiled_filename = CompiledTemplate::compile(&filename_pattern, "--filename")?;

    // Plan and strictly validate EVERY output path BEFORE writing anything.
    let planned_rows = plan_rows(
        rows,
        defaults,
        &compiled_filename,
        output_dir,
        &approved_output_root,
        &protected_inputs,
        explicit_to.as_deref(),
        pdf_engine,
        cli.sandbox,
        cli.strict,
        cli.keep_going,
    )?;

    // In dry-run mode, also verify template rendering for every row without
    // creating any directories or writing any files.
    if cli.dry_run {
        let mut dry_results = Vec::with_capacity(planned_rows.len());
        for planned in &planned_rows {
            match planned {
                PlannedRow::Failed {
                    index,
                    relative,
                    display_path,
                    format,
                    error,
                } => {
                    dry_results.push(RowResult {
                        index: *index,
                        display_path: display_path.clone(),
                        relative: relative.clone(),
                        format: format.clone(),
                        bytes: 0,
                        error: Some(error.clone()),
                    });
                }
                PlannedRow::Ready(plan) => {
                    let row = &rows[plan.index];
                    let render_res = compiled_doc.render_tracking(
                        RowContext {
                            row,
                            defaults,
                            index: plan.index,
                            total: rows.len(),
                        },
                        MAX_RENDERED_BYTES,
                    );
                    let checked = render_res.and_then(|(rendered, missing)| {
                        handle_missing_placeholders(plan.index, &missing, cli.strict)?;
                        Ok(rendered)
                    });
                    match checked {
                        Ok(rendered) => dry_results.push(RowResult {
                            index: plan.index,
                            display_path: plan.display_path.clone(),
                            relative: plan.relative.clone(),
                            format: plan.target_format.clone(),
                            bytes: rendered.len(),
                            error: None,
                        }),
                        Err(err) if cli.keep_going => dry_results.push(RowResult {
                            index: plan.index,
                            display_path: plan.display_path.clone(),
                            relative: plan.relative.clone(),
                            format: plan.target_format.clone(),
                            bytes: 0,
                            error: Some(err.to_string()),
                        }),
                        Err(err) => return Err(err),
                    }
                }
            }
        }
        return emit_summary(
            &dry_results,
            planned_rows.len(),
            output_dir,
            true,
            cli.json,
            started,
        );
    }

    // Pre-compile optional custom layout template once for all workers.
    let custom_layout_template = match cli.layout_template.as_deref() {
        Some(path) => {
            let bytes = read_local_file(
                path,
                usize::try_from(load_ctx.limits.max_input_size).unwrap_or(usize::MAX),
                &mut load_ctx,
            )?;
            crate::convert::check_utf8(path, &bytes)?;
            let text = String::from_utf8_lossy(&crate::convert::clean_template(bytes)).into_owned();
            let mut no_partials = |partial: &str| -> Result<String> {
                let data_key = format!(
                    "templates/{}",
                    partial.rsplit('/').next().unwrap_or(partial)
                );
                weavon_data::data_file(&data_key)
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .ok_or_else(|| crate::data_file_err(&data_key))
            };
            let compiled = weavon_templates::Template::compile(
                path,
                &text,
                crate::CLI_MAX_NESTING_DEPTH,
                &mut no_partials,
            )
            .map_err(|err| match err {
                weavon_templates::CompileError::Partial(inner) => inner,
                other => {
                    crate::parse_err_fmt(format_args!("weavon merge: template '{path}': {other}"))
                }
            })?;
            Some(compiled)
        }
        None => None,
    };

    std::fs::create_dir_all(&approved_output_root).map_err(|err| {
        weavon::error::io_error(
            &approved_output_root.to_string_lossy(),
            "createDirectory",
            &err,
        )
    })?;

    let offline = crate::native::offline_env_enabled(
        std::env::var(crate::native::OFFLINE_VARIABLE)
            .ok()
            .as_deref(),
    );
    let cache = BatchCache::new();
    let shared = RenderShared {
        template_name: template_path,
        compiled_doc: &compiled_doc,
        defaults,
        approved_output_root: &approved_output_root,
        from: cli.from.as_deref(),
        pdf_engine,
        pdf_preset: cli.pdf_preset.as_deref(),
        pdf_standard: cli.pdf_standard.as_deref(),
        custom_layout_template: custom_layout_template.as_ref(),
        css: &cli.css,
        standalone: cli.standalone,
        strict: cli.strict,
        sandbox: cli.sandbox,
        offline,
        cache: &cache,
    };

    let worker_count = cli
        .jobs
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, std::num::NonZeroUsize::get)
                .min(MAX_DEFAULT_JOBS)
        })
        .clamp(1, planned_rows.len().max(1));

    let next_index = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let slots: Vec<Mutex<Option<RowResult>>> =
        planned_rows.iter().map(|_| Mutex::new(None)).collect();

    let run_worker = || {
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let idx = next_index.fetch_add(1, Ordering::Relaxed);
            let Some(planned) = planned_rows.get(idx) else {
                return;
            };
            let row_result = match planned {
                PlannedRow::Failed {
                    index,
                    relative,
                    display_path,
                    format,
                    error,
                } => RowResult {
                    index: *index,
                    display_path: display_path.clone(),
                    relative: relative.clone(),
                    format: format.clone(),
                    bytes: 0,
                    error: Some(error.clone()),
                },
                PlannedRow::Ready(plan) => {
                    let Some(row) = rows.get(plan.index) else {
                        return;
                    };
                    let outcome = render_and_write_row(plan, row, rows.len(), &shared);
                    match outcome {
                        Ok(written_bytes) => RowResult {
                            index: plan.index,
                            display_path: plan.display_path.clone(),
                            relative: plan.relative.clone(),
                            format: plan.target_format.clone(),
                            bytes: written_bytes,
                            error: None,
                        },
                        Err(err) => {
                            if !cli.keep_going {
                                stop.store(true, Ordering::Relaxed);
                            }
                            RowResult {
                                index: plan.index,
                                display_path: plan.display_path.clone(),
                                relative: plan.relative.clone(),
                                format: plan.target_format.clone(),
                                bytes: 0,
                                error: Some(err.to_string()),
                            }
                        }
                    }
                }
            };
            if let Ok(mut guard) = slots[idx].lock() {
                *guard = Some(row_result);
            }
        }
    };

    let mut worker_panicked = false;
    if worker_count == 1 {
        run_worker();
    } else {
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                if let Ok(handle) = std::thread::Builder::new()
                    .stack_size(crate::CONVERSION_STACK_BYTES)
                    .spawn_scoped(scope, run_worker)
                {
                    handles.push(handle);
                }
            }
            if handles.is_empty() {
                run_worker();
            } else {
                for handle in handles {
                    if handle.join().is_err() {
                        worker_panicked = true;
                    }
                }
            }
        });
    }

    let results = collect_worker_results(
        &planned_rows,
        slots,
        stop.load(Ordering::Relaxed),
        worker_panicked,
    );

    emit_summary(
        &results,
        planned_rows.len(),
        output_dir,
        false,
        cli.json,
        started,
    )
}

fn parse_args(arguments: &[String]) -> Result<MergeCli> {
    let mut args = Args::new("merge", OPTIONS, arguments);
    let mut cli = MergeCli::default();
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if cli.template_path.is_none() => {
                cli.template_path = Some(path);
            }
            Arg::Positional(path) => return Err(args.extra(&path)),
            Arg::Option(name, value) => match name.as_str() {
                "-d" | "--data" => cli.data_path = Some(args.value(&name, value)?),
                "--data-format" => cli.data_format = Some(args.value(&name, value)?),
                "--sheet" => cli.sheet = Some(args.value(&name, value)?),
                "--range" => cli.range = Some(args.value(&name, value)?),
                "--output-dir" => cli.output_dir = Some(args.value(&name, value)?),
                "--filename" => cli.filename = Some(args.value(&name, value)?),
                "-f" | "--from" => cli.from = Some(args.value(&name, value)?),
                "-t" | "--to" => cli.to = Some(args.value(&name, value)?),
                "--pdf-engine" => cli.pdf_engine = Some(args.value(&name, value)?),
                "--pdf-preset" => {
                    let raw = args.value(&name, value)?;
                    cli.pdf_preset = Some(crate::native::parse_pdf_preset(&raw)?);
                }
                "--pdf-standard" => {
                    let raw = args.value(&name, value)?;
                    cli.pdf_standard = Some(crate::native::parse_pdf_standard(&raw)?);
                }
                "--template" => cli.layout_template = Some(args.value(&name, value)?),
                "--css" => cli.css.push(args.value(&name, value)?),
                "-j" | "--jobs" => {
                    let raw = args.value(&name, value)?;
                    cli.jobs = Some(crate::native::parse_jobs(&raw)?);
                }
                "-s" | "--standalone" => {
                    args.flag(&name, value)?;
                    cli.standalone = true;
                }
                "--strict" => {
                    args.flag(&name, value)?;
                    cli.strict = true;
                }
                "--keep-going" => {
                    args.flag(&name, value)?;
                    cli.keep_going = true;
                }
                "--dry-run" => {
                    args.flag(&name, value)?;
                    cli.dry_run = true;
                }
                "--sandbox" => {
                    args.flag(&name, value)?;
                    cli.sandbox = true;
                }
                "--json" => {
                    args.flag(&name, value)?;
                    cli.json = true;
                }
                _ => return Err(args.unknown(&name)),
            },
        }
    }
    Ok(cli)
}

fn read_bounded(mut reader: impl std::io::Read, limit: usize, label: &str) -> Result<Vec<u8>> {
    read_bounded_dyn(&mut reader, limit, label)
}

#[inline(never)]
fn read_bounded_dyn(reader: &mut dyn std::io::Read, limit: usize, label: &str) -> Result<Vec<u8>> {
    use std::io::Read as _;

    let cap = (limit as u64).saturating_add(1);
    let mut bytes = Vec::new();
    reader
        .take(cap)
        .read_to_end(&mut bytes)
        .map_err(|err| crate::io_err_fmt(format_args!("{label}: {err}")))?;
    if bytes.len() > limit {
        return Err(crate::app_err_fmt(format_args!(
            "weavon merge: {label} exceeds the maximum size of {limit} bytes."
        )));
    }
    Ok(bytes)
}

fn read_local_file(path: &str, limit: usize, context: &mut Context) -> Result<Vec<u8>> {
    if path == "-" {
        read_bounded(std::io::stdin().lock(), limit, "standard input")
    } else {
        context
            .host()
            .read_file_limited(path, limit)
            .map_err(|err| weavon::error::io_error(path, "withBinaryFile", &err))
    }
}

fn parse_format_spec(spec: &str) -> Result<FormatSpec> {
    if spec.is_empty() || spec.starts_with(['+', '-']) {
        return Err(Error::Format(
            weavon_data::concat3("weavon merge: invalid format specification '", spec, "'.").into(),
        ));
    }
    Ok(native_format_spec(spec).unwrap_or_else(|| FormatSpec::parse(spec)))
}

fn validate_target_format(format_name: &str, pdf_engine: &str, sandbox: bool) -> Result<()> {
    if format_name == "pdf" {
        if pdf_engine == weavon_pdf::EMBEDDED_ENGINE {
            return Ok(());
        }
        if sandbox {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon merge: external --pdf-engine={pdf_engine} is not allowed in --sandbox mode; use --pdf-engine=embedded."
            )));
        }
        weavon_pdf::resolve_pdf_plan(Some("pdf"), Some(pdf_engine))?;
        return Ok(());
    }
    if formats::writer_with_mode(format_name, CompatMode::Native).is_none() {
        return Err(crate::unknown_writer_err(format_name));
    }
    Ok(())
}

fn is_protected_input(path: &Path, protected_inputs: &[PathBuf]) -> bool {
    if protected_inputs.iter().any(|p| p == path) {
        return true;
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        let folded = path.to_string_lossy().to_lowercase();
        if protected_inputs
            .iter()
            .any(|input| input.to_string_lossy().to_lowercase() == folded)
        {
            return true;
        }
    }
    false
}

/// Checks for exact or case-folded file-vs-directory prefix conflicts (such as
/// `a` and `a/b`) and updates `seen_files` and `seen_dirs`.
fn check_path_conflicts(
    key: &str,
    rel_display: &str,
    index: usize,
    seen_files: &HashMap<String, usize>,
    seen_dirs: &HashMap<String, usize>,
    case_insensitive: bool,
) -> Result<()> {
    let suffix = if case_insensitive {
        " on case-insensitive filesystem"
    } else {
        ""
    };
    if let Some(&prev_idx) = seen_files.get(key) {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: colliding output filename '{rel_display}' for rows {} and {}{suffix}; include a unique field or {{{{@index}}}} in --filename.",
            prev_idx + 1,
            index + 1
        )));
    }
    if let Some(&prev_idx) = seen_dirs.get(key) {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: output filename '{rel_display}' for row {} conflicts with directory prefix of row {}{suffix}.",
            index + 1,
            prev_idx + 1
        )));
    }
    for (slash_pos, _) in key.match_indices('/') {
        let dir_prefix = &key[..slash_pos];
        if let Some(&prev_idx) = seen_files.get(dir_prefix) {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon merge: output filename '{rel_display}' for row {} conflicts with file path '{dir_prefix}' of row {}{suffix}.",
                index + 1,
                prev_idx + 1
            )));
        }
    }
    Ok(())
}

fn commit_path_reservation(
    key: &str,
    index: usize,
    seen_files: &mut HashMap<String, usize>,
    seen_dirs: &mut HashMap<String, usize>,
) {
    for (slash_pos, _) in key.match_indices('/') {
        let dir_prefix = &key[..slash_pos];
        seen_dirs.entry(dir_prefix.to_owned()).or_insert(index);
    }
    seen_files.insert(key.to_owned(), index);
}

fn handle_missing_placeholders(row_index: usize, missing: &[String], strict: bool) -> Result<()> {
    if missing.is_empty() {
        return Ok(());
    }
    let joined = missing.join(", ");
    if strict {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: row {}: undefined placeholder(s): {joined}.",
            row_index + 1
        )));
    }
    note(&format!(
        "[WARNING] weavon merge: row {}: undefined placeholder(s): {joined}",
        row_index + 1
    ));
    Ok(())
}

fn format_family(name: &str) -> &str {
    match name {
        "html" | "html4" | "html5" | "chunkedhtml" | "revealjs" | "s5" | "slidy" | "slideous"
        | "dzslides" => "html",
        "markdown" | "markdown_strict" | "markdown_phpextra" | "markdown_github"
        | "markdown_mmd" | "gfm" | "commonmark" | "commonmark_x" | "llm-markdown" | "mkdocs-md"
        | "hugo-md" | "starlight-md" | "myst-md" | "markua" => "markdown",
        "epub" | "epub2" | "epub3" => "epub",
        "latex" | "beamer" => "latex",
        "asciidoc" | "asciidoctor" | "asciidoc_legacy" => "asciidoc",
        "docbook" | "docbook4" | "docbook5" => "docbook",
        "jats" | "jats_archiving" | "jats_articleauthoring" | "jats_publishing" => "jats",
        other => other,
    }
}

/// Renders and validates all output paths, preventing path traversal, symlink
/// escapes, input overwrites, file-vs-directory conflicts, and filename
/// collisions across rows.
#[expect(
    clippy::too_many_arguments,
    reason = "row planning validates rows, defaults, filename template, root paths, protected inputs, and target options"
)]
fn plan_rows(
    rows: &[MergeRow],
    defaults: Option<&MergeRow>,
    compiled_filename: &CompiledTemplate,
    output_dir_display: &str,
    approved_output_root: &Path,
    protected_inputs: &[PathBuf],
    explicit_to: Option<&str>,
    pdf_engine: &str,
    sandbox: bool,
    strict: bool,
    keep_going: bool,
) -> Result<Vec<PlannedRow>> {
    let mut plans = Vec::with_capacity(rows.len());
    let mut seen_real: HashMap<String, usize> = HashMap::with_capacity(rows.len());
    let mut seen_files: HashMap<String, usize> = HashMap::with_capacity(rows.len());
    let mut seen_dirs: HashMap<String, usize> = HashMap::new();
    let mut seen_ci_files: HashMap<String, usize> = HashMap::with_capacity(rows.len());
    let mut seen_ci_dirs: HashMap<String, usize> = HashMap::new();
    let mut warned_ext_conflict = false;

    for (index, row) in rows.iter().enumerate() {
        let planned = (|| -> Result<RowPlan> {
            let (raw_rel, missing) = compiled_filename.render_tracking(
                RowContext {
                    row,
                    defaults,
                    index,
                    total: rows.len(),
                },
                MAX_FILENAME_BYTES,
            )?;
            handle_missing_placeholders(index, &missing, strict)?;
            let rel = validate_relative_filename(&raw_rel, index)?;
            let real = verify_output_confinement(approved_output_root, &rel, index)?;

            if is_protected_input(&real, protected_inputs) {
                return Err(crate::opt_err_fmt(format_args!(
                    "weavon merge: row {}: rendered filename '{rel}' would overwrite an input file.",
                    index + 1
                )));
            }
            let real_key = real.to_string_lossy().into_owned();
            if let Some(&prev_idx) = seen_real.get(&real_key) {
                return Err(crate::opt_err_fmt(format_args!(
                    "weavon merge: duplicate output filename '{rel}' for rows {} and {}; include a unique field or {{{{@index}}}} in --filename.",
                    prev_idx + 1,
                    index + 1
                )));
            }
            check_path_conflicts(&rel, &rel, index, &seen_files, &seen_dirs, false)?;

            #[cfg(any(target_os = "macos", windows))]
            let folded = {
                let folded = rel.to_lowercase();
                check_path_conflicts(&folded, &rel, index, &seen_ci_files, &seen_ci_dirs, true)?;
                folded
            };
            #[cfg(not(any(target_os = "macos", windows)))]
            let _ = (&mut seen_ci_files, &mut seen_ci_dirs);

            let target_format = match explicit_to {
                Some(fmt) => fmt.to_owned(),
                None => format_from_extension(&rel).unwrap_or("html").to_owned(),
            };
            let target_spec = parse_format_spec(&target_format)?;
            validate_target_format(&target_spec.name, pdf_engine, sandbox)?;

            // All path, collision, and target validations succeeded: commit reservations.
            commit_path_reservation(&rel, index, &mut seen_files, &mut seen_dirs);
            #[cfg(any(target_os = "macos", windows))]
            commit_path_reservation(&folded, index, &mut seen_ci_files, &mut seen_ci_dirs);
            seen_real.insert(real_key, index);

            if let Some(fmt) = explicit_to
                && !warned_ext_conflict
                && let Some(ext_fmt) = format_from_extension(&rel)
                && format_family(ext_fmt) != format_family(&target_spec.name)
            {
                warned_ext_conflict = true;
                note(&format!(
                    "[WARNING] weavon merge: --to {fmt} conflicts with filename extension of '{rel}' (expected '{ext_fmt}')."
                ));
            }

            let display_path = join_display_path(output_dir_display, &rel);
            let stem = Path::new(&rel)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("document")
                .to_owned();

            Ok(RowPlan {
                index,
                relative: rel,
                display_path,
                output_path: real,
                target_format,
                stem,
            })
        })();

        match planned {
            Ok(plan) => plans.push(PlannedRow::Ready(plan)),
            Err(err) if keep_going => plans.push(PlannedRow::Failed {
                index,
                relative: format!("row-{}", index + 1),
                display_path: join_display_path(output_dir_display, &format!("row-{}", index + 1)),
                format: explicit_to.unwrap_or("unknown").to_owned(),
                error: err.to_string(),
            }),
            Err(err) => return Err(err),
        }
    }

    Ok(plans)
}

/// Strictly validates a rendered relative filename to prevent path traversal,
/// absolute paths, drive prefixes, backslashes, NUL bytes, and control chars.
pub(super) fn validate_relative_filename(raw: &str, row_index: usize) -> Result<String> {
    if raw.is_empty() || raw.trim().is_empty() {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: row {}: rendered --filename is empty.",
            row_index + 1
        )));
    }
    if raw.bytes().any(|b| b == 0) || raw.chars().any(char::is_control) {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: row {}: rendered filename contains NUL or control characters.",
            row_index + 1
        )));
    }
    if raw.starts_with('/') || raw.starts_with('\\') || raw.contains('\\') {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: row {}: rendered filename '{raw}' must be a relative path inside --output-dir without leading '/' or '\\'.",
            row_index + 1
        )));
    }

    let mut segments = Vec::new();
    let split_segments: Vec<&str> = raw.split('/').collect();
    let last_idx = split_segments.len().saturating_sub(1);
    for (seg_idx, segment) in split_segments.into_iter().enumerate() {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon merge: row {}: rendered filename '{raw}' contains disallowed path segment '{segment}'.",
                row_index + 1
            )));
        }
        if seg_idx == 0 && segment.contains(':') {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon merge: row {}: rendered filename '{raw}' contains a drive or colon prefix.",
                row_index + 1
            )));
        }
        if seg_idx == last_idx
            && (segment.starts_with('.')
                || segment.trim().starts_with('.')
                || segment.ends_with('.'))
        {
            return Err(crate::opt_err_fmt(format_args!(
                "weavon merge: row {}: rendered filename '{raw}' has an empty stem or hidden dotfile name.",
                row_index + 1
            )));
        }
        segments.push(segment);
    }

    let normalized = segments.join("/");
    let path = Path::new(&normalized);
    if path.is_absolute()
        || !path
            .components()
            .all(|comp| matches!(comp, Component::Normal(_)))
    {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: row {}: rendered filename '{raw}' escapes --output-dir.",
            row_index + 1
        )));
    }
    Ok(normalized)
}

/// Checks every path component under `root` for symlinks or directory conflicts.
fn reject_symlink_escape(root: &Path, relative: &str, row_index: usize) -> Result<()> {
    let mut cursor = root.to_path_buf();
    let parts: Vec<&str> = relative.split('/').collect();
    for (idx, part) in parts.iter().enumerate() {
        cursor.push(part);
        let is_last = idx + 1 == parts.len();
        match std::fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(crate::opt_err_fmt(format_args!(
                        "weavon merge: row {}: output path '{relative}' traverses or targets symbolic link '{}'.",
                        row_index + 1,
                        cursor.display()
                    )));
                }
                if is_last && meta.is_dir() {
                    return Err(crate::opt_err_fmt(format_args!(
                        "weavon merge: row {}: output path '{relative}' targets an existing directory.",
                        row_index + 1
                    )));
                }
                if !is_last && !meta.is_dir() {
                    return Err(crate::opt_err_fmt(format_args!(
                        "weavon merge: row {}: output path '{relative}' has non-directory ancestor '{}'.",
                        row_index + 1,
                        cursor.display()
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => break,
        }
    }
    Ok(())
}

/// Verifies that `relative` under `approved_output_root` contains no symlinks
/// or file/directory conflicts and that both the target path and its parent
/// directory stay strictly confined inside `approved_output_root`.
fn verify_output_confinement(
    approved_output_root: &Path,
    relative: &str,
    row_index: usize,
) -> Result<PathBuf> {
    reject_symlink_escape(approved_output_root, relative, row_index)?;
    let candidate = approved_output_root.join(relative);
    let real = resolve_real_path(&candidate)
        .map_err(|err| weavon::error::io_error(relative, "canonicalize", &err))?;
    if !real.starts_with(approved_output_root)
        || real == approved_output_root
        || real
            .parent()
            .is_none_or(|parent| !parent.starts_with(approved_output_root))
    {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: row {}: rendered filename '{relative}' escapes output directory '{}'.",
            row_index + 1,
            approved_output_root.display()
        )));
    }
    Ok(real)
}

fn join_display_path(dir: &str, rel: &str) -> String {
    let trimmed = dir.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed == "." {
        rel.to_owned()
    } else {
        weavon_data::concat3(trimmed, "/", rel)
    }
}

fn render_and_write_row(
    plan: &RowPlan,
    row: &MergeRow,
    total: usize,
    shared: &RenderShared<'_>,
) -> Result<usize> {
    let (rendered_source, missing) = shared.compiled_doc.render_tracking(
        RowContext {
            row,
            defaults: shared.defaults,
            index: plan.index,
            total,
        },
        MAX_RENDERED_BYTES,
    )?;
    handle_missing_placeholders(plan.index, &missing, shared.strict)?;

    let mut ctx = make_worker_context(shared.sandbox, shared.offline, shared.cache);

    // Determine and run input reader.
    let from_raw = match shared.from {
        Some(spec) => spec.to_owned(),
        None => format_from_extension(shared.template_name)
            .unwrap_or_else(|| sniff_format(rendered_source.as_bytes()).format)
            .to_owned(),
    };
    let from_spec = parse_format_spec(&from_raw)?;
    let reader_extensions = from_spec.extensions_with_mode(CompatMode::Native)?;
    let reader = formats::reader_with_mode(&from_spec.name, CompatMode::Native)
        .ok_or_else(|| crate::unknown_reader_err(&from_spec.name))?;
    let mut reader_options = ReaderOptions::default();
    reader_options.extensions = reader_extensions;
    reader_options.native_features = true;
    if shared.sandbox {
        reader_options.extensions.disable(Extension::XInclude);
    }

    let mut doc = match reader {
        Reader::Text(text_reader) => {
            let sources = Sources(vec![Source {
                name: shared.template_name.into(),
                text: rendered_source.as_str().into(),
            }]);
            *ctx.source_map_mut() = SourceMap::from_sources(&sources);
            text_reader.read(&sources, &reader_options, &mut ctx)?
        }
        Reader::Binary(bin_reader) => {
            bin_reader.read(rendered_source.as_bytes(), &reader_options, &mut ctx)?
        }
    };

    if !shared.sandbox && reader_options.extensions.contains(Extension::XInclude) {
        let include = IncludeOptions {
            source_file: (shared.template_name != "-").then(|| shared.template_name.to_owned()),
            reader_options: reader_options.clone(),
            ..IncludeOptions::default()
        };
        expand_includes(&mut doc, &include, &mut ctx)?;
    }
    if reader_options.extensions.contains(Extension::XCrossref) {
        let crossref = CrossrefOptions {
            chapters: chapters_from_meta(&doc.meta),
            ..CrossrefOptions::default()
        };
        resolve_crossrefs(&mut doc, &crossref, &mut ctx)?;
    }

    let target_spec = parse_format_spec(&plan.target_format)?;
    if let Some(diag_out) = DiagramOutput::for_writer(&target_spec.name) {
        let diag_opts = DiagramOptions {
            output: diag_out,
            ..DiagramOptions::default()
        };
        expand_diagrams(&mut doc, &diag_opts, &mut ctx)?;
    }

    // Expose top-level row scalar fields (plus shared wrapper defaults) as
    // document metadata and template variables without clobbering explicit
    // document front matter.
    let mut row_vars = weavon_templates::Context::new();
    apply_row_metadata_and_variables(
        &mut doc,
        &mut row_vars,
        row,
        shared.defaults,
        shared.sandbox,
    );

    let bytes = write_target_document(&doc, &target_spec, &plan.stem, row_vars, shared, &mut ctx)?;

    // Defense-in-depth: re-verify parent directory and target confinement right
    // before creating missing subdirectories and writing atomically.
    let target_path =
        verify_output_confinement(shared.approved_output_root, &plan.relative, plan.index)?;
    if let Some(parent) = target_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|err| {
            weavon::error::io_error(&parent.to_string_lossy(), "createDirectory", &err)
        })?;
    }
    let target_path =
        verify_output_confinement(shared.approved_output_root, &plan.relative, plan.index)?;
    if target_path != plan.output_path {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon merge: row {}: output path '{}' changed during execution.",
            plan.index + 1,
            plan.relative
        )));
    }
    write_bytes_atomic(&target_path, &bytes)?;
    Ok(bytes.len())
}

fn make_worker_context(sandbox: bool, offline: bool, cache: &Arc<BatchCache>) -> Context {
    let mut ctx = if sandbox {
        Context::new(Box::new(PureHost::sandboxed()))
    } else {
        let network = NetworkPolicy::for_mode(CompatMode::Native, offline);
        let host = CachedHost::new(ConfiguredNativeHost::new(network), Arc::clone(cache));
        Context::new(Box::new(host))
    };
    ctx.set_compat_mode(CompatMode::Native);
    ctx.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    ctx
}

fn apply_field_metadata_and_variable(
    doc: &mut Pandoc,
    variables: &mut weavon_templates::Context,
    key: &str,
    value: &MergeValue,
    sandbox: bool,
) {
    if key.is_empty() {
        return;
    }
    if sandbox
        && SANDBOX_BLOCKED_ROW_KEYS
            .split_ascii_whitespace()
            .any(|blocked| key.eq_ignore_ascii_case(blocked))
    {
        return;
    }
    // Keep explicit YAML front-matter metadata intact if the rendered
    // document already defined this key.
    if doc.meta.get(key).is_some() {
        return;
    }
    match value {
        MergeValue::Bool(b) => {
            doc.meta.insert(key, MetaValue::MetaBool(*b));
            variables.insert(key, Val::Bool(*b));
        }
        MergeValue::String(s) | MergeValue::Number(s) if !s.is_empty() => {
            doc.meta
                .insert(key, MetaValue::MetaString(s.as_str().into()));
            variables.insert(key, Val::text(s.as_str()));
        }
        _ => {}
    }
}

fn apply_row_metadata_and_variables(
    doc: &mut Pandoc,
    variables: &mut weavon_templates::Context,
    row: &MergeRow,
    defaults: Option<&MergeRow>,
    sandbox: bool,
) {
    for (key, value) in row {
        apply_field_metadata_and_variable(doc, variables, key, value, sandbox);
    }
    if let Some(defs) = defaults {
        for (key, value) in defs {
            if !row.contains_key(key) {
                apply_field_metadata_and_variable(doc, variables, key, value, sandbox);
            }
        }
    }
}

fn write_target_document(
    doc: &Pandoc,
    target_spec: &FormatSpec,
    stem: &str,
    row_vars: weavon_templates::Context,
    shared: &RenderShared<'_>,
    ctx: &mut Context,
) -> Result<Vec<u8>> {
    let mut row_vars = row_vars;
    // The default templates write `<meta name="generator" content="pandoc
    // $pandoc-version$">`, as a conversion of the command line does.
    if row_vars.get("pandoc-version").is_none() {
        row_vars.insert("pandoc-version", Val::text(weavon::PANDOC_VERSION));
    }
    if target_spec.name == "pdf" {
        return write_pdf_document(doc, row_vars, shared, ctx);
    }

    let writer = formats::writer_with_mode(&target_spec.name, CompatMode::Native)
        .ok_or_else(|| crate::unknown_writer_err(&target_spec.name))?;
    let mut opts = WriterOptions::default();
    opts.native_features = true;
    opts.extensions = target_spec.extensions_with_mode(CompatMode::Native)?;
    opts.variables = row_vars;

    let is_html = matches!(target_spec.name.as_str(), "html" | "html5" | "html4");
    let is_epub = matches!(target_spec.name.as_str(), "epub" | "epub2" | "epub3");
    let wants_standalone = shared.standalone || shared.custom_layout_template.is_some() || is_epub;

    if let Some(custom) = shared.custom_layout_template {
        opts.template = Some(custom.clone());
    } else if wants_standalone && writer.renders_template() {
        let tpl_fmt = crate::template::default_template_format(&target_spec.name);
        if weavon_data::default_template(tpl_fmt).is_some() {
            opts.template = Some(load_cached_default_template(
                tpl_fmt,
                shared.cache,
                ctx.limits.max_nesting_depth,
            )?);
        }
    }

    if is_html
        && opts.template.is_some()
        && doc.meta.get("title").is_none()
        && doc.meta.get("pagetitle").is_none()
        && opts.variables.get("pagetitle").is_none()
    {
        opts.variables.insert("pagetitle", Val::text(stem));
    }

    if !shared.css.is_empty() {
        let list = shared.css.iter().map(|c| Val::text(c.as_str())).collect();
        opts.variables.insert("css", Val::List(list));
    }

    Ok(writer.write(doc, &opts, ctx)?.into_bytes())
}

fn write_pdf_document(
    doc: &Pandoc,
    mut row_vars: weavon_templates::Context,
    shared: &RenderShared<'_>,
    ctx: &mut Context,
) -> Result<Vec<u8>> {
    if let Some(preset) = shared.pdf_preset {
        row_vars.insert("pdf-preset", Val::text(preset));
    }
    if let Some(standard) = shared.pdf_standard {
        row_vars.insert("pdf-standard", Val::text(standard));
    }
    if !shared.css.is_empty() {
        if shared.css.len() == 1 {
            row_vars.insert("pdf-css", Val::text(shared.css[0].as_str()));
        } else {
            let mut combined = String::new();
            for css_path in shared.css {
                if let Ok(bytes) = ctx.host().read_file_limited(css_path, 1 << 20) {
                    combined.push_str(&String::from_utf8_lossy(&bytes));
                    combined.push('\n');
                }
            }
            if !combined.is_empty() {
                row_vars.insert("pdf-css", Val::text(combined));
            }
        }
    }

    if shared.pdf_engine == weavon_pdf::EMBEDDED_ENGINE {
        let mut opts = WriterOptions::default();
        opts.native_features = true;
        opts.extensions = default_extensions("latex");
        opts.variables = row_vars;
        return weavon_pdf::write_embedded_pdf_from_writer_options(doc, &opts, ctx);
    }

    let plan = weavon_pdf::resolve_pdf_plan(Some("pdf"), Some(shared.pdf_engine))?;
    let writer_name = plan.writer();
    let writer = formats::writer_with_mode(writer_name, CompatMode::Native)
        .ok_or_else(|| crate::unknown_writer_err(writer_name))?;
    let mut opts = WriterOptions::default();
    opts.native_features = true;
    opts.extensions = default_extensions(writer_name);
    opts.variables = row_vars;
    opts.template = match shared.custom_layout_template {
        Some(tpl) => Some(tpl.clone()),
        None if writer.renders_template() => Some(load_cached_default_template(
            writer_name,
            shared.cache,
            ctx.limits.max_nesting_depth,
        )?),
        None => None,
    };

    let mut variables = std::collections::BTreeMap::new();
    for (name, value) in &opts.variables.0 {
        if let Val::Simple(text) = value {
            variables.insert(name.as_str().into(), text.render(None).into());
        }
    }
    weavon_pdf::make_pdf(
        &plan,
        doc,
        &opts,
        ctx,
        &mut weavon::NativeHost,
        weavon_pdf::PdfOptions {
            engine_arguments: &[],
            variables,
            stderr: Some(&mut std::io::stderr()),
        },
        |doc, options, context| writer.write(doc, options, context),
    )
}

fn load_cached_default_template(
    format: &str,
    cache: &Arc<BatchCache>,
    max_depth: usize,
) -> Result<weavon_templates::Template> {
    let data_key = crate::info::template_name(format);
    let mut source = weavon_data::data_file(&data_key)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .ok_or_else(|| crate::data_file_err(&data_key))?;
    let cache_key = if matches!(format, "html" | "html5" | "html4") {
        source = source.replacen(
            "<meta name=\"generator\" content=\"pandoc $pandoc-version$\" />",
            &format!(
                "<meta name=\"generator\" content=\"weavon {}\" />",
                weavon::WEAVON_VERSION
            ),
            1,
        );
        weavon_data::concat2(&data_key, "#native")
    } else {
        data_key
    };
    let mut load_partial = |name: &str| -> Result<String> {
        let partial_key =
            weavon_data::concat2("templates/", name.rsplit('/').next().unwrap_or(name));
        weavon_data::data_file(&partial_key)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .ok_or_else(|| crate::data_file_err(&partial_key))
    };
    let compiled =
        cache.get_or_compile_template_source(&cache_key, &source, max_depth, &mut load_partial)?;
    Ok((*compiled).clone())
}

fn planned_error_result(planned: &PlannedRow, message: &str) -> RowResult {
    match planned {
        PlannedRow::Ready(plan) => RowResult {
            index: plan.index,
            display_path: plan.display_path.clone(),
            relative: plan.relative.clone(),
            format: plan.target_format.clone(),
            bytes: 0,
            error: Some(message.to_owned()),
        },
        PlannedRow::Failed {
            index,
            relative,
            display_path,
            format,
            error,
        } => RowResult {
            index: *index,
            display_path: display_path.clone(),
            relative: relative.clone(),
            format: format.clone(),
            bytes: 0,
            error: Some(error.clone()),
        },
    }
}

fn collect_worker_results(
    planned_rows: &[PlannedRow],
    slots: Vec<Mutex<Option<RowResult>>>,
    stopped_early: bool,
    worker_panicked: bool,
) -> Vec<RowResult> {
    let mut results = Vec::with_capacity(planned_rows.len());
    for (planned, slot) in planned_rows.iter().zip(slots) {
        match slot.into_inner() {
            Ok(Some(res)) => results.push(res),
            Err(poisoned) => {
                if let Some(res) = poisoned.into_inner() {
                    results.push(res);
                } else {
                    results.push(planned_error_result(
                        planned,
                        "worker lock poisoned before recording row result",
                    ));
                }
            }
            Ok(None) if worker_panicked || !stopped_early => {
                results.push(planned_error_result(
                    planned,
                    "worker failed to complete row",
                ));
            }
            Ok(None) => {}
        }
    }
    results
}

fn emit_summary(
    results: &[RowResult],
    total_planned: usize,
    output_dir: &str,
    dry_run: bool,
    json: bool,
    started: Instant,
) -> Result<i32> {
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let total = total_planned;
    let rendered = results.iter().filter(|r| r.error.is_none()).count();
    let error_count = results.iter().filter(|r| r.error.is_some()).count();
    let failed = if error_count == 0 && rendered < total {
        total.saturating_sub(rendered)
    } else {
        error_count
    };

    if json {
        let mut out = JsonWriter::pretty(2);
        out.object(|w| {
            w.field_usize("rendered", rendered)
                .field_usize("failed", failed)
                .field_usize("total", total)
                .field_bool("dry_run", dry_run)
                .field_str("output_dir", output_dir)
                .field_u64("elapsed_ms", elapsed_ms)
                .field("files", |w| {
                    w.array(|w| {
                        for item in results.iter().filter(|r| r.error.is_none()) {
                            w.item(|w| {
                                w.object(|w| {
                                    w.field_usize("index", item.index)
                                        .field_str("path", &item.display_path)
                                        .field_str("relative", &item.relative)
                                        .field_str("format", &item.format)
                                        .field_usize("bytes", item.bytes);
                                });
                            });
                        }
                    });
                });
            if error_count > 0 {
                w.field("errors", |w| {
                    w.array(|w| {
                        for item in results.iter().filter(|r| r.error.is_some()) {
                            w.item(|w| {
                                w.object(|w| {
                                    w.field_usize("index", item.index)
                                        .field_str("path", &item.display_path)
                                        .field_str("error", item.error.as_deref().unwrap_or(""));
                                });
                            });
                        }
                    });
                });
            }
        });
        let mut text = out.into_string();
        text.push('\n');
        write_output(None, text.as_bytes())?;
    } else if dry_run {
        let mut text = String::new();
        for item in results {
            let _ = writeln!(text, "{}", item.display_path);
        }
        write_output(None, text.as_bytes())?;
        note(&format!(
            "Dry run: planned {rendered}/{total} documents into {output_dir} in {elapsed_ms} ms"
        ));
    } else {
        for item in results {
            if let Some(err) = &item.error {
                note(&format!(
                    "row {} ({}): {}",
                    item.index + 1,
                    item.relative,
                    err.trim_end()
                ));
            }
        }
        note(&format!(
            "Merged {rendered}/{total} documents ({failed} failed) into {output_dir} in {elapsed_ms} ms"
        ));
    }

    Ok(i32::from(failed > 0 || rendered < total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_validator_rejects_traversal_and_unsafe_paths() {
        for bad in [
            "",
            "   ",
            "../escape.pdf",
            "../../etc/evil.pdf",
            "sub/../escape.pdf",
            "/etc/passwd",
            "\\windows\\evil.pdf",
            "sub\\evil.pdf",
            "C:evil.pdf",
            "a//b.pdf",
            "trailing/",
            "./foo.pdf",
            "bad\0name.pdf",
            "bad\nname.pdf",
        ] {
            assert!(
                validate_relative_filename(bad, 0).is_err(),
                "expected rejection for {bad:?}"
            );
        }
        for good in ["invoice-1.pdf", "2026/q1/inv-001.html", "report.docx"] {
            assert_eq!(
                validate_relative_filename(good, 0).ok().as_deref(),
                Some(good)
            );
        }
    }

    #[test]
    fn read_bounded_stops_at_limit_on_infinite_stream() {
        let ok = read_bounded(std::io::Cursor::new(b"hello"), 5, "test");
        assert_eq!(ok.ok().as_deref(), Some(b"hello".as_slice()));

        let err = read_bounded(std::io::repeat(b'a'), 1024, "standard input");
        assert!(err.is_err());
        if let Err(e) = err {
            assert!(e.to_string().contains("1024 bytes"), "{e}");
        }
    }

    #[test]
    fn sandbox_worker_context_reports_is_sandboxed_true() {
        let cache = BatchCache::new();
        let mut sandboxed = make_worker_context(true, false, &cache);
        assert!(sandboxed.host().is_sandboxed());

        let mut unsandboxed = make_worker_context(false, false, &cache);
        assert!(!unsandboxed.host().is_sandboxed());
    }

    #[test]
    fn conflict_checker_detects_unicode_case_and_file_dir_prefixes() {
        let check_and_commit = |key: &str,
                                display: &str,
                                idx: usize,
                                files: &mut HashMap<String, usize>,
                                dirs: &mut HashMap<String, usize>,
                                ci: bool|
         -> Result<()> {
            check_path_conflicts(key, display, idx, files, dirs, ci)?;
            commit_path_reservation(key, idx, files, dirs);
            Ok(())
        };

        // Exact file-vs-directory conflicts in both orders.
        let mut files = HashMap::new();
        let mut dirs = HashMap::new();
        assert!(check_and_commit("a", "a", 0, &mut files, &mut dirs, false).is_ok());
        assert!(check_and_commit("a/b", "a/b", 1, &mut files, &mut dirs, false).is_err());

        let mut files = HashMap::new();
        let mut dirs = HashMap::new();
        assert!(check_and_commit("x/y/z", "x/y/z", 0, &mut files, &mut dirs, false).is_ok());
        assert!(check_and_commit("x/y", "x/y", 1, &mut files, &mut dirs, false).is_err());

        // Rejected deeper prefix conflict must NOT poison intermediate directories.
        let mut files = HashMap::new();
        let mut dirs = HashMap::new();
        assert!(check_and_commit("p/q", "p/q", 0, &mut files, &mut dirs, false).is_ok());
        assert!(check_and_commit("p/q/r", "p/q/r", 1, &mut files, &mut dirs, false).is_err());
        assert!(check_and_commit("other/p", "other/p", 2, &mut files, &mut dirs, false).is_ok());

        // Pure conflict check does not mutate reservation maps when rejected.
        let mut files = HashMap::new();
        let mut dirs = HashMap::new();
        assert!(check_and_commit("k/leaf", "k/leaf", 0, &mut files, &mut dirs, false).is_ok());
        assert!(check_path_conflicts("k/leaf/sub", "k/leaf/sub", 1, &files, &dirs, false).is_err());
        assert!(!dirs.contains_key("k/leaf"));

        // Unicode case-folded collisions (`É.html` vs `é.html`) and prefix conflicts (`É` vs `é/b`).
        let mut ci_files = HashMap::new();
        let mut ci_dirs = HashMap::new();
        assert!(
            check_and_commit(
                &"É.html".to_lowercase(),
                "É.html",
                0,
                &mut ci_files,
                &mut ci_dirs,
                true
            )
            .is_ok()
        );
        assert!(
            check_and_commit(
                &"é.html".to_lowercase(),
                "é.html",
                1,
                &mut ci_files,
                &mut ci_dirs,
                true
            )
            .is_err()
        );

        let mut ci_files = HashMap::new();
        let mut ci_dirs = HashMap::new();
        assert!(
            check_and_commit(
                &"É".to_lowercase(),
                "É",
                0,
                &mut ci_files,
                &mut ci_dirs,
                true
            )
            .is_ok()
        );
        assert!(
            check_and_commit(
                &"é/doc.html".to_lowercase(),
                "é/doc.html",
                1,
                &mut ci_files,
                &mut ci_dirs,
                true
            )
            .is_err()
        );
    }

    #[test]
    fn rejected_row_under_keep_going_does_not_poison_later_valid_row() {
        let base = std::env::temp_dir().join(format!(
            "weavon-merge-keep-going-poison-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let root = std::fs::canonicalize(&base).unwrap();

        let make_row = |name: &str| {
            let mut row = MergeRow::new();
            row.insert("name".to_owned(), data::MergeValue::String(name.to_owned()));
            row
        };
        // Row 1 uses `sub/doc.pdf` with an unknown target format in `--to`? Even better:
        // Row 1 collides with Row 0 on macOS case-insensitively OR tries a directory-prefix
        // after an earlier file, or fails target validation under `--sandbox` (e.g. external engine).
        // Under sandbox with pdf_engine = "xelatex", row 1 (`report/out.pdf`) fails
        // `validate_target_format`, which MUST NOT reserve `report` or `report/out.pdf`.
        // Row 2 (`report`) is then a valid file path if `report` was NOT poisoned into `seen_dirs`!
        let rows = vec![make_row("report/out.pdf"), make_row("report")];
        let compiled =
            super::template::CompiledTemplate::compile("{{name}}", "--filename").unwrap();
        let plans = plan_rows(
            &rows,
            None,
            &compiled,
            &root.to_string_lossy(),
            &root,
            &[],
            None,
            "xelatex",
            true,
            false,
            true,
        )
        .unwrap();
        assert_eq!(plans.len(), 2);
        assert!(
            matches!(plans[0], PlannedRow::Failed { .. }),
            "row 1 should fail sandbox external PDF validation"
        );
        assert!(
            matches!(plans[1], PlannedRow::Ready(ref p) if p.relative == "report"),
            "row 2 must succeed and not be poisoned by rejected row 1"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn merge_summary_counts_planned_rows_on_worker_panic_or_poison() {
        let make_plan = |index: usize| {
            PlannedRow::Ready(RowPlan {
                index,
                relative: format!("row-{index}.html"),
                display_path: format!("out/row-{index}.html"),
                output_path: PathBuf::from(format!("out/row-{index}.html")),
                target_format: "html".to_owned(),
                stem: format!("row-{index}"),
            })
        };
        let make_ok = |index: usize| RowResult {
            index,
            display_path: format!("out/row-{index}.html"),
            relative: format!("row-{index}.html"),
            format: "html".to_owned(),
            bytes: 32,
            error: None,
        };

        // Worker panics and leaves slot 2 empty while slots 0 and 1 succeeded.
        let planned = vec![make_plan(0), make_plan(1), make_plan(2)];
        let slots = vec![
            Mutex::new(Some(make_ok(0))),
            Mutex::new(Some(make_ok(1))),
            Mutex::new(None),
        ];
        let collected = collect_worker_results(&planned, slots, false, true);
        assert_eq!(collected.len(), 3);
        assert!(collected[2].error.is_some());
        let code = emit_summary(
            &collected,
            planned.len(),
            "out",
            false,
            false,
            Instant::now(),
        )
        .unwrap();
        assert_eq!(code, 1, "worker panic must produce non-zero exit code");

        // Mutex for slot 2 is poisoned without storing a RowResult.
        let poisoned_slot: Arc<Mutex<Option<RowResult>>> = Arc::new(Mutex::new(None));
        let slot_for_thread = Arc::clone(&poisoned_slot);
        let _ = std::thread::spawn(move || {
            let _guard = slot_for_thread.lock().unwrap();
            panic!("poison slot");
        })
        .join();
        let poisoned_mutex = Arc::try_unwrap(poisoned_slot).unwrap();
        let slots_poisoned = vec![
            Mutex::new(Some(make_ok(0))),
            Mutex::new(Some(make_ok(1))),
            poisoned_mutex,
        ];
        let collected_poisoned = collect_worker_results(&planned, slots_poisoned, false, true);
        assert_eq!(collected_poisoned.len(), 3);
        assert!(collected_poisoned[2].error.is_some());
        let code_poisoned = emit_summary(
            &collected_poisoned,
            planned.len(),
            "out",
            false,
            false,
            Instant::now(),
        )
        .unwrap();
        assert_eq!(
            code_poisoned, 1,
            "poisoned slot must produce non-zero exit code"
        );

        // Even if the results slice has fewer items than planned, exit code is 1.
        let partial_ok = vec![make_ok(0), make_ok(1)];
        let code_partial =
            emit_summary(&partial_ok, 3, "out", false, false, Instant::now()).unwrap();
        assert_eq!(
            code_partial, 1,
            "incomplete result set must not return exit code 0"
        );
    }
}
