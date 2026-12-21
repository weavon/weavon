use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use weavon_ast::Text;

use crate::byte_source::ByteSource;
use crate::error::Result;
use crate::logging::LogMessage;

use super::{
    Accounts, Context, EntryAccess, FetchRequest, FetchResponse, Host, PathKind, PathTimes,
    ProcessOutput, ProcessRequest, PureHost, StandardStream, Timestamp,
};

type Slot = Arc<Mutex<Option<Box<dyn Host>>>>;

/// The host of a [`Context`] while [`Context::with_host_layer`] runs. It
/// forwards each call to that host, and gives the host back to the context
/// when the wrapper drops it.
pub struct LentHost {
    inner: Box<dyn Host>,
    slot: Slot,
}

impl Drop for LentHost {
    fn drop(&mut self) {
        let inner = std::mem::replace(&mut self.inner, PureHost::default().boxed());
        *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(inner);
    }
}

impl Context {
    /// Runs `f` with the host that `wrap` makes around the host of the
    /// context, then puts the original host back, also when `f` panics.
    pub fn with_host_layer<T>(
        &mut self,
        wrap: impl FnOnce(LentHost) -> Box<dyn Host>,
        f: impl FnOnce(&mut Context) -> T,
    ) -> T {
        struct Restore<'a> {
            context: &'a mut Context,
            slot: Slot,
        }
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                drop(self.context.replace_host(PureHost::default().boxed()));
                let inner = self
                    .slot
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some(inner) = inner {
                    let _ = self.context.replace_host(inner);
                }
            }
        }

        let slot = Slot::default();
        let lent = LentHost {
            inner: self.replace_host(PureHost::default().boxed()),
            slot: Arc::clone(&slot),
        };
        let _ = self.replace_host(wrap(lent));
        let restore = Restore {
            context: self,
            slot,
        };
        f(restore.context)
    }
}

impl Host for LentHost {
    fn is_sandboxed(&self) -> bool {
        self.inner.is_sandboxed()
    }

    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.inner.read_file(path)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.inner.read_file_limited(path, max_bytes)
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.inner.read_font(path, max_bytes)
    }

    fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>> {
        self.inner.read_regular_file(path, max_bytes)
    }

    fn open_regular_file(&mut self, path: &str, max_bytes: u64) -> io::Result<Box<dyn ByteSource>> {
        self.inner.open_regular_file(path, max_bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.inner.file_exists(path)
    }

    fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        self.inner.write_file(path, contents)
    }

    fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> io::Result<()> {
        self.inner.write_media_file(root_dir, rel_path, contents)
    }

    fn fetch_url(
        &mut self,
        url: &str,
        headers: &[(Text, Text)],
    ) -> Result<(Vec<u8>, Option<Text>)> {
        self.inner.fetch_url(url, headers)
    }

    fn supports_single_hop_fetch(&self) -> bool {
        self.inner.supports_single_hop_fetch()
    }

    fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse> {
        self.inner.fetch(request)
    }

    fn fetch_with_idle(
        &mut self,
        request: &FetchRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> Result<FetchResponse> {
        self.inner.fetch_with_idle(request, idle_timeout)
    }

    fn current_time(&mut self) -> Timestamp {
        self.inner.current_time()
    }

    fn random_bytes(&mut self, count: usize) -> Vec<u8> {
        self.inner.random_bytes(count)
    }

    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        self.inner.environment_variable(name)
    }

    fn show_log_message(&mut self, message: &LogMessage) {
        self.inner.show_log_message(message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        self.inner.show_process_stderr(bytes);
    }

    fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
        self.inner.write_standard_stream(stream, bytes);
    }

    fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        self.inner.list_directory(path)
    }

    fn create_directory(&mut self, path: &str, parents: bool) -> io::Result<()> {
        self.inner.create_directory(path, parents)
    }

    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn remove_directory(&mut self, path: &str, recursive: bool) -> io::Result<()> {
        self.inner.remove_directory(path, recursive)
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.inner.rename(from, to)
    }

    fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.inner.copy_file(from, to)
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        self.inner.path_kind(path, follow_links)
    }

    fn is_regular_file(&mut self, path: &str) -> io::Result<bool> {
        self.inner.is_regular_file(path)
    }

    fn path_times(&mut self, path: &str) -> io::Result<PathTimes> {
        self.inner.path_times(path)
    }

    fn canonical_path(&mut self, path: &str) -> io::Result<Text> {
        self.inner.canonical_path(path)
    }

    fn read_link(&mut self, path: &str) -> io::Result<Text> {
        self.inner.read_link(path)
    }

    fn entry_access(&mut self, paths: &[&str]) -> io::Result<Vec<EntryAccess>> {
        self.inner.entry_access(paths)
    }

    fn accounts(&mut self) -> io::Result<Accounts> {
        self.inner.accounts()
    }

    fn user_id(&mut self) -> io::Result<u32> {
        self.inner.user_id()
    }

    fn working_directory(&mut self) -> io::Result<Text> {
        self.inner.working_directory()
    }

    fn set_working_directory(&mut self, path: &str) -> io::Result<()> {
        self.inner.set_working_directory(path)
    }

    fn environment(&mut self) -> io::Result<Vec<(Text, Text)>> {
        self.inner.environment()
    }

    fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> io::Result<()> {
        self.inner.set_environment_variable(name, value)
    }

    fn run_process(
        &mut self,
        program: &str,
        arguments: &[Text],
        input: &[u8],
    ) -> io::Result<ProcessOutput> {
        self.inner.run_process(program, arguments, input)
    }

    fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput> {
        self.inner.run_process_with(request)
    }

    fn run_process_until(
        &mut self,
        request: &ProcessRequest<'_>,
        deadline: Option<std::time::Instant>,
        cancel: Option<&crate::CancelToken>,
    ) -> io::Result<ProcessOutput> {
        self.inner.run_process_until(request, deadline, cancel)
    }

    fn run_process_with_idle(
        &mut self,
        request: &ProcessRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> io::Result<ProcessOutput> {
        self.inner.run_process_with_idle(request, idle_timeout)
    }

    fn create_temporary_directory(&mut self, parent: &str, template: &str) -> io::Result<Text> {
        self.inner.create_temporary_directory(parent, template)
    }

    fn processor_time(&mut self) -> io::Result<std::time::Duration> {
        self.inner.processor_time()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::{CapabilityPolicy, PolicyHost, ProcessRequest, StandardStream, StartGuard};

    struct Marked;

    impl Host for Marked {
        fn environment_variable(&mut self, _name: &str) -> Option<Text> {
            Some("inner".into())
        }
    }

    struct Upper<H>(H);

    impl<H: Host> Host for Upper<H> {
        fn environment_variable(&mut self, name: &str) -> Option<Text> {
            self.0
                .environment_variable(name)
                .map(|value| value.to_uppercase())
        }
    }

    #[test]
    fn the_layer_wraps_the_host_while_the_step_runs_and_then_goes_away() {
        let mut context = Context::new(Box::new(Marked));
        let inside = context.with_host_layer(
            |lent| Box::new(Upper(lent)),
            |context| context.host().environment_variable("X"),
        );
        assert_eq!(inside.as_deref(), Some("INNER"));
        assert_eq!(
            context.host().environment_variable("X").as_deref(),
            Some("inner")
        );
    }

    #[test]
    fn the_host_comes_back_when_the_step_panics() {
        let mut context = Context::new(Box::new(Marked));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            context.with_host_layer(|lent| Box::new(Upper(lent)), |_| panic!("step"))
        }));
        assert!(result.is_err());
        assert_eq!(
            context.host().environment_variable("X").as_deref(),
            Some("inner")
        );
    }

    type Writes = Arc<Mutex<Vec<(StandardStream, Vec<u8>)>>>;

    struct StreamProbe(Writes);

    impl Host for StreamProbe {
        fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
            self.0.lock().unwrap().push((stream, bytes.to_vec()));
        }
    }

    #[test]
    fn each_wrapper_passes_on_the_bytes_of_a_standard_stream() {
        let writes = Writes::default();
        let mut context = Context::new(Box::new(StreamProbe(Arc::clone(&writes))));
        struct NoStart;
        impl StartGuard for NoStart {
            fn program(
                &self,
                _request: &ProcessRequest<'_>,
            ) -> std::result::Result<Text, crate::StartRefusal> {
                Err(crate::StartRefusal::Refused("no start".into()))
            }
        }
        context.set_start_guard(Arc::new(NoStart));
        context.with_host_layer(
            |lent| {
                let (recording, _) = crate::RecordingHost::new(lent);
                Box::new(PolicyHost::new(recording, CapabilityPolicy::deny_all()))
            },
            |context| {
                context
                    .host()
                    .write_standard_stream(StandardStream::Output, b"out\x1b");
                context
                    .host()
                    .write_standard_stream(StandardStream::Error, b"err\x1b");
            },
        );
        assert_eq!(
            *writes.lock().unwrap(),
            [
                (StandardStream::Output, b"out\x1b".to_vec()),
                (StandardStream::Error, b"err\x1b".to_vec()),
            ]
        );
    }
}
