use std::io;
use std::sync::Arc;

use weavon_ast::Text;

use crate::error::Result;

use super::{FetchRequest, FetchResponse, Host, ProcessOutput, ProcessRequest};

/// Why a [`StartGuard`] stops a start.
///
/// A host gives [`StartRefusal::Refused`] as an error of the kind
/// [`io::ErrorKind::Other`] that holds this value.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StartRefusal {
    /// No folder of the `PATH` with an absolute path holds the program.
    NotFound(String),
    /// The guard refuses the file, with the reason.
    Refused(String),
}

impl std::fmt::Display for StartRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartRefusal::NotFound(message) | StartRefusal::Refused(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for StartRefusal {}

impl From<StartRefusal> for io::Error {
    fn from(refusal: StartRefusal) -> io::Error {
        match refusal {
            StartRefusal::NotFound(message) => io::Error::new(io::ErrorKind::NotFound, message),
            refused @ StartRefusal::Refused(_) => io::Error::other(refused),
        }
    }
}

/// Decides which file a program request of a [`Context`] starts.
///
/// [`Context`]: super::Context
pub trait StartGuard: Send + Sync {
    /// Returns the file to start for `request`.
    ///
    /// # Errors
    ///
    /// A program that the guard refuses gives the refusal with the reason.
    fn program(&self, request: &ProcessRequest<'_>) -> std::result::Result<Text, StartRefusal>;

    /// Checks `contents`, the bytes of the file `path` that the caller read
    /// and runs itself, for example a WebAssembly module. The default checks
    /// the file at `path`.
    ///
    /// # Errors
    ///
    /// A file that the guard refuses gives the refusal with the reason.
    fn contents(&self, path: &str, contents: &[u8]) -> std::result::Result<(), StartRefusal> {
        let _ = contents;
        self.program(&plain_request(path)).map(drop)
    }
}

/// The host of a [`Context`]. Each start of a program goes through its
/// guard, also after [`Context::replace_host`], which changes only the inner
/// host.
///
/// [`Context`]: super::Context
/// [`Context::replace_host`]: super::Context::replace_host
pub(super) struct GuardedHost {
    pub(super) host: Box<dyn Host>,
    pub(super) guard: Option<Arc<dyn StartGuard>>,
}

impl GuardedHost {
    fn checked(&self, request: &ProcessRequest<'_>) -> io::Result<Option<Text>> {
        self.guard
            .as_ref()
            .map(|guard| guard.program(request))
            .transpose()
            .map_err(io::Error::from)
    }

    pub(super) fn check_file(&self, path: &str) -> io::Result<()> {
        self.checked(&plain_request(path)).map(drop)
    }

    pub(super) fn check_contents(&self, path: &str, contents: &[u8]) -> io::Result<()> {
        match &self.guard {
            Some(guard) => guard.contents(path, contents).map_err(io::Error::from),
            None => Ok(()),
        }
    }

    fn check_fetch(&self, url: &str) -> Result<()> {
        match &self.guard {
            Some(guard) => guard
                .program(&plain_request("curl"))
                .map(drop)
                .map_err(|refusal| super::net::http_error(url, refusal.to_string())),
            None => Ok(()),
        }
    }
}

/// Returns the file of the program `name` in a folder of `path_variable`
/// that has an absolute path. A relative folder, for example `.`, never gives
/// a program.
pub fn find_on_absolute_path<H: Host + ?Sized>(
    name: &str,
    path_variable: &str,
    host: &mut H,
) -> Option<String> {
    let separator = if cfg!(windows) { ';' } else { ':' };
    path_variable
        .split(separator)
        .filter(|dir| !dir.is_empty() && std::path::Path::new(dir).is_absolute())
        .find_map(|dir| {
            let file = weavon_ast::join_text!(dir, "/", name);
            if host.file_exists(&file) {
                return Some(file);
            }
            let exe = weavon_ast::join_text!(file, ".exe");
            (cfg!(windows) && host.file_exists(&exe)).then_some(exe)
        })
}

fn plain_request(program: &str) -> ProcessRequest<'_> {
    ProcessRequest::new(program, &[], &[])
}

fn with_program<'a>(request: &ProcessRequest<'a>, program: &'a str) -> ProcessRequest<'a> {
    ProcessRequest {
        program,
        ..*request
    }
}

impl Host for GuardedHost {
    forward_host! { self => self.host;
        is_sandboxed
        read_file
        read_file_limited
        read_font
        read_regular_file
        open_regular_file
        file_exists
        write_file
        write_media_file
        supports_single_hop_fetch
        current_time
        random_bytes
        environment_variable
        show_log_message
        show_process_stderr
        write_standard_stream
        list_directory
        create_directory
        remove_file
        remove_directory
        rename
        copy_file
        path_kind
        is_regular_file
        path_times
        canonical_path
        read_link
        entry_access
        accounts
        user_id
        working_directory
        set_working_directory
        environment
        set_environment_variable
        create_temporary_directory
        processor_time
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        self.check_fetch(url)?;
        self.host.fetch_url(url, headers)
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        self.check_fetch(request.url)?;
        self.host.fetch(request)
    }

    fn fetch_with_idle(
        &mut self,
        request: &FetchRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> Result<FetchResponse> {
        self.check_fetch(request.url)?;
        self.host.fetch_with_idle(request, idle_timeout)
    }

    fn run_process(
        &mut self,
        program: &str,
        arguments: &[Text],
        input: &[u8],
    ) -> io::Result<ProcessOutput> {
        self.run_process_with(&ProcessRequest::new(program, arguments, input))
    }

    fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput> {
        match self.checked(request)? {
            Some(program) => self.host.run_process_with(&with_program(request, &program)),
            None => self.host.run_process_with(request),
        }
    }

    fn run_process_until(
        &mut self,
        request: &ProcessRequest<'_>,
        deadline: Option<std::time::Instant>,
        cancel: Option<&crate::CancelToken>,
    ) -> io::Result<ProcessOutput> {
        match self.checked(request)? {
            Some(program) => {
                self.host
                    .run_process_until(&with_program(request, &program), deadline, cancel)
            }
            None => self.host.run_process_until(request, deadline, cancel),
        }
    }

    fn run_process_with_idle(
        &mut self,
        request: &ProcessRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> io::Result<ProcessOutput> {
        match self.checked(request)? {
            Some(program) => self
                .host
                .run_process_with_idle(&with_program(request, &program), idle_timeout),
            None => self.host.run_process_with_idle(request, idle_timeout),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::{CancelToken, Context, PureHost};

    struct Recorder(Arc<Mutex<Vec<String>>>);

    impl Host for Recorder {
        fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput> {
            self.0.lock().unwrap().push(request.program.to_owned());
            Ok(ProcessOutput {
                exit_code: 0,
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }

        fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
            self.0.lock().unwrap().push(request.url.to_owned());
            Err(super::super::net::http_error(request.url, "no network"))
        }
    }

    struct OnlyTools;

    impl StartGuard for OnlyTools {
        fn program(&self, request: &ProcessRequest<'_>) -> std::result::Result<Text, StartRefusal> {
            match request.program {
                "tool" => Ok("/bin/tool".into()),
                other => Err(StartRefusal::Refused(format!("{other} is refused"))),
            }
        }
    }

    fn starts(context: &mut Context, program: &str) -> Vec<io::Result<ProcessOutput>> {
        let request = ProcessRequest::new(program, &[], b"");
        let host = context.host();
        vec![
            host.run_process(program, &[], b""),
            host.run_process_with(&request),
            host.run_process_until(&request, None, Some(&CancelToken::new())),
            host.run_process_with_idle(&request, None),
        ]
    }

    #[test]
    fn each_start_of_a_context_goes_through_its_guard_after_a_change_of_host() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut context = Context::new(Box::new(PureHost::default()));
        context.set_start_guard(Arc::new(OnlyTools));
        context.replace_host(Box::new(Recorder(Arc::clone(&seen))));
        for result in starts(&mut context, "./evil") {
            let error = result.unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::Other);
            assert_eq!(error.to_string(), "./evil is refused");
        }
        assert!(starts(&mut context, "tool").iter().all(io::Result::is_ok));
        context.with_host_layer(
            |lent| Box::new(lent),
            |context| {
                assert!(starts(context, "./evil").iter().all(io::Result::is_err));
            },
        );
        assert_eq!(*seen.lock().unwrap(), vec!["/bin/tool"; 4]);
    }

    #[test]
    fn a_step_without_the_guard_starts_each_program_and_then_the_guard_comes_back() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut context = Context::new(Box::new(Recorder(Arc::clone(&seen))));
        context.set_start_guard(Arc::new(OnlyTools));
        context.without_start_guard(|context| {
            assert!(context.start_guard().is_none());
            assert!(starts(context, "./mine").iter().all(io::Result::is_ok));
        });
        let stopped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            context.without_start_guard(|_| panic!("the step stops"))
        }));
        assert!(stopped.is_err());
        assert!(
            starts(&mut context, "./mine")
                .iter()
                .all(io::Result::is_err)
        );
        assert_eq!(*seen.lock().unwrap(), vec!["./mine"; 4]);
    }

    #[test]
    fn a_fetch_of_a_context_checks_its_curl_with_the_guard() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut context = Context::new(Box::new(Recorder(Arc::clone(&seen))));
        context.set_start_guard(Arc::new(OnlyTools));
        let url = "http://a.example/x";
        let refused = context.host().fetch(&FetchRequest::new(url, &[]));
        assert!(refused.is_err_and(|error| error.to_string().contains("curl is refused")),);
        assert!(context.host().fetch_url(url, &[]).is_err());
        assert!(seen.lock().unwrap().is_empty());
    }
}
