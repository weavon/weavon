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

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(5);

const STACK_BYTES: usize = 8 << 20;

#[derive(FromPyObject)]
pub struct HostCalls {
    hooks: u32,
    ask: Py<PyAny>,
    cancel_token: Option<Py<crate::CancelToken>>,
    timeout_ms: u64,
}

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
        self.deadline.map_or(CANCEL_POLL_INTERVAL, |deadline| {
            deadline
                .saturating_duration_since(Instant::now())
                .min(CANCEL_POLL_INTERVAL)
        })
    }
}

impl HostCalls {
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

pub fn run<T: Send + 'static>(
    py: Python<'_>,
    call: HostCalls,
    work: impl FnOnce(Session) -> Result<T, WasmOutput> + Send + 'static,
) -> PyResult<T> {
    let result = call.stop(py).and_then(|stop| {
        let HostCalls { hooks, ask, .. } = call;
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
                run_until_stopped(&stop, &host, work)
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

fn run_until_stopped<T: Send + 'static>(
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
