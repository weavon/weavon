//! Extracts document text and structure for downstream tools.

#![forbid(unsafe_code)]

use crate::Result;
use crate::lists::CollectVec as _;
use std::time::{Duration, Instant};
use weavon::shared::IntoText;

use weavon::ast::json::{JsonWriter, value_to_json};
use weavon::ast::{Block, Inline, Pandoc, Row, Text, walk};
use weavon::rag::{ChunkOptions, chunk_document, chunks_to_jsonl, clean_ast_for_llm};
use weavon::shared::{stringify, stringify_blocks};
use weavon::{
    CancelToken, CompatMode, ConfiguredNativeHost, Context, Error, FetchRequest, FetchResponse,
    FormatId, GuardedNativeHost, Host, Limits, NativeHost, NetworkPolicy, PdfPageFallback,
    PdfPageInfo, ProcessRequest, ReaderOptions, Source, Sources, WriterOptions, formats,
    read_pdf_with_fallback,
};

use crate::convert::clipper::{clip_html_article, fetch_page, validate_url};
use crate::convert::is_http_url;
use crate::envelope::{Facts, scan_reads};

#[cfg(feature = "pdf-edit")]
mod outputs;
#[cfg(feature = "pdf-edit")]
mod pages;

use super::args::{Arg, Args};
use super::document::{
    LoadOptions, load_bytes, note, note_diagnostics, read_bytes, refuse_output_over_input,
    write_regular_output,
};

#[inline(never)]
pub(super) fn run(arguments: &[String], json: crate::JsonMode) -> Result<i32> {
    let mut args = Args::new("extract", arguments);
    let mut load = LoadOptions::default();
    let mut chunks = ChunkOptions::default();
    let (mut input, mut output, mut ocr, mut ocr_max_pages) = (None, None, None, None);
    let (mut allow_network, mut envelope, mut overlap_given, mut timeout) =
        (false, false, false, 30);
    let mut format = "markdown";
    #[cfg(feature = "pdf-edit")]
    let mut request = pages::Request::new(json);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(path) if input.is_none() => input = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
            #[cfg(feature = "pdf-edit")]
            Arg::Option(name) if request.take(name, &mut args)? => {}
            #[cfg(not(feature = "pdf-edit"))]
            Arg::Option(name)
                if weavon::ast::is_name!(name, "--stream" | "--pages" | "--overlay") =>
            {
                return Err(opt_err!(
                    "--stream, --pages and --overlay need the `pdf-edit` feature. The default build has it, but this weavon program was built with `--no-default-features`.\nInstall the default build with `cargo install weavon-cli`, or add `--features pdf-edit`."
                ));
            }
            Arg::Option(name) => weavon::ast::match_name! { name,
                "-f" | "--from" => load.from = Some(args.text()?),
                "-o" | "--output" => output = Some(args.text()?),
                "-t" | "--to" | "--format" => format = args.text()?,
                "--password-env" => {
                    load.password = weavon::Password::new(crate::native::password_env(
                        args.text()?,
                    )?)
                },
                "--max-tokens" => chunks.max_tokens = args.number()?,
                "--overlap" => {
                    chunks.overlap_tokens = args.number()?;
                    overlap_given = true;
                },
                "--timeout" => timeout = args.number()?,
                "--ocr" => ocr = Some(command_words(args.text()?)?),
                "--ocr-max-pages" => ocr_max_pages = Some(args.number()?),
                "--clean" | "--main-content" | "--allow-network" | "--envelope" => {
                    args.flag()?;
                    weavon::ast::match_name! { name,
                        "--clean" => load.clean = true,
                        "--main-content" => load.main_content = true,
                        "--envelope" => envelope = true,
                        _ => allow_network = true,
                    }
                },
                _ => return Err(args.unknown()),
            },
        }
    }
    if !matches!(
        FormatId::from_name(format),
        Some(FormatId::Markdown | FormatId::LlmMarkdown | FormatId::Json)
    ) && !matches!(format, "chunks" | "tables")
    {
        return Err(opt_err!(
            "Use markdown, llm-markdown, json, tables or chunks with --format."
        ));
    }
    if format == "chunks" {
        super::chunk::check_chunk_options("extract", &chunks, overlap_given)?;
    }
    let input = input.ok_or_else(|| opt_err!("Specify an input for extract."))?;
    refuse_output_over_input(input, output)?;
    #[cfg(feature = "pdf-edit")]
    let reads_pages = request.check(input, output, load.from)?;
    let ocr = match (ocr, ocr_max_pages) {
        (Some(argv), max_pages) => Some((argv, max_pages.unwrap_or(usize::MAX))),
        (None, Some(_)) => return Err(opt_err!("Use --ocr-max-pages with --ocr.")),
        (None, None) => None,
    };
    if let Some(program) = ocr.as_ref().and_then(|(argv, _)| argv.first()) {
        require_tool(program)?;
    }
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(timeout as u64))
        .filter(|_| timeout != 0)
        .ok_or_else(|| opt_err!("Specify a positive timeout in seconds."))?;
    let host: Box<dyn Host> = if is_http_url(input) {
        if !allow_network || crate::native::offline_from_env() {
            return Err(opt_err!(
                "Use --allow-network and disable offline mode for URL input."
            ));
        }
        validate_url(input, "").map_err(|message| Error::Http {
            url: input.into_text(),
            message: message.into_text(),
        })?;
        Box::new(RemoteHost::new(deadline))
    } else {
        ConfiguredNativeHost::new(NetworkPolicy::Disabled).boxed()
    };
    let mut context = Context::new(host);
    context.set_compat_mode(CompatMode::Native);
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    context.set_deadline(Some(deadline));
    #[cfg(feature = "pdf-edit")]
    if reads_pages {
        request.run(input, output, &load.password, &context)?;
        return Ok(0);
    }
    let needs_ocr = ocr.is_none();
    let ReadDocument {
        doc,
        format: source_format,
        envelope_facts,
    } = read_document(
        input,
        &load,
        ocr,
        deadline,
        envelope,
        json.enabled(),
        &mut context,
    )?;
    if needs_ocr && format != FormatId::Json && has_scanned_page(context.diagnostics()) {
        return Err(Error::ocr_pack_missing().into());
    }
    let mut result = match (FormatId::from_name(format), format) {
        (_, "tables") => tables_csv(&doc),
        (_, "chunks") => chunks_to_jsonl(&chunk_document(&doc, &chunks, &mut context)?),
        (Some(FormatId::Json), _) => {
            let markdown = markdown(&doc, "markdown", load.clean, &mut context)?;
            extraction_json(&doc, &source_format, &markdown, &context)
        }
        (Some(FormatId::LlmMarkdown), _) => {
            markdown(&doc, "llm-markdown", load.clean, &mut context)?
        }
        _ => markdown(&doc, "markdown", load.clean, &mut context)?,
    };
    context.check_deadline()?;
    if format != FormatId::Json && !json.enabled() {
        note_diagnostics(&context);
    }
    if let Some(facts) = envelope_facts {
        let source = (input != "-").then_some(input);
        let json = format == FormatId::Json || format == "chunks";
        result = crate::envelope::wrap(&result, &facts.into_meta(), source, json)?;
    }
    if format == "tables" && json == crate::JsonMode::Output {
        if output.is_some() {
            write_regular_output(output, result.as_bytes(), "-o takes")?;
            crate::write_output(super::topic("receipt extract tables").as_bytes())?;
        } else {
            let mut w = JsonWriter::new();
            w.object(|w| {
                w.field_str("schema", super::topic("schema extract tables"))
                    .field_str("schema_version", "1.0")
                    .field_str("csv", &result);
            });
            crate::write_output((w.into_string() + "\n").as_bytes())?;
        }
    } else {
        write_regular_output(output, result.as_bytes(), "-o takes")?;
    }
    Ok(0)
}

fn has_scanned_page(diagnostics: &[weavon::Diagnostic]) -> bool {
    diagnostics
        .iter()
        .any(|d| d.code == weavon_pdf::SCANNED_PAGE_DIAGNOSTIC_CODE)
}

fn installed_ocr(json: bool) -> Result<Option<Vec<Text>>> {
    let (command, refused) = crate::pack_loader::ocr::installed_command();
    if command.is_none() && !refused.is_empty() {
        let messages: Vec<String> = refused.iter().map(ToString::to_string).collect_vec();
        return Err(Error::ocr_pack_refused(&messages.join("\n")).into());
    }
    if !json {
        for error in refused {
            note(&weavon_data::concat2("Warning: ", &error.to_string()));
        }
    }
    Ok(command)
}

fn require_tool(program: &str) -> Result<()> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !std::path::Path::new(program).is_file()
        && super::doctor::find_program(program, &path).is_none()
    {
        return Err(Error::tool_missing(program).into());
    }
    Ok(())
}

struct ReadDocument {
    doc: Pandoc,
    format: String,
    envelope_facts: Option<Facts>,
}

#[inline(never)]
fn read_document(
    input: &str,
    load: &LoadOptions<'_>,
    ocr: Option<(Vec<Text>, usize)>,
    deadline: Instant,
    envelope: bool,
    json: bool,
    context: &mut Context,
) -> Result<ReadDocument> {
    let mut load = load.clone();
    let (page, read);
    let (bytes, name) = if is_http_url(input) {
        let fetched = fetch_page(input, context)?;
        let spec = formats::format_spec_with_mode(
            load.from.unwrap_or(&fetched.format),
            CompatMode::Native,
        );
        if fetched.is_html && spec.name == FormatId::Html && load.main_content {
            let envelope_facts =
                envelope.then(|| Facts::of_input(&fetched.bytes, &fetched.final_url));
            let mut options = ReaderOptions::default();
            options.native_features = true;
            options.extensions = spec.extensions_with_mode(CompatMode::Native)?;
            let mut doc = clip_html_article(
                fetched,
                &crate::settings::Settings::default(),
                &options,
                context,
            )?;
            if load.clean {
                clean_ast_for_llm(&mut doc, None);
            }
            return Ok(ReadDocument {
                doc,
                format: "html".to_owned(),
                envelope_facts,
            });
        }
        page = fetched;
        load.from.get_or_insert(&page.format);
        if formats::text_reader_with_mode(&spec.name, CompatMode::Native).is_some() {
            load.base_url = Some(&page.final_url);
        }
        (&page.bytes, page.final_url.as_str())
    } else {
        read = read_bytes(Some(input), context)?;
        (&read, if input == "-" { "" } else { input })
    };
    if load.from.is_none()
        && (bytes.starts_with(b"7z\xbc\xaf\x27\x1c") || bytes.starts_with(b"Rar!\x1a\x07"))
    {
        require_tool("7z")?;
        return Err(opt_err!("Extract the archive with 7z first."));
    }
    let mut envelope_facts = envelope.then(|| Facts::of_input(bytes, name));
    let (argv, max_pages) = match ocr {
        Some(ocr) => ocr,
        None => {
            let start = context.diagnostics().len();
            let (doc, format) = load_scanned(bytes, name, &load, envelope_facts.as_mut(), context)?;
            let installed =
                if has_scanned_page(context.diagnostics().get(start..).unwrap_or_default()) {
                    installed_ocr(json)?
                } else {
                    None
                };
            let Some(argv) = installed else {
                return Ok(ReadDocument {
                    doc,
                    format,
                    envelope_facts,
                });
            };
            context.truncate_diagnostics(start);
            (argv, usize::MAX)
        }
    };
    let format = match load.from {
        Some(format) => format,
        None => formats::native_input_format(name, bytes)?,
    };
    let spec = formats::format_spec_with_mode(format, CompatMode::Native);
    if spec.name != FormatId::Pdf {
        return Err(opt_err!("Use --ocr with PDF input."));
    }
    let mut options = ReaderOptions::default();
    options.extensions = spec.extensions_with_mode(CompatMode::Native)?;
    options.password = load.password.clone();
    let input = weavon::byte_source::SliceSource(bytes);
    let mut ocr = Ocr {
        argv,
        pages_left: max_pages,
        skipped: 0,
        source: &input,
        password: options.password.clone(),
        deadline,
        limits: context.limits,
        cancel: context.cancel_token().cloned(),
        host: Context::new(NativeHost.boxed()),
        batch: Vec::new().into_iter(),
        facts: envelope_facts.as_mut(),
        failure: None,
    };
    if max_pages > 1
        && let Some(program) = ocr.argv.first()
        && matches!(
            std::path::Path::new(program.as_str())
                .file_name()
                .and_then(|n| n.to_str()),
            Some("weavon-ocr" | "weavon-ocr.exe")
        )
    {
        let mut pages = Scans(Vec::new());
        let mut preview = ocr.context();
        read_pdf_with_fallback(bytes, &options, &mut preview, Some(&mut pages))?;
        pages.0.truncate(max_pages);
        if pages.0.len() > 1 {
            ocr.batch = ocr
                .batch_pages(&pages.0, &preview)
                .unwrap_or_default()
                .into_iter();
        }
    }
    let mut doc = read_pdf_with_fallback(bytes, &options, context, Some(&mut ocr))?;
    if let Some(failure) = ocr.failure {
        return Err(failure.into());
    }
    if ocr.skipped > 0 && !json {
        let plural = if ocr.skipped == 1 { "" } else { "s" };
        note(&say!(
            "Warning: --ocr-max-pages={} skipped OCR on {} scanned page{}.",
            display: max_pages,
            ocr.skipped,
            plural
        ));
    }
    if load.clean {
        clean_ast_for_llm(&mut doc, None);
    }
    Ok(ReadDocument {
        doc,
        format: "pdf".to_owned(),
        envelope_facts,
    })
}

pub(super) fn load_scanned(
    bytes: &[u8],
    name: &str,
    load: &LoadOptions<'_>,
    facts: Option<&mut Facts>,
    context: &mut Context,
) -> Result<(Pandoc, String)> {
    let mut document = Default::default();
    scan_reads(facts, context, &mut |context| {
        let loaded = load_bytes(bytes, name, load, context)?;
        document = (loaded.doc, loaded.format);
        Ok(())
    })?;
    Ok(document)
}

struct RemoteHost {
    deadline: Instant,
    host: GuardedNativeHost,
}

impl RemoteHost {
    fn new(deadline: Instant) -> Self {
        RemoteHost {
            deadline,
            host: GuardedNativeHost::for_mode(CompatMode::Native, false, &[]),
        }
    }
}

impl Host for RemoteHost {
    fn supports_single_hop_fetch(&self) -> bool {
        true
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> weavon::Result<FetchResponse> {
        self.fetch_with_idle(request, Some(FetchRequest::DEFAULT_IDLE_TIMEOUT))
    }

    fn fetch_with_idle(
        &mut self,
        request: &FetchRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> weavon::Result<FetchResponse> {
        Context::check_deadline_at(Some(self.deadline))?;
        let left = self.deadline.saturating_duration_since(Instant::now());
        self.host.fetch_with_idle(
            &FetchRequest {
                timeout: Some(request.timeout.map_or(left, |limit| limit.min(left))),
                ..*request
            },
            idle_timeout,
        )
    }
}

/// Reads the scanned pages of each later PDF read with the installed OCR
/// pack, but not in the sandbox. `extract` runs OCR itself, with its options.
pub(crate) fn use_installed_ocr() {
    weavon::formats::set_pdf_source_ocr(|source, options, context| {
        Box::new(InstalledOcr {
            source,
            password: options.password.clone(),
            limits: context.limits,
            deadline: context.deadline(),
            cancel: context.cancel_token().cloned(),
            ocr: context.is_sandboxed().then_some(None),
        })
    });
}

struct InstalledOcr<'a> {
    source: &'a dyn weavon::byte_source::ByteSource,
    password: weavon::Password,
    limits: Limits,
    deadline: Option<Instant>,
    cancel: Option<CancelToken>,
    ocr: Option<Option<Ocr<'a>>>,
}

impl PdfPageFallback for InstalledOcr<'_> {
    fn extract_page(&mut self, page: &PdfPageInfo) -> Option<Vec<Block>> {
        let ocr = self.ocr.get_or_insert_with(|| {
            Some(Ocr {
                argv: installed_ocr(false).unwrap_or_else(|error| {
                    note(&weavon_data::concat2("Warning: ", &error.to_string()));
                    None
                })?,
                pages_left: usize::MAX,
                skipped: 0,
                source: self.source,
                password: self.password.clone(),
                deadline: self
                    .deadline
                    .unwrap_or_else(|| Instant::now() + Duration::from_secs(600)),
                limits: self.limits,
                cancel: self.cancel.clone(),
                host: Context::new(NativeHost.boxed()),
                batch: Vec::new().into_iter(),
                facts: None,
                failure: None,
            })
        });
        ocr.as_mut()?.extract_page(page)
    }
}

struct Scans(Vec<usize>);

impl PdfPageFallback for Scans {
    fn extract_page(&mut self, page: &PdfPageInfo) -> Option<Vec<Block>> {
        self.0.push(page.page_number);
        None
    }
}

struct Ocr<'a> {
    argv: Vec<Text>,
    pages_left: usize,
    skipped: usize,
    source: &'a dyn weavon::byte_source::ByteSource,
    password: weavon::Password,
    deadline: Instant,
    limits: Limits,
    cancel: Option<CancelToken>,
    host: Context,
    batch: std::vec::IntoIter<String>,
    facts: Option<&'a mut Facts>,
    failure: Option<Error>,
}

impl Ocr<'_> {
    fn fail(&mut self, message: &str) {
        self.failure
            .get_or_insert_with(|| Error::ocr_failed(message));
    }

    fn context(&self) -> Context {
        let mut context = Context::pure();
        context.limits = self.limits;
        context.set_compat_mode(CompatMode::Native);
        context.set_deadline(Some(self.deadline));
        context.set_cancel_token(self.cancel.clone());
        context
    }

    fn batch_pages(&mut self, pages: &[usize], context: &Context) -> Option<Vec<String>> {
        let mut input = Vec::new();
        for &number in pages {
            let page =
                weavon_pdf::copy_pdf_page_source(self.source, &self.password, number, context)
                    .ok()?;
            if input.len() + 4 + page.len() > 256 << 20 {
                return None;
            }
            input.extend_from_slice(&(page.len() as u32).to_le_bytes());
            input.extend_from_slice(&page);
        }
        self.argv.push("--batch".into());
        let output = self.host.host().run_process_until(
            &ProcessRequest {
                program: &self.argv[0],
                arguments: &self.argv[1..],
                environment: &[],
                input: &input,
                working_directory: None,
                max_stdout_bytes: Some((pages.len().min(64) as u64) << 20),
                max_stderr_bytes: Some(64 << 10),
            },
            Some(self.deadline),
            self.cancel.as_ref(),
        );
        self.argv.pop();
        let output = output.ok().filter(|out| out.exit_code == 0)?;
        let text = std::str::from_utf8(&output.stdout).ok()?;
        let mut lines = Vec::new();
        for line in text.lines() {
            if lines.len() == pages.len() || line.len() > 1 << 20 || !line.starts_with('{') {
                return None;
            }
            lines.push(line.to_owned());
        }
        (lines.len() == pages.len()).then_some(lines)
    }

    fn single_page(&mut self, page: &PdfPageInfo, context: &Context) -> Option<String> {
        let (program, arguments) = self.argv.split_first()?;
        let number = page.page_number;
        let input =
            match weavon_pdf::copy_pdf_page_source(self.source, &self.password, number, context) {
                Ok(input) => input,
                Err(error) => {
                    self.fail(&say!("OCR skipped page {}. {}", display: number, error));
                    return None;
                }
            };
        self.pages_left -= 1;
        let environment = [
            (
                "WEAVON_OCR_PAGE".into_text(),
                Some(number.to_string().into_text()),
            ),
            (
                "WEAVON_OCR_WIDTH_PT".into_text(),
                Some(page.width_pt.to_string().into_text()),
            ),
            (
                "WEAVON_OCR_HEIGHT_PT".into_text(),
                Some(page.height_pt.to_string().into_text()),
            ),
            (
                "WEAVON_OCR_IMAGE_COUNT".into_text(),
                Some(page.image_count.to_string().into_text()),
            ),
        ];
        let request = ProcessRequest {
            program,
            arguments,
            environment: &environment,
            input: &input,
            working_directory: None,
            max_stdout_bytes: Some(1 << 20),
            max_stderr_bytes: Some(64 << 10),
        };
        let result = match self.host.host().run_process_until(
            &request,
            Some(self.deadline),
            self.cancel.as_ref(),
        ) {
            Ok(result) => result,
            Err(error) => {
                self.fail(&say!("OCR failed on page {}. {}", display: number, error));
                return None;
            }
        };
        if result.exit_code != 0 {
            self.fail(&say!(
                "OCR failed on page {} with exit code {}.",
                display: number,
                result.exit_code
            ));
            return None;
        }
        let Ok(text) = String::from_utf8(result.stdout) else {
            self.fail(&say!("OCR returned invalid UTF-8 on page {}.", display: number));
            return None;
        };
        Some(text)
    }
}

impl PdfPageFallback for Ocr<'_> {
    fn extract_page(&mut self, page: &PdfPageInfo) -> Option<Vec<Block>> {
        if self.failure.is_some() {
            return None;
        }
        if self.pages_left == 0 {
            self.skipped += 1;
            return None;
        }
        let mut context = self.context();
        let text = if let Some(line) = self.batch.next() {
            self.pages_left -= 1;
            line
        } else {
            self.single_page(page, &context)?
        };
        if let Some(facts) = self.facts.as_deref_mut() {
            facts.add(text.as_bytes(), "");
        }
        let number = page.page_number;
        match ocr_blocks(&text, &mut context) {
            Ok(blocks) => (!blocks.is_empty()).then_some(blocks),
            Err(error) => {
                self.fail(&say!(
                    "Weavon cannot read the OCR output of page {}. {}",
                    display: number,
                    error
                ));
                None
            }
        }
    }
}

fn ocr_blocks(text: &str, context: &mut Context) -> Result<Vec<Block>> {
    let text = text.replace('\x0c', "\n").replace('\r', "");
    let mode = CompatMode::Native;
    let mut read = |format: &str| {
        let reader = formats::text_reader_with_mode(format, mode)
            .ok_or_else(|| Error::UnknownReader(format.into_text()))?;
        let mut options = ReaderOptions::default();
        options.extensions =
            formats::format_spec_with_mode(format, mode).extensions_with_mode(mode)?;
        let sources = Sources(vec![Source {
            name: Text::default(),
            text: text.as_str().into_text(),
        }]);
        reader.read(&sources, &options, context)
    };
    let doc = match text.trim_start().as_bytes().first() {
        Some(b'{') => read("json").or_else(|_| read("markdown")),
        Some(b'<') => read("html"),
        _ => read("markdown"),
    }?;
    Ok(doc.blocks)
}

fn command_words(command: &str) -> Result<Vec<Text>> {
    if std::path::Path::new(command).is_file() {
        return Ok(vec![command.into_text()]);
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut started = false;
    let mut chars = command.chars();
    let invalid = || opt_err!("Specify an OCR executable and correctly quoted arguments.");
    while let Some(ch) = chars.next() {
        match (ch, quote) {
            ('\\', None | Some('"')) => word.push(chars.next().ok_or_else(invalid)?),
            ('\'' | '"', None) => quote = Some(ch),
            (_, Some(end)) if ch == end => quote = None,
            (_, None) if ch.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word).into_text());
                    started = false;
                }
                continue;
            }
            _ => word.push(ch),
        }
        started = true;
    }
    if started {
        words.push(word.into_text());
    }
    if quote.is_some() || words.first().is_none_or(Text::is_empty) {
        return Err(invalid());
    }
    Ok(words)
}

fn markdown(doc: &Pandoc, writer_name: &str, clean: bool, context: &mut Context) -> Result<String> {
    let mut copy;
    let doc = if clean {
        doc
    } else {
        copy = doc.clone();
        clean_ast_for_llm(&mut copy, None);
        &copy
    };
    let mode = CompatMode::Native;
    let writer = formats::writer_with_mode(writer_name, mode)
        .ok_or_else(|| Error::UnknownWriter(writer_name.into_text()))?;
    let mut options = WriterOptions::default();
    options.extensions =
        formats::format_spec_with_mode(writer_name, mode).extensions_with_mode(mode)?;
    options.wrap_text = weavon::WrapOption::WrapNone;
    let bytes = writer.write(doc, &options, context)?.into_bytes();
    String::from_utf8(bytes).map_err(|_| app_err!("The Markdown writer returned invalid UTF-8."))
}

fn extraction_json(doc: &Pandoc, format: &str, markdown: &str, context: &Context) -> String {
    let coverage = super::document::ExtractionCoverage::from_diagnostics(context.diagnostics());
    let empty_source = doc.blocks.is_empty() && markdown.trim().is_empty();
    let completeness = coverage.completeness_str(empty_source, false);
    let mut json = JsonWriter::new();
    json.object(|w| {
        w.field_str("schema", "weavon.extract")
            .field_str("schema_version", "1.0")
            .field_str("format", format)
            .field_bool("complete", !coverage.has_missing())
            .field_str("completeness", completeness)
            .field("missing_pages", |w| {
                w.array(|w| {
                    for &page in &coverage.missing_pages {
                        w.item(|w| {
                            w.u64(u64::from(page));
                        });
                    }
                });
            })
            .field("missing_sections", |w| {
                w.array(|w| {
                    for section in &coverage.missing_sections {
                        w.item_str(section);
                    }
                });
            })
            .field("intentional_omissions", |w| {
                w.array(|w| {
                    for item in &coverage.intentional_omissions {
                        w.item_str(item);
                    }
                });
            });
        w.field_raw("metadata", &value_to_json(&doc.meta));
        w.field_str("markdown", markdown);
        w.field("headings", |w| {
            w.array(|w| {
                walk::query_blocks(&doc.blocks, |b| {
                    if let Block::Header(b) = b {
                        w.item(|w| {
                            w.object(|w| {
                                w.field_i64("level", b.0);
                                w.field_str("id", &b.1.id);
                                w.field_str("text", &stringify(&b.2));
                            });
                        });
                    }
                })
            });
        });
        w.field("tables", |w| {
            w.array(|w| {
                walk::query_blocks(&doc.blocks, |b| {
                    if let Block::Table(table) = b {
                        w.item(|w| {
                            w.object(|w| {
                                w.field("headers", |w| rows(w, table.head.rows.iter()));
                                w.field("rows", |w| {
                                    rows(
                                        w,
                                        table
                                            .bodies
                                            .iter()
                                            .flat_map(|body| body.head.iter().chain(&body.body))
                                            .chain(&table.foot.rows),
                                    )
                                });
                            });
                        });
                    }
                })
            });
        });
        w.field("links", |w| {
            w.array(|w| {
                walk::query_inlines(&doc.blocks, |i| {
                    if let Inline::Link(link) = i {
                        w.item(|w| {
                            w.object(|w| {
                                w.field_str("text", &stringify(&link.1));
                                w.field_str("url", &link.2.url);
                            });
                        });
                    }
                })
            });
        });
        w.field("code_blocks", |w| {
            w.array(|w| {
                walk::query_blocks(&doc.blocks, |b| {
                    if let Block::CodeBlock(b) = b {
                        w.item(|w| {
                            w.object(|w| {
                                let language =
                                    b.0.classes.iter().find(|c| c.as_str() != "sourceCode");
                                w.field_opt_str("language", language.map(Text::as_str));
                                w.field_str("code", &b.1);
                            });
                        });
                    }
                })
            });
        });
        w.field("citations", |w| {
            w.array(|w| {
                walk::query_inlines(&doc.blocks, |i| {
                    if let Inline::Cite(cite) = i {
                        for citation in &cite.0 {
                            w.item_str(&citation.id);
                        }
                    }
                })
            });
        });
        w.field("media", |w| {
            w.array(|w| {
                for (path, item) in context.media.iter() {
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("path", path);
                            w.field_str("mime_type", &item.mime_type);
                            w.field_usize("bytes", item.contents.len());
                        });
                    });
                }
            });
        });
        w.field_raw(
            "diagnostics",
            &weavon::render_json(context.diagnostics(), context.source_map()),
        );
    });
    let mut result = json.into_string();
    result.push('\n');
    result
}

fn tables_csv(doc: &Pandoc) -> String {
    let mut csv = String::new();
    walk::query_blocks(&doc.blocks, |b| {
        if let Block::Table(table) = b {
            let body = table
                .bodies
                .iter()
                .flat_map(|b| b.head.iter().chain(&b.body));
            for row in table.head.rows.iter().chain(body).chain(&table.foot.rows) {
                for (i, cell) in row.cells.iter().enumerate() {
                    if i > 0 {
                        csv.push(',');
                    }
                    csv.push('"');
                    for ch in stringify_blocks(&cell.content).chars() {
                        if ch == '"' {
                            csv.push(ch);
                        }
                        csv.push(ch);
                    }
                    csv.push('"');
                }
                csv.push('\n');
            }
        }
    });
    csv
}

fn rows<'a>(w: &mut JsonWriter, mut rows: impl Iterator<Item = &'a Row>) {
    rows_dyn(w, &mut rows);
}

#[inline(never)]
fn rows_dyn(w: &mut JsonWriter, rows: &mut dyn Iterator<Item = &Row>) {
    w.array(|w| {
        for row in rows {
            w.item(|w| {
                w.array(|w| {
                    for cell in &row.cells {
                        w.item_str(&stringify_blocks(&cell.content));
                    }
                });
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    struct PageHost;

    impl Host for PageHost {
        fn supports_single_hop_fetch(&self) -> bool {
            true
        }

        fn fetch(&mut self, request: &FetchRequest<'_>) -> weavon::Result<FetchResponse> {
            let html = r#"<html><head><title>Page title</title></head><body><main><h1>Web extraction</h1><p>Read the <a href="next">next chapter</a> for another example of this document.</p></main></body></html>"#;
            Ok(FetchResponse {
                status: 200,
                body: html.as_bytes().to_vec(),
                content_type: Some("text/html".into()),
                final_url: request.url.into(),
                location: None,
            })
        }
    }

    #[test]
    fn a_remote_extract_reads_the_main_content_of_a_page() {
        let mut context = Context::new(Box::new(PageHost));
        context.set_compat_mode(CompatMode::Native);
        let load = LoadOptions {
            main_content: true,
            ..LoadOptions::default()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let url = "https://news.example/articles/current";
        let read = read_document(url, &load, None, deadline, false, false, &mut context).unwrap();
        let markdown = markdown(&read.doc, "markdown", false, &mut context).unwrap();
        let json = extraction_json(&read.doc, &read.format, &markdown, &context);
        assert_eq!(read.format, "html");
        assert!(markdown.contains("next chapter"), "{markdown}");
        assert!(
            json.contains(r#""url":"https://news.example/articles/next""#),
            "{json}"
        );
    }

    #[test]
    fn a_remote_extract_refuses_private_and_metadata_addresses() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut host = RemoteHost::new(deadline);
        for url in [
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1:9/",
        ] {
            let error = host.fetch(&FetchRequest::new(url, &[])).unwrap_err();
            assert!(
                error.to_string().contains("not a public address"),
                "{error}"
            );
        }
    }

    #[test]
    fn llm_markdown_writer_produces_clean_markdown() {
        let mut context = Context::pure();
        context.set_compat_mode(CompatMode::Native);
        let doc = Pandoc {
            meta: weavon::ast::Meta::default(),
            blocks: vec![
                Block::header(
                    1,
                    weavon::ast::Attr::new("sec", vec!["cls".into()], vec![]),
                    vec![Inline::Str("Title".into())],
                ),
                Block::Para(vec![Inline::Str("Body".into())]),
            ],
        };
        let out = markdown(&doc, "llm-markdown", false, &mut context);
        assert!(out.is_ok(), "{out:?}");
        if let Ok(rendered) = out {
            assert!(rendered.contains("# Title"));
            assert!(!rendered.contains("#sec"));
            assert!(rendered.contains("Body"));
        }
    }

    #[test]
    fn llm_markdown_figure_with_empty_alt_prints_caption_once() {
        let mut context = Context::pure();
        context.set_compat_mode(CompatMode::Native);
        let caption_text = "Figure 1: Layout segmentation pipeline.";
        let doc = Pandoc {
            meta: weavon::ast::Meta::default(),
            blocks: vec![Block::figure(
                weavon::ast::Attr::default(),
                weavon::ast::Caption {
                    short: None,
                    long: vec![Block::Plain(vec![Inline::Str(caption_text.into())])],
                },
                vec![Block::Plain(vec![Inline::image(
                    weavon::ast::Attr::default(),
                    Vec::new(),
                    weavon::ast::Target::new("", ""),
                )])],
            )],
        };
        let rendered = markdown(&doc, "llm-markdown", false, &mut context).expect("render");
        assert_eq!(
            rendered.matches(caption_text).count(),
            1,
            "caption must appear once in llm-markdown output:\n{rendered}"
        );
    }
}
