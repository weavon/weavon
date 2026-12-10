#![expect(
    clippy::disallowed_methods,
    reason = "`NativeHost` makes the real file system, environment and process calls"
)]

use std::io;

use weavon_ast::Text;

use crate::compat::CompatMode;
use crate::error::Result;
use crate::logging::LogMessage;

use super::files::{
    copy_real_file, is_plain_file_name, list_real_directory, map_windows_open_error,
    read_real_file_limited, real_path_kind, write_real_media_file,
};
use super::net::{
    NetworkGuard, check_native_url_guard, curl_fetch_once, effective_address_policy,
    follow_redirects, http_error, http_scheme,
};
use super::{
    FetchRequest, FetchResponse, Host, PathKind, PathTimes, ProcessOutput, ProcessRequest,
    Timestamp,
};

fn timestamp(time: std::time::SystemTime) -> Timestamp {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(since_epoch) => Timestamp {
            unix_seconds: i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX),
            nanoseconds: since_epoch.subsec_nanos(),
            utc_offset_minutes: 0,
        },
        Err(error) => {
            let before_epoch = error.duration();
            let secs = i64::try_from(before_epoch.as_secs()).unwrap_or(i64::MAX);
            let subsec = before_epoch.subsec_nanos();
            if subsec == 0 {
                Timestamp {
                    unix_seconds: secs.saturating_neg(),
                    nanoseconds: 0,
                    utc_offset_minutes: 0,
                }
            } else {
                Timestamp {
                    unix_seconds: secs.saturating_neg().saturating_sub(1),
                    nanoseconds: 1_000_000_000 - subsec,
                    utc_offset_minutes: 0,
                }
            }
        }
    }
}

pub(super) fn path_text(path: &std::path::Path) -> io::Result<Text> {
    path.to_str().map(Text::from).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: the path is not UTF-8", path.display()),
        )
    })
}

/// The environment changes of [`NativeHost`]: a value, or `None` for a
/// removed variable. The process environment itself stays unchanged,
/// because a change of it is `unsafe` in Rust 2024 when other threads run.
static ENVIRONMENT_CHANGES: std::sync::Mutex<Vec<(Text, Option<Text>)>> =
    std::sync::Mutex::new(Vec::new());

fn environment_changes() -> std::sync::MutexGuard<'static, Vec<(Text, Option<Text>)>> {
    ENVIRONMENT_CHANGES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The text of an environment name or value: each byte that is not part of
/// a valid UTF-8 sequence gives one U+FFFD, as Pandoc decodes such bytes.
pub(super) fn os_text(text: &std::ffi::OsStr) -> Text {
    #[cfg(unix)]
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(text);
    #[cfg(not(unix))]
    let lossy = text.to_string_lossy();
    #[cfg(not(unix))]
    let bytes = lossy.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                out.push_str(valid);
                return crate::shared::text_owned(out);
            }
            Err(error) => {
                let valid = rest.get(..error.valid_up_to()).unwrap_or_default();
                let invalid = rest.get(error.valid_up_to()..).unwrap_or_default();
                out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                let count = error.error_len().unwrap_or(invalid.len());
                out.extend(std::iter::repeat_n('\u{FFFD}', count));
                rest = invalid.get(count..).unwrap_or_default();
            }
        }
    }
}

/// Whether a [`ConfiguredNativeHost`] can use the network.
///
/// ```
/// use weavon_core::{CompatMode, NetworkPolicy};
///
/// assert_eq!(NetworkPolicy::default(), NetworkPolicy::Disabled);
/// assert_eq!(NetworkPolicy::for_mode(CompatMode::Native, false), NetworkPolicy::Enabled);
/// assert_eq!(NetworkPolicy::for_mode(CompatMode::Native, true), NetworkPolicy::Disabled);
/// assert_eq!(NetworkPolicy::for_mode(CompatMode::Pandoc3_14, false), NetworkPolicy::Enabled);
/// assert_eq!(NetworkPolicy::for_mode(CompatMode::Pandoc3_14, true), NetworkPolicy::Disabled);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkPolicy {
    /// Each fetch fails with [`crate::Error::Http`]. This is the default.
    #[default]
    Disabled,
    /// A fetch sends an HTTP or HTTPS request through `curl`.
    Enabled,
}

impl NetworkPolicy {
    /// Returns the policy of a conversion: enabled unless `offline` is set.
    pub fn for_mode(_mode: CompatMode, offline: bool) -> Self {
        if offline {
            NetworkPolicy::Disabled
        } else {
            NetworkPolicy::Enabled
        }
    }
}

/// Fetches `request` through `curl` when `network` permits it, enforcing
/// `guard` on every hop and following each redirect in Rust.
fn native_fetch(
    network: NetworkPolicy,
    guard: &NetworkGuard,
    request: &FetchRequest<'_>,
) -> Result<FetchResponse> {
    if network == NetworkPolicy::Disabled {
        return Err(http_error(request.url, "network access is not available"));
    }
    follow_redirects(
        request,
        |hop| {
            let addresses = effective_address_policy(guard, hop.addresses, hop.url);
            let guarded = hop.with_addresses(addresses);
            curl_fetch_once(&mut NativeHost, &guarded)
        },
        |url| match http_scheme(url) {
            Some(_) => check_native_url_guard(guard, url),
            None => Err(http_error(url, "only http and https URLs can be fetched")),
        },
    )
}

/// Returns the processor time of the process, from the clock
/// `CLOCK_PROCESS_CPUTIME_ID`: the user time and the system time of all its
/// threads.
#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd",
))]
pub(super) fn processor_time() -> io::Result<std::time::Duration> {
    use nix::time::{ClockId, clock_gettime};
    clock_gettime(ClockId::CLOCK_PROCESS_CPUTIME_ID)
        .map(std::time::Duration::from)
        .map_err(io::Error::from)
}

/// Gives an error of the kind [`io::ErrorKind::Unsupported`]: this system
/// has no processor clock that safe Rust can read.
#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd",
)))]
pub(super) fn processor_time() -> io::Result<std::time::Duration> {
    Err(super::files::not_available("the processor time"))
}

/// On Windows, opening a directory as a file returns `PermissionDenied`; map
/// it to `IsADirectory` to match POSIX/GHC error kinds.
fn map_windows_dir_error(path: &str, error: io::Error) -> io::Error {
    map_windows_open_error(path, error)
}

/// A host that uses the real file system, clock and environment.
///
/// The host has no network: each fetch fails. [`ConfiguredNativeHost`] is
/// the same host with a [`NetworkPolicy`] of its own. The processor time comes from the clock
/// `CLOCK_PROCESS_CPUTIME_ID` on Linux, macOS and the BSD systems; other
/// systems give [`io::ErrorKind::Unsupported`].
/// Environment changes are a table of the program that
/// [`Host::environment_variable`], [`Host::environment`] and
/// [`Host::run_process`] apply; the process environment stays unchanged.
#[derive(Debug, Default)]
pub struct NativeHost;

impl Host for NativeHost {
    fn random_bytes(&mut self, count: usize) -> Vec<u8> {
        use std::hash::{BuildHasher, RandomState};

        let mut bytes = vec![0; count];
        if bytes.is_empty() {
            return bytes;
        }
        #[cfg(unix)]
        {
            use std::io::Read;
            if std::fs::File::open("/dev/urandom")
                .and_then(|mut source| source.read_exact(&mut bytes))
                .is_ok()
            {
                return bytes;
            }
        }
        // Use the standard library's randomized hash seed if the device is unavailable.
        let seed = RandomState::new();
        for (index, chunk) in bytes.chunks_mut(8).enumerate() {
            for (d, s) in chunk.iter_mut().zip(seed.hash_one(index).to_ne_bytes()) {
                *d = s;
            }
        }
        bytes
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        std::fs::read(path).map_err(|error| map_windows_dir_error(path, error))
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        read_real_file_limited(path, max_bytes)
    }

    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        super::files::read_real_regular_file(path, max_bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        std::path::Path::new(path).is_file()
    }

    fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        std::fs::write(path, contents).map_err(|error| map_windows_dir_error(path, error))
    }

    fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> io::Result<()> {
        write_real_media_file(root_dir, rel_path, contents)
    }

    fn supports_single_hop_fetch(&self) -> bool {
        true
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        native_fetch(NetworkPolicy::Disabled, &NetworkGuard::AllowAny, request)
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        let response = self.fetch(&FetchRequest::new(url, headers))?;
        success_body(url, response)
    }

    fn current_time(&mut self) -> Timestamp {
        timestamp(std::time::SystemTime::now())
    }

    fn processor_time(&mut self) -> io::Result<std::time::Duration> {
        processor_time()
    }

    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        match environment_changes().iter().find(|(k, _)| k == name) {
            Some((_, changed)) => changed.clone(),
            None => std::env::var(name).ok().map(Text::from),
        }
    }

    fn show_log_message(&mut self, message: &LogMessage) {
        use std::io::Write;
        // A failure to write a log message must not stop the conversion.
        let _ = io::stderr().write_all(message.render().as_bytes());
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        use std::io::Write;
        let _ = io::stderr().write_all(bytes);
    }

    fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        list_real_directory(path)
    }

    fn create_directory(&mut self, path: &str, parents: bool) -> io::Result<()> {
        if parents {
            std::fs::create_dir_all(path)
        } else {
            std::fs::create_dir(path)
        }
    }

    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn remove_directory(&mut self, path: &str, recursive: bool) -> io::Result<()> {
        if recursive {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_dir(path)
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    /// Copies through a new file in the folder of `to`, then renames it, as
    /// the `copyFile` of the Haskell `directory` library does: a copy of a
    /// file onto itself (also through another form of the path or a link)
    /// keeps its bytes, and a failed copy leaves `to` as it was.
    fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()> {
        copy_real_file(from, to)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        real_path_kind(path, follow_links)
    }

    fn is_regular_file(&mut self, path: &str) -> io::Result<bool> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) => Ok(metadata.file_type().is_file()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn path_times(&mut self, path: &str) -> io::Result<PathTimes> {
        let metadata = std::fs::metadata(path)?;
        Ok(PathTimes {
            modified: timestamp(metadata.modified()?),
            accessed: timestamp(metadata.accessed()?),
        })
    }

    fn working_directory(&mut self) -> io::Result<Text> {
        path_text(&std::env::current_dir()?)
    }

    fn canonical_path(&mut self, path: &str) -> io::Result<Text> {
        path_text(&std::fs::canonicalize(path)?)
    }

    fn set_working_directory(&mut self, path: &str) -> io::Result<()> {
        std::env::set_current_dir(path)
    }

    fn environment(&mut self) -> io::Result<Vec<(Text, Text)>> {
        let changes = environment_changes();
        // `vars` panics for a variable that is not UTF-8; `vars_os` does not.
        let mut variables: Vec<(Text, Text)> = std::env::vars_os()
            .map(|(name, value)| (os_text(&name), os_text(&value)))
            .filter(|(name, _)| !changes.iter().any(|(k, _)| k == name))
            .collect();
        variables.extend(
            changes
                .iter()
                .filter_map(|(name, value)| Some((name.clone(), value.clone()?))),
        );
        Ok(variables)
    }

    fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> io::Result<()> {
        check_environment_change(name, value)?;
        let mut changes = environment_changes();
        let val = value.map(crate::shared::text_from);
        if let Some((_, slot)) = changes.iter_mut().find(|(k, _)| k == name) {
            *slot = val;
        } else {
            changes.push((crate::shared::text_from(name), val));
        }
        Ok(())
    }

    fn run_process(
        &mut self,
        program: &str,
        arguments: &[Text],
        input: &[u8],
    ) -> io::Result<ProcessOutput> {
        self.run_process_with(&ProcessRequest {
            program,
            arguments,
            input,
            working_directory: None,
            environment: &[],
            max_stdout_bytes: None,
            max_stderr_bytes: None,
        })
    }

    fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput> {
        self.run_process_until(request, None, None)
    }

    fn run_process_until(
        &mut self,
        request: &ProcessRequest<'_>,
        deadline: Option<std::time::Instant>,
        cancel: Option<&crate::CancelToken>,
    ) -> io::Result<ProcessOutput> {
        run_process_inner(request, deadline, cancel, None)
    }

    fn run_process_with_idle(
        &mut self,
        request: &ProcessRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> io::Result<ProcessOutput> {
        run_process_inner(request, None, None, idle_timeout)
    }

    fn create_temporary_directory(&mut self, parent: &str, template: &str) -> io::Result<Text> {
        use std::hash::{BuildHasher, RandomState};
        if !is_plain_file_name(template) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{template}: the template is not a plain file name"),
            ));
        }
        #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets a mode"))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        let seed = RandomState::new();
        let mut last_error = None;
        for attempt in 0..100_u32 {
            let suffix = seed.hash_one(attempt);
            let path = std::path::Path::new(parent).join(format!("{template}-{suffix:016x}"));
            match builder.create(&path) {
                Ok(()) => return path_text(&path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    last_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last_error.unwrap_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists)))
    }
}

/// Returns the body and the content type of a successful response, or an
/// HTTP error with the status.
pub(super) fn success_body(url: &str, response: FetchResponse) -> Result<(Vec<u8>, Option<Text>)> {
    if response.is_success() {
        Ok((response.body, response.content_type))
    } else {
        Err(http_error(url, format!("HTTP status {}", response.status)))
    }
}

/// Refuses an empty variable name, a name with `=` or NUL, and a value
/// with NUL.
pub(super) fn check_environment_change(name: &str, value: Option<&str>) -> io::Result<()> {
    if name.is_empty() || name.contains(['=', '\0']) || value.is_some_and(|v| v.contains('\0')) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name}: not a valid environment variable"),
        ));
    }
    Ok(())
}

fn run_process_inner(
    request: &ProcessRequest<'_>,
    deadline: Option<std::time::Instant>,
    cancel: Option<&crate::CancelToken>,
    idle_timeout: Option<std::time::Duration>,
) -> io::Result<ProcessOutput> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    let mut command = Command::new(request.program);
    command
        .args(request.arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(directory) = request.working_directory {
        command.current_dir(directory);
    }
    for (name, value) in environment_changes()
        .iter()
        .chain(request.environment.iter())
    {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let started = std::time::Instant::now();
    let last_activity_ms = Arc::new(AtomicU64::new(0));
    let check_abort = |stdout_done: bool| -> io::Result<()> {
        if cancel.is_some_and(crate::CancelToken::is_cancelled) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "The conversion was cancelled.",
            ));
        }
        if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The child process exceeded the deadline.",
            ));
        }
        if !stdout_done && let Some(idle) = idle_timeout {
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let last_ms = last_activity_ms.load(Ordering::Relaxed);
            let idle_ms = u64::try_from(idle.as_millis()).unwrap_or(u64::MAX);
            if elapsed_ms.saturating_sub(last_ms) >= idle_ms {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "no data received from server for {:.1}s",
                        idle.as_secs_f64()
                    ),
                ));
            }
        }
        Ok(())
    };
    check_abort(false)?;
    let mut child = command.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let input = request.input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let (ready, done) = std::sync::mpsc::channel();
    spawn_pipe_reader(
        0,
        child.stdout.take(),
        request.max_stdout_bytes,
        "Standard output",
        idle_timeout.map(|_| (started, Arc::clone(&last_activity_ms))),
        ready.clone(),
    );
    spawn_pipe_reader(
        1,
        child.stderr.take(),
        request.max_stderr_bytes,
        "Standard error",
        None,
        ready,
    );
    let stop = |child: &mut std::process::Child, error: io::Error| {
        let _ = child.kill();
        let _ = child.wait();
        Err(error)
    };
    let step = (deadline.is_some() || cancel.is_some() || idle_timeout.is_some())
        .then_some(std::time::Duration::from_millis(25));
    let mut outputs = [Vec::new(), Vec::new()];
    let mut finished = 0;
    let mut stdout_done = false;
    while finished < 2 {
        let received = match step {
            Some(step) => done.recv_timeout(step),
            None => done
                .recv()
                .map_err(|_| std::sync::mpsc::RecvTimeoutError::Disconnected),
        };
        match received {
            Ok((index, Ok(bytes))) => {
                if index == 0 {
                    stdout_done = true;
                }
                if let Some(slot) = outputs.get_mut(index) {
                    *slot = bytes;
                }
                finished += 1;
            }
            Ok((_, Err(error))) => return stop(&mut child, error),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Err(error) = check_abort(stdout_done) {
                    return stop(&mut child, error);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return stop(
                    &mut child,
                    io::Error::other("process pipe channel disconnected"),
                );
            }
        }
    }
    let status = if step.is_none() {
        child.wait()?
    } else {
        loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if let Err(error) = check_abort(true) {
                return stop(&mut child, error);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let [stdout_bytes, stderr_bytes] = outputs;
    Ok(ProcessOutput {
        exit_code: exit_code(status),
        stdout: stdout_bytes,
        stderr: stderr_bytes,
    })
}

/// Reads a pipe of a child process on a detached thread and sends the bytes
/// with the index of the pipe.
fn spawn_pipe_reader(
    index: usize,
    pipe: Option<impl io::Read + Send + 'static>,
    limit: Option<u64>,
    name: &'static str,
    activity: Option<(
        std::time::Instant,
        std::sync::Arc<std::sync::atomic::AtomicU64>,
    )>,
    ready: std::sync::mpsc::Sender<(usize, io::Result<Vec<u8>>)>,
) {
    std::thread::spawn(move || {
        let _ = ready.send((index, read_process_pipe(pipe, limit, name, activity)));
    });
}

/// Reads a pipe of a child process in chunks, enforcing an optional byte limit
/// and updating `activity` on each received chunk.
fn read_process_pipe(
    pipe: Option<impl io::Read>,
    limit: Option<u64>,
    name: &str,
    activity: Option<(
        std::time::Instant,
        std::sync::Arc<std::sync::atomic::AtomicU64>,
    )>,
) -> io::Result<Vec<u8>> {
    use std::sync::atomic::Ordering;

    let mut bytes = Vec::new();
    let Some(mut pipe) = pipe else {
        return Ok(bytes);
    };
    let mut chunk = [0u8; 16384];
    loop {
        match io::Read::read(&mut pipe, &mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if let Some((started, ref last_ms)) = activity {
                    let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    last_ms.store(elapsed, Ordering::Relaxed);
                }
                if let Some(limit) = limit {
                    let new_len = (bytes.len() as u64).saturating_add(n as u64);
                    if new_len > limit {
                        return Err(io::Error::new(
                            io::ErrorKind::FileTooLarge,
                            format!("{name} exceeds {limit} bytes."),
                        ));
                    }
                }
                bytes.extend_from_slice(&chunk[..n]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(bytes)
}

#[cfg(unix)]
pub(super) fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .unwrap_or(-1)
}

#[cfg(not(unix))]
pub(super) fn exit_code(status: std::process::ExitStatus) -> i32 {
    status.code().unwrap_or(-1)
}

/// A [`NativeHost`] with a [`NetworkPolicy`] of its own.
///
/// Each conversion gets its own host, so two conversions in one process
/// can have different policies. With [`NetworkPolicy::Enabled`], a fetch
/// starts `curl` without a shell, and the host follows each redirect
/// itself. Each other access is the access of [`NativeHost`].
///
/// ```
/// use weavon_core::{ConfiguredNativeHost, FetchRequest, Host, NetworkPolicy};
///
/// let mut host = ConfiguredNativeHost::new(NetworkPolicy::Disabled);
/// assert_eq!(host.network(), NetworkPolicy::Disabled);
/// assert!(host.fetch(&FetchRequest::new("https://example.org/", &[])).is_err());
/// ```
#[derive(Debug, Default, Clone)]
pub struct ConfiguredNativeHost {
    network: NetworkPolicy,
    guard: NetworkGuard,
}

impl ConfiguredNativeHost {
    /// Makes a host with the network policy `network`.
    pub fn new(network: NetworkPolicy) -> Self {
        ConfiguredNativeHost {
            network,
            guard: NetworkGuard::AllowAny,
        }
    }

    /// Makes a host for a conversion in `mode` with command-line `inputs`,
    /// enforcing the native SSRF guard on every hop in native mode.
    pub fn for_mode(mode: CompatMode, offline: bool, inputs: &[String]) -> Self {
        ConfiguredNativeHost {
            network: NetworkPolicy::for_mode(mode, offline),
            guard: NetworkGuard::for_mode(mode, inputs),
        }
    }

    /// Returns the same host with the address guard `guard`.
    #[must_use]
    pub fn with_guard(mut self, guard: NetworkGuard) -> Self {
        self.guard = guard;
        self
    }

    /// Returns the network policy of the host.
    pub fn network(&self) -> NetworkPolicy {
        self.network
    }

    /// Returns the address guard of the host.
    pub fn guard(&self) -> &NetworkGuard {
        &self.guard
    }
}

/// Implements each listed method of [`Host`] with the method of
/// [`NativeHost`].
macro_rules! native_methods {
    ($(fn $name:ident(&mut self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)*) => {
        $(fn $name(&mut self $(, $arg: $ty)*) -> $ret {
            NativeHost.$name($($arg),*)
        })*
    };
}

impl Host for ConfiguredNativeHost {
    fn supports_single_hop_fetch(&self) -> bool {
        true
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        native_fetch(self.network, &self.guard, request)
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        let response = self.fetch(&FetchRequest::new(url, headers))?;
        success_body(url, response)
    }

    fn show_log_message(&mut self, message: &LogMessage) {
        NativeHost.show_log_message(message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        NativeHost.show_process_stderr(bytes);
    }

    native_methods! {
        fn random_bytes(&mut self, count: usize) -> Vec<u8>;
        fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>>;
        fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>>;
        fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>>;
        fn file_exists(&mut self, path: &str) -> bool;
        fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()>;
        fn write_media_file(&mut self, root_dir: &str, rel_path: &str, contents: &[u8]) -> io::Result<()>;
        fn current_time(&mut self) -> Timestamp;
        fn processor_time(&mut self) -> io::Result<std::time::Duration>;
        fn environment_variable(&mut self, name: &str) -> Option<Text>;
        fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>>;
        fn create_directory(&mut self, path: &str, parents: bool) -> io::Result<()>;
        fn remove_file(&mut self, path: &str) -> io::Result<()>;
        fn remove_directory(&mut self, path: &str, recursive: bool) -> io::Result<()>;
        fn rename(&mut self, from: &str, to: &str) -> io::Result<()>;
        fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()>;
        fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind>;
        fn is_regular_file(&mut self, path: &str) -> io::Result<bool>;
        fn path_times(&mut self, path: &str) -> io::Result<PathTimes>;
        fn working_directory(&mut self) -> io::Result<Text>;
        fn canonical_path(&mut self, path: &str) -> io::Result<Text>;
        fn set_working_directory(&mut self, path: &str) -> io::Result<()>;
        fn environment(&mut self) -> io::Result<Vec<(Text, Text)>>;
        fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> io::Result<()>;
        fn run_process(&mut self, program: &str, arguments: &[Text], input: &[u8]) -> io::Result<ProcessOutput>;
        fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput>;
        fn run_process_until(&mut self, request: &ProcessRequest<'_>, deadline: Option<std::time::Instant>, cancel: Option<&crate::CancelToken>) -> io::Result<ProcessOutput>;
        fn run_process_with_idle(&mut self, request: &ProcessRequest<'_>, idle_timeout: Option<std::time::Duration>) -> io::Result<ProcessOutput>;
        fn create_temporary_directory(&mut self, parent: &str, template: &str) -> io::Result<Text>;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn timestamp_preserves_pre_1970_whole_and_fractional_seconds() {
        let exact = UNIX_EPOCH - Duration::from_secs(1);
        assert_eq!(
            timestamp(exact),
            Timestamp {
                unix_seconds: -1,
                nanoseconds: 0,
                utc_offset_minutes: 0,
            }
        );
        let frac = UNIX_EPOCH - Duration::new(0, 750_000_000);
        assert_eq!(
            timestamp(frac),
            Timestamp {
                unix_seconds: -1,
                nanoseconds: 250_000_000,
                utc_offset_minutes: 0,
            }
        );
        let year_1965 = UNIX_EPOCH - Duration::from_secs(157_668_955);
        assert_eq!(
            timestamp(year_1965),
            Timestamp {
                unix_seconds: -157_668_955,
                nanoseconds: 0,
                utc_offset_minutes: 0,
            }
        );
    }
}
