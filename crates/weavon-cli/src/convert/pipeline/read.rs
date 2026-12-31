//! The reader phase of a conversion and the native steps that come before
//! the filters.

use std::fs::File;
use std::io::{Seek as _, SeekFrom};

use super::*;

/// The inputs that name an open descriptor of a regular file, with the read
/// position of each one.
///
/// On macOS, an open of `/dev/stdin` or `/dev/fd/N` shares the read position of
/// the descriptor. A second read of the input then starts at the end of the
/// first one, so the pipeline restores the position between two reads.
pub(super) struct DescriptorInputs(Vec<(File, u64)>);

impl DescriptorInputs {
    pub(super) fn new(inputs: &[String]) -> Self {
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

    pub(super) fn restore(&mut self) -> Result<()> {
        for (file, position) in &mut self.0 {
            file.seek(SeekFrom::Start(*position))
                .map_err(|error| io_err!("{}", display: error))?;
        }
        Ok(())
    }
}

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
    if format.needs_source_layout || format.preserves_office_shadow() || from == Some(FormatId::T2t)
    {
        return None;
    }
    let mut options = options.clone();
    if !options.extensions.contains(Extension::XInclude) {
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
enum KeptDoc {
    Document {
        doc: Pandoc,
        media: weavon::MediaBag,
        reader_translations: Option<std::collections::BTreeMap<weavon::Text, weavon::Text>>,
    },
    Joined(join::JoinedRead),
}

#[derive(Clone)]
struct KeptRead {
    key: ReadKey,
    content: KeptDoc,
    log: Vec<LogMessage>,
}

pub(super) enum ReusedRead {
    Document(
        Pandoc,
        Option<std::collections::BTreeMap<weavon::Text, weavon::Text>>,
    ),
    Joined(join::JoinedRead),
}

pub(in crate::convert) struct SharedRead {
    pub(in crate::convert) from: Option<String>,
    pub(in crate::convert) last: bool,
    pub(in crate::convert) staged: Vec<StagedMedia>,
    log_start: usize,
    replayed: Option<std::ops::Range<usize>>,
    kept: Option<KeptRead>,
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
            warned_deprecated_reader: false,
        }
    }

    pub(in crate::convert) fn single(context: &Context) -> Self {
        Self {
            last: true,
            ..Self::new(context)
        }
    }

    pub(super) fn reuse(
        &mut self,
        key: Option<&ReadKey>,
        context: &mut Context,
    ) -> Option<ReusedRead> {
        let kept = self.kept.as_ref().filter(|kept| Some(&kept.key) == key)?;
        let kept = if self.last {
            self.kept.take()?
        } else {
            kept.clone()
        };
        let start = context.log().len();
        context.append_log(kept.log);
        self.replayed = Some(start..context.log().len());
        match kept.content {
            KeptDoc::Document {
                doc,
                media,
                reader_translations,
            } => {
                context.media = media;
                Some(ReusedRead::Document(doc, reader_translations))
            }
            KeptDoc::Joined(joined) => Some(ReusedRead::Joined(joined)),
        }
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
            let reader_translations = weavon::has_explicit_translations(context)
                .then(|| context.state.translations.clone())
                .flatten();
            self.kept = Some(KeptRead {
                key,
                content: KeptDoc::Document {
                    doc: doc.clone(),
                    media: context.media.clone(),
                    reader_translations,
                },
                log: context.log().at(read_start..).to_vec(),
            });
        }
    }

    pub(super) fn keep_joined(
        &mut self,
        key: Option<ReadKey>,
        joined: &join::JoinedRead,
        read_start: usize,
        context: &Context,
    ) {
        if let Some(key) = key
            && joined.is_reusable()
            && self.kept.is_none()
            && !self.last
        {
            self.kept = Some(KeptRead {
                key,
                content: KeptDoc::Joined(joined.clone()),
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
    /// A joined build read its parts before per-output chart expansion.
    Joined(join::JoinedRead, ReadAudit),
    /// The JSON input went to the output unchanged.
    Finished(Converted),
}

/// The document that the reader phase made.
pub(super) struct ReadDocument {
    pub(super) doc: Pandoc,
    pub(super) cached: CachedSteps,
    pub(super) reusable: bool,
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
    pub(super) sources: Vec<(String, String, Vec<u8>)>,
    pub(super) reader_flags: (weavon::TrackChanges, bool, bool),
}

pub(super) enum LoadedDocument {
    Ready {
        doc: Pandoc,
        read_blocks: Option<Vec<Block>>,
        include_deps: Vec<weavon::cache::DepDigest>,
        audit: ReadAudit,
    },
    Finished(Converted),
}

pub(super) struct ReadHooks<'a, 'b, 'c> {
    pub(super) capture: &'a Option<&'b mut Option<Pandoc>>,
    pub(super) loss: &'a Option<&'b mut LossCapture>,
    pub(super) post_process: &'a Option<PostProcessHook<'c>>,
}

/// Reuses a shared read or reads, resolves, and caches the document for one
/// output target.
pub(super) fn load_document(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    from: String,
    mut shared: Option<&mut SharedRead>,
    request: ReadRequest<'_>,
    hooks: ReadHooks<'_, '_, '_>,
    context: &mut Context,
) -> Result<LoadedDocument> {
    let key = shared.as_ref().and_then(|_| {
        read_key(
            format,
            request.reader,
            request.reader_options,
            request.apply_east_asian,
        )
    });
    let later_output = shared
        .as_deref_mut()
        .is_some_and(|shared| shared.from.replace(from).is_some());
    let reused = shared
        .as_deref_mut()
        .and_then(|shared| shared.reuse(key.as_ref(), context));
    if let Some(reused) = reused {
        context.hold_messages();
        load_translations(
            reader_language(job.settings).as_deref(),
            Phase::Reader,
            job.data_dir,
            context,
        );
        context.release_messages();
        let doc = match reused {
            ReusedRead::Document(doc, reader_translations) => {
                if let Some(table) = reader_translations {
                    context.set_translations(Some(table));
                }
                doc
            }
            ReusedRead::Joined(joined) => finish_joined_read(
                job,
                format,
                joined,
                &mut request.setup.file_metadata,
                request.reader_options,
                request.envelope_facts.and_then(Option::as_mut),
                context,
            )?,
        };
        return Ok(LoadedDocument::Ready {
            doc,
            read_blocks: None,
            include_deps: Vec::new(),
            audit: ReadAudit::default(),
        });
    }
    let streamed = job.inputs.is_empty()
        || job
            .inputs
            .iter()
            .any(|input| input == "-" || is_http_url(input));
    if later_output && streamed {
        return Err(opt_err!(
            "weavon: these outputs need separate reads of the input, but standard input and a URL are read one time only. Give the input as a file."
        ));
    }
    let ReadRequest {
        reader,
        reader_options,
        setup,
        clipped_page,
        preloaded,
        apply_east_asian,
        mut envelope_facts,
        ..
    } = request;
    let request = ReadRequest {
        reader,
        reader_options,
        setup,
        clipped_page,
        preloaded,
        apply_east_asian,
        json_passthrough: shared.as_ref().is_none_or(|shared| shared.last),
        envelope_facts: envelope_facts.as_deref_mut(),
    };
    context.report_progress(&ProgressEvent::new(Stage::Read));
    let read_start = context.log().len();
    match read_document(
        job,
        format,
        request,
        hooks.capture,
        hooks.loss,
        hooks.post_process,
        context,
    )? {
        ReadOutcome::Document(ReadDocument {
            mut doc,
            cached,
            reusable,
            audit,
        }) => {
            let read_blocks = (!context.span_table().is_empty()).then(|| doc.blocks.clone());
            resolve_document(
                job,
                &mut doc,
                &cached,
                &mut setup.file_metadata,
                reader_options,
                envelope_facts.and_then(Option::as_mut),
                context,
            )?;
            if reusable && let Some(shared) = shared {
                shared.keep(key, &doc, read_start, context);
            }
            Ok(LoadedDocument::Ready {
                doc,
                read_blocks,
                include_deps: cached.include_deps,
                audit,
            })
        }
        ReadOutcome::Joined(joined, audit) => {
            if let Some(shared) = shared {
                shared.keep_joined(key, &joined, read_start, context);
            }
            let doc = finish_joined_read(
                job,
                format,
                joined,
                &mut setup.file_metadata,
                reader_options,
                envelope_facts.and_then(Option::as_mut),
                context,
            )?;
            Ok(LoadedDocument::Ready {
                doc,
                read_blocks: None,
                include_deps: Vec::new(),
                audit,
            })
        }
        ReadOutcome::Finished(converted) => Ok(LoadedDocument::Finished(converted)),
    }
}

/// Reads the document from the clipped page, the persistent cache or the
/// inputs. Canonical Pandoc JSON can go to the output unchanged.
fn read_document(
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
    let mut audit = ReadAudit::default();
    let mut cached = CachedSteps::default();
    let mut reusable = true;
    let doc = if let Some(page) = clipped_page {
        let facts =
            envelope_facts.map(|slot| slot.insert(Facts::of_input(&page.bytes, &page.final_url)));
        prepare_read(job, context)?;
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
    } else if preloaded.is_none()
        && envelope_facts.is_none()
        && loss.is_none()
        && !needs_source_layout
        && active_cache.is_none()
        && let Some((binary, path)) = reader.binary_file(inputs)
    {
        let mut doc = read_binary_file(binary, path, job, reader_options, context)?;
        if apply_east_asian {
            remove_east_asian_line_breaks(&mut doc);
        }
        doc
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
            collect_loss_audit(
                &raw,
                reader,
                &from_spec.name,
                reader_options,
                context,
                &mut audit,
            )?;
        }
        prepare_read(job, context)?;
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
        if let InputReader::Join(join) = reader {
            let mut joined =
                read_joined_parts(join, job, format, raw, reader_options, facts, context)?;
            if apply_east_asian {
                joined.remove_east_asian_line_breaks();
            }
            if joined.has_charts() {
                return Ok(ReadOutcome::Joined(joined, audit));
            }
            reusable = joined.is_reusable();
            joined.finish(&to_spec.name, settings, None, context)?
        } else {
            let mut parsed =
                read_scanned(reader, job, format, raw, reader_options, facts, context)?;
            if apply_east_asian {
                remove_east_asian_line_breaks(&mut parsed);
            }
            parsed
        }
    };
    // A native DOCX to DOCX or PPTX to PPTX run of one file keeps the source
    // package when the reader saved it. The state of the document after the
    // read tells later whether the writer can replay the package.
    audit.read_state = (loss.is_some() && inputs.len() <= 1 && context.office_shadow().is_some())
        .then(|| {
            (
                weavon::OfficeShadow::hash_blocks(&doc.blocks),
                doc.meta.clone(),
            )
        });
    Ok(ReadOutcome::Document(ReadDocument {
        doc,
        cached,
        reusable,
        audit,
    }))
}

#[cold]
#[inline(never)]
fn collect_loss_audit(
    raw: &[RawInput],
    reader: &InputReader,
    from_name: &weavon::Text,
    reader_options: &ReaderOptions,
    context: &Context,
    audit: &mut ReadAudit,
) -> Result<()> {
    for item in raw {
        let item_format = reader.format_of(item, from_name)?;
        audit
            .office_events
            .extend(weavon::audit::scan_office_package(
                &item.bytes,
                &item_format,
                reader_options,
                context,
            )?);
        audit.sources.push((
            item.name.clone(),
            item_format.to_string(),
            item.bytes.clone(),
        ));
    }
    audit.reader_flags = (
        reader_options.track_changes,
        reader_options
            .extensions
            .contains(weavon::Extension::XHidden),
        reader_options
            .extensions
            .contains(weavon::Extension::XNotes),
    );
    Ok(())
}

fn finish_joined_read(
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    joined: join::JoinedRead,
    file_metadata: &mut Option<weavon::ast::Meta>,
    reader_options: &ReaderOptions,
    mut facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<Pandoc> {
    let mut doc = joined.finish(
        &format.to_spec.name,
        job.settings,
        facts.as_deref_mut(),
        context,
    )?;
    resolve_document(
        job,
        &mut doc,
        &CachedSteps::default(),
        file_metadata,
        reader_options,
        facts,
        context,
    )?;
    Ok(doc)
}

fn read_joined_parts(
    join: &mut join::JoinReader,
    job: &Job<'_>,
    format: &FormatPlan<'_>,
    mut raw: Vec<RawInput>,
    options: &ReaderOptions,
    facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<join::JoinedRead> {
    let mut joined = join::JoinedRead::default();
    scan_reads(facts, context, &mut |context| {
        joined = join.read_parts(
            &format.from_spec.name,
            job.settings,
            std::mem::take(&mut raw),
            options,
            context,
        )?;
        Ok(())
    })?;
    Ok(joined)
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
        write_output(format.mode, format.output, &bytes)?;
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

pub(super) fn binary_signature(path: &str, context: &mut Context) -> Option<&'static str> {
    use weavon_archive::zip::{KernelSource, SourceArchive};
    let limit = context.limits.max_input_size;
    let source = context.host().open_regular_file(path, limit).ok()?;
    let mut signature = [0; 5];
    source.read_exact_at(0, &mut signature).ok()?;
    if &signature == b"%PDF-" {
        return Some("pdf");
    }
    if !signature.starts_with(b"PK\x03\x04") {
        return None;
    }
    let input = KernelSource::new(&*source);
    let mut stop = SourceArchive::stop(context);
    let zip = SourceArchive::open(&input, context, &mut stop).ok()??;
    if zip.contains("mimetype") {
        return None;
    }
    let names = zip
        .entry_names()
        .into_iter()
        .map(str::as_bytes)
        .collect_vec();
    Some(weavon::sniff_zip_entries(&names).format)
}

fn read_binary_file(
    reader: &dyn weavon::BinaryReader,
    name: &str,
    job: &Job<'_>,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    let mode = context.compat_mode();
    let path = input_path(name, mode);
    let limit = context.limits.max_input_size;
    let source = context
        .host()
        .open_regular_file(&path, limit)
        .map_err(|error| {
            crate::native::hints::io_error_for_mode(
                mode,
                &crate::display_path(&path),
                "withBinaryFile",
                &error,
            )
        })?;
    prepare_read(job, context)?;
    Ok(reader.read_source(&*source, options, context)?)
}

fn prepare_read(job: &Job<'_>, context: &mut Context) -> Result<()> {
    read_sandbox_named_files(job.settings, context)?;
    load_translations(
        reader_language(job.settings).as_deref(),
        Phase::Reader,
        job.data_dir,
        context,
    );
    Ok(())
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
