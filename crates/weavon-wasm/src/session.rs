//! What a host gives to one operation of [`crate::api`].
//!
//! The WebAssembly module, the Node.js addon and the Python extension run the
//! same operations. Each one makes a [`Session`] from its own callbacks.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::Instant;

use weavon_ast::Text;
use weavon_core::{
    CancelToken, CompatMode, Context, ConversionLimits, Error, FetchRequest, FetchResponse, Host,
    LentHost, PathKind, ProgressEvent, ProgressSink, PureHost,
};

use crate::api::{MAX_INPUT_BYTES, MAX_NESTING_DEPTH, MAX_OUTPUT_BYTES};

#[cfg(feature = "editor")]
pub use weavon_office::edit::calculation::{Calculator, Request, Response};

#[cfg(feature = "editor")]
thread_local! {
    static CALCULATOR: std::cell::Cell<Option<&'static dyn Calculator>> = const { std::cell::Cell::new(None) };
}

/// Install the host calculator for this worker's subsequent editor calls.
#[cfg(feature = "editor")]
pub fn set_editor_calculator(service: &'static dyn Calculator) {
    CALCULATOR.set(Some(service));
}

#[cfg(feature = "editor")]
pub(crate) fn editor_calculator() -> Option<&'static dyn Calculator> {
    CALCULATOR.get()
}

const WASM_ARCHIVE_BYTES: u64 = 4 * MAX_INPUT_BYTES as u64;

/// Reads the file at a path, of at most the given number of bytes.
pub type ReadFile = Box<dyn FnMut(&str, usize) -> io::Result<Vec<u8>> + Send>;
/// Fetches an `http` or `https` URL.
pub type Fetch = Box<dyn FnMut(&FetchRequest<'_>) -> weavon_core::Result<FetchedBody> + Send>;
/// Runs the filter with the given index on a document in the Pandoc JSON format.
pub type DocumentFilter = Box<dyn FnMut(usize, &str) -> Result<String, String> + Send>;

/// The answer of a [`Fetch`] callback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchedBody {
    /// The bytes of the body.
    pub body: Vec<u8>,
    /// The value of the `Content-Type` header.
    pub content_type: Option<Text>,
}

/// The callbacks of the host. A callback that is `None` keeps that access off.
#[derive(Default)]
pub struct Hooks {
    /// Gives a file that the document, a template or a citation names.
    pub read_file: Option<ReadFile>,
    /// Gives a remote resource that the document names.
    pub fetch: Option<Fetch>,
    /// Runs the `host` filters of the request.
    pub filter: Option<DocumentFilter>,
}

/// The callbacks of a JavaScript host. `HostCalls` in `js/weavon.mjs` has
/// the same numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Callback {
    /// The payload is a path, and the argument is the largest size.
    ReadFile = 1,
    /// The payload is a URL, and the argument is the largest size.
    Fetch = 2,
    /// The payload is a document, and the argument is the index of the filter.
    Filter = 3,
    /// The payload is a progress event in JSON.
    Progress = 4,
}

/// The reply of a [`Callback`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The bytes, and the content type of a fetched resource.
    Data(Vec<u8>, Option<Text>),
    /// The message of the error in the callback.
    Failed(String),
    /// The callback has no data for the payload.
    NotFound(String),
}

impl Reply {
    /// Makes a reply from the fields that `HostCalls` gives.
    pub fn new(status: i32, body: Vec<u8>, info: &[u8]) -> Self {
        let info = String::from_utf8_lossy(info).into_owned();
        match status {
            0 => Reply::Data(body, (!info.is_empty()).then(|| info.into())),
            2 => Reply::NotFound(info),
            _ => Reply::Failed(info),
        }
    }

    fn into_result(self) -> Result<(Vec<u8>, Option<Text>), String> {
        match self {
            Reply::Data(body, info) => Ok((body, info)),
            Reply::Failed(message) | Reply::NotFound(message) => Err(message),
        }
    }
}

/// Runs a callback with its argument and its payload.
pub type CallHost = Arc<dyn Fn(Callback, u32, &str) -> Reply + Send + Sync>;

/// The settings, the callbacks and the binary inputs of one operation.
pub struct Session {
    /// The limits of the conversion.
    pub limits: ConversionLimits,
    cancel_token: CancelToken,
    can_fetch: bool,
    wasm: bool,
    /// Stops the operation with [`crate::api::CODE_TIMEOUT`]. It must be
    /// `None` on `wasm32-unknown-unknown`, which has no clock.
    pub deadline: Option<Instant>,
    /// Receives an event at the start of each stage.
    pub progress: Option<Arc<dyn ProgressSink>>,
    /// The callbacks of the host.
    pub hooks: Hooks,
    /// Request fields as bytes, by field name (`input`, `old`, `new`,
    /// `reference_doc`) or as `media/PATH`, `files/PATH` and
    /// `filters/INDEX`. A native host uses them in place of base64 text.
    pub parts: BTreeMap<String, Vec<u8>>,
}

impl Session {
    /// Returns a session with the default limits of the WebAssembly module.
    pub fn wasm() -> Self {
        let mut conversion = ConversionLimits::restricted();
        let limits = &mut conversion.limits;
        limits.max_input_size = MAX_INPUT_BYTES as u64;
        limits.max_output_size = MAX_OUTPUT_BYTES as u64;
        limits.max_resource_size = MAX_INPUT_BYTES as u64;
        limits.max_embedded_size = MAX_OUTPUT_BYTES as u64;
        limits.max_archive_size = limits.max_archive_size.min(WASM_ARCHIVE_BYTES);
        limits.max_nesting_depth = MAX_NESTING_DEPTH;
        let mut session = Self::with_limits(conversion);
        session.wasm = true;
        session
    }

    /// Returns a session with [`ConversionLimits::restricted`] and the given
    /// nesting depth, for a host that runs native code.
    pub fn library(max_nesting_depth: usize) -> Self {
        let mut conversion = ConversionLimits::restricted();
        conversion.limits.max_nesting_depth = max_nesting_depth;
        Self::with_limits(conversion)
    }

    fn with_limits(limits: ConversionLimits) -> Self {
        Session {
            limits,
            cancel_token: CancelToken::new(),
            can_fetch: false,
            wasm: false,
            deadline: None,
            progress: None,
            hooks: Hooks::default(),
            parts: BTreeMap::new(),
        }
    }

    /// Returns the token that stops the operation with
    /// [`crate::api::CODE_CANCELLED`]. Only this operation has the token. A
    /// caller can use its own token for more than one operation, so the host
    /// cancels this token when it sees a cancel of the caller.
    pub fn cancel_token(&self) -> CancelToken {
        self.cancel_token.clone()
    }

    /// Takes each callback whose bit `1 << callback` is in `offered` from
    /// `call`. An error in the progress callback cancels the operation.
    pub fn set_host(&mut self, offered: u32, call: &CallHost) {
        let ask = |callback: Callback| {
            let call = Arc::clone(call);
            (offered & (1 << callback as u32) != 0).then_some(
                move |argument: usize, payload: &str| {
                    call(
                        callback,
                        u32::try_from(argument).unwrap_or(u32::MAX),
                        payload,
                    )
                },
            )
        };
        self.hooks.read_file = ask(Callback::ReadFile).map(|ask| {
            Box::new(
                move |path: &str, max_bytes: usize| match ask(max_bytes, path) {
                    Reply::Data(body, _) => Ok(body),
                    Reply::Failed(message) => Err(io::Error::other(format!("{path}: {message}"))),
                    Reply::NotFound(_) => Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("{path}: does not exist"),
                    )),
                },
            ) as ReadFile
        });
        self.hooks.fetch = ask(Callback::Fetch).map(|ask| {
            Box::new(move |request: &FetchRequest<'_>| {
                let max_bytes = usize::try_from(request.max_bytes).unwrap_or(usize::MAX);
                match ask(max_bytes, request.url).into_result() {
                    Ok((body, content_type)) => Ok(FetchedBody { body, content_type }),
                    Err(message) => Err(Error::Http {
                        url: request.url.into(),
                        message: message.into(),
                    }),
                }
            }) as Fetch
        });
        self.hooks.filter = ask(Callback::Filter).map(|ask| {
            Box::new(move |index: usize, document: &str| {
                let (body, _) = ask(index, document).into_result()?;
                String::from_utf8(body).map_err(|_| "the filter output is not valid UTF-8".into())
            }) as DocumentFilter
        });
        if let Some(ask) = ask(Callback::Progress) {
            let token = self.cancel_token();
            self.progress = Some(Arc::new(move |event: &ProgressEvent| {
                if token.is_cancelled() {
                    return;
                }
                let payload = serde_json::json!({
                    "stage": event.stage.as_str(),
                    "message": event.message,
                });
                if ask(0, &payload.to_string()).into_result().is_err() {
                    token.cancel();
                }
            }));
        }
    }

    pub(crate) fn input_budget(&self, current: u64, requested: usize) -> u64 {
        let requested = requested as u64;
        if self.wasm && current == MAX_INPUT_BYTES as u64 {
            requested
        } else {
            current.min(requested)
        }
    }

    pub(crate) fn set_input_budget(&mut self, bytes: usize) {
        self.limits.limits.max_input_size =
            self.input_budget(self.limits.limits.max_input_size, bytes);
        self.limits.limits.max_resource_size =
            self.input_budget(self.limits.limits.max_resource_size, bytes);
        let limits = &mut self.limits.limits;
        if self.wasm && limits.max_archive_size == WASM_ARCHIVE_BYTES {
            limits.max_archive_size = WASM_ARCHIVE_BYTES.max(4 * limits.max_input_size);
        }
    }

    pub(crate) fn archive_part_limit(&self) -> u64 {
        let limits = &self.limits.limits;
        if self.wasm && limits.max_output_size == MAX_OUTPUT_BYTES as u64 {
            limits
                .max_output_size
                .max(limits.max_input_size.saturating_mul(2))
        } else {
            limits.max_output_size
        }
    }

    pub(crate) fn editor_input(&mut self) -> Result<Vec<u8>, &'static str> {
        if self.parts.len() != 1 {
            return Err("editor.v1 needs one binary input part.");
        }
        let bytes = self.parts.remove("input").ok_or("Missing input part.")?;
        if bytes.len() > self.max_input_bytes().min(MAX_INPUT_BYTES) {
            return Err("The document exceeds the editor input limit.");
        }
        Ok(bytes)
    }

    pub(crate) fn max_input_bytes(&self) -> usize {
        usize::try_from(self.limits.limits.max_input_size).unwrap_or(usize::MAX)
    }

    pub(crate) fn max_output_bytes(&self) -> usize {
        usize::try_from(self.limits.limits.max_output_size).unwrap_or(usize::MAX)
    }

    /// Makes the context of the operation. `files` are the virtual files that
    /// the conversion can read. `source_date_epoch` is also the only
    /// environment variable of the host, because the LaTeX writer reads it there.
    pub fn context(
        &mut self,
        mode: CompatMode,
        source_date_epoch: Option<i64>,
        files: BTreeMap<Text, Vec<u8>>,
    ) -> Context {
        let mut memory = PureHost::sandboxed();
        memory.files = files;
        if let Some(epoch) = source_date_epoch {
            memory
                .environment
                .insert("SOURCE_DATE_EPOCH".into(), epoch.to_string().into());
        }
        self.can_fetch = self.hooks.fetch.is_some();
        let host = HookHost {
            memory,
            read_file: self.hooks.read_file.take(),
            fetch: self.hooks.fetch.take(),
            max_bytes: usize::try_from(self.limits.limits.max_resource_size).unwrap_or(usize::MAX),
            read_ahead: None,
        };
        let mut context = Context::new(Box::new(host));
        context.set_conversion_limits(self.limits);
        context.set_compat_mode(mode);
        context.set_deadline(self.deadline);
        context.set_cancel_token(Some(self.cancel_token()));
        context.set_progress_sink(self.progress.clone());
        if source_date_epoch.is_some() {
            context.set_source_date_epoch(source_date_epoch);
        }
        context
    }

    /// Runs `write`, which writes a PDF with a context of this session. The
    /// PDF writer refuses each remote image in a sandbox, so `write` runs
    /// outside the sandbox when the host has a [`Hooks::fetch`] callback.
    pub fn with_remote_images<T>(
        &self,
        context: &mut Context,
        write: impl FnOnce(&mut Context) -> T,
    ) -> T {
        if self.can_fetch {
            context.with_host_layer(|host| Box::new(PdfHost(host)), write)
        } else {
            write(context)
        }
    }
}

struct PdfHost(LentHost);

impl Host for PdfHost {
    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        if name == "WEAVON_NO_SYSTEM_FONTS" {
            return Some("1".into());
        }
        self.0.environment_variable(name)
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.0.read_file(path)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.0.read_file_limited(path, max_bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.0.file_exists(path)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        self.0.path_kind(path, follow_links)
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> weavon_core::Result<FetchResponse> {
        self.0.fetch(request)
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> weavon_core::Result<(Vec<u8>, Option<Text>)> {
        self.0.fetch_url(url, headers)
    }

    fn create_temporary_directory(&mut self, _parent: &str, _template: &str) -> io::Result<Text> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "the sandbox does not permit external programs",
        ))
    }
}

struct HookHost {
    memory: PureHost,
    read_file: Option<ReadFile>,
    fetch: Option<Fetch>,
    max_bytes: usize,
    read_ahead: Option<(String, Vec<u8>)>,
}

impl Host for HookHost {
    fn is_sandboxed(&self) -> bool {
        self.memory.is_sandboxed()
    }

    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        self.memory.environment_variable(name)
    }

    fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        self.memory.write_file(path, contents)
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.read_file_limited(path, self.max_bytes)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        let limit = max_bytes.min(self.max_bytes);
        let bytes = match (self.read_ahead.take(), &mut self.read_file) {
            (Some((found, bytes)), _) if found == path => bytes,
            (_, Some(read)) if !self.memory.file_exists(path) => read(path, limit)?,
            _ => return self.memory.read_file_limited(path, max_bytes),
        };
        if bytes.len() > limit {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("the file is larger than {limit} bytes"),
            ));
        }
        Ok(bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        if self.memory.file_exists(path) {
            return true;
        }
        let Some(read) = &mut self.read_file else {
            return false;
        };
        self.read_ahead = read(path, self.max_bytes)
            .ok()
            .map(|bytes| (path.to_owned(), bytes));
        self.read_ahead.is_some()
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        match self.memory.path_kind(path, follow_links)? {
            PathKind::Missing if self.file_exists(path) => Ok(PathKind::File),
            kind => Ok(kind),
        }
    }

    fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        self.memory.list_directory(path)
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> weavon_core::Result<FetchResponse> {
        let Some(fetch) = &mut self.fetch else {
            return self.memory.fetch(request);
        };
        let failure = |message: String| Error::Http {
            url: request.url.into(),
            message: message.into(),
        };
        if !is_http_url(request.url) {
            return Err(failure("only http and https URLs are permitted".to_owned()));
        }
        let max_bytes = request.max_bytes.min(self.max_bytes as u64);
        let mut limited = *request;
        limited.max_bytes = max_bytes;
        let FetchedBody { body, content_type } = fetch(&limited)?;
        if body.len() as u64 > max_bytes {
            return Err(failure(format!("the response exceeds {max_bytes} bytes")));
        }
        Ok(FetchResponse {
            status: 200,
            body,
            content_type,
            final_url: request.url.into(),
            location: None,
        })
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> weavon_core::Result<(Vec<u8>, Option<Text>)> {
        let response = self.fetch(&FetchRequest::new(url, headers))?;
        Ok((response.body, response.content_type))
    }
}

fn is_http_url(url: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
    })
}
