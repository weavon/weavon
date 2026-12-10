mod files;
mod lent;
mod native;
mod net;
mod policy;
mod recording;
mod scoped;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use weavon_ast::Text;

use crate::compat::CompatMode;
use crate::control::{CancelToken, ProgressEvent, ProgressSink};
use crate::diagnostics::Diagnostic;
use crate::error::{Error, Result};
use crate::logging::{LogMessage, Verbosity};
use crate::spans::{SourceMap, SpanTable};

pub use files::{
    PureHost, canonicalize_real_path, is_safe_media_segment, open_regular_nofollow,
    read_real_file_limited, read_regular_nofollow_file, write_real_media_file,
};
pub use lent::LentHost;
pub use native::{ConfiguredNativeHost, NativeHost, NetworkPolicy};
pub use net::{
    AddressPolicy, NetworkGuard, check_address, effective_address_policy, follow_redirects,
    resolve_redirect, resolve_resource_url,
};
pub use policy::{CapabilityPolicy, PolicyHost};
pub use recording::{DependencyLog, ReadDigest, RecordingHost};
pub use scoped::ScopedNativeHost;

/// A point in time with the local time zone offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Timestamp {
    /// The seconds since 1970-01-01 00:00:00 UTC.
    pub unix_seconds: i64,
    /// The nanoseconds in the current second.
    pub nanoseconds: u32,
    /// The offset of local time from UTC, in minutes.
    pub utc_offset_minutes: i32,
}

/// The kind of the file system object at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    /// No object is at the path. A symbolic link to nothing is missing when
    /// the query follows links.
    Missing,
    /// An object that is not a directory or a symbolic link, for example a
    /// regular file or a device.
    File,
    /// A directory.
    Directory,
    /// A symbolic link. Only a query that does not follow links gives it.
    SymbolicLink,
}

/// The times of a file system object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathTimes {
    /// The time of the last change of the contents.
    pub modified: Timestamp,
    /// The time of the last read.
    pub accessed: Timestamp,
}

/// The program and settings for one child process.
#[derive(Debug)]
pub struct ProcessRequest<'a> {
    /// The program name or path.
    pub program: &'a str,
    /// The command-line arguments, without the program name.
    pub arguments: &'a [Text],
    /// The bytes to write to standard input.
    pub input: &'a [u8],
    /// The child working directory. `None` uses the host directory.
    pub working_directory: Option<&'a str>,
    /// Child environment changes. A value of `None` removes the variable.
    pub environment: &'a [(Text, Option<Text>)],
    /// The maximum number of standard output bytes. `None` sets no limit.
    pub max_stdout_bytes: Option<u64>,
    /// The maximum number of standard error bytes. `None` sets no limit.
    pub max_stderr_bytes: Option<u64>,
}

/// The result of a process that ran to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    /// The exit code: 0 for success. A process that a signal stopped has the
    /// negative signal number, as in Haskell.
    pub exit_code: i32,
    /// The bytes that the process wrote to standard output.
    pub stdout: Vec<u8>,
    /// The bytes that the process wrote to standard error.
    pub stderr: Vec<u8>,
}

/// One HTTP or HTTPS request of [`Host::fetch`].
///
/// ```
/// use weavon_core::FetchRequest;
///
/// let request = FetchRequest::new("https://example.org/a.png", &[]);
/// assert_eq!(request.max_redirects, 10);
/// assert_eq!(request.no_redirects().max_redirects, 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchRequest<'a> {
    /// The absolute `http` or `https` URL.
    pub url: &'a str,
    /// The request headers, as name and value.
    pub headers: &'a [(Text, Text)],
    /// The largest permitted body size in bytes.
    pub max_bytes: u64,
    /// The longest permitted time for the full request. `None` sets no limit.
    pub timeout: Option<std::time::Duration>,
    /// The longest permitted time without receiving data from the server
    /// (and the connection timeout cap). `None` sets no idle limit.
    pub idle_timeout: Option<std::time::Duration>,
    /// The largest number of redirects that the host follows. With 0, a
    /// redirect response is the result, with its `Location` in
    /// [`FetchResponse::location`].
    pub max_redirects: u32,
    /// The network addresses that the request can reach. A host that sends
    /// requests to the network applies it to each hop.
    pub addresses: AddressPolicy,
}

impl<'a> FetchRequest<'a> {
    /// The default number of redirects that a fetch follows.
    pub const DEFAULT_MAX_REDIRECTS: u32 = 10;

    /// The default largest body size: 1 GiB, the default of
    /// [`Limits::max_resource_size`].
    pub const DEFAULT_MAX_BYTES: u64 = 1 << 30;

    /// Default idle/no-data timeout matching <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->'s 30-second response
    /// timeout.
    pub const DEFAULT_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

    /// Default idle/no-data timeout for interactive native-mode CLI requests.
    pub const NATIVE_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

    /// Makes a request with the default limits: 1 GiB, a time limit of
    /// 300 seconds, a 30-second idle timeout, and 10 redirects.
    pub fn new(url: &'a str, headers: &'a [(Text, Text)]) -> Self {
        FetchRequest {
            url,
            headers,
            max_bytes: Self::DEFAULT_MAX_BYTES,
            timeout: Some(std::time::Duration::from_secs(300)),
            idle_timeout: Some(Self::DEFAULT_IDLE_TIMEOUT),
            max_redirects: Self::DEFAULT_MAX_REDIRECTS,
            addresses: AddressPolicy::Any,
        }
    }

    /// Returns the same request with the idle timeout `idle_timeout`.
    #[must_use]
    pub fn with_idle_timeout(self, idle_timeout: Option<std::time::Duration>) -> Self {
        FetchRequest {
            idle_timeout,
            ..self
        }
    }

    /// Returns the same request with the address policy `addresses`.
    #[must_use]
    pub fn with_addresses(self, addresses: AddressPolicy) -> Self {
        FetchRequest { addresses, ..self }
    }

    /// Returns the same request for one hop: the host does not follow a
    /// redirect.
    #[must_use]
    pub fn no_redirects(self) -> Self {
        FetchRequest {
            max_redirects: 0,
            ..self
        }
    }
}

/// The response of [`Host::fetch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    /// The HTTP status code of the last response.
    pub status: u16,
    /// The body of the last response.
    pub body: Vec<u8>,
    /// The value of the `Content-Type` header, if any.
    pub content_type: Option<Text>,
    /// The URL of the last response, after each followed redirect.
    pub final_url: Text,
    /// The absolute target of a redirect response that the host did not
    /// follow. `None` for each other response.
    pub location: Option<Text>,
}

impl FetchResponse {
    /// Returns `true` for a status from 200 to 299.
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Returns `true` for a status from 300 to 399 with a target.
    pub fn is_redirect(&self) -> bool {
        (300..400).contains(&self.status) && self.location.is_some()
    }
}

/// The services that a conversion gets from its environment.
///
/// A reader or a writer must not use the file system, the network, the clock
/// or a random source directly. It calls the [`Context`], and the context
/// calls the host. [`NativeHost`] gives access to the real system.
/// [`PureHost`] gives access to memory only.
///
/// Each method has a default that reports "not supported", so that a new
/// method does not break a host.
pub trait Host: Send {
    /// Returns `true` if the host runs the conversion in sandbox mode.
    fn is_sandboxed(&self) -> bool {
        false
    }

    /// Reads a file.
    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        Err(files::unsupported(path))
    }

    /// Reads a file of at most `max_bytes` bytes. A larger file gives an
    /// error of the kind [`io::ErrorKind::FileTooLarge`]. A host with
    /// access to real files stops the read after `max_bytes + 1` bytes;
    /// the default reads the whole file first.
    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        let bytes = self.read_file(path)?;
        if bytes.len() > max_bytes {
            return Err(files::too_large(max_bytes));
        }
        Ok(bytes)
    }

    /// Reads a font file of at most `max_bytes` bytes for a font loader.
    ///
    /// A host that limits file access can permit a font file here only, so
    /// that an image, an include or a package of a document cannot read
    /// it. The default calls [`Host::read_file_limited`].
    fn read_font(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.read_file_limited(path, max_bytes)
    }

    /// Reads a regular file, rejecting directories, FIFOs, sockets, and devices
    /// on the opened file handle without blocking. When `max_bytes` is `Some`,
    /// stops after `max_bytes + 1` bytes.
    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        match max_bytes {
            Some(limit) => self.read_file_limited(path, limit),
            None => self.read_file(path),
        }
    }

    /// Returns `true` when the file exists.
    fn file_exists(&mut self, _path: &str) -> bool {
        false
    }

    /// Writes a file.
    fn write_file(&mut self, path: &str, _contents: &[u8]) -> io::Result<()> {
        Err(files::unsupported(path))
    }

    /// Writes a media file at safe relative POSIX path `rel_path` inside `root_dir`,
    /// creating intermediate subdirectories and refusing to traverse or overwrite symlinks.
    fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> io::Result<()> {
        files::validate_relative_media_path(rel_path)?;
        let root = files::media_root(root_dir)?;
        let full = if root.ends_with(files::SEPARATORS) {
            format!("{root}{rel_path}")
        } else {
            format!("{root}/{rel_path}")
        };
        if let Some((parent, _)) = full.rsplit_once('/')
            && !parent.is_empty()
            && let Err(err) = self.create_directory(parent, true)
            && err.kind() != io::ErrorKind::Unsupported
        {
            return Err(err);
        }
        self.write_file(&full, contents)
    }

    /// Fetches a URL. Returns the body and the content type.
    fn fetch_url(
        &mut self,
        url: &str,
        _headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        Err(Error::Http {
            url: crate::shared::text_from(url),
            message: crate::shared::text_from("network access is not available"),
        })
    }

    /// Returns `true` when [`Host::fetch`] sends one request for a request
    /// with [`FetchRequest::max_redirects`] 0 and gives a redirect response
    /// as the result. [`PolicyHost`] needs that to check each redirect
    /// target. The default is `false`, because the default [`Host::fetch`]
    /// calls [`Host::fetch_url`], which can follow redirects that no check
    /// sees.
    fn supports_single_hop_fetch(&self) -> bool {
        false
    }

    /// Fetches an `http` or `https` URL with limits, and gives the status
    /// and the redirect target.
    ///
    /// A host that checks URLs, for example [`PolicyHost`], calls the inner
    /// host with [`FetchRequest::max_redirects`] 0 and follows each
    /// redirect itself, so that it checks each URL.
    ///
    /// The default calls [`Host::fetch_url`], so that a host that has only
    /// `fetch_url` keeps its behaviour. Its response has the status 200.
    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        let (body, content_type) = self.fetch_url(request.url, request.headers)?;
        if body.len() as u64 > request.max_bytes {
            return Err(Error::Http {
                url: crate::shared::text_from(request.url),
                message: crate::shared::text_owned(format!(
                    "the response exceeds {} bytes",
                    request.max_bytes
                )),
            });
        }
        Ok(FetchResponse {
            status: 200,
            body,
            content_type,
            final_url: crate::shared::text_from(request.url),
            location: None,
        })
    }

    /// Returns the current time.
    fn current_time(&mut self) -> Timestamp {
        Timestamp::default()
    }

    /// Returns `count` random bytes.
    fn random_bytes(&mut self, count: usize) -> Vec<u8> {
        vec![0; count]
    }

    /// Returns the value of an environment variable.
    fn environment_variable(&mut self, _name: &str) -> Option<Text> {
        None
    }

    /// Shows a log message to the user. The context calls this method only
    /// for a message that the verbosity level permits.
    fn show_log_message(&mut self, _message: &LogMessage) {}

    /// Shows the standard error output of a child process to the user, as
    /// Pandoc passes it through.
    fn show_process_stderr(&mut self, _bytes: &[u8]) {}

    /// Returns the names of the entries of a directory, without `.` and `..`,
    /// in the order of the system.
    fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        Err(files::unsupported(path))
    }

    /// Makes a directory. With `parents`, also makes each missing parent and
    /// accepts a directory that exists.
    fn create_directory(&mut self, path: &str, _parents: bool) -> io::Result<()> {
        Err(files::unsupported(path))
    }

    /// Removes a file.
    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        Err(files::unsupported(path))
    }

    /// Removes a directory. Without `recursive`, the directory must be empty.
    fn remove_directory(&mut self, path: &str, _recursive: bool) -> io::Result<()> {
        Err(files::unsupported(path))
    }

    /// Gives a file or a directory a new path.
    fn rename(&mut self, from: &str, _to: &str) -> io::Result<()> {
        Err(files::unsupported(from))
    }

    /// Copies a file with its permissions. The copy replaces a file at `to`.
    fn copy_file(&mut self, from: &str, _to: &str) -> io::Result<()> {
        Err(files::unsupported(from))
    }

    /// Returns the kind of the object at a path. With `follow_links`, the
    /// result is the kind of the object that a symbolic link points to.
    fn path_kind(&mut self, path: &str, _follow_links: bool) -> io::Result<PathKind> {
        Err(files::unsupported(path))
    }

    /// Returns `true` when a regular file is at the path. A symbolic link,
    /// a directory, a device and a FIFO give `false`, so a read cannot
    /// follow a link or wait for a writer. The default asks
    /// [`Host::path_kind`] without following links.
    fn is_regular_file(&mut self, path: &str) -> io::Result<bool> {
        Ok(self.path_kind(path, false)? == PathKind::File)
    }

    /// Returns the modification and access times of a file or a directory.
    fn path_times(&mut self, path: &str) -> io::Result<PathTimes> {
        Err(files::unsupported(path))
    }

    /// Returns the absolute form of a path with each symbolic link and each
    /// `.` and `..` part resolved. A host without real files has no links
    /// and gives an error of the kind [`io::ErrorKind::Unsupported`].
    fn canonical_path(&mut self, path: &str) -> io::Result<Text> {
        Err(files::unsupported(path))
    }

    /// Returns the absolute path of the working directory.
    fn working_directory(&mut self) -> io::Result<Text> {
        Err(files::not_available("the working directory"))
    }

    /// Changes the working directory.
    fn set_working_directory(&mut self, path: &str) -> io::Result<()> {
        Err(files::unsupported(path))
    }

    /// Returns each environment variable with its value.
    fn environment(&mut self) -> io::Result<Vec<(Text, Text)>> {
        Err(files::not_available("the environment"))
    }

    /// Sets an environment variable, or removes it when `value` is `None`.
    fn set_environment_variable(&mut self, name: &str, _value: Option<&str>) -> io::Result<()> {
        Err(files::not_available(name))
    }

    /// Runs a program with arguments, writes `input` to its standard input,
    /// and waits for its end. The system search path finds `program`.
    fn run_process(
        &mut self,
        program: &str,
        _arguments: &[Text],
        _input: &[u8],
    ) -> io::Result<ProcessOutput> {
        Err(files::not_available(program))
    }

    /// Runs a child process with optional directory, environment, and output limits.
    ///
    /// Hosts that implement only `run_process` accept requests with no overrides.
    fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput> {
        if request.working_directory.is_none()
            && request.environment.is_empty()
            && request.max_stdout_bytes.is_none()
            && request.max_stderr_bytes.is_none()
        {
            self.run_process(request.program, request.arguments, request.input)
        } else {
            Err(files::not_available(request.program))
        }
    }

    /// Runs a child process bounded by an optional wall-clock `deadline` and
    /// `cancel` token, terminating the child if either fires before exit.
    ///
    /// The default delegates to [`Host::run_process_with`].
    fn run_process_until(
        &mut self,
        request: &ProcessRequest<'_>,
        deadline: Option<Instant>,
        cancel: Option<&CancelToken>,
    ) -> io::Result<ProcessOutput> {
        let _ = (deadline, cancel);
        self.run_process_with(request)
    }

    /// Runs a child process bounded by an optional stdout idle timeout
    /// `idle_timeout`, terminating the child if no stdout byte arrives for that
    /// duration.
    ///
    /// The default delegates to [`Host::run_process_with`].
    fn run_process_with_idle(
        &mut self,
        request: &ProcessRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> io::Result<ProcessOutput> {
        let _ = idle_timeout;
        self.run_process_with(request)
    }

    /// Makes a new directory in `parent` whose name starts with `template`,
    /// and returns its path.
    fn create_temporary_directory(&mut self, parent: &str, _template: &str) -> io::Result<Text> {
        Err(files::unsupported(parent))
    }

    /// Returns the processor time that the process used.
    fn processor_time(&mut self) -> io::Result<std::time::Duration> {
        Err(files::not_available("the processor time"))
    }
}

/// Limits that protect the program from hostile input.
///
/// Pandoc has no such limits. The defaults are high enough that a normal
/// document does not reach them.
///
/// A reader or a writer can use recursion that is as deep as the document.
/// The default nesting limit is safe on a thread with a 2 MB stack. The
/// `weavon` program runs on a thread with a large stack and raises the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest nesting depth of blocks and inlines that a reader accepts.
    pub max_nesting_depth: usize,
    /// The largest total size, in bytes, of the entries that a reader extracts from one archive.
    pub max_archive_size: u64,
    /// The largest number of entries that a reader accepts in one archive.
    pub max_archive_entries: usize,
    /// The largest size, in bytes, of one fetched resource.
    pub max_resource_size: u64,
    /// The largest total size, in bytes, that resource embedding adds.
    pub max_embedded_size: u64,
    /// The largest number of table cells and columns that a reader makes for
    /// one document without input text for each one. One span attribute can
    /// ask for them; Pandoc has no limit.
    pub max_table_cells: usize,
    /// The largest size, in bytes, of one input that a reader accepts: a
    /// file, standard input, or an archive file before the reader opens it.
    pub max_input_size: u64,
    /// The largest permitted output size in bytes.
    pub max_output_size: u64,
    /// The base budget, in tokens, of all macro expansions of the LaTeX
    /// reader in one document. The reader adds 20 tokens to the budget for
    /// each token of the input, so that the work stays linear in the input.
    /// A document that uses the budget stops with a macro loop error.
    pub max_macro_expansions: usize,
    /// The largest number of Lua VM instructions that one Lua filter,
    /// custom reader or custom writer can run. The Lua runtime limits also
    /// apply. [`usize::MAX`] adds no limit.
    pub max_filter_steps: usize,
    /// The largest memory, in bytes, of the XML trees that the readers make
    /// for one document, summed over all of its parts. A reader charges each
    /// element, attribute and text node at its size in memory.
    pub max_xml_memory: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_nesting_depth: 128,
            max_archive_size: 4 << 30,
            max_archive_entries: 100_000,
            max_resource_size: 1 << 30,
            max_embedded_size: 4 << 30,
            max_table_cells: 200_000,
            max_input_size: 4 << 30,
            max_output_size: 4 << 30,
            max_macro_expansions: 1_000_000,
            max_filter_steps: usize::MAX,
            max_xml_memory: 1 << 30,
        }
    }
}

/// The default `max_input` of `weavon mcp`, which [`Limits::local_server`] takes.
pub const LOCAL_SERVER_INPUT: u64 = 64 << 20;

impl Limits {
    /// Returns strict limits for a server that converts input from the network.
    pub fn restricted() -> Self {
        Limits {
            max_nesting_depth: 64,
            max_archive_size: 256 << 20,
            max_archive_entries: 10_000,
            max_resource_size: 64 << 20,
            max_embedded_size: 256 << 20,
            max_table_cells: 20_000,
            max_input_size: 64 << 20,
            max_output_size: 64 << 20,
            // The same budget as the default, so that the server output in
            // compat mode does not change. A caller can set a lower budget.
            max_macro_expansions: 1_000_000,
            max_filter_steps: 500_000_000,
            max_xml_memory: 16 << 20,
        }
    }

    /// Returns the limits of a tool server that a program on the same
    /// computer starts for the files of its user (`weavon mcp`).
    ///
    /// The input and resource limits are `max_input`. The output and embedded
    /// limits are 2 times `max_input`, and the archive and XML memory limits
    /// are 4 times `max_input`. All other limits come from [`Limits::restricted`].
    pub fn local_server(max_input: u64) -> Self {
        let restricted = Limits::restricted();
        let max_output = max_input.saturating_mul(2);
        Limits {
            max_input_size: max_input,
            max_output_size: max_output,
            max_archive_size: max_input.saturating_mul(4),
            max_xml_memory: max_input.saturating_mul(4),
            max_resource_size: max_input,
            max_embedded_size: max_output,
            ..restricted
        }
    }
}

/// The bytes of XML trees that the readers of one conversion made. All
/// clones share one count, so that each part of a document uses the same
/// [`Limits::max_xml_memory`].
#[derive(Debug, Clone, Default)]
pub struct XmlMemory(Arc<AtomicU64>);

impl XmlMemory {
    /// Returns the bytes that all clones added.
    pub fn used(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    /// Adds `bytes` to the shared count.
    pub fn add(&self, bytes: u64) {
        self.0.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// One file in a [`MediaBag`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItem {
    /// The MIME type.
    pub mime_type: Text,
    /// The file contents.
    pub contents: Vec<u8>,
}

/// The binary resources of a document, for example images.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaBag {
    items: Vec<(Text, MediaItem)>,
}

impl MediaBag {
    /// Adds a resource and returns the resource that it replaces.
    pub fn insert(&mut self, path: impl Into<Text>, item: MediaItem) -> Option<MediaItem> {
        self.insert_inner(path.into(), item)
    }

    #[inline(never)]
    fn insert_inner(&mut self, path: Text, item: MediaItem) -> Option<MediaItem> {
        match self.items.binary_search_by(|(k, _)| k.cmp(&path)) {
            Ok(idx) => Some(std::mem::replace(&mut self.items[idx].1, item)),
            Err(idx) => {
                self.items.insert(idx, (path, item));
                None
            }
        }
    }

    /// Returns the resource with the given path.
    pub fn get(&self, path: &str) -> Option<&MediaItem> {
        self.items
            .binary_search_by(|(k, _)| k.as_str().cmp(path))
            .ok()
            .map(|idx| &self.items[idx].1)
    }

    /// Removes the resource with the given path.
    pub fn remove(&mut self, path: &str) -> Option<MediaItem> {
        self.items
            .binary_search_by(|(k, _)| k.as_str().cmp(path))
            .ok()
            .map(|idx| self.items.remove(idx).1)
    }

    /// Returns each path with its resource, in path order.
    pub fn iter(&self) -> impl Iterator<Item = (&Text, &MediaItem)> {
        self.items.iter().map(|(k, v)| (k, v))
    }

    /// Returns the number of resources.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Returns `true` when there is no resource.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// A document label that can use a translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Term {
    /// Label for an abstract.
    Abstract,
    /// Label for a figure.
    Figure,
    /// Label for a table.
    Table,
    /// Heading for the table of contents.
    Contents,
    /// Heading for the reference list.
    References,
    /// Label for a code listing.
    Listing,
    /// Label for an appendix.
    Appendix,
    /// Label for a proof.
    Proof,
    /// Label for a note.
    Note,
    /// Label for a warning.
    Warning,
    /// Label for a tip.
    Tip,
    /// Label for an important notice.
    Important,
    /// Label for a caution.
    Caution,
    /// Heading for a bibliography.
    Bibliography,
    /// Label for a chapter.
    Chapter,
    /// Label for a part.
    Part,
    /// Heading for the list of figures.
    ListOfFigures,
    /// Heading for the list of tables.
    ListOfTables,
    /// Heading for an index.
    Index,
    /// Heading for a preface.
    Preface,
    /// Label for a page.
    Page,
    /// Label for a cross-reference.
    See,
    /// Heading for a glossary.
    Glossary,
    /// Label for letter enclosures.
    Encl,
    /// Label for recipients of a letter copy.
    Cc,
    /// Label for the main recipients of a letter.
    To,
}

impl Term {
    /// Returns the exact key in a translation table.
    pub fn key(self) -> &'static str {
        match self {
            Self::Abstract => "Abstract",
            Self::Figure => "Figure",
            Self::Table => "Table",
            Self::Contents => "Contents",
            Self::References => "References",
            Self::Listing => "Listing",
            Self::Appendix => "Appendix",
            Self::Proof => "Proof",
            Self::Note => "Note",
            Self::Warning => "Warning",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Caution => "Caution",
            Self::Bibliography => "Bibliography",
            Self::Chapter => "Chapter",
            Self::Part => "Part",
            Self::ListOfFigures => "ListOfFigures",
            Self::ListOfTables => "ListOfTables",
            Self::Index => "Index",
            Self::Preface => "Preface",
            Self::Page => "Page",
            Self::See => "See",
            Self::Glossary => "Glossary",
            Self::Encl => "Encl",
            Self::Cc => "Cc",
            Self::To => "To",
        }
    }
}

/// The settings that all steps of one conversion share.
#[derive(Debug, PartialEq, Eq)]
pub struct CommonState {
    /// The level of the messages that the user sees.
    pub verbosity: Verbosity,
    /// The directories that the program searches for resources.
    pub resource_path: Vec<Text>,
    /// The input file paths. The list is empty for standard input.
    pub input_files: Vec<Text>,
    /// The output file path. `None` means standard output.
    pub output_file: Option<Text>,
    /// The user data directory.
    pub user_data_dir: Option<Text>,
    /// Additional absolute data directories from `PANDOC_DATA_DIRS`, searched
    /// in order after `user_data_dir` and before built-in defaults.
    pub data_dirs: Vec<Text>,
    /// The translations for the document language.
    pub translations: Option<BTreeMap<Text, Text>>,
    /// The URL of the source document, for relative resource URLs.
    pub source_url: Option<Text>,
    /// The headers for each network request.
    pub request_headers: Vec<(Text, Text)>,
    /// `true` to skip certificate checks for network requests.
    pub no_check_certificate: bool,
    /// `true` to print parser trace output.
    pub trace: bool,
}

impl Clone for CommonState {
    #[inline(never)]
    fn clone(&self) -> Self {
        Self {
            verbosity: self.verbosity,
            resource_path: self.resource_path.clone(),
            input_files: self.input_files.clone(),
            output_file: self.output_file.clone(),
            user_data_dir: self.user_data_dir.clone(),
            data_dirs: self.data_dirs.clone(),
            translations: self.translations.clone(),
            source_url: self.source_url.clone(),
            request_headers: self.request_headers.clone(),
            no_check_certificate: self.no_check_certificate,
            trace: self.trace,
        }
    }
}

impl Default for CommonState {
    fn default() -> Self {
        CommonState {
            verbosity: Verbosity::default(),
            resource_path: vec![crate::shared::text_from(".")],
            input_files: Vec::new(),
            output_file: None,
            user_data_dir: None,
            data_dirs: Vec::new(),
            translations: None,
            source_url: None,
            request_headers: Vec::new(),
            no_check_certificate: false,
            trace: false,
        }
    }
}

impl CommonState {
    /// Returns all data directories in lookup order: `user_data_dir` first,
    /// followed by each directory in `data_dirs`.
    pub fn all_data_dirs(&self) -> impl Iterator<Item = &str> {
        self.user_data_dir
            .as_deref()
            .into_iter()
            .chain(self.data_dirs.iter().map(Text::as_str))
    }
}

/// A deferred load of the translation table: see [`Context::set_lazy_translations`].
///
/// The loader gets the context and sets the table with
/// [`Context::set_translations`] or [`Context::set_translation_missing`].
pub type TranslationLoader = Box<dyn FnOnce(&mut Context) + Send>;

/// The environment of one conversion.
///
/// A reader or a writer does all input, output and logging through this type.
pub struct Context {
    /// The shared settings of the conversion.
    pub state: CommonState,
    /// The binary resources of the document.
    pub media: MediaBag,
    /// The limits for hostile input.
    pub limits: Limits,
    /// Content-hashed Office package shadow captured by DOCX/PPTX readers in
    /// native mode for lossless round-trip writes (ADR 43). Always `None` in
    /// compat mode.
    pub office_shadow: Option<crate::OfficeShadow>,
    inner: Box<ContextPrivate>,
}

struct ContextPrivate {
    host: Box<dyn Host>,
    deadline: Option<Instant>,
    log: Vec<LogMessage>,
    held: Vec<MessageHold>,
    /// `false` keeps each new message out of the display of the host.
    show_messages: bool,
    /// `false` skips recording [`Verbosity::Info`] messages when verbosity is
    /// below [`Verbosity::Info`] and no hold is active.
    record_info: bool,
    missing_translation: Option<(Text, Text)>,
    /// The loader of [`Context::set_lazy_translations`], until the first term lookup.
    pending_translations: Option<TranslationLoader>,
    compat: CompatMode,
    source_map: SourceMap,
    span_table: SpanTable,
    /// Readers record source spans (see [`Context::set_track_source_spans`]).
    track_source_spans: bool,
    diagnostics: Vec<Diagnostic>,
    cancel_token: Option<CancelToken>,
    progress_sink: Option<Arc<dyn ProgressSink>>,
    /// `Some` after [`Context::set_source_date_epoch`]: the value replaces
    /// the environment variable.
    source_date_epoch: Option<Option<i64>>,
    /// Whether native DOCX/PPTX readers should capture [`Context::office_shadow`]
    /// and preserve round-trip style scaffolding. Enabled only when the
    /// conversion target is the matching Office format.
    preserve_office_shadow: bool,
    xml_memory: XmlMemory,
    /// Trusted PDF fallback mode set explicitly by the CLI, a trusted project
    /// configuration, or the embedding application. Document metadata never
    /// populates this field.
    trusted_pdf_fallback: Option<Text>,
}

#[derive(Default)]
struct MessageHold {
    messages: Vec<LogMessage>,
    reported_missing_translation: bool,
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("state", &self.state)
            .field("media", &self.media.len())
            .field("limits", &self.limits)
            .field("log", &self.inner.log)
            .field("compat", &self.inner.compat)
            .field("diagnostics", &self.inner.diagnostics)
            .finish_non_exhaustive()
    }
}

impl Context {
    /// Sets or clears the conversion deadline.
    pub fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.inner.deadline = deadline;
    }

    /// Returns the conversion deadline, if set.
    pub fn deadline(&self) -> Option<Instant> {
        self.inner.deadline
    }

    /// Returns an error if the cancel token is set or the conversion
    /// deadline passed. Cancellation gives [`Error::Cancelled`] and an
    /// expired deadline gives [`Error::Timeout`].
    pub fn check_deadline(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Self::check_deadline_at(self.inner.deadline)
    }

    /// Checks a saved conversion deadline without borrowing the context.
    pub fn check_deadline_at(deadline: Option<Instant>) -> Result<()> {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(Error::Timeout);
        }
        Ok(())
    }

    /// Renders template fields within the conversion limits.
    pub fn render_template(
        &self,
        template: &weavon_templates::Template,
        fields: &weavon_templates::Context,
        width: Option<usize>,
    ) -> Result<String> {
        let limit = usize::try_from(self.limits.max_output_size).unwrap_or(usize::MAX);
        let work_limit = limit.saturating_mul(4);
        let output =
            template.render_limited_width(fields, width, work_limit, limit, self.inner.deadline);
        self.check_deadline()?;
        output.ok_or_else(|| {
            Error::App(crate::shared::text_from(
                "The template exceeds the output limit.",
            ))
        })
    }

    /// Returns the translated label. Uses English when no table is set.
    /// Reports a warning each time a configured table has no entry for the label.
    /// Returns empty text for a missing entry.
    pub fn term(&mut self, term: Term) -> Text {
        self.load_pending_translations();
        self.report_missing_translation();
        let key = term.key();
        let Some(translations) = &self.state.translations else {
            return crate::shared::text_from(
                weavon_data::terms::term_table("en")
                    .and_then(|table| table.iter().find(|(name, _)| *name == key))
                    .map_or(key, |(_, value)| value),
            );
        };
        if let Some(value) = translations.get(key) {
            return value.clone();
        }
        self.report(LogMessage::NoTranslation(crate::shared::text_from(key)));
        Text::default()
    }

    /// Sets the table for a new translation phase. Uses English if the table is absent.
    ///
    /// The call replaces a loader of [`Context::set_lazy_translations`].
    pub fn set_translations(&mut self, translations: Option<BTreeMap<Text, Text>>) {
        self.inner.pending_translations = None;
        self.state.translations = translations;
        self.inner.missing_translation = None;
    }

    /// Starts a new translation phase whose table `loader` sets on the first
    /// term lookup. A conversion that looks up no term does not load the table.
    ///
    /// Until the load, the phase uses English, as after `set_translations(None)`.
    /// [`Context::set_translations`] and [`Context::set_translation_missing`]
    /// replace the loader.
    ///
    /// ```
    /// use weavon_core::{Context, Term};
    ///
    /// let mut context = Context::pure();
    /// context.set_lazy_translations(Box::new(|context: &mut Context| {
    ///     context.set_translations(Some([("Figure".into(), "Abbildung".into())].into()));
    /// }));
    /// assert!(context.state.translations.is_none());
    /// assert_eq!(context.term(Term::Figure), "Abbildung");
    /// ```
    pub fn set_lazy_translations(&mut self, loader: TranslationLoader) {
        self.set_translations(None);
        self.inner.pending_translations = Some(loader);
    }

    /// Runs the loader of [`Context::set_lazy_translations`] now, if it did not
    /// run yet. Call it before a direct read of `state.translations`.
    pub fn load_pending_translations(&mut self) {
        if let Some(loader) = self.inner.pending_translations.take() {
            loader(self);
        }
    }

    /// Returns the translation table of the current phase, after the loader
    /// of [`Context::set_lazy_translations`] ran. `None` means English. Use
    /// it in place of a direct read of `state.translations`, which is still
    /// `None` while the loader waits.
    ///
    /// ```
    /// use weavon_core::Context;
    ///
    /// let mut context = Context::pure();
    /// context.set_lazy_translations(Box::new(|context: &mut Context| {
    ///     context.set_translations(Some([("Figure".into(), "Abbildung".into())].into()));
    /// }));
    /// let table = context.translations_loaded();
    /// assert_eq!(table.and_then(|t| t.get("Figure")).map(|v| v.as_str()), Some("Abbildung"));
    /// ```
    pub fn translations_loaded(&mut self) -> Option<&BTreeMap<Text, Text>> {
        self.load_pending_translations();
        self.state.translations.as_ref()
    }

    /// Returns `true` while a loader of [`Context::set_lazy_translations`] waits
    /// for the first term lookup.
    pub fn has_pending_translations(&self) -> bool {
        self.inner.pending_translations.is_some()
    }

    /// Records a missing table for a new translation phase.
    /// The first term lookup reports the locale and path.
    ///
    /// The call replaces a loader of [`Context::set_lazy_translations`].
    pub fn set_translation_missing(&mut self, locale: Text, path: Text) {
        self.inner.pending_translations = None;
        self.state.translations = Some(BTreeMap::new());
        self.inner.missing_translation = Some((locale, path));
        for hold in &mut self.inner.held {
            hold.reported_missing_translation = false;
        }
    }

    fn report_missing_translation(&mut self) {
        let missing = if let Some(hold) = self.inner.held.last_mut() {
            if hold.reported_missing_translation {
                return;
            }
            hold.reported_missing_translation = true;
            self.inner.missing_translation.clone()
        } else {
            self.inner.missing_translation.take()
        };
        if let Some((locale, path)) = missing {
            self.report(LogMessage::CouldNotLoadTranslations(locale, path));
        }
    }

    /// Makes a context that uses `host` for system access.
    #[inline(never)]
    pub fn new(host: Box<dyn Host>) -> Self {
        Context {
            state: CommonState::default(),
            media: MediaBag::default(),
            limits: Limits::default(),
            office_shadow: None,
            inner: Box::new(ContextPrivate {
                host,
                deadline: None,
                log: Vec::new(),
                held: Vec::new(),
                show_messages: true,
                record_info: true,
                missing_translation: None,
                pending_translations: None,
                compat: CompatMode::default(),
                source_map: SourceMap::new(),
                span_table: SpanTable::new(),
                track_source_spans: false,
                diagnostics: Vec::new(),
                cancel_token: None,
                progress_sink: None,
                source_date_epoch: None,
                preserve_office_shadow: false,
                xml_memory: XmlMemory::default(),
                trusted_pdf_fallback: None,
            }),
        }
    }

    /// Returns the XML memory count of this conversion. Readers add the
    /// size of each XML tree that they make to it.
    pub fn xml_memory(&self) -> XmlMemory {
        self.inner.xml_memory.clone()
    }

    /// Controls whether native DOCX and PPTX readers capture
    /// [`Self::office_shadow`] and preserve round-trip style metadata.
    pub fn set_preserve_office_shadow(&mut self, enable: bool) {
        self.inner.preserve_office_shadow = enable;
    }

    /// Returns `true` when native Office readers should capture a lossless
    /// round-trip shadow. Always `false` in compat mode.
    pub fn preserve_office_shadow(&self) -> bool {
        self.inner.preserve_office_shadow && self.inner.compat.is_native()
    }

    /// Sets the trusted PDF fallback mode (`off`, `fragment`, or `document`)
    /// authorized by the CLI, trusted project config, or embedding caller.
    pub fn set_trusted_pdf_fallback(&mut self, mode: Option<Text>) {
        self.inner.trusted_pdf_fallback = mode;
    }

    /// Returns the trusted PDF fallback mode authorized by the caller, if any.
    /// Always `None` in compat mode.
    pub fn trusted_pdf_fallback(&self) -> Option<&str> {
        if self.inner.compat.is_native() {
            self.inner.trusted_pdf_fallback.as_deref()
        } else {
            None
        }
    }

    /// Returns the context with the given conversion mode.
    #[must_use]
    pub fn with_compat(mut self, mode: CompatMode) -> Self {
        self.inner.compat = mode;
        self
    }

    /// Sets the conversion mode. The default is [`CompatMode::Pandoc3_14`].
    pub fn set_compat_mode(&mut self, mode: CompatMode) {
        self.inner.compat = mode;
    }

    /// Returns the conversion mode.
    pub fn compat_mode(&self) -> CompatMode {
        self.inner.compat
    }

    /// Returns the files of the conversion. The map is empty in compat mode.
    pub fn source_map(&self) -> &SourceMap {
        &self.inner.source_map
    }

    /// Returns the files of the conversion, for a change.
    pub fn source_map_mut(&mut self) -> &mut SourceMap {
        &mut self.inner.source_map
    }

    /// Returns the source spans of the AST nodes of the last read. The
    /// table is empty unless [`Context::set_track_source_spans`] is on.
    pub fn span_table(&self) -> &SpanTable {
        &self.inner.span_table
    }

    /// Asks the readers to record the source span of each node in the
    /// span table. The default is off, so a reader that does not need
    /// positions does no extra work.
    pub fn set_track_source_spans(&mut self, on: bool) {
        self.inner.track_source_spans = on;
    }

    /// Returns `true` when the readers record source spans.
    pub fn track_source_spans(&self) -> bool {
        self.inner.track_source_spans
    }

    /// Returns a new recorder when the readers record source spans, else
    /// `None`. A reader calls it at the start of a read.
    pub fn span_recorder(&self) -> Option<crate::SpanRecorder> {
        self.inner.track_source_spans.then(crate::SpanRecorder::new)
    }

    /// Matches the records of a recorder to the finished blocks and puts
    /// the result in the span table. `None` does nothing.
    pub fn store_spans(
        &mut self,
        recorder: Option<crate::SpanRecorder>,
        blocks: &[weavon_ast::Block],
    ) {
        if let Some(recorder) = recorder {
            self.inner.span_table = recorder.finish(blocks);
        }
    }

    /// Returns the source spans of the AST nodes, for a change.
    pub fn span_table_mut(&mut self) -> &mut SpanTable {
        &mut self.inner.span_table
    }

    /// Records a structured diagnostic. The context does not show it: the
    /// program renders the list with the form of `--diagnostics`.
    pub fn emit_diagnostic(&mut self, diagnostic: Diagnostic) {
        self.inner.diagnostics.push(diagnostic);
    }

    /// Returns each structured diagnostic in emit order.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.inner.diagnostics
    }

    /// Removes each structured diagnostic.
    pub fn clear_diagnostics(&mut self) {
        self.inner.diagnostics.clear();
    }

    /// Sets or removes the cancel token that [`Context::check_deadline`]
    /// checks.
    pub fn set_cancel_token(&mut self, token: Option<CancelToken>) {
        self.inner.cancel_token = token;
    }

    /// Returns the cancel token, if set.
    pub fn cancel_token(&self) -> Option<&CancelToken> {
        self.inner.cancel_token.as_ref()
    }

    /// Returns `true` when the cancel token is set and cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.inner
            .cancel_token
            .as_ref()
            .is_some_and(CancelToken::is_cancelled)
    }

    /// Sets or removes the receiver of progress events.
    pub fn set_progress_sink(&mut self, sink: Option<Arc<dyn ProgressSink>>) {
        self.inner.progress_sink = sink;
    }

    /// Returns the receiver of progress events, if set.
    pub fn progress_sink(&self) -> Option<&Arc<dyn ProgressSink>> {
        self.inner.progress_sink.as_ref()
    }

    /// Sends an event to the progress sink. Does nothing with no sink.
    pub fn report_progress(&self, event: &ProgressEvent) {
        if let Some(sink) = &self.inner.progress_sink {
            sink.on_progress(event);
        }
    }

    /// Sets the time for reproducible output, in seconds since 1970-01-01
    /// 00:00:00 UTC. The value replaces the `SOURCE_DATE_EPOCH` variable in
    /// each mode. `None` means no fixed time, also when the variable is set.
    pub fn set_source_date_epoch(&mut self, seconds: Option<i64>) {
        self.inner.source_date_epoch = Some(seconds);
    }

    /// Returns the time for reproducible archive, HTML and PDF output.
    ///
    /// The value of [`Context::set_source_date_epoch`] comes first. Else, in
    /// native mode, the host variable `SOURCE_DATE_EPOCH` gives the value
    /// when it is a whole number. Compat mode does not read the variable, so
    /// it gives `None`.
    pub fn source_date_epoch(&mut self) -> Option<i64> {
        if let Some(seconds) = self.inner.source_date_epoch {
            return seconds;
        }
        if self.inner.compat.is_compat() {
            return None;
        }
        self.inner
            .host
            .environment_variable("SOURCE_DATE_EPOCH")
            .and_then(|value| value.trim().parse().ok())
    }

    /// Makes a context with no access to the system.
    pub fn pure() -> Self {
        Context::new(Box::new(PureHost::default()))
    }

    /// Makes a context with access to the real system.
    pub fn native() -> Self {
        Context::new(Box::new(NativeHost))
    }

    /// Returns the host, for system access.
    pub fn host(&mut self) -> &mut dyn Host {
        self.inner.host.as_mut()
    }

    /// Puts `host` in place of the host and returns the old host. A step
    /// that Pandoc runs outside `--sandbox`, such as the citation filter,
    /// uses the host of the program for its time.
    pub fn replace_host(&mut self, host: Box<dyn Host>) -> Box<dyn Host> {
        std::mem::replace(&mut self.inner.host, host)
    }

    /// Starts a hold for new messages. Held messages stay out of the conversion log.
    pub fn hold_messages(&mut self) {
        self.inner.held.push(MessageHold::default());
    }

    /// Ends the innermost hold and returns its messages in report order.
    pub fn release_messages(&mut self) -> Vec<LogMessage> {
        self.inner
            .held
            .pop()
            .map_or_else(Vec::new, |hold| hold.messages)
    }

    /// Sets whether [`Context::report`] shows each new message. The log
    /// keeps the messages in both cases. A program that writes its messages
    /// in another form, such as one JSON document, turns the display off.
    pub fn set_show_messages(&mut self, show: bool) {
        self.inner.show_messages = show;
    }

    /// Returns `true` when [`Context::report`] shows the messages that the
    /// verbosity level permits.
    pub fn shows_messages(&self) -> bool {
        self.inner.show_messages
    }

    /// Sets whether [`Context::report`] records [`Verbosity::Info`] messages
    /// when [`CommonState::verbosity`] is below [`Verbosity::Info`] and no
    /// [`Context::hold_messages`] hold is active.
    pub fn set_record_info(&mut self, record: bool) {
        self.inner.record_info = record;
    }

    /// Returns `true` when [`Context::report`] records or shows
    /// [`Verbosity::Info`] messages.
    #[inline]
    pub fn records_info(&self) -> bool {
        !self.inner.held.is_empty()
            || self.inner.record_info
            || self.state.verbosity >= Verbosity::Info
    }

    /// Records a message and shows it when the verbosity level permits.
    /// During a hold, adds the message to the innermost hold only.
    pub fn report(&mut self, message: LogMessage) {
        if let Some(hold) = self.inner.held.last_mut() {
            hold.messages.push(message);
            return;
        }
        if !self.records_info() && message.level() == Verbosity::Info {
            return;
        }
        if self.inner.show_messages && message.level() <= self.state.verbosity {
            self.inner.host.show_log_message(&message);
        }
        self.inner.log.push(message);
    }

    /// Returns each message of the conversion in report order.
    pub fn log(&self) -> &[LogMessage] {
        &self.inner.log
    }

    /// Reads a file and reports a failure as a Pandoc input and output error.
    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>> {
        self.inner
            .host
            .read_file(path)
            .map_err(|error| Error::Io(crate::shared::text_owned(format!("{path}: {error}"))))
    }

    /// Reads a file of at most `max_bytes` bytes, as
    /// [`Host::read_file_limited`] does, and reports a failure as a Pandoc
    /// input and output error.
    pub fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> Result<Vec<u8>> {
        self.inner
            .host
            .read_file_limited(path, max_bytes)
            .map_err(|error| Error::Io(crate::shared::text_owned(format!("{path}: {error}"))))
    }
}
