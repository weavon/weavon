//! The functions `request` and `requestAsync`, which run the operations of
//! `weavon_wasm::api`. `WeavonNative` in `index.mjs` calls them.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use napi::bindgen_prelude::{
    Buffer, Either, FnArgs, Function, FunctionRef, JsObjectValue, Object, Uint8Array,
};
use napi::threadsafe_function::{ThreadsafeFunctionCallMode, UnknownReturnValue};
use napi::{Env, Error, Result, Status, sys};
use napi_derive::napi;

use weavon_core::CancelToken;
use weavon_wasm::api::{self, Operation, WasmOutput};
use weavon_wasm::session::{CallHost, Callback, Reply, Session};

use crate::engine::MAX_NESTING_DEPTH;
use crate::pool;

/// How often a call that waits for a callback reads its cancel token.
const CANCEL_INTERVAL: Duration = Duration::from_millis(5);

/// The number of the callback, its argument and its payload.
type AskArgs = FnArgs<(u32, u32, String)>;
type Bytes = Either<String, Uint8Array>;

/// The reply of `HostCalls` in `core.mjs`.
#[napi(object)]
pub struct HostReply {
    pub status: i32,
    pub body: Option<Bytes>,
    pub info: Option<Bytes>,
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

/// The result code and the bytes of an operation.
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

/// The input of an operation. `names` and `values` are the binary parts, and
/// `hooks` has a bit for each callback of the host.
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
    fn prepare(self, token: Option<&crate::CancelToken>) -> Result<Prepared> {
        let operation = Operation::from_name(&self.operation).ok_or_else(|| {
            let message = format!("unknown operation \"{}\".", self.operation);
            Error::new(Status::InvalidArg, message)
        })?;
        let mut session = Session::library(MAX_NESTING_DEPTH);
        session.cancel_token = Some(token.map(|token| token.inner.clone()).unwrap_or_default());
        session.deadline = self
            .timeout_ms
            .and_then(|limit| Duration::try_from_secs_f64(limit / 1000.0).ok())
            .and_then(|limit| Instant::now().checked_add(limit));
        let values = self.values.iter().map(|value| value.to_vec());
        session.parts = self.names.into_iter().zip(values).collect();
        Ok(Prepared {
            operation,
            body: self.body.map(|body| body.to_vec()).unwrap_or_default(),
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
}

/// A function that only the thread of `env` can call.
struct SameThread {
    thread: ThreadId,
    env: sys::napi_env,
    ask: FunctionRef<AskArgs, HostReply>,
}

// SAFETY: `call` uses `env` and `ask` only in the thread that made them, and
// `request` drops them in that thread before it returns.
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
            .map_or_else(|error| Reply::Failed(error.reason.clone()), Reply::from)
    }
}

/// Runs an operation in the thread of JavaScript. `ask` runs a callback and
/// returns its reply.
#[napi]
pub fn request(
    env: Env,
    request: Request,
    token: Option<&crate::CancelToken>,
    ask: Function<'_, AskArgs, HostReply>,
) -> Result<RequestOutput> {
    let prepared = request.prepare(token)?;
    let host = SameThread {
        thread: thread::current().id(),
        env: env.raw(),
        ask: ask.create_ref()?,
    };
    let call: CallHost =
        Arc::new(move |callback, argument, payload| host.call(callback, argument, payload));
    Ok(prepared.run(&call).into())
}

/// Runs an operation in a thread of the pool and returns `{ promise, reply }`.
/// `ask` starts a callback, and JavaScript gives its reply to `reply`.
#[napi(ts_return_type = "{ promise: Promise<RequestOutput>, reply: (reply: HostReply) => void }")]
pub fn request_async<'env>(
    env: &'env Env,
    request: Request,
    token: Option<&crate::CancelToken>,
    ask: Function<'_, AskArgs, UnknownReturnValue>,
) -> Result<Object<'env>> {
    let prepared = request.prepare(token)?;
    let cancel = prepared.session.cancel_token.clone().unwrap_or_default();
    let ask = ask
        .build_threadsafe_function::<AskArgs>()
        .callee_handled::<false>()
        .build()?;
    let (sender, receiver) = channel();
    let receiver = std::sync::Mutex::new(receiver);
    let call: CallHost = Arc::new(move |callback, argument, payload| {
        let arguments = (callback as u32, argument, payload.to_owned()).into();
        let status = ask.call(arguments, ThreadsafeFunctionCallMode::NonBlocking);
        if status != Status::Ok {
            return Reply::Failed(format!("the callback did not start ({status})"));
        }
        let receiver = receiver.lock().unwrap_or_else(|error| error.into_inner());
        pool::block(|| wait(&receiver, &cancel))
    });
    let (deferred, promise) = env.create_deferred()?;
    pool::spawn(Box::new(move || {
        let output = prepared.run(&call);
        deferred.resolve(move |_| Ok(RequestOutput::from(output)));
    }))
    .map_err(|error| Error::new(Status::GenericFailure, error.to_string()))?;
    let mut started = Object::new(env)?;
    started.set_named_property("promise", promise)?;
    started.set_named_property("reply", reply_function(env, sender)?)?;
    Ok(started)
}

fn reply_function(env: &Env, sender: Sender<Reply>) -> Result<Function<'_, HostReply, ()>> {
    env.create_function_from_closure("reply", move |context| {
        // The operation can stop before its callback has a result.
        let _ = sender.send(context.get::<HostReply>(0)?.into());
        Ok(())
    })
}

fn wait(replies: &Receiver<Reply>, cancel: &CancelToken) -> Reply {
    loop {
        match replies.recv_timeout(CANCEL_INTERVAL) {
            Ok(reply) => return reply,
            Err(RecvTimeoutError::Timeout) if !cancel.is_cancelled() => {}
            Err(_) => return Reply::Failed("the call stopped".to_owned()),
        }
    }
}
