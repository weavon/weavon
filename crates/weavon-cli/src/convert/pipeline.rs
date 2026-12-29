//! The pipeline of one conversion. It resolves the formats, prepares the
//! writer, reads the document, changes it and writes it.

use std::fs::File;
use std::io::{Seek as _, SeekFrom};
use weavon::AccessibleMath;
use weavon::parts::SceneContext as _;

use super::*;
use weavon::shared::IntoText;

mod read;
mod transform;

pub(super) use read::SharedRead;
use read::{LoadedDocument, ReadHooks, ReadRequest, expand_document, load_document};
pub(crate) use transform::apply_filters;
use transform::{audit_loss, finish_document, run_filters, set_writer_options};

/// The inputs and the flags of one conversion, as the caller gives them.
#[derive(Clone, Copy)]
struct Job<'a> {
    settings: &'a Settings,
    inputs: &'a [String],
    data_dir: &'a str,
    process_exits: bool,
    can_stream_json: bool,
    active_cache: Option<&'a weavon::cache::PersistentCache>,
    build_dep_hash: Option<&'a str>,
}

/// The formats and the PDF route of one conversion.
struct FormatPlan<'a> {
    output: Option<&'a str>,
    pdf_output: bool,
    standalone: bool,
    mode: weavon::CompatMode,
    embedded_pdf: bool,
    from_spec: weavon::FormatSpec,
    /// For PDF output, the intermediate writer of the engine.
    to_spec: weavon::FormatSpec,
    pdf_plan: Option<weavon_pdf::PdfPlan>,
    east_asian_line_breaks: bool,
    /// The embedded engine lays out a Word or a workbook source with its
    /// layout model.
    /// The AST cache keeps no layout model, so this conversion reads the
    /// source each time.
    needs_source_layout: bool,
}

impl FormatPlan<'_> {
    fn preserves_office_shadow(&self) -> bool {
        self.mode.is_native()
            && self.from_spec.name == self.to_spec.name
            && matches!(
                FormatId::from_name(&self.from_spec.name),
                Some(FormatId::Docx | FormatId::Pptx)
            )
    }
}

/// The reader of one conversion and the input that `resolve_formats` read
/// before the reader phase.
struct ReaderSetup {
    from: String,
    reader: InputReader,
    reader_options: ReaderOptions,
    clipped_page: Option<clipper::ClippedPage>,
    preloaded: Option<RawInput>,
}

/// The writer of one conversion and the files that `prepare_writer` read
/// for it.
struct WriterSetup {
    writer: OutputWriter,
    writer_options: WriterOptions,
    template: Option<weavon_templates::Template>,
    template_refs: crate::template::TemplateRefs,
    syntax_definitions: Vec<weavon::LoadedFile>,
    highlight_theme: Option<weavon::LoadedFile>,
    includes: Includes,
    file_metadata: Option<weavon::ast::Meta>,
    word_pages: Option<u32>,
    citeproc_enabled: bool,
}

/// The inputs that name an open descriptor of a regular file, with the read
/// position of each one.
///
/// On macOS, an open of `/dev/stdin` or `/dev/fd/N` shares the read position of
/// the descriptor. A second read of the input then starts at the end of the
/// first one, so the pipeline restores the position between two reads.
struct DescriptorInputs(Vec<(File, u64)>);

impl DescriptorInputs {
    fn new(inputs: &[String]) -> Self {
        let position = |path: &String| {
            let mut file = File::open(path).ok()?;
            let position = file.stream_position().ok()?;
            Some((file, position))
        };
        Self(
            inputs
                .iter()
                .filter(|path| *path == "/dev/stdin" || path.starts_with("/dev/fd/"))
                .filter(|path| weavon::os_path::decode(path).is_file())
                .filter_map(position)
                .collect_vec(),
        )
    }

    fn restore(&mut self) -> Result<()> {
        for (file, position) in &mut self.0 {
            file.seek(SeekFrom::Start(*position))
                .map_err(|error| io_err!("{}", display: error))?;
        }
        Ok(())
    }
}

/// Returns `true` for a pipe, a socket or a terminal. The program can read its
/// bytes one time only.
pub(super) fn is_stream(path: &str) -> bool {
    path != "/dev/null"
        && std::fs::metadata(path).is_ok_and(|meta| !meta.is_file() && !meta.is_dir())
}

fn maybe_standalone_pdf_check(
    settings: &Settings,
    inputs: &[String],
    has_envelope: bool,
    context: &mut Context,
) -> Option<Result<Converted>> {
    let standard = settings
        .native
        .mode
        .is_native()
        .then_some(settings.native.pdf_check)
        .flatten()?;
    if settings.output_file.is_some()
        || settings.to.is_some()
        || inputs.len() != 1
        || inputs[0] == "-"
        || !inputs[0].to_ascii_lowercase().ends_with(".pdf")
    {
        return None;
    }
    if has_envelope {
        return Some(Err(opt_err!(
            "weavon: --envelope needs a conversion, not the --pdf-check of a PDF file."
        )));
    }
    Some(run_standalone_pdf_check(
        &inputs[0], standard, settings, context,
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "conversion pipeline receives settings, inputs, context, capture hooks, and optional build cache"
)]
pub(super) fn convert_with_cache(
    settings: &Settings,
    inputs: &[String],
    data_dir: &str,
    context: &mut Context,
    captures: Captures<'_>,
    post_process: Option<PostProcessHook<'_>>,
    process_exits: bool,
    can_stream_json: bool,
    persistent_cache: Option<&weavon::cache::PersistentCache>,
    build_dep_hash: Option<&str>,
) -> Result<Converted> {
    let Captures {
        preloaded,
        doc: capture,
        loss,
        mut shared,
        mut envelope_facts,
        pure_scan,
    } = captures;
    let mut loss = loss;
    let mode = settings.native.mode;
    if settings.native.current_folder_only {
        context.state.data_dirs.clear();
    }
    if let Some(checked) =
        maybe_standalone_pdf_check(settings, inputs, envelope_facts.is_some(), context)
    {
        return checked;
    }
    let job = Job {
        settings,
        inputs,
        data_dir,
        process_exits,
        can_stream_json,
        active_cache: persistent_cache
            .filter(|_| !settings.sandbox && mode.is_native() && loss.is_none()),
        build_dep_hash,
    };
    context.set_accessible_math(settings.native.accessible);
    let mut descriptors = DescriptorInputs::new(inputs);
    let (format, reader_setup) = resolve_formats(&job, context, preloaded)?;
    descriptors.restore()?;
    let ReaderSetup {
        from,
        mut reader,
        mut reader_options,
        clipped_page,
        preloaded,
    } = reader_setup;
    let warned_deprecated = shared
        .as_deref()
        .is_some_and(|shared| shared.warned_deprecated_reader);
    let mut setup = prepare_writer(
        &job,
        &format,
        &mut reader_options,
        warned_deprecated,
        context,
    )?;
    if let Some(shared) = shared.as_deref_mut()
        && format.from_spec.name == FormatId::MarkdownGithub
    {
        shared.warned_deprecated_reader = true;
    }
    configure_run(settings, &format, loss.as_deref_mut(), context)?;
    let apply_east_asian = format.east_asian_line_breaks
        && !(setup
            .writer_options
            .extensions
            .contains(Extension::EastAsianLineBreaks)
            && settings.wrap == WrapOption::WrapPreserve);
    let request = ReadRequest {
        reader: &mut reader,
        reader_options: &reader_options,
        setup: &mut setup,
        clipped_page,
        preloaded,
        apply_east_asian,
        json_passthrough: settings.native.destination.is_none() && !settings.native.accessible,
        envelope_facts: envelope_facts.as_deref_mut(),
    };
    let hooks = ReadHooks {
        capture: &capture,
        loss: &loss,
        post_process: &post_process,
    };
    let is_later_output = shared
        .as_deref()
        .is_some_and(|shared| shared.from.is_some());
    let has_later_output = shared.as_deref().is_some_and(|shared| !shared.last);
    // `load_document` refuses a second read of `-`, and a pipe is the same.
    let stream_names = is_later_output.then(|| {
        inputs
            .iter()
            .map(|input| if is_stream(input) { "-" } else { input }.to_owned())
            .collect_vec()
    });
    let read_job = Job {
        inputs: stream_names.as_deref().unwrap_or(inputs),
        ..job
    };
    let (mut doc, read_blocks, include_deps, audit) = match load_document(
        &read_job,
        &format,
        from,
        shared.as_deref_mut(),
        request,
        hooks,
        context,
    )? {
        LoadedDocument::Ready {
            doc,
            read_blocks,
            include_deps,
            audit,
        } => (doc, read_blocks, include_deps, audit),
        LoadedDocument::Finished(converted) => return Ok(converted),
    };
    if let Some(slot) = pure_scan
        && doc.blocks.is_empty()
        && context
            .diagnostics()
            .iter()
            .any(|d| d.code == weavon_pdf::SCANNED_PAGE_DIAGNOSTIC_CODE)
    {
        *slot = true;
    }
    if has_later_output {
        descriptors.restore()?;
    }
    expand_document(
        &job,
        &format,
        &mut doc,
        &include_deps,
        &reader_options,
        envelope_facts.as_deref_mut().and_then(Option::as_mut),
        context,
    )?;
    tracks::select(&mut doc, &settings.native.map)?;
    let has_lua_filter = settings
        .filters
        .iter()
        .any(|filter| matches!(filter, Filter::Lua(_)));
    set_writer_options(&job, &format, &mut setup, has_lua_filter, context)?;
    let mut doc = run_filters(
        &job,
        &format,
        doc,
        &mut reader_options,
        &setup.writer_options,
        has_lua_filter,
        envelope_facts.and_then(Option::as_mut),
        context,
    )?;
    let stream_json = can_stream_json
        && matches!(setup.writer, OutputWriter::Builtin(_))
        && format.to_spec.name == FormatId::Json;
    finish_document(&job, &format, &mut doc, stream_json, post_process, context)?;
    if let Some(read_blocks) = read_blocks {
        context.span_table_mut().follow(&read_blocks, &doc.blocks);
    }
    if let Some(slot) = capture {
        *slot = Some(doc.clone());
    }
    audit_loss(
        &job,
        loss.as_deref_mut(),
        &doc,
        &setup.writer_options,
        audit,
        setup.citeproc_enabled,
        context,
    );
    let staged = shared.map(|shared| &mut shared.staged);
    let converted = write_document(
        &job,
        &format,
        doc,
        &mut setup,
        stream_json,
        loss,
        staged,
        context,
    )?;
    if settings.native.accessible && format.embedded_pdf {
        super::policy::check_pdf(&converted)?;
    }
    Ok(converted)
}

fn has_page_layout(format: &str) -> bool {
    let format = FormatId::from_name(format);
    matches!(format, Some(FormatId::Docx | FormatId::Xlsx))
}

fn reads_packs(settings: &Settings) -> bool {
    settings.native.mode.is_native() && !settings.native.current_folder_only
}

/// Resolves the input and the output formats, the reader and the PDF route.
fn resolve_formats<'a>(
    job: &Job<'a>,
    context: &mut Context,
    preloaded: Option<Vec<u8>>,
) -> Result<(FormatPlan<'a>, ReaderSetup)> {
    let Job {
        settings,
        inputs,
        data_dir,
        ..
    } = *job;
    let output = settings.output_file.as_deref().filter(|path| *path != "-");
    let pdf_output = settings.to.as_deref() == Some(FormatId::Pdf.as_str())
        || output.and_then(format_from_extension) == Some(FormatId::Pdf.as_str());
    let standalone = settings.is_standalone() || pdf_output;
    let mode = settings.native.mode;
    if mode.is_native() && settings.native.pdf_check.is_some() && !pdf_output {
        return Err(opt_err!(
            "--pdf-check requires either PDF output (-o FILE.pdf or -t pdf) or a single .pdf input file."
        ));
    }
    let default_embedded_pdf = pdf_output
        && mode.is_native()
        && settings.pdf_engine.is_none()
        && settings.to.as_deref().is_none_or(|to| to == FormatId::Pdf);
    let embedded_pdf_selected = default_embedded_pdf
        || (pdf_output
            && mode.is_native()
            && settings.pdf_engine.as_deref() == Some(weavon_pdf::EMBEDDED_ENGINE));
    if mode.is_native() && has_pdf_assembly_options(&settings.native) && !embedded_pdf_selected {
        return Err(pdf_assembly_requires_embedded_err(true));
    }
    // Native mode clips a single http(s) URL with no `-f`, and reads standard
    // input with no `-f` first to sniff the format from its bytes (ADR 34 item 6).
    let mut clipped_page = None;
    let mut preloaded = match (preloaded, inputs) {
        (None, _) => None,
        (Some(bytes), [name]) => Some(RawInput {
            name: if name == "-" {
                String::new()
            } else {
                name.clone()
            },
            bytes,
            content_type: None,
        }),
        (Some(_), _) => {
            return Err(Error::ShouldNeverHappen(cold!("Expected one input file.").into()).into());
        }
    };
    let paths = &inputs
        .iter()
        .map(|input| input_path(input, mode).into_owned())
        .collect_vec();
    let mut plugin = None;
    let mut named = settings.from.clone().or_else(|| join::run_format(settings));
    if named.is_none()
        && reads_packs(settings)
        && plugin::are_local_files(paths)
        && paths
            .iter()
            .all(|path| weavon::formats::native_extension_format(path).is_none())
    {
        plugin = plugin::plugin_for_inputs(paths, context)?;
        named = plugin.as_ref().map(|plugin| plugin.format().to_owned());
    }
    let from = match (named, &preloaded) {
        (Some(from), _) => from,
        (None, Some(input)) => {
            weavon::formats::native_input_format(&input.name, &input.bytes)?.to_owned()
        }
        (None, None)
            if mode.is_native()
                && !settings.sandbox
                && inputs.len() == 1
                && is_http_url(&inputs[0]) =>
        {
            let page = clipper::fetch_page(&inputs[0], context)?;
            let format = page.format.clone();
            clipped_page = Some(page);
            format
        }
        (None, None) if mode.is_native() && (inputs.is_empty() || inputs == ["-"]) => {
            let bytes = input::read_stdin_limited(context.limits.max_input_size)?;
            let format = weavon::formats::native_input_format("", &bytes)?.to_owned();
            preloaded = Some(RawInput {
                name: String::new(),
                bytes,
                content_type: None,
            });
            format
        }
        (None, None)
            if mode.is_native()
                && paths
                    .iter()
                    .all(|path| weavon::formats::native_extension_format(path).is_none()) =>
        {
            let limit = usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX);
            let first = paths
                .iter()
                .find(|path| *path != "-" && !is_http_url(path))
                .filter(|path| weavon::os_path::decode(path).is_file())
                .and_then(|path| {
                    if let Some(format) = read::binary_signature(path, context) {
                        return Some(Ok(format));
                    }
                    let bytes = context.host().read_regular_file(path, Some(limit)).ok()?;
                    Some(weavon::formats::native_input_format(path, &bytes))
                });
            match first {
                Some(format) => format?.to_owned(),
                None => guess_format(inputs, "markdown", context),
            }
        }
        (None, None) => guess_format(inputs, "markdown", context),
    };
    if context.state.source_url.is_none()
        && let Some(first_url) = inputs.first().filter(|p| is_http_url(p))
    {
        context.state.source_url = Some(first_url.as_str().into_text());
    }
    let to = settings
        .to
        .clone()
        .unwrap_or_else(|| guess_output_format(output, &mut *context));
    let mut from_spec = input::format_spec_with_mode(&from, mode)?;
    if plugin.is_none() && reads_packs(settings) && settings.from.is_some() {
        plugin = plugin::plugin_for_format(&from, &from_spec, context)?;
    }
    // Pandoc loads a custom reader script before it checks the extensions.
    // The script gets the options of each read when it reads.
    let (reader, reader_extensions) = match plugin {
        Some(plugin) => {
            from_spec = weavon::FormatSpec {
                name: plugin.format().into_text(),
                changes: Vec::new(),
            };
            (InputReader::Plugin(plugin), weavon::Extensions::empty())
        }
        None => InputReader::select(&from_spec, settings, data_dir, context)?,
    };
    let mut reader_options = reader_options(settings, reader_extensions, standalone);
    // The program applies `east_asian_line_breaks` after the reader; the
    // readers of Pandoc do not look at it.
    let east_asian_line_breaks = reader_options
        .extensions
        .contains(Extension::EastAsianLineBreaks);
    reader_options
        .extensions
        .disable(Extension::EastAsianLineBreaks);
    let to_spec = input::format_spec_with_mode(&to, mode)?;
    // The embedded engine writes the PDF from the document tree in this
    // process, so it needs no program and works in the sandbox. In native
    // mode, PDF output defaults to `embedded` when no `--pdf-engine` and no
    // intermediate `-t` format are requested; compat mode keeps `pdflatex`.
    let embedded_pdf = embedded_pdf_selected;
    let (to_spec, pdf_plan) = if embedded_pdf {
        if let Some(writer) = settings.to.as_deref().filter(|to| *to != FormatId::Pdf) {
            let base = format_spec(writer)?.name;
            return Err(app_err!(
                "pdf-engine {} is not compatible with output format {}",
                weavon_pdf::EMBEDDED_ENGINE,
                base
            ));
        }
        (format_spec("latex")?, None)
    } else if pdf_output {
        if mode.is_native() && has_pdf_assembly_options(&settings.native) {
            return Err(pdf_assembly_requires_embedded_err(false));
        }
        let plan =
            weavon_pdf::resolve_pdf_plan(settings.to.as_deref(), settings.pdf_engine.as_deref())?;
        (format_spec(plan.writer())?, Some(plan))
    } else {
        (to_spec, None)
    };
    reader_options.output_format = Some(to_spec.name.clone());
    let needs_source_layout = embedded_pdf && has_page_layout(&from_spec.name);
    let format = FormatPlan {
        output,
        pdf_output,
        standalone,
        mode,
        embedded_pdf,
        from_spec,
        to_spec,
        pdf_plan,
        east_asian_line_breaks,
        needs_source_layout,
    };
    let reader_setup = ReaderSetup {
        from,
        reader: join::wrap_for_join(reader, settings, &format.from_spec, data_dir),
        reader_options,
        clipped_page,
        preloaded,
    };
    Ok((format, reader_setup))
}

/// Selects the writer and reads the template, the theme, the include files,
/// the abbreviations and the metadata files.
fn prepare_writer(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    reader_options: &mut ReaderOptions,
    warned_deprecated_reader: bool,
    context: &mut Context,
) -> Result<WriterSetup> {
    let Job {
        settings, data_dir, ..
    } = *job;
    let FormatPlan {
        pdf_output,
        standalone,
        mode,
        ref from_spec,
        ref to_spec,
        ..
    } = *format;
    // Pandoc calls the `Template` function of a custom writer after it
    // loads the script, before the extension check; it compiles the text
    // only when it uses it.
    let mut script_template = None;
    let citeproc_enabled = settings.filters.contains(&Filter::Citeproc);
    let (writer, writer_extensions) = if formats::is_lua_script(&to_spec.name) {
        let defaults = (ReaderOptions::default(), WriterOptions::default());
        let script_options = crate::lua::Options {
            reader: &defaults.0,
            writer: &defaults.1,
        };
        let mut script =
            crate::lua::load_custom(&to_spec.name, settings, data_dir, script_options, context)?;
        let kind = script.writer_kind()?;
        if settings.native.envelope && matches!(kind, ScriptKind::Binary) {
            return Err(opt_err!(
                "weavon: --envelope needs text output, and {} output is not text.",
                to_spec.name
            ));
        }
        script_template = script.template(context)?;
        let (mut names, known) = script.extensions(to_spec)?;
        if citeproc_enabled {
            names.retain(|name| name != "citations");
        }
        (OutputWriter::Script(script, kind, names), known)
    } else {
        let writer = formats::writer_with_mode(&to_spec.name, mode)
            .ok_or(Error::UnknownWriter(to_spec.name.clone()))?;
        let replacement = match FormatId::from_name(to_spec.name.as_str()) {
            Some(FormatId::Asciidoctor) => Some(cold!("use asciidoc instead")),
            Some(FormatId::MarkdownGithub) => Some("Use gfm instead."),
            _ => None,
        };
        if let Some(message) = replacement {
            context.report(LogMessage::Deprecated(
                to_spec.name.clone(),
                message.into_text(),
            ));
        }
        (
            OutputWriter::Builtin(writer),
            to_spec.extensions_with_mode(mode)?,
        )
    };
    let mut writer_extensions = writer_extensions;
    // Pandoc disables citations for the writer even with an explicit +citations.
    if citeproc_enabled {
        writer_extensions.disable(Extension::Citations);
    }
    let mut writer_options = writer_options(settings, writer_extensions);
    if settings.output_file.is_none()
        && !pdf_output
        && is_binary_format(&to_spec.name)
        && std::io::stdout().is_terminal()
    {
        return Err(terminal_output_error(&to_spec.name));
    }
    writer_options.epub_metadata = settings
        .epub_metadata
        .as_deref()
        .map(|path| read_epub_metadata(path, context).map(Into::into))
        .transpose()?;
    let files = TemplateFiles::new(settings, data_dir);
    let compiled_template = match (&settings.template, &writer) {
        (Some(name), _) => Some(find_template(name, &to_spec.name, &files, context)?),
        // A custom writer gives its template in the global `Template`.
        (None, OutputWriter::Script(..)) if standalone => {
            let Some(text) = script_template else {
                return Err(Error::NoTemplate(to_spec.name.clone()).into());
            };
            let text = TemplateText {
                path: to_spec.name.to_string(),
                text,
                // Pandoc looks for a partial of this text in the data folders only.
                is_file: false,
            };
            Some(crate::template::compile_with_refs(&text, &files, context)?)
        }
        (None, _) if standalone => {
            let mut text = crate::template::default_template(&to_spec.name, &files, context)?;
            if mode.is_native()
                && !text.is_file
                && matches!(
                    FormatId::from_name(to_spec.name.as_str()),
                    Some(FormatId::Html | FormatId::Html5 | FormatId::Html4)
                )
            {
                text.text = text.text.replacen(
                    "<meta name=\"generator\" content=\"pandoc $pandoc-version$\" />",
                    &weavon_data::concat3(
                        "<meta name=\"generator\" content=\"weavon ",
                        weavon::WEAVON_VERSION,
                        "\" />",
                    ),
                    1,
                );
            }
            Some(crate::template::compile_with_refs(&text, &files, context)?)
        }
        (None, _) => None,
    };
    let (template, template_refs) = match compiled_template {
        Some((template, refs)) => (Some(template), refs),
        None => (None, crate::template::TemplateRefs::default()),
    };
    let syntax_definitions = read_syntax_definitions(settings, context)?;
    // Pandoc reads the template, then the theme file, then the include files.
    let style = settings.syntax_highlighting.as_str();
    let highlight_theme = if !weavon::ast::is_name!(style, "none" | "default" | "idiomatic") {
        load_highlight_theme(style, |path| {
            context
                .host()
                .read_file_limited(path, weavon_highlight::MAX_THEME_BYTES)
        })?
    } else {
        None
    };
    if standalone
        && !writer.renders_template()
        && weavon_data::default_template(&to_spec.name).is_some()
    {
        return Err(subsystem::missing(Subsystem::Templates).into());
    }
    // Pandoc reads the before-body files, then the after-body files, then the header files.
    let mut includes = Includes::default();
    for (paths, texts) in [
        (&settings.include_before_body, &mut includes.before),
        (&settings.include_after_body, &mut includes.after),
        (&settings.include_in_header, &mut includes.header),
    ] {
        for path in paths {
            let bytes = read_include(path, settings, context)?;
            check_utf8(path, &bytes)?;
            // Pandoc cleans an include file as a template.
            texts.push(String::from_utf8_lossy(&clean_template(bytes)).into_owned());
        }
    }
    if !warned_deprecated_reader {
        input::warn_deprecated_reader(&from_spec.name, &to_spec.name, context);
    }
    reader_options.abbreviations = abbreviations(settings, data_dir, context)?;
    let file_metadata = Some(if settings.metadata_files.is_empty() {
        weavon::ast::Meta::default()
    } else {
        read_metadata_files(
            settings,
            data_dir,
            &metadata_options(reader_options, &from_spec.name),
            context,
        )?
    });
    Ok(WriterSetup {
        writer,
        writer_options,
        template,
        template_refs,
        syntax_definitions,
        highlight_theme,
        includes,
        file_metadata,
        word_pages: None,
        citeproc_enabled,
    })
}

/// Sets the state of the context that the reader needs, and the names of
/// the formats in the loss capture.
fn configure_run(
    settings: &Settings,
    format: &FormatPlan<'_>,
    loss: Option<&mut LossCapture>,
    context: &mut Context,
) -> Result<()> {
    let FormatPlan {
        pdf_output,
        mode,
        embedded_pdf,
        needs_source_layout,
        ref from_spec,
        ref to_spec,
        ..
    } = *format;
    if pdf_output && settings.output_file.is_none() && std::io::stdout().is_terminal() {
        return Err(terminal_output_error("pdf"));
    }
    context.set_preserve_office_shadow(format.preserves_office_shadow());
    context.set_office_shadow(None);
    context.set_scene(None);
    context.set_capture_scene(needs_source_layout);
    if mode.is_native()
        && let Some(fallback) = &settings.native.pdf_fallback
    {
        context.set_trusted_pdf_fallback(Some(fallback.as_str().into_text()));
    }
    if let Some(loss) = loss {
        // The readers record the source span of each node, so that each
        // loss event has the exact range of its node.
        context.set_track_source_spans(true);
        loss.source = from_spec.name.to_string();
        loss.target = if pdf_output {
            "pdf".to_owned()
        } else {
            to_spec.name.to_string()
        };
        // For PDF output, `to_spec` is the intermediate writer of the engine.
        loss.writer = if embedded_pdf {
            "embedded".to_owned()
        } else {
            to_spec.name.to_string()
        };
    }
    Ok(())
}

fn is_epub(format: &str) -> bool {
    let format = FormatId::from_name(format);
    matches!(
        format,
        Some(FormatId::Epub | FormatId::Epub2 | FormatId::Epub3)
    )
}

/// Reads the cover image as Pandoc does, by its name as it is: not in the
/// resource path, and with no URI. The writer finds a file in more places.
fn check_epub_cover(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<()> {
    let variable = match options.variables.get("epub-cover-image") {
        Some(weavon_templates::Val::Simple(text)) => Some(text.render(None)),
        _ => None,
    };
    let metadata = || {
        let value = doc.meta.get("cover-image")?;
        Some(weavon::shared::stringify_meta(value).into_string())
    };
    if let Some(path) = variable.or_else(|| metadata().filter(|path| !path.is_empty())) {
        context
            .host()
            .read_file(&path)
            .map_err(|error| io_error(&path, "openBinaryFile", &error))?;
    }
    Ok(())
}

/// Extracts the media, then writes the document as PDF, as streamed JSON
/// or as the bytes of the writer.
#[expect(
    clippy::too_many_arguments,
    reason = "the writer phase takes the plans, the document, the loss capture and the staged media"
)]
fn write_document(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    mut doc: Pandoc,
    setup: &mut WriterSetup,
    stream_json: bool,
    loss: Option<&mut LossCapture>,
    mut staged: Option<&mut Vec<StagedMedia>>,
    context: &mut Context,
) -> Result<Converted> {
    let Job {
        settings,
        process_exits,
        ..
    } = *job;
    let FormatPlan {
        output,
        standalone,
        mode,
        embedded_pdf,
        ref to_spec,
        ref pdf_plan,
        ..
    } = *format;
    let WriterSetup {
        writer,
        writer_options,
        template_refs,
        ..
    } = setup;
    if settings.native.accessible {
        super::policy::math(
            &mut doc,
            context,
            is_html_format(&to_spec.name) && !format.pdf_output,
            embedded_pdf,
        )?;
    }
    let latex_media_output = mode.is_native()
        && matches!(
            FormatId::from_name(to_spec.name.as_str()),
            Some(FormatId::Latex | FormatId::Beamer)
        );
    if let Some(dir) = &settings.extract_media {
        extract_media(dir, &mut doc, settings, staged.as_deref_mut(), context)?;
        if latex_media_output && staged.is_none() {
            native_steps::alias_extracted_latex_svgs(dir, context);
        }
    }
    // Pandoc reports `NoLangSpecified` and `NoTitleElement` after the
    // messages of the writer and before `LoadedResource` of
    // `--embed-resources`. The checks run now because the template needs
    // `pagetitle`, so their messages wait until the writer is done.
    context.hold_messages();
    if is_html_format(&to_spec.name) && writer_options.template.is_some() {
        if template_refs.lang {
            crate::template::warn_missing_lang(&writer_options.variables, &doc, context);
        }
        if template_refs.pagetitle {
            crate::template::page_title_fallback(&mut writer_options.variables, &doc, context);
        }
    }
    let mut template_messages = context.release_messages();
    let mut report_template_messages = |context: &mut Context| {
        for message in template_messages.drain(..) {
            context.report(message);
        }
    };
    if embedded_pdf || pdf_plan.is_some() {
        context.report_progress(&ProgressEvent::new(Stage::Layout));
    } else {
        context.report_progress(&ProgressEvent::new(Stage::Write));
    }
    resources::drop_unused_syntax_definitions(&doc, writer, embedded_pdf, writer_options);
    if embedded_pdf {
        apply_embedded_pdf_css(settings, writer_options, context)?;
        let converted = write_embedded_pdf_output(
            &doc,
            writer_options,
            settings,
            setup.word_pages,
            &mut template_messages,
            context,
        );
        if let Some(loss) = loss {
            loss.doc = Some(doc);
        }
        return converted;
    }
    if let Some(plan) = pdf_plan {
        return write_external_pdf_output(
            plan,
            &doc,
            writer,
            writer_options,
            settings,
            &mut template_messages,
            context,
        );
    }
    // Stream built-in `-t json` directly into a 64 KiB BufWriter so peak RSS
    // does not double while the Pandoc AST is still live.
    if stream_json {
        finalize_log_and_warnings(settings, context)?;
        stream_json_output(mode, &doc, output, standalone, settings.eol)?;
        if mode.is_native() {
            native_steps::print_diagnostics(&settings.native, context, None);
        }
        if process_exits {
            std::mem::forget(doc);
        }
        return Ok(Converted::Streamed);
    }
    if process_exits && writer.lays_out_what_it_drops() {
        weavon_layout::keep_dropped_documents(KEPT_LAYOUT_BYTES);
    }
    let mut before_latex_media: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    if latex_media_output {
        for (k, _) in context.media.iter() {
            before_latex_media.insert(k.to_string());
        }
    }
    if mode.is_compat() && !settings.sandbox && is_epub(&to_spec.name) {
        check_epub_cover(&doc, writer_options, context)?;
    }
    let written = writer.write(&doc, writer_options, context);
    report_template_messages(context);
    let written = written?;
    let bytes = match written {
        Output::Text(text) => {
            if latex_media_output {
                native_steps::write_latex_media_pngs(
                    &before_latex_media,
                    settings,
                    output,
                    staged,
                    context,
                )?;
            }
            let mut text = text.into_string();
            if settings.embed_resources && supports_embed_resources(&to_spec.name) {
                text = weavon_embed::embed_resources(&text, context)?;
            }
            let empty_bibliography = text.is_empty()
                && matches!(
                    FormatId::from_name(to_spec.name.as_str()),
                    Some(FormatId::Bibtex | FormatId::Biblatex)
                );
            let wants_nl = !standalone || to_spec.name == FormatId::Xml;
            if wants_nl && !empty_bibliography && !text.ends_with('\n') {
                text.push('\n');
            }
            if settings.eol.is_crlf() {
                text = text.replace('\n', "\r\n");
            }
            text.into_bytes()
        }
        Output::Binary(bytes) => bytes,
    };
    if process_exits {
        std::mem::forget(doc);
    }
    if mode.is_native()
        && to_spec.name == FormatId::Ansi
        && matches!(writer, OutputWriter::Builtin(_))
    {
        return Ok(Converted::Ansi(bytes));
    }
    if to_spec.name == FormatId::Chunkedhtml {
        return Ok(Converted::ChunkedHtml(bytes));
    }
    Ok(Converted::Bytes(bytes))
}
