//! The conversion of many input files to an output folder with `--output-dir`.

pub(super) mod receipts;

use super::dep_hash::build_dep_hash_for_batch;
use super::links::rewrite_folder_markdown_links;
use super::*;
use crate::Result;
use crate::lists::PushAll as _;
use weavon::os_path::{decode, encode};

/// Converts each input of a batch with the settings of the command line.
/// `settings.native.output_dir` is the output folder.
///
/// # Errors
///
/// An input that does not exist, or no input, gives [`Error::Option`]. A
/// failed file does not give an error: it gives exit code 1.
pub fn run_conversion_batch(settings: Settings, inputs: Vec<String>) -> weavon::Result<i32> {
    run_conversion_batch_inner(settings, inputs, false, false, None, false).map_err(Into::into)
}

pub(super) fn run_conversion_batch_inner(
    settings: Settings,
    inputs: Vec<String>,
    clean_output: bool,
    force: bool,
    project_root: Option<PathBuf>,
    has_project_inputs: bool,
) -> Result<i32> {
    let json = settings.native.json;
    refuse_single_output_options(&settings)?;
    let started = Instant::now();
    let output_dir = settings.native.output_dir.clone().unwrap_or_default();
    let folder = decode(&output_dir);
    let approved_output_root = resolve_real_path(&folder)
        .map_err(|error| crate::io_error(&output_dir, "canonicalize", &error))?;
    let inputs = crate::convert::input_files(&settings, inputs);
    let to = settings.to.clone().unwrap_or_else(|| "html".to_owned());
    let format = crate::convert::native_format_spec(&to)
        .unwrap_or_else(|| FormatSpec::parse(&to))
        .name;
    let extension = output_extension(&format);
    let lock = BuildLock::take(&approved_output_root, &output_dir, json)?;
    recover_interrupted_build(&approved_output_root, lock.state());
    let jobs = expand_inputs(&inputs, &folder, extension, force)?;
    if has_project_inputs && let Some(root) = &project_root {
        for job in &jobs {
            ensure_project_file(root, "input-files", &job.input)?;
        }
    }
    if jobs.is_empty() {
        return Err(opt_err!(
            "weavon: the batch has no input files.\nhint: pass a file, folder, or glob, for example: weavon build ."
        ));
    }
    let outputs: Vec<String> = jobs
        .iter()
        .map(|job| output_path(&output_dir, &job.relative, extension))
        .collect_vec();
    let persistent_cache = batch_persistent_cache(&settings);
    let (planner, mut record, journal) = plan_outputs(
        &jobs,
        &outputs,
        &approved_output_root,
        &folder,
        settings.native.emit_llms_txt,
        force,
        clean_output,
    )
    .inspect_err(|_| {
        if let Some(pc) = &persistent_cache {
            for output in &outputs {
                pc.revoke_receipt(&receipts::output_key(&approved_output_root, output));
            }
        }
    })?;
    let allowed_asset_roots = batch_allowed_asset_roots(&settings, &inputs);
    let threads = worker_count(settings.native.jobs, jobs.len());
    // The workers share each file that more than one conversion reads,
    // such as a template, a CSL style or a bibliography (ADR 32).
    let cache = BatchCache::new();
    let optimizer = batch_asset_optimizer(&settings, &inputs, &approved_output_root);
    let build_dep_hash = persistent_cache
        .as_ref()
        .map(|_| build_dep_hash_for_batch(&settings));
    let receipt_settings = build_dep_hash
        .as_deref()
        .filter(|_| format != FormatId::Chunkedhtml)
        .and_then(|deps| receipts::settings_key(&settings, deps, project_root.as_deref()));
    let persistent_cache = persistent_cache.map(|mut cache| {
        if receipt_settings.is_some() {
            cache.record_parse_reads();
        }
        Arc::new(cache)
    });
    let reservations = Mutex::new(planner);
    let order = dispatch_order(jobs.len(), threads, |i| {
        std::fs::metadata(decode(&jobs.at(i).input)).map_or(0, |meta| meta.len())
    });
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let results: Vec<_> = jobs.iter().map(|_| Mutex::new(None)).collect_vec();
    let progress = crate::terminal::progress(
        &settings,
        crate::terminal::Kind::Steps,
        steps_status("Building", jobs.len(), "file"),
    );
    let worker = || {
        loop {
            if crate::termination::interrupted() || stop.load(Ordering::Relaxed) {
                return;
            }
            let slot = next.fetch_add(1, Ordering::Relaxed);
            let Some(&index) = order.get(slot) else {
                return;
            };
            let job = jobs.at(index);
            if let Some(progress) = &progress {
                progress.update(|status| {
                    status.detail.clone_from(&job.relative);
                });
            }
            let mut messages = String::new();
            let mut predicate_status = 0i32;
            let done = convert_one(
                &settings,
                job,
                &to,
                &format,
                outputs.at(index),
                &approved_output_root,
                &allowed_asset_roots,
                project_root.as_deref(),
                &reservations,
                &cache,
                optimizer.as_deref(),
                persistent_cache.as_ref(),
                build_dep_hash.as_deref(),
                &journal,
                receipt_settings.as_deref(),
                force,
                &mut messages,
                &mut predicate_status,
            );
            if done.is_err() && !settings.native.keep_going {
                stop.store(true, Ordering::Relaxed);
            }
            if let Some(progress) = &progress {
                progress.step(done.is_ok() && predicate_status == 0);
            }
            if let Ok(mut slot) = results.at(index).lock() {
                *slot = Some((messages, predicate_status, done));
            }
        }
    };
    run_workers(threads, &worker)?;
    crate::termination::check()?;
    drop(progress);
    let mut converted = 0;
    let mut failed = 0;
    let mut predicate = 0i32;
    let mut errors = Vec::new();
    let mut entries = Vec::new();
    for (job, slot) in jobs.iter().zip(results) {
        let Some((messages, job_predicate, result)) = slot.into_inner().ok().flatten() else {
            continue;
        };
        if !messages.is_empty() {
            let _ = crate::stderr::text(&messages);
        }
        predicate = predicate.max(job_predicate);
        match result {
            Ok(llms) => {
                if job_predicate == 0 {
                    converted += 1;
                    entries.push_all(llms);
                } else {
                    failed += 1;
                }
            }
            Err(error) => {
                failed += 1;
                report_file_error(json, &job.input, &error, &mut errors);
            }
        }
    }
    if settings.native.emit_llms_txt {
        write_llms_txt(&output_dir, &entries, &journal)?;
    }
    if converted > 0 {
        mark_weavon_output_dir(&approved_output_root, None);
    }
    stop_for_test("WEAVON_TEST_STOP_BEFORE_RECORD");
    journal.finish(&mut record);
    if let Some(pc) = &persistent_cache {
        pc.prune(256 << 20);
    }
    let elapsed_ms = started.elapsed().as_millis();
    if !json.enabled() {
        if let Some(summary) = optimizer.as_deref().and_then(|o| o.stats().summary_line()) {
            note(&summary);
        }
        note_summary(converted, failed, jobs.len(), "files", |counts| {
            weavon::ast::join_text!("Converted ", counts, " in ", elapsed_ms, " ms")
        });
    }
    report_cache_and_summary(
        settings.verbosity == Verbosity::Info && !json.enabled(),
        json == crate::JsonMode::Output
            || settings.native.diagnostics == Some(DiagnosticFormat::Json),
        "batch",
        (converted, jobs.len(), failed, &errors),
        elapsed_ms,
        &output_dir,
        persistent_cache.as_deref(),
    )?;
    if predicate > 0 && errors.is_empty() {
        return Ok(predicate);
    }
    Ok(i32::from(failed > 0 || converted < jobs.len()))
}

fn plan_outputs(
    jobs: &[Job],
    outputs: &[String],
    approved_output_root: &Path,
    folder: &Path,
    emit_llms_txt: bool,
    force: bool,
    clean_output: bool,
) -> Result<(OutputPlanner, OutputRecord, Journal)> {
    let mut planner = OutputPlanner::default();
    let mut protected_inputs: Vec<PathBuf> = Vec::with_capacity(jobs.len());
    for job in jobs {
        let p = decode(&job.input);
        planner.register_input(weavon_data::concat3("input '", &(job.input), "'"), &p);
        if let Ok(real) = resolve_real_path(&p) {
            protected_inputs.push(real);
        }
    }
    let mut planned_outputs: Vec<PathBuf> = Vec::with_capacity(outputs.len() + 2);
    // The paths as the user names them: a link at an output path stays a link.
    let mut named_outputs: Vec<PathBuf> = outputs
        .iter()
        .map(|out| decode(out).into_owned())
        .collect_vec();
    for (job, out) in jobs.iter().zip(&named_outputs) {
        let resolved = planner.register_output(
            weavon_data::concat3("output for '", &job.input, "'"),
            out,
            approved_output_root,
            "output",
        )?;
        planned_outputs.push(resolved);
    }
    if emit_llms_txt {
        for index_name in ["llms.txt", "llms-full.txt"] {
            let index_path = folder.join(index_name);
            let resolved = planner.register_output(
                weavon_data::concat3("generated index '", index_name, "'"),
                &index_path,
                approved_output_root,
                index_name,
            )?;
            planned_outputs.push(resolved);
            named_outputs.push(index_path);
        }
    }
    let mut record = OutputRecord::load(approved_output_root);
    record.check_planned(&named_outputs, &protected_inputs, force)?;
    record.prune(&planned_outputs, prune_rule(clean_output))?;
    if clean_output {
        clean_planned_paths(&protected_inputs, &planned_outputs)?;
    }
    let journal = record.begin(&planned_outputs)?;
    Ok((planner, record, journal))
}

fn dispatch_order(count: usize, threads: usize, size: impl Fn(usize) -> u64) -> Vec<usize> {
    let mut order: Vec<_> = (0..count).collect();
    if threads > 1 {
        let sizes = (0..count).map(size).collect_vec();
        order.sort_cold_by_key(|&i| std::cmp::Reverse(*sizes.at(i)));
    }
    order
}

fn report_file_error(json: crate::JsonMode, input: &str, error: &Error, errors: &mut Vec<String>) {
    let name = crate::display_path(input);
    let input = name.as_ref();
    if json.enabled() {
        errors.push(crate::report::failure(error, Some(input)));
    } else {
        note(&weavon_data::concat3(
            input,
            ": ",
            error.to_string().trim_end(),
        ));
    }
}

/// Refuses the options that need one output file. The workers run at the
/// same time, so each would overwrite the one report file of the others.
fn refuse_single_output_options(settings: &Settings) -> Result<()> {
    if settings.native.loss_report_file.is_some() {
        return Err(opt_err!(
            "weavon: --loss-report-file needs one output file, not --output-dir. Use --loss-report to write the report of each file to standard error."
        ));
    }
    if settings.native.depfile.is_some() {
        return Err(opt_err!(
            "weavon: --depfile needs one conversion, not --output-dir."
        ));
    }
    if settings.native.max_memory.is_some() {
        return Err(opt_err!(
            "weavon: --max-memory needs one output file, not --output-dir."
        ));
    }
    if !settings.native.outputs.is_empty() {
        return Err(opt_err!(
            "weavon: more than one -o needs output files, not --output-dir."
        ));
    }
    if settings.native.envelope {
        return Err(opt_err!(
            "weavon: --envelope needs -o or standard output, not --output-dir."
        ));
    }
    Ok(())
}

fn batch_asset_optimizer(
    settings: &Settings,
    inputs: &[String],
    approved_output_root: &Path,
) -> Option<Arc<AssetOptimizer>> {
    settings.native.optimize_assets.then(|| {
        let max_w = settings
            .native
            .max_image_width
            .unwrap_or(assets::DEFAULT_MAX_IMAGE_WIDTH);
        let read_policy = batch_asset_read_policy(settings, inputs);
        Arc::new(AssetOptimizer::new(
            approved_output_root.join("assets"),
            approved_output_root.to_path_buf(),
            read_policy,
            max_w,
        ))
    })
}

fn batch_persistent_cache(settings: &Settings) -> Option<PersistentCache> {
    if settings.sandbox || settings.native.no_cache {
        None
    } else {
        let cache_dir = settings
            .native
            .cache_dir
            .clone()
            .unwrap_or_else(|| DEFAULT_CACHE_DIR.to_owned());
        PersistentCache::open(&cache_dir)
    }
}

fn batch_input_roots(inputs: &[String]) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push_root = |path: &Path| {
        if let Ok(canonical) = std::fs::canonicalize(path)
            && !roots.contains(&canonical)
        {
            roots.push(canonical);
        }
    };
    for input in inputs {
        if input.contains(['*', '?']) {
            let (base, _) = split_glob(input);
            push_root(&decode(&base));
        } else {
            let path = decode(input);
            if path.is_dir() {
                push_root(&path);
            } else {
                let parent = path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                push_root(parent);
            }
        }
    }
    roots
}

fn batch_allowed_asset_roots(settings: &Settings, inputs: &[String]) -> Vec<PathBuf> {
    let mut roots = batch_input_roots(inputs);
    for dir in settings.named_resource_folders() {
        if !dir.is_empty()
            && let Ok(canonical) = std::fs::canonicalize(decode(dir))
            && !roots.contains(&canonical)
        {
            roots.push(canonical);
        }
    }
    roots
}

fn batch_asset_read_policy(settings: &Settings, inputs: &[String]) -> AssetReadPolicy {
    if settings.sandbox {
        return AssetReadPolicy::MediaOnly;
    }
    AssetReadPolicy::ConfinedRoots(batch_allowed_asset_roots(settings, inputs))
}

#[expect(
    clippy::too_many_arguments,
    reason = "batch worker receives settings, job paths, asset policy, caches, and the journal"
)]
fn convert_one(
    settings: &Settings,
    job: &Job,
    to: &str,
    target_format: &str,
    output: &str,
    approved_output_root: &Path,
    allowed_asset_roots: &[PathBuf],
    project_root: Option<&Path>,
    reservations: &Mutex<OutputPlanner>,
    cache: &Arc<BatchCache>,
    optimizer: Option<&AssetOptimizer>,
    persistent_cache: Option<&Arc<PersistentCache>>,
    build_dep_hash: Option<&str>,
    journal: &Journal,
    receipt_settings: Option<&str>,
    force: bool,
    messages: &mut String,
    predicate_status: &mut i32,
) -> Result<Option<LlmsEntry>> {
    let key = persistent_cache.map(|_| receipts::output_key(approved_output_root, output));
    let receipt = persistent_cache.zip(key.as_deref()).zip(receipt_settings);
    if let Some((pc, key)) = persistent_cache.zip(key.as_deref()) {
        if !force
            && let Some(settings_key) = receipt_settings
            && let Some(data) = pc.receipt(key)
            && let Some((text, warning)) = receipts::verify(
                &data,
                settings_key,
                &job.input,
                output,
                approved_output_root,
                reservations,
            )
        {
            messages.push_str(text);
            if warning && settings.fail_if_warnings {
                pc.revoke_receipt(key);
                return Err(Error::FailOnWarning.into());
            }
            return Ok(None);
        }
        pc.revoke_receipt(key);
    }
    let buffer_messages = settings.native.mode.is_native()
        && settings.native.diagnostics.is_none()
        && !settings.native.json.enabled()
        && settings.verbosity >= Verbosity::Warning;
    let log = weavon::DependencyLog::default();
    let mut files = receipt.map(|_| receipts::Files::default());
    let host = |policy| {
        let inner =
            crate::cached_host(Box::new(ScopedNativeHost::new()), Arc::clone(cache), policy);
        if buffer_messages {
            log.batch_host(inner)
        } else {
            inner
        }
    };
    let mut warning = false;
    let mut diagnostics = Vec::new();
    let mut sources = weavon::SourceMap::default();
    let mut file_settings = settings.clone();
    file_settings.input_files = None;
    file_settings.ignore_args = false;
    file_settings.output_file = Some(output.to_owned());
    file_settings.to = Some(to.to_owned());
    file_settings.native.output_dir = None;
    let mut document = None;
    let capture = settings.native.emit_llms_txt.then_some(&mut document);
    let input_path = decode(&job.input);
    let output_path = decode(output);
    let source_dir = input_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    file_settings.add_resource_path(vec![encode(source_dir.as_os_str()).into_owned()]);
    let out_dir = output_path
        .parent()
        .and_then(|p| resolve_real_path(p).ok())
        .unwrap_or_else(|| approved_output_root.to_path_buf());
    let html_output = is_html_target(target_format);
    let copy_local_assets =
        html_output && optimizer.is_none() && !settings.sandbox && !settings.embed_resources;
    let css_key = metadata_css_key(target_format)
        .or(settings.embed_resources.then_some("css"))
        .filter(|css_key| {
            !settings.sandbox
                && settings.css.is_empty()
                && !settings.metadata.iter().any(|(key, _)| key == css_key)
        });
    let read_roots: Vec<&Path> = project_root
        .into_iter()
        .chain(allowed_asset_roots.iter().map(PathBuf::as_path))
        .collect_vec();
    file_settings.native.read_roots = Some(
        read_roots
            .iter()
            .map(|root| root.to_path_buf())
            .collect_vec(),
    );
    let mut post_hook = |doc: &mut Pandoc, ctx: &mut Context| -> Result<()> {
        if let Some(key) = css_key {
            let folders = &ctx.state.resource_path;
            check_metadata_css(&mut doc.meta, key, folders, &read_roots)?;
        }
        if !settings.sandbox && !formats::is_lua_script(to) {
            let policy = crate::convert::build_read_policy(settings, &read_roots, ctx);
            ctx.replace_host(host(Some(policy)));
        }
        if html_output {
            rewrite_folder_markdown_links(doc);
        }
        if let Some(opt) = optimizer {
            if let Some(files) = &mut files {
                files.optimize_inputs(doc, ctx, &source_dir, allowed_asset_roots);
            }
            opt.optimize_document(doc, &source_dir, &out_dir, ctx)?;
            if let Some(files) = &mut files {
                files.optimized_products(doc, ctx, &out_dir);
            }
        } else if copy_local_assets {
            super::links::copy_assets(
                doc,
                &source_dir,
                &out_dir,
                approved_output_root,
                allowed_asset_roots,
                reservations,
                files.as_mut(),
            )?;
        }
        if buffer_messages {
            warning = collect_reader_warnings(ctx, messages);
            if warning && settings.fail_if_warnings {
                return Err(Error::FailOnWarning.into());
            }
        }
        Ok(())
    };
    let mut bytes = None;
    let hooks = crate::convert::RunHooks {
        predicate: settings.native.destination.map(|_| &mut *predicate_status),
        preloaded: None,
        capture,
        post_process: Some(&mut post_hook),
        output: (!matches!(target_format.parse(), Ok(weavon::FormatId::Chunkedhtml)))
            .then_some(&mut bytes),
        // Each worker has its own working directory and environment, so a
        // filter of one worker does not change the paths of another worker.
        host: Some(host(None)),
        process_exits: false,
        loss_report: None,
        diagnostics: receipt.map(|_| (&mut diagnostics, &mut sources)),
        persistent_cache: persistent_cache
            .filter(|_| {
                !force
                    && (receipt.is_none()
                        || settings.native.cache_dir.is_some()
                        || formats::format_from_extension(&job.input).and_then(FormatId::from_name)
                            != Some(FormatId::Markdown))
            })
            .cloned(),
        build_dep_hash: build_dep_hash.map(str::to_owned),
    };
    let result = crate::convert::run_with(file_settings, vec![job.input.clone()], hooks);
    let (logged, logged_warning) = log.take_messages();
    messages.insert_str(0, &logged);
    result?;
    if let Some(bytes) = bytes {
        journal.write(&output_path, Some(&input_path), &bytes)?;
        if let Some(((pc, key), settings_key)) = receipt
            && let Some(mut files) = files
        {
            files.product(&output_path, Some(weavon::shared::sha256_hex(&bytes)), None);
            diagnostics.retain(|d| {
                matches!(
                    d.severity,
                    weavon::Severity::Warning | weavon::Severity::Error
                )
            });
            warning |= logged_warning || !diagnostics.is_empty();
            let mut replay = messages.clone();
            replay.push_str(weavon::render_terminal(&diagnostics, &sources, false).as_str());
            if let Some(data) = files.encode(&log, settings_key, &replay, warning) {
                let _ = pc.put_receipt(key, &data);
            }
        }
    }
    document
        .map(|doc| llms_entry(settings, job, output, doc))
        .transpose()
}

fn collect_reader_warnings(ctx: &mut Context, messages: &mut String) -> bool {
    if ctx.diagnostics().is_empty() {
        return false;
    }
    let shown = ctx
        .diagnostics()
        .iter()
        .filter(|d| {
            matches!(
                d.severity,
                weavon::Severity::Warning | weavon::Severity::Error
            )
        })
        .cloned()
        .collect_vec();
    messages.push_str(weavon::render_terminal(&shown, ctx.source_map(), false).as_str());
    ctx.clear_diagnostics();
    !shown.is_empty()
}

/// Writes the document of the conversion again as clean Markdown for
/// `llms-full.txt`. The file is not read a second time.
fn llms_entry(
    settings: &Settings,
    job: &Job,
    output: &str,
    mut document: Pandoc,
) -> Result<LlmsEntry> {
    clean_ast_for_llm(&mut document, settings.native.base_url.as_deref());
    let writer = formats::writer_with_mode("llm-markdown", CompatMode::Native)
        .ok_or_else(|| crate::unknown_writer_err("llm-markdown"))?;
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("llm-markdown");
    options.native_features = true;
    let markdown = match writer.write(&document, &options, &mut native_context())? {
        Output::Text(text) => text.into_string(),
        Output::Binary(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
    };
    let title = match document.meta.0.get("title") {
        Some(MetaValue::MetaInlines(inlines)) => stringify(inlines).into_string(),
        Some(MetaValue::MetaString(text)) => text.to_string(),
        _ => document
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::Header(b) => {
                    let (_, _, inlines) = &**b;
                    Some(stringify(inlines).into_string())
                }
                _ => None,
            })
            .unwrap_or_else(|| file_stem(&job.relative).to_owned()),
    };
    let url = decode(output)
        .strip_prefix(decode(
            settings.native.output_dir.as_deref().unwrap_or_default(),
        ))
        .map_or_else(|_| output.to_owned(), slash_path);
    Ok(LlmsEntry {
        title,
        url,
        description: None,
        markdown,
    })
}

fn write_llms_txt(output_dir: &str, entries: &[LlmsEntry], journal: &Journal) -> Result<()> {
    let site = decode(output_dir).file_name().map_or_else(
        || "Documentation".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    let (index, full) = render_llms_txt(&site, None, entries);
    for (name, text) in [("llms.txt", index), ("llms-full.txt", full)] {
        let path = decode(output_dir).join(name);
        journal.write(&path, None, text.as_bytes())?;
    }
    Ok(())
}

pub(super) fn file_stem(relative: &str) -> &str {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

pub(super) fn slash_path(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect_vec()
        .join("/")
}

/// Returns the output path of a file: the output folder, the relative path,
/// and the extension of the output format in place of the input extension.
/// The path uses `/` on every platform, as the relative paths do.
pub(super) fn output_path(output_dir: &str, relative: &str, extension: &str) -> String {
    let stem = match relative.rsplit_once('.') {
        Some((stem, _)) if !stem.ends_with('/') && !stem.is_empty() => stem,
        _ => relative,
    };
    join(output_dir, &weavon_data::concat3(stem, ".", extension))
}

/// Returns the file extension for an output format.
pub(in crate::subcommands) fn output_extension(format: &str) -> &str {
    match FormatId::from_name(format) {
        Some(
            FormatId::Html
            | FormatId::Html4
            | FormatId::Html5
            | FormatId::Revealjs
            | FormatId::S5
            | FormatId::Slidy
            | FormatId::Slideous
            | FormatId::Dzslides
            | FormatId::Chunkedhtml,
        ) => "html",
        Some(
            FormatId::Markdown
            | FormatId::MarkdownStrict
            | FormatId::MarkdownPhpextra
            | FormatId::MarkdownGithub
            | FormatId::MarkdownMmd
            | FormatId::Gfm
            | FormatId::Commonmark
            | FormatId::CommonmarkX
            | FormatId::LlmMarkdown
            | FormatId::MkdocsMd
            | FormatId::HugoMd
            | FormatId::StarlightMd
            | FormatId::MystMd
            | FormatId::Markua,
        ) => "md",
        Some(FormatId::DocusaurusMdx) => "mdx",
        Some(FormatId::Latex | FormatId::Beamer | FormatId::Context) => "tex",
        Some(FormatId::Plain | FormatId::Ansi) => "txt",
        Some(FormatId::Epub | FormatId::Epub2 | FormatId::Epub3) => "epub",
        Some(FormatId::Typst) => "typ",
        Some(FormatId::Asciidoc | FormatId::Asciidoctor | FormatId::AsciidocLegacy) => "adoc",
        Some(FormatId::Mediawiki) => "wiki",
        Some(FormatId::Man) => "1",
        Some(FormatId::Texinfo) => "texi",
        Some(
            FormatId::Docbook
            | FormatId::Docbook4
            | FormatId::Docbook5
            | FormatId::Jats
            | FormatId::JatsArchiving
            | FormatId::JatsArticleauthoring
            | FormatId::JatsPublishing
            | FormatId::Tei,
        ) => "xml",
        _ => format,
    }
}

/// Expands the inputs to files. A folder gives its document files; a glob
/// pattern gives the files that match it.
fn expand_inputs(
    inputs: &[String],
    output_dir: &Path,
    target_extension: &str,
    force: bool,
) -> Result<Vec<Job>> {
    let skip = resolve_real_path(output_dir).ok();
    let record = skip.as_deref().map(OutputRecord::load);
    let mut jobs = Vec::new();
    // The file inputs, by job index. They keep their path below the
    // longest common folder of all file inputs.
    let mut files: Vec<(usize, String)> = Vec::new();
    for input in inputs {
        if input.contains(['*', '?']) {
            let (base, pattern) = split_glob(input);
            let mut found = Vec::new();
            walk(&decode(&base), "", skip.as_deref(), &mut found);
            let pattern = weavon::shared::nfc(&pattern);
            let pattern: Vec<&str> = pattern
                .split('/')
                .filter(|part| !part.is_empty())
                .collect_vec();
            for relative in found {
                let name = weavon::shared::nfc(&relative);
                let parts: Vec<&str> = name.split('/').collect_vec();
                if glob_match(&pattern, &parts) {
                    jobs.push(Job {
                        input: join(&base, &relative),
                        relative,
                    });
                }
            }
            continue;
        }
        let path = decode(input);
        if path.is_dir() {
            let mut found = Vec::new();
            walk(&path, "", skip.as_deref(), &mut found);
            let docs: Vec<String> = found
                .into_iter()
                .filter(|relative| has_document_extension(relative))
                .collect_vec();
            let mut source_by_stem: HashMap<String, String> = HashMap::new();
            for relative in &docs {
                if file_extension(relative)
                    .is_some_and(|ext| !is_rendered_output_extension(&ext.to_ascii_lowercase()))
                    && let Some(stem) = relative_stem_key(relative)
                {
                    source_by_stem
                        .entry(stem)
                        .or_insert_with(|| join(input, relative));
                }
            }
            let output_dir_str = encode(output_dir.as_os_str());
            for relative in docs {
                let full = join(input, &relative);
                let ext_lower = file_extension(&relative).map(str::to_ascii_lowercase);
                let is_target_ext = ext_lower
                    .as_deref()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(target_extension));
                let planned = output_path(&output_dir_str, &relative, target_extension);
                let in_place = lexical_path(&full) == lexical_path(&planned);
                // Skip prior Weavon build outputs already tracked in this output dir
                // during in-place rebuilds so they are not re-read as inputs.
                if is_target_ext
                    && in_place
                    && is_generated_weavon_output(&decode(&full), record.as_ref())
                {
                    continue;
                }
                // When a folder holds a markup source alongside rendered outputs of
                // the same stem (for example `notes.md` with `notes.html` and
                // `notes.docx`), skip those rendered siblings unless writing to
                // `output_dir` would overwrite them in place, and always report
                // each skipped file on stderr.
                if ext_lower
                    .as_deref()
                    .is_some_and(is_rendered_output_extension)
                    && let Some(source) =
                        relative_stem_key(&relative).and_then(|stem| source_by_stem.get(&stem))
                    && (force || !in_place)
                {
                    note(&say!(
                        "skipped '{}' because source '{}' writes to the same output; pass '{}' as an explicit input to convert it",
                        full,
                        source,
                        full
                    ));
                    continue;
                }
                jobs.push(Job {
                    input: full,
                    relative,
                });
            }
        } else if path.is_file() {
            files.push((jobs.len(), input.clone()));
            jobs.push(Job {
                input: input.clone(),
                relative: String::new(),
            });
        } else {
            return Err(opt_err!(
                "weavon: the input '{}' is not a file, a folder or a glob pattern that matches files.",
                display: path.display()
            ));
        }
    }
    for ((index, _), relative) in files.iter().zip(relative_paths(&files)) {
        jobs[*index].relative = relative;
    }
    let mut unique = std::collections::HashSet::new();
    jobs.retain(|job| unique.insert(lexical_path(&job.input)));
    Ok(jobs)
}

/// True when `path` is an earlier Weavon output. With a record, only a file
/// that the record lists with its current hash counts.
fn is_generated_weavon_output(path: &Path, record: Option<&OutputRecord>) -> bool {
    match record {
        Some(record) if record.found() => {
            matches!(record.state_of(path), Ok(Existing::Unchanged))
        }
        _ => is_generated_weavon_html(path),
    }
}

pub(super) fn prune_rule(clean_output: bool) -> Prune {
    if clean_output {
        Prune::NotPlanned
    } else {
        Prune::SourceGone
    }
}

fn is_generated_weavon_html(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = Vec::with_capacity(2048);
    if crate::read_at_most(&mut file, 2048, &mut head).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&head);
    text.contains("<meta name=\"generator\" content=\"weavon ") || text.contains("id=\"book-toc\"")
}

fn clean_planned_paths(input_paths: &[PathBuf], outputs: &[PathBuf]) -> Result<()> {
    let input_set: HashSet<String> = input_paths
        .iter()
        .map(|p| output_plan::path_key(p))
        .collect();
    for path in outputs {
        if input_set.contains(&output_plan::path_key(path)) {
            continue;
        }
        match std::fs::symlink_metadata(path) {
            Ok(meta) if !meta.is_dir() => {
                if let Err(error) = std::fs::remove_file(path)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(crate::io_error(
                        &path.to_string_lossy(),
                        "removeFile",
                        &error,
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Write as _};

    #[test]
    fn parallel_dispatch_starts_with_large_inputs_and_keeps_ties_stable() {
        let size = |i: usize| [1, 200, 2, 200][i];
        assert_eq!(dispatch_order(4, 1, size), [0, 1, 2, 3]);
        assert_eq!(dispatch_order(4, 2, size), [1, 3, 2, 0]);
    }

    #[test]
    fn stdout_reports_short_writes_and_a_full_disk() {
        let mut short = [0; 2];
        for result in [
            short.as_mut_slice().write_all(b"long"),
            Err(io::ErrorKind::StorageFull.into()),
        ] {
            let kind = result.as_ref().err().map(io::Error::kind);
            assert!(matches!(
                kind,
                Some(io::ErrorKind::WriteZero | io::ErrorKind::StorageFull)
            ));
            assert!(
                matches!(crate::stdout_result(result), Err(err) if matches!(*err, Error::Io(_)))
            );
        }
    }
}
