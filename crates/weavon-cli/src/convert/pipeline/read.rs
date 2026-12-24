//! The reader phase of a conversion and the native steps that come before
//! the filters.

use super::*;

/// What the reader phase gets besides the job and the format plan.
pub(super) struct ReadRequest<'r> {
    pub(super) reader: &'r mut InputReader,
    pub(super) reader_options: &'r ReaderOptions,
    pub(super) setup: &'r mut WriterSetup,
    pub(super) clipped_page: Option<clipper::ClippedPage>,
    pub(super) preloaded: Option<RawInput>,
    pub(super) apply_east_asian: bool,
    pub(super) json_passthrough: bool,
    pub(super) envelope_facts: Option<&'r mut Option<Facts>>,
}

/// The result of the reader phase.
pub(super) enum ReadOutcome {
    /// The reader made a document.
    Document(ReadDocument),
    /// The JSON input went to the output unchanged.
    Finished(Converted),
}

/// The document that the reader phase made.
pub(super) struct ReadDocument {
    pub(super) doc: Pandoc,
    pub(super) cached: CachedSteps,
    pub(super) audit: ReadAudit,
}

/// The steps that a cached read did already.
#[derive(Default)]
pub(super) struct CachedSteps {
    expanded_include: bool,
    applied_metadata: bool,
    pub(super) include_deps: Vec<weavon::cache::DepDigest>,
}

/// What the loss analysis needs from the reader phase.
#[derive(Default)]
pub(super) struct ReadAudit {
    pub(super) office_events: Vec<weavon::audit::LossEvent>,
    pub(super) read_state: Option<(weavon::BlockHash, weavon::ast::Meta)>,
}

/// Reads the document from the clipped page, the persistent cache or the
/// inputs. Canonical Pandoc JSON can go to the output unchanged.
pub(super) fn read_document(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    request: ReadRequest<'_>,
    capture: &Option<&mut Option<Pandoc>>,
    loss: &Option<&mut LossCapture>,
    post_process: &Option<PostProcessHook<'_>>,
    context: &mut Context,
) -> Result<ReadOutcome> {
    let Job {
        settings,
        inputs,
        data_dir,
        process_exits,
        can_stream_json,
        active_cache,
        build_dep_hash,
    } = *job;
    let FormatPlan {
        output,
        standalone,
        mode,
        needs_source_layout,
        ref from_spec,
        ref to_spec,
        ..
    } = *format;
    let ReadRequest {
        reader,
        reader_options,
        setup,
        clipped_page,
        preloaded,
        apply_east_asian,
        json_passthrough,
        envelope_facts,
    } = request;
    let WriterSetup {
        writer,
        file_metadata,
        word_pages,
        ..
    } = setup;
    let mut office_events = Vec::new();
    let mut cached = CachedSteps::default();
    let doc = if let Some(page) = clipped_page {
        let facts =
            envelope_facts.map(|slot| slot.insert(Facts::of_input(&page.bytes, &page.final_url)));
        read_sandbox_named_files(settings, context)?;
        load_translations(
            reader_language(settings).as_deref(),
            Phase::Reader,
            data_dir,
            context,
        );
        let mut parsed = if page.is_html {
            clipper::clip_html_article(page, settings, reader_options, context)?
        } else {
            let raw = vec![RawInput {
                name: page.final_url,
                bytes: page.bytes,
                content_type: page.content_type,
            }];
            read_scanned(reader, job, format, raw, reader_options, facts, context)?
        };
        if apply_east_asian {
            remove_east_asian_line_breaks(&mut parsed);
        }
        parsed
    } else if let (Some(plugin), None, None) =
        (reader.plugin_for_files(inputs), &preloaded, &envelope_facts)
    {
        plugin::read_files_with_plugin(plugin, inputs, settings, context)?
    } else if let Some(pc) = active_cache.filter(|_| {
        preloaded.is_none()
            && reader.is_builtin()
            && !needs_source_layout
            && !inputs.iter().any(|p| is_http_url(p))
            && envelope_facts.is_none()
            && reader_options.password.as_bytes().is_empty()
    }) {
        read_cached_document(
            pc,
            inputs,
            &from_spec.name,
            settings,
            data_dir,
            reader,
            reader_options,
            apply_east_asian,
            file_metadata,
            build_dep_hash,
            &mut cached.expanded_include,
            &mut cached.applied_metadata,
            &mut cached.include_deps,
            context,
        )?
    } else {
        let raw = match preloaded {
            Some(input) => vec![input],
            None => read_inputs(inputs, context)?,
        };
        let mut facts = envelope_facts.map(|slot| slot.insert(Facts::new()));
        if let Some(facts) = &mut facts {
            for item in &raw {
                facts.add_input(&item.bytes, &item.name);
            }
        }
        if needs_source_layout
            && mode.is_native()
            && let [input] = raw.as_slice()
        {
            *word_pages = weavon_docx::stored_page_count(&input.bytes, context);
        }
        if loss.is_some() {
            for item in &raw {
                office_events.extend(weavon::audit::scan_office_package(
                    &item.bytes,
                    &reader.format_of(item, &from_spec.name)?,
                    reader_options,
                    context,
                )?);
            }
        }
        read_sandbox_named_files(settings, context)?;
        load_translations(
            reader_language(settings).as_deref(),
            Phase::Reader,
            data_dir,
            context,
        );
        if json_passthrough
            && can_passthrough_json(
                settings,
                &from_spec.name,
                &to_spec.name,
                reader,
                writer,
                reader_options,
                &raw,
                standalone,
                apply_east_asian,
                capture,
                loss,
                post_process,
            )
        {
            let max_depth = context.limits.max_nesting_depth.saturating_mul(2);
            let input_bytes = &raw[0].bytes;
            let body = input_bytes.strip_suffix(b"\n").unwrap_or(input_bytes);
            if weavon::ast::json::is_canonical_pandoc_json(body, max_depth) {
                if can_stream_json {
                    finalize_log_and_warnings(settings, context)?;
                }
                let mut bytes = match raw.into_iter().next() {
                    Some(item) => item.bytes,
                    None => Vec::new(),
                };
                if !bytes.ends_with(b"\n") {
                    bytes.push(b'\n');
                }
                if can_stream_json {
                    write_output(output, &bytes)
                        .map_err(|error| Error::from(error).uncaught_io(mode))?;
                    if mode.is_native() {
                        native_steps::print_diagnostics(&settings.native, context, None);
                    }
                    if process_exits {
                        std::mem::forget(bytes);
                    }
                    return Ok(ReadOutcome::Finished(Converted::Streamed));
                }
                return Ok(ReadOutcome::Finished(Converted::Bytes(bytes)));
            }
        }
        // The reader takes the input bytes, so they are freed before the writer runs.
        let mut parsed = read_scanned(reader, job, format, raw, reader_options, facts, context)?;
        if apply_east_asian {
            remove_east_asian_line_breaks(&mut parsed);
        }
        parsed
    };
    // A native DOCX to DOCX or PPTX to PPTX run of one file keeps the source
    // package when the reader saved it. The state of the document after the
    // read tells later whether the writer can replay the package.
    let read_state =
        (loss.is_some() && inputs.len() <= 1 && context.office_shadow.is_some()).then(|| {
            (
                weavon::OfficeShadow::hash_blocks(&doc.blocks),
                doc.meta.clone(),
            )
        });
    Ok(ReadOutcome::Document(ReadDocument {
        doc,
        cached,
        audit: ReadAudit {
            office_events,
            read_state,
        },
    }))
}

fn read_scanned(
    reader: &mut InputReader,
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    mut raw: Vec<RawInput>,
    options: &ReaderOptions,
    facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<Pandoc> {
    let mut doc = Pandoc::default();
    scan_reads(facts, context, &mut |context| {
        let raw = std::mem::take(&mut raw);
        doc = reader.read(&format.from_spec.name, job.settings, raw, options, context)?;
        Ok(())
    })?;
    Ok(doc)
}

pub(super) fn resolve_document(
    job: &Job<'_>,
    doc: &mut Pandoc,
    cached: &CachedSteps,
    file_metadata: &mut Option<weavon::ast::Meta>,
    reader_options: &ReaderOptions,
    facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<()> {
    let Job {
        settings, inputs, ..
    } = *job;
    let native = settings.native.mode.is_native();
    if !cached.applied_metadata {
        apply_metadata(doc, file_metadata.take().unwrap_or_default(), settings);
        add_citation_metadata(doc, settings);
        if native {
            native_steps::apply_native_metadata(doc, &settings.native);
        }
    }
    let join_expanded_includes = settings.native.join.is_some();
    if native && !cached.expanded_include && !join_expanded_includes {
        scan_reads(facts, context, &mut |context| {
            native_steps::include(doc, inputs, reader_options, settings, context)
        })?;
    }
    Ok(())
}

pub(super) fn expand_document(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    doc: &mut Pandoc,
    include_deps: &[weavon::cache::DepDigest],
    reader_options: &ReaderOptions,
    facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<()> {
    let Job {
        settings,
        inputs,
        active_cache,
        build_dep_hash,
        ..
    } = *job;
    let FormatPlan {
        mode, ref to_spec, ..
    } = *format;
    // Transclusion, diagrams, cross-references and the citation lockfile
    // run before the filters, so they come before `--citeproc` (ADR 34
    // items 9, 10 and 11).
    if mode.is_native() {
        native_steps::expand(
            doc,
            inputs,
            reader_options,
            &to_spec.name,
            settings,
            active_cache,
            build_dep_hash,
            include_deps,
            facts,
            context,
        )?;
    }
    Ok(())
}
