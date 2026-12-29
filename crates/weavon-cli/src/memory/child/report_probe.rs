//! Private supervised child probe for `weavon report` reduction attempts.

use std::io::{self, Read, Write};
use std::process::{ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use weavon::ast::slicing::SliceExt as _;
use weavon::memory::{ALLOCATION_FAILURE, MEMORY_EXIT_CODE, MemoryLimit, STOP_MARK};
use weavon_report_shrink::{FaultCode, FaultPredicate, Format, MAX_INPUT, Signature, Stage};

use super::super::{OnStop, Watcher, count_from_now, this_program};
use super::{
    RECORD_VARIABLE, RUNNING, UNFORWARDED_STDERR_BYTES, Unforwarded, aborted, end_with_parent,
    find, memory_stop,
};

const REPORT_PROBE_ARGUMENT: &str = "__weavon-report-probe";
const REPORT_PROBE_ENV: &str = "WEAVON_REPORT_PROBE";
const PROBE_REQ_MAGIC: &[u8; 8] = b"WVRPRB01";
const PROBE_RES_MAGIC: &[u8; 4] = b"WVRP";
const PROBE_RES_LEN: usize = 20;
pub(crate) const PROBE_MAX_FORMAT_NAME: usize = 4096;
const PROBE_POLL: Duration = Duration::from_millis(2);
const PROBE_PANIC_CLASS: u32 = 0x5041_4e43;

const FORMATS: [Format; 10] = [
    Format::Markdown,
    Format::Latex,
    Format::Html,
    Format::Plain,
    Format::Json,
    Format::Csv,
    Format::Docx,
    Format::Xlsx,
    Format::Pptx,
    Format::Pdf,
];

const STAGES: [Stage; 5] = [
    Stage::Read,
    Stage::Transform,
    Stage::Layout,
    Stage::Write,
    Stage::Check,
];

const FAULT_CODES: [FaultCode; 7] = [
    FaultCode::Parse,
    FaultCode::Format,
    FaultCode::Convert,
    FaultCode::Layout,
    FaultCode::Check,
    FaultCode::Panic,
    FaultCode::Difference,
];

/// Parameters for one isolated local-report reduction probe attempt.
pub(crate) struct ReportProbeSpec<'a> {
    pub(crate) input_format: Format,
    pub(crate) target_format: Format,
    pub(crate) from_name: &'a str,
    pub(crate) to_name: &'a str,
    pub(crate) compat: weavon::CompatMode,
    pub(crate) standalone: bool,
    pub(crate) memory_limit: MemoryLimit,
    pub(crate) attempt_timeout: Duration,
}

/// Returns `true` when the arguments and private env gate start a report probe.
pub(crate) fn is_report_probe(args: &[String]) -> bool {
    args.first()
        .is_some_and(|first| first == REPORT_PROBE_ARGUMENT)
        && std::env::var_os(REPORT_PROBE_ENV).is_some()
}

fn lock_running() -> std::sync::MutexGuard<'static, Option<std::process::Child>> {
    RUNNING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn reap_running_child() -> io::Result<ExitStatus> {
    let mut child = lock_running()
        .take()
        .ok_or_else(|| io::Error::other("missing probe child"))?;
    let _ = child.kill();
    child.wait()
}

struct RunningChildGuard;

impl Drop for RunningChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = lock_running().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Runs one candidate document in a fresh, isolated child process with bounded
/// pipes, no inherited logging, no output file, and a shared monotonic deadline.
#[cold]
#[inline(never)]
pub(crate) fn run_report_probe(
    spec: &ReportProbeSpec<'_>,
    candidate: &[u8],
    job_deadline: Instant,
) -> FaultPredicate {
    if crate::termination::interrupted() || candidate.len() > MAX_INPUT {
        return FaultPredicate::Limit;
    }
    let now = Instant::now();
    if now >= job_deadline {
        return FaultPredicate::Limit;
    }
    let remaining = job_deadline.saturating_duration_since(now);
    let attempt_timeout = spec.attempt_timeout.min(remaining);
    if attempt_timeout.is_zero() {
        return FaultPredicate::Limit;
    }
    let attempt_deadline = now.checked_add(attempt_timeout).unwrap_or(job_deadline);
    let Ok(program) = this_program() else {
        return FaultPredicate::Inconclusive;
    };
    let Some(header) = encode_probe_header(spec, attempt_timeout, candidate.len()) else {
        return FaultPredicate::Limit;
    };
    let mut child = match Command::new(program)
        .arg(REPORT_PROBE_ARGUMENT)
        .env(REPORT_PROBE_ENV, "1")
        .env_remove(RECORD_VARIABLE)
        .env_remove("WEAVON_MCP_CONTEXT")
        .env_remove("WEAVON_WORKER_CHANNEL")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory
            ) =>
        {
            return FaultPredicate::Limit;
        }
        Err(_) => return FaultPredicate::Inconclusive,
    };
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return FaultPredicate::Inconclusive;
    };

    *lock_running() = Some(child);
    let guard = RunningChildGuard;

    let (timed_out, status, stdout_bytes, stderr_state) = std::thread::scope(|scope| {
        let _writer = scope.spawn(move || {
            let _ = stdin.write_all(&header);
            let _ = stdin.write_all(candidate);
            let _ = stdin.flush();
        });
        let stdout_handle = scope.spawn(move || read_probe_stdout(stdout));
        let stderr_handle = scope.spawn(move || drain_probe_stderr(stderr));

        let mut timed_out = false;
        let status = loop {
            if crate::termination::interrupted() || Instant::now() >= attempt_deadline {
                timed_out = true;
                break reap_running_child();
            }
            let done = {
                let mut slot = lock_running();
                match slot.as_mut().map(std::process::Child::try_wait) {
                    Some(Ok(Some(status))) => {
                        let _ = slot.take();
                        Some(Ok(status))
                    }
                    Some(Ok(None)) => None,
                    Some(Err(err)) => {
                        let _ = slot.take();
                        Some(Err(err))
                    }
                    None => Some(Err(io::Error::other("missing probe child"))),
                }
            };
            if let Some(status) = done {
                break status;
            }
            let wait = attempt_deadline
                .saturating_duration_since(Instant::now())
                .min(PROBE_POLL);
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
        };

        let stdout_bytes = stdout_handle.join().unwrap_or_default();
        let stderr_state = stderr_handle.join().unwrap_or_default();
        (timed_out, status, stdout_bytes, stderr_state)
    });
    drop(guard);

    if timed_out || crate::termination::interrupted() || Instant::now() >= job_deadline {
        return FaultPredicate::Limit;
    }
    let Ok(status) = status else {
        return FaultPredicate::Inconclusive;
    };
    if memory_stop(status, &stderr_state)
        || status.code() == Some(MEMORY_EXIT_CODE)
        || is_resource_signal(status)
    {
        return FaultPredicate::Limit;
    }
    if let Some(predicate) = decode_probe_status(&stdout_bytes) {
        return predicate;
    }
    if aborted(status) {
        return FaultPredicate::Limit;
    }
    FaultPredicate::Inconclusive
}

fn read_probe_stdout(stdout: ChildStdout) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(PROBE_RES_LEN);
    let _ = stdout
        .take((PROBE_RES_LEN + 1) as u64)
        .read_to_end(&mut bytes);
    bytes
}

fn drain_probe_stderr(mut stderr: ChildStderr) -> Unforwarded {
    let mut state = Unforwarded::default();
    let mut buf = [0u8; 1024];
    let overlap = STOP_MARK.len().max(ALLOCATION_FAILURE.len());
    let mut window = Vec::with_capacity(overlap + buf.len());
    loop {
        let read = match stderr.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let chunk = buf.at(..read);
        window.extend_from_slice(chunk);
        if !state.stop_marked && find(&window, STOP_MARK).is_some() {
            state.stop_marked = true;
        }
        if state.from_allocation_failure.is_empty() {
            if let Some(pos) = find(&window, ALLOCATION_FAILURE.as_bytes()) {
                let tail = window.at(pos..);
                let take = tail.len().min(UNFORWARDED_STDERR_BYTES);
                state
                    .from_allocation_failure
                    .extend_from_slice(tail.at(..take));
            }
        } else if state.from_allocation_failure.len() < UNFORWARDED_STDERR_BYTES {
            let room = UNFORWARDED_STDERR_BYTES.saturating_sub(state.from_allocation_failure.len());
            let take = chunk.len().min(room);
            state
                .from_allocation_failure
                .extend_from_slice(chunk.at(..take));
        }
        if window.len() > overlap {
            window.drain(..window.len() - overlap);
        }
    }
    state
}

#[cfg(unix)]
fn is_resource_signal(status: ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    const SIGKILL: i32 = 9;
    const SIGXCPU: i32 = 24;
    const SIGXFSZ: i32 = 25;
    matches!(status.signal(), Some(SIGKILL | SIGXCPU | SIGXFSZ))
}

#[cfg(not(unix))]
fn is_resource_signal(_status: ExitStatus) -> bool {
    false
}

/// Child entry point for `__weavon-report-probe`.
#[cold]
#[inline(never)]
pub(crate) fn serve_report_probe() -> i32 {
    count_from_now();
    end_with_parent();

    let mut stdin = io::stdin().lock();
    let Some(req) = read_probe_header(&mut stdin) else {
        write_probe_status(FaultPredicate::Inconclusive);
        return 0;
    };
    if req.candidate_len > req.memory_limit {
        write_probe_status(FaultPredicate::Limit);
        return 0;
    }
    let Ok(watcher) = Watcher::start(MemoryLimit::from_bytes(req.memory_limit), OnStop::Mark)
    else {
        write_probe_status(FaultPredicate::Inconclusive);
        return 0;
    };
    watcher.arm();

    let mut candidate = Vec::new();
    if stdin
        .take(req.candidate_len.saturating_add(1))
        .read_to_end(&mut candidate)
        .is_err()
        || candidate.len() as u64 != req.candidate_len
    {
        write_probe_status(FaultPredicate::Inconclusive);
        return 0;
    }

    let stage = Arc::new(AtomicU8::new(encode_stage(Stage::Read)));
    let wrote_status = Arc::new(AtomicBool::new(false));
    let hook_stage = Arc::clone(&stage);
    let hook_wrote = Arc::clone(&wrote_status);
    let hook_target = req.target_format;
    std::panic::set_hook(Box::new(move |info| {
        if !hook_wrote.swap(true, Ordering::AcqRel) {
            let sig = Signature {
                target: hook_target,
                stage: decode_stage(hook_stage.load(Ordering::Acquire)).unwrap_or(Stage::Transform),
                code: FaultCode::Panic,
                class: PROBE_PANIC_CLASS,
                site: hash_panic_location(info.location()),
            };
            write_probe_status(FaultPredicate::Reproduced(sig));
        }
        #[cfg(panic = "abort")]
        std::process::exit(62);
    }));

    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_probe_conversion(&req, &candidate, &stage)
    }));

    let Some(peak) = watcher.finish() else {
        loop {
            std::thread::park();
        }
    };
    if peak as u64 > req.memory_limit {
        if !wrote_status.swap(true, Ordering::AcqRel) {
            write_probe_status(FaultPredicate::Limit);
        }
        return 0;
    }

    if !wrote_status.swap(true, Ordering::AcqRel) {
        let predicate = match run {
            Ok(predicate) => predicate,
            Err(_) => FaultPredicate::Reproduced(Signature {
                target: req.target_format,
                stage: decode_stage(stage.load(Ordering::Acquire)).unwrap_or(Stage::Transform),
                code: FaultCode::Panic,
                class: PROBE_PANIC_CLASS,
                site: 0,
            }),
        };
        write_probe_status(predicate);
    }
    0
}

struct DecodedProbeRequest {
    input_format: Format,
    target_format: Format,
    compat: weavon::CompatMode,
    standalone: bool,
    memory_limit: u64,
    attempt_timeout_ms: u64,
    from_name: String,
    to_name: String,
    candidate_len: u64,
}

fn encode_probe_header(
    spec: &ReportProbeSpec<'_>,
    attempt_timeout: Duration,
    candidate_len: usize,
) -> Option<Vec<u8>> {
    let from = spec.from_name.as_bytes();
    let to = spec.to_name.as_bytes();
    if from.len() > PROBE_MAX_FORMAT_NAME || to.len() > PROBE_MAX_FORMAT_NAME {
        return None;
    }
    let timeout_ms = u64::try_from(attempt_timeout.as_millis()).unwrap_or(u64::MAX);
    let mut buf = Vec::with_capacity(40 + from.len() + to.len());
    buf.extend_from_slice(PROBE_REQ_MAGIC);
    buf.push(encode_format(spec.input_format));
    buf.push(encode_format(spec.target_format));
    buf.push(u8::from(!spec.compat.is_native()));
    buf.push(u8::from(spec.standalone));
    buf.extend_from_slice(&spec.memory_limit.bytes().to_le_bytes());
    buf.extend_from_slice(&timeout_ms.to_le_bytes());
    buf.extend_from_slice(&(from.len() as u16).to_le_bytes());
    buf.extend_from_slice(&(to.len() as u16).to_le_bytes());
    buf.extend_from_slice(&(candidate_len as u64).to_le_bytes());
    buf.extend_from_slice(from);
    buf.extend_from_slice(to);
    Some(buf)
}

fn read_probe_header(stdin: &mut impl Read) -> Option<DecodedProbeRequest> {
    let mut fixed = [0u8; 40];
    stdin.read_exact(&mut fixed).ok()?;
    if fixed.at(..8) != PROBE_REQ_MAGIC {
        return None;
    }
    let input_format = decode_format(fixed[8])?;
    let target_format = decode_format(fixed[9])?;
    let compat = match fixed[10] {
        0 => weavon::CompatMode::Native,
        1 => weavon::CompatMode::Pandoc,
        _ => return None,
    };
    if fixed[11] > 1 {
        return None;
    }
    let standalone = fixed[11] == 1;
    let memory_limit = u64::from_le_bytes(fixed.at(12..20).try_into().ok()?);
    let attempt_timeout_ms = u64::from_le_bytes(fixed.at(20..28).try_into().ok()?);
    let from_len = usize::from(u16::from_le_bytes(fixed.at(28..30).try_into().ok()?));
    let to_len = usize::from(u16::from_le_bytes(fixed.at(30..32).try_into().ok()?));
    let candidate_len = u64::from_le_bytes(fixed.at(32..40).try_into().ok()?);
    if from_len > PROBE_MAX_FORMAT_NAME
        || to_len > PROBE_MAX_FORMAT_NAME
        || candidate_len > MAX_INPUT as u64
    {
        return None;
    }
    let mut from_buf = vec![0u8; from_len];
    let mut to_buf = vec![0u8; to_len];
    stdin.read_exact(&mut from_buf).ok()?;
    stdin.read_exact(&mut to_buf).ok()?;
    Some(DecodedProbeRequest {
        input_format,
        target_format,
        compat,
        standalone,
        memory_limit,
        attempt_timeout_ms,
        from_name: String::from_utf8(from_buf).ok()?,
        to_name: String::from_utf8(to_buf).ok()?,
        candidate_len,
    })
}

fn write_probe_status(predicate: FaultPredicate) {
    let mut frame = [0u8; PROBE_RES_LEN];
    frame[..4].copy_from_slice(PROBE_RES_MAGIC);
    match predicate {
        FaultPredicate::Clean => frame[4] = 0,
        FaultPredicate::Limit => frame[4] = 1,
        FaultPredicate::Inconclusive => frame[4] = 2,
        FaultPredicate::Reproduced(sig) => {
            frame[4] = 3;
            frame[5] = encode_format(sig.target);
            frame[6] = encode_stage(sig.stage);
            frame[7] = encode_fault_code(sig.code);
            frame[8..12].copy_from_slice(&sig.class.to_le_bytes());
            frame[12..20].copy_from_slice(&sig.site.to_le_bytes());
        }
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(&frame);
    let _ = out.flush();
}

fn decode_probe_status(bytes: &[u8]) -> Option<FaultPredicate> {
    if bytes.len() != PROBE_RES_LEN || bytes.at(..4) != PROBE_RES_MAGIC {
        return None;
    }
    match bytes[4] {
        0 => Some(FaultPredicate::Clean),
        1 => Some(FaultPredicate::Limit),
        2 => Some(FaultPredicate::Inconclusive),
        3 => Some(FaultPredicate::Reproduced(Signature {
            target: decode_format(bytes[5])?,
            stage: decode_stage(bytes[6])?,
            code: decode_fault_code(bytes[7])?,
            class: u32::from_le_bytes(bytes.at(8..12).try_into().ok()?),
            site: u64::from_le_bytes(bytes.at(12..20).try_into().ok()?),
        })),
        _ => None,
    }
}

fn run_probe_conversion(
    req: &DecodedProbeRequest,
    candidate: &[u8],
    stage: &Arc<AtomicU8>,
) -> FaultPredicate {
    use weavon::pipeline::{PipelineOptions, convert_bytes};
    use weavon::{Context, FormatId, ProgressEvent, PureHost, Reader, WriterOptions, formats};

    let mut context = Context::new(PureHost::sandboxed().boxed());
    context.set_compat_mode(req.compat);
    context.set_source_date_epoch(Some(0));
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    context.set_deadline(Instant::now().checked_add(Duration::from_millis(req.attempt_timeout_ms)));
    let tracked = Arc::clone(stage);
    context.set_progress_sink(Some(Arc::new(move |event: &ProgressEvent| {
        let mapped = match event.stage {
            weavon::Stage::Read => Stage::Read,
            weavon::Stage::Include
            | weavon::Stage::Filter
            | weavon::Stage::Crossref
            | weavon::Stage::Citeproc => Stage::Transform,
            weavon::Stage::Layout => Stage::Layout,
            weavon::Stage::Write => Stage::Write,
            weavon::Stage::Lint | weavon::Stage::Chunk | weavon::Stage::Diff => Stage::Check,
        };
        tracked.store(encode_stage(mapped), Ordering::Release);
    })));

    let case_name = weavon_data::concat2("case.", req.input_format.extension());
    let from = if req.from_name.is_empty() {
        default_reader_name(req.input_format)
    } else {
        req.from_name.as_str()
    };

    let result: weavon::Result<()> = if req.to_name == FormatId::Pdf.as_str() {
        let from_spec = formats::format_spec_with_mode(from, req.compat);
        let Some(reader) = formats::reader_with_mode(&from_spec.name, req.compat) else {
            return FaultPredicate::Inconclusive;
        };
        let mut reader_options = weavon::ReaderOptions::default();
        reader_options.native_features = req.compat.is_native();
        let doc = (|| -> weavon::Result<weavon::ast::Pandoc> {
            reader_options.extensions = from_spec.extensions_with_mode(req.compat)?;
            match reader {
                Reader::Binary(r) => r.read(candidate, &reader_options, &mut context),
                Reader::Text(r) => {
                    let text = std::str::from_utf8(candidate).map_err(|err| {
                        let offset = err.valid_up_to();
                        weavon::Error::Utf8Decoding {
                            source: weavon::shared::text_from(&case_name),
                            offset: offset as u64,
                            byte: candidate.get(offset).copied().unwrap_or(0),
                        }
                    })?;
                    let sources = weavon::Sources(vec![weavon::Source {
                        name: weavon::shared::text_from(&case_name),
                        text: weavon::shared::text_from(text),
                    }]);
                    r.read(&sources, &reader_options, &mut context)
                }
            }
        })();
        match doc {
            Ok(doc) => {
                stage.store(encode_stage(Stage::Layout), Ordering::Release);
                let mut writer_options = WriterOptions::default();
                writer_options.native_features = req.compat.is_native();
                weavon_pdf::write_embedded_pdf_from_writer_options(
                    &doc,
                    &writer_options,
                    &mut context,
                )
                .map(|_| ())
            }
            Err(err) => Err(err),
        }
    } else {
        let mut options = PipelineOptions::new(req.compat, req.to_name.as_str());
        options.from = Some(from.to_owned());
        if req.standalone {
            let to_spec = formats::format_spec_with_mode(req.to_name.as_str(), req.compat);
            let tpl_fmt = crate::template::default_template_format(&to_spec.name);
            let tpl_name = crate::info::template_name(tpl_fmt);
            if let Some(source) =
                crate::template::bundled_template(&tpl_name, tpl_fmt, req.compat.is_native())
            {
                let mut load_partial = |name: &str| {
                    let key = weavon_data::concat2("templates/", name);
                    weavon_data::data_file(&key)
                        .and_then(|bytes| std::str::from_utf8(bytes).ok())
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            weavon::Error::CouldNotFindDataFile(weavon::shared::text_from(&key))
                        })
                };
                if let Ok(compiled) = weavon_templates::Template::compile(
                    &tpl_name,
                    &source,
                    context.limits.max_nesting_depth,
                    &mut load_partial,
                ) {
                    options.writer_options.template = Some(compiled);
                }
            }
        }
        convert_bytes(candidate, Some(&case_name), &options, &mut context).map(|_| ())
    };

    match result {
        Ok(()) => FaultPredicate::Clean,
        Err(err) => {
            let current_stage =
                decode_stage(stage.load(Ordering::Acquire)).unwrap_or(Stage::Transform);
            classify_probe_error(&err, current_stage, req.target_format)
        }
    }
}

fn default_reader_name(format: Format) -> &'static str {
    match format {
        Format::Markdown => "markdown",
        Format::Latex => "latex",
        Format::Html => "html",
        Format::Plain => "plain",
        Format::Json => "json",
        Format::Csv => "csv",
        Format::Docx => "docx",
        Format::Xlsx => "xlsx",
        Format::Pptx => "pptx",
        Format::Pdf => "pdf",
    }
}

fn classify_probe_error(error: &weavon::Error, stage: Stage, target: Format) -> FaultPredicate {
    use weavon::Error;

    if matches!(error, Error::Timeout | Error::Cancelled) || error.native_code() == "E_LIMIT" {
        return FaultPredicate::Limit;
    }
    if matches!(
        error,
        Error::Option(_)
            | Error::UnknownReader(_)
            | Error::UnknownWriter(_)
            | Error::UnsupportedExtension { .. }
    ) {
        return FaultPredicate::Inconclusive;
    }
    let (code, class, detail): (FaultCode, u32, &str) = match error {
        Error::Parse(msg) => (FaultCode::Parse, 1, msg),
        Error::Xml { message, .. } => (FaultCode::Parse, 2, message),
        Error::Utf8Decoding { .. } => (FaultCode::Parse, 3, "utf8"),
        Error::IpynbDecoding(msg) => (FaultCode::Parse, 4, msg),
        Error::InputNotText(msg) => (FaultCode::Parse, 5, msg),
        Error::UnsupportedCharset(msg) => (FaultCode::Parse, 6, msg),
        Error::Format(msg) => (FaultCode::Format, 7, msg),
        Error::Pdf(msg) => (FaultCode::Layout, 8, msg),
        Error::MakePdf(msg) => (FaultCode::Layout, 9, msg),
        Error::ShouldNeverHappen(msg) => (FaultCode::Panic, 10, msg),
        Error::Fatal(msg) => (FaultCode::Panic, 11, msg),
        Error::App(msg) => (FaultCode::Convert, 12, msg),
        Error::Template(msg) => (FaultCode::Convert, 13, msg),
        Error::Citeproc(msg) => (FaultCode::Convert, 14, msg),
        Error::Bibliography { message, .. } => (FaultCode::Convert, 15, message),
        Error::MacroLoop(_) => (FaultCode::Convert, 16, "macro_loop"),
        Error::Some(msg) => (FaultCode::Convert, 17, msg),
        Error::Io(msg) => (FaultCode::Convert, 18, msg),
        Error::FailOnWarning => (FaultCode::Check, 19, "warn"),
        _ => (FaultCode::Convert, 20, error.native_code()),
    };
    FaultPredicate::Reproduced(Signature {
        target,
        stage,
        code,
        class,
        site: hash_normalized_detail(detail),
    })
}

fn fnv1a_step(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
}

fn hash_panic_location(location: Option<&std::panic::Location<'_>>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    if let Some(loc) = location {
        for byte in loc.file().bytes() {
            hash = fnv1a_step(hash, byte);
        }
        hash = fnv1a_step(hash, b':');
        for byte in loc.line().to_le_bytes() {
            hash = fnv1a_step(hash, byte);
        }
        for byte in loc.column().to_le_bytes() {
            hash = fnv1a_step(hash, byte);
        }
    }
    hash
}

const PUBLIC_ERROR_QUOTES: &[&str] = &[
    "pandoc-api-version",
    "meta",
    "blocks",
    "t",
    "c",
    "citationId",
    "citationPrefix",
    "citationSuffix",
    "citationMode",
    "citationNoteNum",
    "citationHash",
    "unMeta",
];

fn hash_normalized_line(hash: &mut u64, emitted: &mut usize, text: &str) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && *emitted < 256 {
        let b = bytes[i];
        if matches!(b, b'\'' | b'"' | b'`') {
            let quote = b;
            let content_start = i + 1;
            i += 1;
            let mut content_end = bytes.len();
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    content_end = i;
                    i += 1;
                    break;
                }
                i += 1;
            }
            if quote == b'"'
                && content_end <= bytes.len()
                && let Ok(inner) = std::str::from_utf8(&bytes[content_start..content_end])
                && PUBLIC_ERROR_QUOTES.contains(&inner)
            {
                for byte in inner.bytes() {
                    *hash = fnv1a_step(*hash, byte.to_ascii_lowercase());
                    *emitted += 1;
                    if *emitted >= 256 {
                        break;
                    }
                }
            } else {
                *hash = fnv1a_step(*hash, b'Q');
                *emitted += 1;
            }
            continue;
        }
        if b == b'0' && matches!(bytes.get(i + 1), Some(b'x' | b'X')) {
            i += 2;
            while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                i += 1;
            }
            *hash = fnv1a_step(*hash, b'H');
            *emitted += 1;
            continue;
        }
        if b.is_ascii_digit() || (b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            if b == b'-' {
                i += 1;
            }
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if matches!(bytes.get(i), Some(b'e' | b'E')) {
                let mut exp = i + 1;
                if matches!(bytes.get(exp), Some(b'+' | b'-')) {
                    exp += 1;
                }
                if bytes.get(exp).is_some_and(u8::is_ascii_digit) {
                    i = exp + 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            *hash = fnv1a_step(*hash, b'N');
            *emitted += 1;
            continue;
        }
        let lower = b.to_ascii_lowercase();
        *hash = fnv1a_step(
            *hash,
            if lower.is_ascii_whitespace() {
                b' '
            } else {
                lower
            },
        );
        *emitted += 1;
        i += 1;
    }
}

fn is_caret_line(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && trimmed.bytes().all(|b| b == b'^')
}

fn is_yaml_snippet_line(line: &str) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if trimmed.starts_with('|') {
        return true;
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && trimmed[digits..].starts_with(" |")
}

fn hash_normalized_detail(text: &str) -> u64 {
    let lines: Vec<&str> = text.lines().collect();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut emitted = 0usize;
    let mut saw_error_at = false;
    let mut idx = 0usize;
    while idx < lines.len() && emitted < 256 {
        let line = lines[idx];
        if is_yaml_snippet_line(line) {
            idx += 1;
            continue;
        }
        if lines.get(idx + 1).is_some_and(|next| is_caret_line(next)) {
            idx += 2;
            continue;
        }
        if is_caret_line(line) {
            idx += 1;
            continue;
        }
        if emitted > 0 {
            hash = fnv1a_step(hash, b'\n');
            emitted += 1;
        }
        if line.starts_with("Error at ") {
            saw_error_at = true;
            hash_normalized_line(&mut hash, &mut emitted, line);
        } else if saw_error_at && let Some(after) = line.strip_prefix("unexpected ") {
            let trimmed = after.trim();
            if trimmed == "end of input" {
                hash_normalized_line(&mut hash, &mut emitted, line);
            } else if trimmed.starts_with("\\end{") && trimmed.ends_with('}') {
                hash_normalized_line(&mut hash, &mut emitted, "unexpected \\end{E}");
            } else if !trimmed.is_empty()
                && trimmed.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                hash_normalized_line(&mut hash, &mut emitted, "unexpected W");
            } else {
                hash_normalized_line(&mut hash, &mut emitted, line);
            }
        } else if let Some(pos) = line.find("Unknown MetaValue constructor ") {
            let prefix_end = pos + "Unknown MetaValue constructor ".len();
            hash_normalized_line(&mut hash, &mut emitted, &line[..prefix_end]);
            hash_normalized_line(&mut hash, &mut emitted, "W");
        } else if let Some(pos) = line.find("], but got ") {
            let prefix_end = pos + "], but got ".len();
            hash_normalized_line(&mut hash, &mut emitted, &line[..prefix_end]);
            hash_normalized_line(&mut hash, &mut emitted, "W");
        } else if let Some(pos) = line.find("undefined alias *") {
            let prefix_end = pos + "undefined alias *".len();
            hash_normalized_line(&mut hash, &mut emitted, &line[..prefix_end]);
            hash_normalized_line(&mut hash, &mut emitted, "K");
        } else if let Some(pos) = line.find("Loop encountered in expanding macro ") {
            let prefix_end = pos + "Loop encountered in expanding macro ".len();
            hash_normalized_line(&mut hash, &mut emitted, &line[..prefix_end]);
            hash_normalized_line(&mut hash, &mut emitted, "M");
        } else if let Some(alias_pos) = line.find(": the alias *") {
            let suffix = line[alias_pos + ": the alias *".len()..]
                .find(' ')
                .map_or("", |sp| &line[alias_pos + ": the alias *".len() + sp..]);
            if let Some(colon_pos) = line[..alias_pos].rfind(": ") {
                hash_normalized_line(&mut hash, &mut emitted, &line[..colon_pos + 2]);
                hash_normalized_line(&mut hash, &mut emitted, "K: the alias *K");
                hash_normalized_line(&mut hash, &mut emitted, suffix);
            } else {
                hash_normalized_line(&mut hash, &mut emitted, line);
            }
        } else if let Some(alias_pos) = line.find(": the aliases add more than ") {
            if let Some(colon_pos) = line[..alias_pos].rfind(": ") {
                hash_normalized_line(&mut hash, &mut emitted, &line[..colon_pos + 2]);
                hash_normalized_line(&mut hash, &mut emitted, "K");
                hash_normalized_line(&mut hash, &mut emitted, &line[alias_pos..]);
            } else {
                hash_normalized_line(&mut hash, &mut emitted, line);
            }
        } else {
            hash_normalized_line(&mut hash, &mut emitted, line);
        }
        idx += 1;
    }
    hash
}

fn encode_format(format: Format) -> u8 {
    FORMATS.iter().position(|f| *f == format).unwrap_or(0) as u8
}

fn decode_format(tag: u8) -> Option<Format> {
    FORMATS.get(usize::from(tag)).copied()
}

fn encode_stage(stage: Stage) -> u8 {
    STAGES.iter().position(|s| *s == stage).unwrap_or(0) as u8
}

fn decode_stage(tag: u8) -> Option<Stage> {
    STAGES.get(usize::from(tag)).copied()
}

fn encode_fault_code(code: FaultCode) -> u8 {
    FAULT_CODES.iter().position(|c| *c == code).unwrap_or(0) as u8
}

fn decode_fault_code(tag: u8) -> Option<FaultCode> {
    FAULT_CODES.get(usize::from(tag)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_error_hash_ignores_quotes_and_coordinates() {
        let a = hash_normalized_detail("unexpected token 'Amberlyn' at line 42, col 10 (0x1a2b)");
        let b = hash_normalized_detail("unexpected token 'a' at line 1, col 2 (0x0)");
        let c = hash_normalized_detail("corrupt central directory");
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn normalized_error_hash_pins_real_reader_faults_and_separates_schema_keys() {
        let yaml_priv = "Error parsing YAML metadata at \"case.md\" (line 1, column 1):\ncase.md:2:9: unexpected ':', quote the value if it contains \": \"\n  |\n2 | title: Amberlyn: Netherford\n  |         ^\n";
        let yaml_syn = "Error parsing YAML metadata at \"case.md\" (line 1, column 1):\ncase.md:2:9: unexpected ':', quote the value if it contains \": \"\n  |\n2 | title: w: w\n  |         ^\n";
        assert_eq!(
            hash_normalized_detail(yaml_priv),
            hash_normalized_detail(yaml_syn)
        );

        let tex_priv = "Error at \"case.tex\" (line 229, column 54):\nunexpected or\n|\\parbox| or the |minipage|\n          ^\n";
        let tex_syn =
            "Error at \"case.tex\" (line 2, column 11):\nunexpected w\n|\\parbox| w\n          ^\n";
        assert_eq!(
            hash_normalized_detail(tex_priv),
            hash_normalized_detail(tex_syn)
        );

        let missing_meta = "JSON parse error: Error in $: key \"meta\" not found";
        let missing_blocks = "JSON parse error: Error in $: key \"blocks\" not found";
        assert_ne!(
            hash_normalized_detail(missing_meta),
            hash_normalized_detail(missing_blocks)
        );

        let bad_meta_a =
            "JSON parse error: Error in $.meta[0][1]: Unknown MetaValue constructor SecretMeta";
        let bad_meta_b = "JSON parse error: Error in $.meta[0][1]: Unknown MetaValue constructor w";
        assert_eq!(
            hash_normalized_detail(bad_meta_a),
            hash_normalized_detail(bad_meta_b)
        );
    }

    #[test]
    fn resource_errors_map_to_limit_never_reproduced() {
        assert_eq!(
            classify_probe_error(&weavon::Error::Timeout, Stage::Read, Format::Html),
            FaultPredicate::Limit
        );
        assert_eq!(
            classify_probe_error(&weavon::Error::Cancelled, Stage::Write, Format::Html),
            FaultPredicate::Limit
        );
    }

    #[test]
    fn expired_deadline_returns_limit_without_spawning_child() {
        let spec = ReportProbeSpec {
            input_format: Format::Json,
            target_format: Format::Html,
            from_name: "json",
            to_name: "html",
            compat: weavon::CompatMode::Native,
            standalone: false,
            memory_limit: MemoryLimit::from_bytes(64 << 20),
            attempt_timeout: Duration::from_secs(5),
        };
        assert_eq!(
            run_report_probe(&spec, b"{}", Instant::now()),
            FaultPredicate::Limit
        );
    }
}
