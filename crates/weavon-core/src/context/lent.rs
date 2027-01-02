use std::sync::{Arc, Mutex, PoisonError};

use super::{Context, Host, PureHost};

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
    forward_host! { self => self.inner;
        is_sandboxed
        read_file
        read_file_limited
        read_font
        read_regular_file
        open_regular_file
        file_exists
        write_file
        write_media_file
        fetch_url
        supports_single_hop_fetch
        fetch
        fetch_with_idle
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
        run_process
        run_process_with
        run_process_until
        run_process_with_idle
        create_temporary_directory
        processor_time
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::{CapabilityPolicy, PolicyHost, ProcessRequest, StandardStream, StartGuard, Text};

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
