use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use napi::bindgen_prelude::{
    Buffer, Either, FnArgs, Function, FunctionRef, JsObjectValue, Object, Uint8Array, Unknown,
};
use napi::threadsafe_function::{ThreadsafeFunctionCallMode, UnknownReturnValue};
use napi::{Env, Error, Result, Status, sys};
use napi_derive::napi;

use weavon_ast::Pandoc;
use weavon_core::{CancelToken, Limits};
use weavon_wasm::api::{self, CODE_INVALID_ARG, Operation, WasmOutput};
use weavon_wasm::session::{CallHost, Callback, Reply, Session};

use crate::engine::MAX_NESTING_DEPTH;
use crate::pool;

const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(5);

pub type AskArgs = FnArgs<(u32, u32, String)>;
type Bytes = Either<String, Uint8Array>;

#[napi(object)]
pub struct HostReply {
    pub status: i32,
    pub body: Option<Bytes>,
    pub info: Option<Bytes>,
    /// `true` when the caller stopped the call during the callback.
    pub stop: Option<bool>,
}

impl From<HostReply> for Reply {
    fn from(reply: HostReply) -> Self {
        let bytes = |value: Option<Bytes>| match value {
            None => Vec::new(),
            Some(Either::A(text)) => text.into_bytes(),
            Some(Either::B(data)) => data.to_vec(),
        };
        Reply::new(reply.status, bytes(reply.body), &bytes(reply.info))
    }
}

#[napi(object, object_from_js = false)]
pub struct RequestOutput {
    pub code: i32,
    pub data: Buffer,
}

impl From<WasmOutput> for RequestOutput {
    fn from(output: WasmOutput) -> Self {
        Self {
            code: output.code,
            data: output.data.into(),
        }
    }
}

#[napi(object, object_to_js = false)]
pub struct Request {
    pub operation: String,
    pub body: Option<Uint8Array>,
    pub names: Vec<String>,
    pub values: Vec<Uint8Array>,
    pub hooks: u32,
    pub timeout_ms: Option<f64>,
}

struct Prepared {
    operation: Operation,
    body: Vec<u8>,
    session: Session,
    hooks: u32,
}

impl Request {
    fn prepare(self) -> std::result::Result<Prepared, WasmOutput> {
        let operation = Operation::from_name(&self.operation).ok_or_else(|| {
            let message = format!("unknown operation \"{}\".", self.operation);
            WasmOutput::error(CODE_INVALID_ARG, &message)
        })?;
        let mut session = Session::library(MAX_NESTING_DEPTH);
        session.deadline = self
            .timeout_ms
            .and_then(|limit| Duration::try_from_secs_f64(limit / 1000.0).ok())
            .and_then(|limit| Instant::now().checked_add(limit));
        let parts: Vec<(String, &[u8])> = self
            .names
            .into_iter()
            .zip(self.values.iter().map(AsRef::as_ref))
            .collect();
        let body = self.body.as_deref().unwrap_or_default();
        let body = api::copy_request(operation, body, &parts, &mut session)?;
        Ok(Prepared {
            operation,
            body,
            session,
            hooks: self.hooks,
        })
    }
}

impl Prepared {
    fn run(mut self, call: &CallHost) -> WasmOutput {
        self.session.set_host(self.hooks, call);
        api::run(self.operation, &self.body, self.session)
    }

    fn read_document(mut self, call: &CallHost) -> std::result::Result<Pandoc, WasmOutput> {
        self.session.set_host(self.hooks, call);
        api::read_document(&self.body, self.session)
    }
}

struct SameThread {
    thread: ThreadId,
    env: sys::napi_env,
    ask: FunctionRef<AskArgs, HostReply>,
    cancel: CancelToken,
}

// SAFETY: `call` uses `env` and `ask` only in the thread that made them, and
// `run_here` drops them in that thread before it returns.
unsafe impl Send for SameThread {}
// SAFETY: as above.
unsafe impl Sync for SameThread {}

impl SameThread {
    fn call(&self, callback: Callback, argument: u32, payload: &str) -> Reply {
        if thread::current().id() != self.thread {
            return Reply::Failed("the callback runs only in its own thread".to_owned());
        }
        let env = Env::from_raw(self.env);
        self.ask
            .borrow_back(&env)
            .and_then(|ask| ask.call((callback as u32, argument, payload.to_owned()).into()))
            .map_or_else(failed, |reply| {
                if reply.stop == Some(true) {
                    self.cancel.cancel();
                }
                reply.into()
            })
    }
}

fn failed(error: Error) -> Reply {
    Reply::Failed(error.reason.clone())
}

fn run_here<T>(
    env: &Env,
    request: Request,
    ask: &Function<'_, AskArgs, HostReply>,
    work: impl FnOnce(Prepared, &CallHost) -> std::result::Result<T, WasmOutput>,
) -> Result<std::result::Result<T, WasmOutput>> {
    let prepared = match request.prepare() {
        Ok(prepared) => prepared,
        Err(output) => return Ok(Err(output)),
    };
    let host = SameThread {
        thread: thread::current().id(),
        env: env.raw(),
        ask: ask.create_ref()?,
        cancel: prepared.session.cancel_token(),
    };
    let call: CallHost =
        Arc::new(move |callback, argument, payload| host.call(callback, argument, payload));
    Ok(work(prepared, &call))
}

/// Returns the largest size of the documents and the files of one request. A
/// comparison has two documents, and each other request has one.
#[napi]
pub fn max_bytes() -> f64 {
    2.0 * Limits::restricted().max_input_size as f64
}

#[napi]
pub fn request(
    env: Env,
    request: Request,
    ask: Function<'_, AskArgs, HostReply>,
) -> Result<RequestOutput> {
    let output = run_here(&env, request, &ask, |prepared, call| Ok(prepared.run(call)))?;
    Ok(output.unwrap_or_else(|failed| failed).into())
}

/// Reads a document for `Document.parse`. A failed result has no document.
pub fn read_document(
    env: &Env,
    request: Request,
    ask: &Function<'_, AskArgs, HostReply>,
) -> Result<std::result::Result<Pandoc, RequestOutput>> {
    run_here(env, request, ask, Prepared::read_document)
        .map(|document| document.map_err(RequestOutput::from))
}

#[napi(
    ts_return_type = "{ promise: Promise<RequestOutput>, reply: (reply: HostReply) => void, cancel: () => void }"
)]
pub fn request_async<'env>(
    env: &'env Env,
    request: Request,
    ask: Function<'_, AskArgs, UnknownReturnValue>,
) -> Result<Object<'env>> {
    let (sender, receiver) = channel();
    let (deferred, promise) = env.create_deferred()?;
    let result = |output: WasmOutput| move |_: Env| Ok(RequestOutput::from(output));
    let cancel = match request.prepare() {
        Ok(prepared) => {
            let cancel = prepared.session.cancel_token();
            let call = call_other_thread(&ask, receiver, cancel.clone())?;
            pool::spawn(Box::new(move || {
                deferred.resolve(result(prepared.run(&call)));
            }))
            .map_err(|error| Error::new(Status::GenericFailure, error.to_string()))?;
            cancel
        }
        Err(output) => {
            deferred.resolve(result(output));
            CancelToken::new()
        }
    };
    let mut started = Object::new(env)?;
    started.set_named_property("promise", promise)?;
    started.set_named_property("reply", reply_function(env, sender)?)?;
    started.set_named_property("cancel", cancel_function(env, cancel)?)?;
    Ok(started)
}

fn call_other_thread(
    ask: &Function<'_, AskArgs, UnknownReturnValue>,
    receiver: Receiver<Reply>,
    cancel: CancelToken,
) -> Result<CallHost> {
    let ask = ask
        .build_threadsafe_function::<AskArgs>()
        .callee_handled::<false>()
        .build()?;
    let receiver = Mutex::new(receiver);
    Ok(Arc::new(move |callback, argument, payload| {
        let arguments = (callback as u32, argument, payload.to_owned()).into();
        let status = ask.call(arguments, ThreadsafeFunctionCallMode::NonBlocking);
        if status != Status::Ok {
            return Reply::Failed(format!("the callback did not start ({status})"));
        }
        let receiver = receiver.lock().unwrap_or_else(PoisonError::into_inner);
        pool::block(|| wait(&receiver, &cancel))
    }))
}

/// The thread of the call waits for one reply after each question, so a value
/// that is not a [`HostReply`] is also a reply.
fn reply_function(env: &Env, sender: Sender<Reply>) -> Result<Function<'_, HostReply, ()>> {
    env.create_function_from_closure("reply", move |context| {
        let reply = match context.get::<Either<HostReply, Unknown<'_>>>(0) {
            Ok(Either::A(reply)) => reply.into(),
            Ok(Either::B(_)) => Reply::Failed("the reply is not an object".to_owned()),
            Err(error) => failed(error),
        };
        let _ = sender.send(reply);
        Ok(())
    })
}

fn cancel_function(env: &Env, cancel: CancelToken) -> Result<Function<'_, (), ()>> {
    env.create_function_from_closure("cancel", move |_| {
        cancel.cancel();
        Ok(())
    })
}

fn wait(replies: &Receiver<Reply>, cancel: &CancelToken) -> Reply {
    loop {
        match replies.recv_timeout(CANCEL_POLL_INTERVAL) {
            Ok(reply) => return reply,
            Err(RecvTimeoutError::Timeout) if !cancel.is_cancelled() => {}
            Err(_) => return Reply::Failed("the call stopped".to_owned()),
        }
    }
}
