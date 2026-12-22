//! The callbacks and the stop conditions of one call from Python.

use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use pyo3::prelude::*;
use pyo3::types::PyBytes;

use weavon_core::CancelToken;
use weavon_wasm::api::{CODE_CONVERT, CODE_INVALID_ARG, WasmOutput, catch_panic};
use weavon_wasm::session::{CallHost, Callback, Reply, Session};

use crate::engine::{MAX_NESTING_DEPTH, to_py_err};

/// How often a waiting call reads its cancel token.
const CANCEL_INTERVAL: Duration = Duration::from_millis(5);

/// The stack of a thread, which is as large as the stack of the main thread.
const STACK_BYTES: usize = 8 << 20;

/// The attributes of `HostCalls` in `_host.py`.
#[derive(FromPyObject)]
pub struct Call {
    hooks: u32,
    ask: Py<PyAny>,
    cancel_token: Option<Py<crate::CancelToken>>,
    timeout_ms: u64,
}

/// What stops a call before its result.
#[derive(Clone)]
struct Stop {
    token: Option<CancelToken>,
    deadline: Option<Instant>,
}

impl Stop {
    fn reached(&self) -> Option<WasmOutput> {
        if self.token.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Some(WasmOutput::cancelled());
        }
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
            .then(WasmOutput::timeout)
    }

    fn wait(&self) -> Duration {
        self.deadline.map_or(CANCEL_INTERVAL, |deadline| {
            deadline
                .saturating_duration_since(Instant::now())
                .min(CANCEL_INTERVAL)
        })
    }
}

impl Call {
    fn stop(&self, py: Python<'_>) -> Result<Stop, WasmOutput> {
        let deadline = match self.timeout_ms {
            0 => None,
            limit => Some(
                Instant::now()
                    .checked_add(Duration::from_millis(limit))
                    .ok_or_else(|| {
                        WasmOutput::error(CODE_INVALID_ARG, "timeout_ms is too large.")
                    })?,
            ),
        };
        Ok(Stop {
            token: self
                .cancel_token
                .as_ref()
                .map(|token| token.borrow(py).inner.clone()),
            deadline,
        })
    }
}

/// Runs `work` without the GIL and gives it the session of `call`.
///
/// With a cancel token or a time limit, `work` runs in its own thread, so this
/// function returns when the call must stop. The thread ends at its next check
/// of the token. Each callback runs in the thread of the caller.
pub fn run<T: Send + 'static>(
    py: Python<'_>,
    call: Call,
    work: impl FnOnce(Session) -> Result<T, WasmOutput> + Send + 'static,
) -> PyResult<T> {
    let result = call.stop(py).and_then(|stop| {
        let Call { hooks, ask, .. } = call;
        py.detach(move || {
            let host: CallHost = Arc::new(move |callback, argument, payload| {
                ask_python(&ask, callback, argument, payload)
            });
            let mut session = Session::library(MAX_NESTING_DEPTH);
            session.cancel_token.clone_from(&stop.token);
            session.deadline = stop.deadline;
            let work = move |host: &CallHost| {
                session.set_host(hooks, host);
                catch_panic(move || work(session))
            };
            if stop.token.is_none() && stop.deadline.is_none() {
                work(&host)
            } else {
                run_in_thread(&stop, &host, work)
            }
        })
    });
    result.map_err(|error| to_py_err(py, &error))
}

fn ask_python(ask: &Py<PyAny>, callback: Callback, argument: u32, payload: &str) -> Reply {
    type Fields<'py> = (i32, Option<Bound<'py, PyBytes>>, Option<String>);
    Python::attach(|py| {
        ask.bind(py)
            .call1((callback as u32, argument, payload))
            .and_then(|reply| reply.extract::<Fields<'_>>())
            .map_or_else(
                |error| Reply::Failed(error.to_string()),
                |(status, body, info)| {
                    let body = body.map(|body| body.as_bytes().to_vec());
                    Reply::new(
                        status,
                        body.unwrap_or_default(),
                        info.unwrap_or_default().as_bytes(),
                    )
                },
            )
    })
}

enum Event<T> {
    Ask(Callback, u32, String),
    Done(Result<T, WasmOutput>),
}

fn run_in_thread<T: Send + 'static>(
    stop: &Stop,
    host: &CallHost,
    work: impl FnOnce(&CallHost) -> Result<T, WasmOutput> + Send + 'static,
) -> Result<T, WasmOutput> {
    let (sender, events) = channel();
    let (reply, replies) = channel();
    let replies = Mutex::new(replies);
    let ask = sender.clone();
    let forward: CallHost = Arc::new(move |callback, argument, payload| {
        let replies = replies.lock().unwrap_or_else(PoisonError::into_inner);
        ask.send(Event::Ask(callback, argument, payload.to_owned()))
            .ok()
            .and_then(|()| replies.recv().ok())
            .unwrap_or_else(|| Reply::Failed("the call stopped".to_owned()))
    });
    let failed = |message: &str| WasmOutput::error(CODE_CONVERT, message);
    let start = move || {
        // The caller does not wait for the result of a stopped call.
        let _ = sender.send(Event::Done(work(&forward)));
    };
    if let Some(stopped) = stop.reached() {
        return Err(stopped);
    }
    thread::Builder::new()
        .name("weavon".to_owned())
        .stack_size(STACK_BYTES)
        .spawn(start)
        .map_err(|error| failed(&format!("the thread did not start: {error}")))?;
    loop {
        match events.recv_timeout(stop.wait()) {
            Ok(Event::Done(result)) => return result,
            Ok(Event::Ask(callback, argument, payload)) => {
                if reply.send(host(callback, argument, &payload)).is_err() {
                    return Err(failed("the thread stopped."));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(failed("the thread stopped.")),
        }
        if let Some(stopped) = stop.reached() {
            return Err(stopped);
        }
    }
}
