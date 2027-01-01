//! The phases between the read and the write. They set the writer options,
//! run the filters and the last native steps, and record the loss events.

use super::read::ReadAudit;
use super::*;

/// Gives the writer options the files that the writer setup read, and
/// the template variables.
pub(super) fn set_writer_options(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    setup: &mut WriterSetup,
    has_lua_filter: bool,
    context: &mut Context,
) -> Result<()> {
    let Job {
        settings, inputs, ..
    } = *job;
    let FormatPlan {
        mode,
        embedded_pdf,
        ref to_spec,
        ref pdf_plan,
        ..
    } = *format;
    let WriterSetup {
        writer,
        writer_options,
        template,
        syntax_definitions,
        highlight_theme,
        includes,
        ..
    } = setup;
    // A Lua filter sees the writer options, so they are ready before the filters.
    writer_options.syntax_definitions = std::mem::take(syntax_definitions);
    writer_options.highlight_theme = highlight_theme.take();
    // Pandoc ignores the template text of a format without a default
    // template; its writer takes the presence of a template as the
    // standalone flag.
    writer_options.template = template.take().map(|template| {
        if writer.renders_template() {
            template
        } else {
            Default::default()
        }
    });
    let has_native_writer_vars = mode.is_native()
        && (settings.native.docx_live_fields
            || settings.native.pdf_preset.is_some()
            || settings.native.pdf_standard.is_some()
            || settings.native.pdf_fallback.is_some()
            || settings.native.pdf_watermark.is_some()
            || settings.native.pdf_bates.is_some());
    let needs_variables = writer_options.template.is_some()
        || !settings.variables.is_empty()
        || has_lua_filter
        || embedded_pdf
        || pdf_plan.is_some()
        || matches!(writer, OutputWriter::Script(..))
        || is_binary_format(&to_spec.name)
        || (to_spec.name == FormatId::Ms && settings.pdf_engine.is_some())
        || has_native_writer_vars;
    if needs_variables {
        let native_sandbox = mode.is_native() && settings.sandbox;
        let curdir = if native_sandbox {
            weavon::Text::default()
        } else {
            context.host().working_directory().unwrap_or_default()
        };
        writer_options.variables = crate::template::variables(
            settings,
            inputs,
            includes,
            &curdir,
            context.limits.max_nesting_depth,
        )?;
        if native_sandbox && !settings.variables.iter().any(|(k, _)| k == "curdir") {
            writer_options.variables.0.remove("curdir");
        }
        if mode.is_native() {
            native_steps::apply_native_variables(&mut writer_options.variables, &settings.native);
        }
        let pdf_engine = pdf_plan.as_ref().map(|plan| plan.program()).or_else(|| {
            settings
                .pdf_engine
                .as_deref()
                .filter(|_| to_spec.name == FormatId::Ms)
        });
        if let Some(engine) = pdf_engine
            && writer_options.variables.get("pdf-engine").is_none()
        {
            writer_options
                .variables
                .insert("pdf-engine", weavon_templates::Val::text(engine));
        }
    }
    Ok(())
}

/// Runs the JSON filters, the Lua filters and `--citeproc` in the order of
/// the command line.
#[expect(
    clippy::too_many_arguments,
    reason = "the filters get the plan of the run, both option sets and the facts of the envelope"
)]
pub(super) fn run_filters(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    doc: Pandoc,
    reader_options: &mut ReaderOptions,
    writer_options: &WriterOptions,
    has_lua_filter: bool,
    facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<Pandoc> {
    let Job {
        settings, data_dir, ..
    } = *job;
    let FormatPlan {
        ref from_spec,
        ref to_spec,
        east_asian_line_breaks,
        ..
    } = *format;
    // A filter gets the reader options as the reader of Pandoc has them.
    if east_asian_line_breaks {
        reader_options
            .extensions
            .enable(Extension::EastAsianLineBreaks);
    }
    // Pandoc gives a format without default extensions (`json`, `native`,
    // `docbook`) and `gfm` (I-CLI-54) the extension `auto_identifiers` in
    // Lua-visible reader options. The filters see it; the reader has run.
    if !formats::is_lua_script(&from_spec.name)
        && (weavon::default_extensions(&from_spec.name).is_empty()
            || from_spec.name == FormatId::Gfm)
    {
        reader_options.extensions.enable(Extension::AutoIdentifiers);
    }
    let reader_options: &ReaderOptions = reader_options;
    // The writer options as a Lua filter sees them: the option defaults of
    // Pandoc for a format without default extensions and `gfm` (I-CLI-54),
    // and no number offset when the command line gives none (oracle matrix
    // `tests/data/lua-options.json`). Allocated only when a Lua filter runs.
    let lua_writer_options = has_lua_filter.then(|| {
        let mut options = writer_options.clone();
        if !formats::is_lua_script(&to_spec.name)
            && (weavon::default_extensions(&to_spec.name).is_empty()
                || to_spec.name == FormatId::Gfm)
        {
            options.extensions.enable(Extension::AutoIdentifiers);
        }
        if settings.number_offset == [0, 0, 0, 0, 0, 0] {
            options.number_offset.clear();
        }
        options
    });
    scan_filters(
        settings,
        data_dir,
        &to_spec.name,
        &from_spec.name,
        doc,
        reader_options,
        lua_writer_options.as_ref().unwrap_or(writer_options),
        facts,
        context,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "a filter gets the settings, the data folder, both formats, both option sets and the context"
)]
pub(crate) fn apply_filters(
    settings: &Settings,
    data_dir: &str,
    format: &weavon::Text,
    citeproc_from: &str,
    doc: Pandoc,
    reader_options: &ReaderOptions,
    writer_options: &WriterOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    scan_filters(
        settings,
        data_dir,
        format,
        citeproc_from,
        doc,
        reader_options,
        writer_options,
        None,
        context,
    )
}

/// Runs the filters, and adds each file that `--citeproc` reads to `facts`.
#[expect(
    clippy::too_many_arguments,
    reason = "a filter gets the arguments of `apply_filters` and the facts of the envelope"
)]
fn scan_filters(
    settings: &Settings,
    data_dir: &str,
    format: &weavon::Text,
    citeproc_from: &str,
    mut doc: Pandoc,
    reader_options: &ReaderOptions,
    writer_options: &WriterOptions,
    mut facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<Pandoc> {
    for filter in &settings.filters {
        context.report_progress(&match filter {
            Filter::Json(path) | Filter::Lua(path) => {
                ProgressEvent::new(Stage::Filter).with_message(path.as_str())
            }
            Filter::Citeproc => ProgressEvent::new(Stage::Citeproc),
        });
        doc = match filter {
            Filter::Json(path) => {
                if context.is_sandboxed()
                    && context.compat_mode().is_native()
                    && !crate::filter::is_wasm(path)
                {
                    return Err(crate::filter::sandbox_external_filter_error(path));
                }
                crate::native::run_step(settings.native.guards(path), context, |context| {
                    crate::filter::run(
                        path,
                        &doc,
                        std::slice::from_ref(format),
                        data_dir,
                        reader_options,
                        settings.native.effective_filter_api(),
                        settings.native.depfile.as_ref(),
                        context,
                    )
                })?
            }
            Filter::Lua(path) => {
                let options = crate::lua::Options {
                    reader: reader_options,
                    writer: writer_options,
                };
                crate::native::run_step(settings.native.guards(path), context, |context| {
                    crate::lua::run(path, &mut doc, format, settings, data_dir, options, context)
                })?;
                doc
            }
            Filter::Citeproc => {
                let facts = facts.as_deref_mut();
                run_citeproc(
                    &mut doc,
                    settings,
                    reader_options,
                    citeproc_from,
                    facts,
                    context,
                )?;
                doc
            }
        };
    }
    Ok(doc)
}

/// Loads the translations of the writer, shifts the headings and runs the
/// native steps that come after the filters.
pub(super) fn finish_document(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    doc: &mut Pandoc,
    stream_json: bool,
    post_process: Option<PostProcessHook<'_>>,
    context: &mut Context,
) -> Result<()> {
    let Job {
        settings, data_dir, ..
    } = *job;
    let FormatPlan {
        mode, ref to_spec, ..
    } = *format;
    if stream_json {
        context.set_translations(None);
    } else {
        let doc_lang = document_language(doc);
        if doc_lang.is_some() || !weavon::has_explicit_translations(context) {
            load_translations(doc_lang.as_deref(), Phase::Writer, data_dir, context);
        }
    }
    // Pandoc shifts the headings after the filters.
    shift_headings(doc, settings.shift_heading_level_by);
    if mode.is_native() {
        native_steps::clean(doc, &settings.native, &to_spec.name);
        if let Some(hook) = post_process {
            hook(doc, context)?;
        }
    }
    Ok(())
}

/// Adds the loss events of the document to the loss capture, unless the
/// writer replays the source package.
pub(super) fn audit_loss(
    job: &Job<'_>,
    loss: Option<&mut LossCapture>,
    doc: &Pandoc,
    writer_options: &WriterOptions,
    audit: ReadAudit,
    citeproc_enabled: bool,
    context: &mut Context,
) {
    let Job {
        settings, inputs, ..
    } = *job;
    let ReadAudit {
        mut office_events,
        read_state,
    } = audit;
    if let Some(loss) = loss {
        // When no step changed the document, the writer replays the source
        // package, so the comments, changes and drawings of the package stay.
        let replayed = writer_options.reference_doc.is_none()
            && settings.extract_media.is_none()
            && settings.slide_level.is_none()
            && settings.template.is_none()
            && !writer_options.table_of_contents
            && !writer_options.number_sections
            && read_state.is_some_and(|(hash, meta)| {
                hash == weavon::OfficeShadow::hash_blocks(&doc.blocks) && meta == doc.meta
            });
        if !replayed {
            loss.events.append(&mut office_events);
            let options = weavon::audit::AuditOptions {
                target: loss.writer.clone(),
                citations_processed: citeproc_enabled,
                media_dirs: media_dirs(&context.state.resource_path, inputs),
            };
            loss.events
                .extend(weavon::audit::analyze_document(doc, &options, context));
        }
    }
}
