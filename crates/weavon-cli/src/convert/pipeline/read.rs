//! The reader phase of a conversion and the native steps that come before
//! the filters.

use super::*;

#[derive(Clone, PartialEq)]
pub(super) struct ReadKey {
    options: ReaderOptions,
    east_asian_line_breaks: bool,
}

pub(super) fn read_key(
    format: &FormatPlan<'_>,
    reader: &InputReader,
    options: &ReaderOptions,
    east_asian_line_breaks: bool,
) -> Option<ReadKey> {
    let from = FormatId::from_name(&format.from_spec.name);
    if format.needs_source_layout
        || format.preserves_office_shadow()
        || from == Some(FormatId::T2t)
        || matches!(reader, InputReader::Join(join) if !join.one_read)
    {
        return None;
    }
    let mut options = options.clone();
    let exp = options.extensions;
    let join_expands_charts =
        matches!(reader, InputReader::Join(_)) && exp.contains(Extension::XCharts);
    if !exp.contains(Extension::XInclude) && !join_expands_charts {
        if from != Some(FormatId::Ipynb) {
            options.output_format = None;
        }
        let builtin = reader.is_builtin() || matches!(reader, InputReader::Join(_));
        if builtin && from != Some(FormatId::Rst) {
            options.standalone = false;
        }
    }
    Some(ReadKey {
        options,
        east_asian_line_breaks,
    })
}

#[derive(Clone)]
struct KeptRead {
    key: ReadKey,
    doc: Pandoc,
    media: weavon::MediaBag,
    log: Vec<LogMessage>,
}

pub(in crate::convert) struct SharedRead {
    pub(in crate::convert) from: Option<String>,
    pub(in crate::convert) last: bool,
    pub(in crate::convert) staged: Vec<StagedMedia>,
    log_start: usize,
    replayed: Option<std::ops::Range<usize>>,
    kept: Option<KeptRead>,
    stdin: Option<Vec<u8>>,
    pub(super) warned_deprecated_reader: bool,
}

impl SharedRead {
    pub(in crate::convert) fn new(context: &Context) -> Self {
        Self {
            from: None,
            last: false,
            staged: Vec::new(),
            log_start: context.log().len(),
            replayed: None,
            kept: None,
            stdin: None,
            warned_deprecated_reader: false,
        }
    }

    pub(in crate::convert) fn single(context: &Context) -> Self {
        Self {
            last: true,
            ..Self::new(context)
        }
    }

    pub(super) fn reuse(&mut self, key: Option<&ReadKey>, context: &mut Context) -> Option<Pandoc> {
        let kept = self.kept.as_ref().filter(|kept| Some(&kept.key) == key)?;
        let kept = if self.last {
            self.kept.take()?
        } else {
            kept.clone()
        };
        let start = context.log().len();
        context.append_log(kept.log);
        self.replayed = Some(start..context.log().len());
        context.media = kept.media;
        Some(kept.doc)
    }

    pub(super) fn keep(
        &mut self,
        key: Option<ReadKey>,
        doc: &Pandoc,
        read_start: usize,
        context: &Context,
    ) {
        if let Some(key) = key
            && self.kept.is_none()
            && !self.last
        {
            self.kept = Some(KeptRead {
                key,
                doc: doc.clone(),
                media: context.media.clone(),
                log: context.log().at(read_start..).to_vec(),
            });
        }
    }

    pub(in crate::convert) fn take_log(&mut self, context: &mut Context) -> Vec<LogMessage> {
        let mut after_replay = Vec::new();
        if let Some(replayed) = self.replayed.take() {
            after_replay = context.take_log_from(replayed.end);
            context.take_log_from(replayed.start);
        }
        let mut log = context.take_log_from(self.log_start);
        log.append(&mut after_replay);
        log
    }
}

type StdinPlan<'a> = (Option<Vec<u8>>, Option<&'a mut Option<Vec<u8>>>, bool);

pub(super) fn prepare_stdin_read<'a>(
    shared: Option<&'a mut SharedRead>,
    reader: &InputReader,
    inputs: &[String],
    later_output: bool,
) -> Result<StdinPlan<'a>> {
    let buffers_join_stdin = matches!(reader, InputReader::Join(_))
        && inputs.iter().any(|input| input == "-")
        && !inputs.iter().any(|input| is_http_url(input));
    let (buffered_stdin, json_passthrough, save_stdin) = match shared {
        Some(shared) => {
            let buffered = buffers_join_stdin
                .then(|| {
                    if shared.last {
                        shared.stdin.take()
                    } else {
                        shared.stdin.clone()
                    }
                })
                .flatten();
            let passthrough = shared.last;
            let save = (buffers_join_stdin && !shared.last && shared.stdin.is_none())
                .then_some(&mut shared.stdin);
            (buffered, passthrough, save)
        }
        None => (None, true, None),
    };
    let streamed = inputs.is_empty()
        || inputs
            .iter()
            .any(|input| is_http_url(input) || (input == "-" && buffered_stdin.is_none()));
    if later_output && streamed {
        return Err(opt_err!(
            "weavon: these outputs need separate reads of the input, but standard input and a URL are read one time only. Give the input as a file."
        ));
    }
    Ok((buffered_stdin, save_stdin, json_passthrough))
}

/// What the reader phase gets besides the job and the format plan.
pub(super) struct ReadRequest<'r> {
    pub(super) reader: &'r mut InputReader,
    pub(super) reader_options: &'r ReaderOptions,
    pub(super) setup: &'r mut WriterSetup,
    pub(super) clipped_page: Option<clipper::ClippedPage>,
    pub(super) preloaded: Option<RawInput>,
    pub(super) buffered_stdin: Option<Vec<u8>>,
    pub(super) save_stdin: Option<&'r mut Option<Vec<u8>>>,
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
        active_cache,
        build_dep_hash,
        ..
    } = *job;
    let FormatPlan {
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
        buffered_stdin,
        save_stdin,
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
        let mut raw = match preloaded {
            Some(input) => vec![input],
            None => read_inputs_with_stdin(inputs, buffered_stdin, save_stdin, context)?,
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
            && let Some(converted) = try_passthrough_json(job, format, &mut raw, context)?
        {
            return Ok(ReadOutcome::Finished(converted));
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

fn try_passthrough_json(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    raw: &mut Vec<RawInput>,
    context: &mut Context,
) -> Result<Option<Converted>> {
    let max_depth = context.limits.max_nesting_depth.saturating_mul(2);
    let input_bytes = &raw[0].bytes;
    let body = input_bytes.strip_suffix(b"\n").unwrap_or(input_bytes);
    if !weavon::ast::json::is_canonical_pandoc_json(body, max_depth) {
        return Ok(None);
    }
    if job.can_stream_json {
        finalize_log_and_warnings(job.settings, context)?;
    }
    let mut bytes = match raw.drain(..).next() {
        Some(item) => item.bytes,
        None => Vec::new(),
    };
    if !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    if job.can_stream_json {
        write_output(format.output, &bytes).map_err(|e| Error::from(e).uncaught_io(format.mode))?;
        if format.mode.is_native() {
            native_steps::print_diagnostics(&job.settings.native, context, None);
        }
        if job.process_exits {
            std::mem::forget(bytes);
        }
        return Ok(Some(Converted::Streamed));
    }
    Ok(Some(Converted::Bytes(bytes)))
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
