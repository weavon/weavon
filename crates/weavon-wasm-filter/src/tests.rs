//! Unit tests. The modules are built by hand with a small encoder.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test stops at the first failure"
)]

use std::time::{Duration, Instant};

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{CancelToken, Context, PureHost};

use super::*;

const I32: u8 = 0x7F;
const I64: u8 = 0x7E;
const F32: u8 = 0x7D;
const F64: u8 = 0x7C;
const VOID: u8 = 0x40;
const BLOCK: u8 = 0x02;
const LOOP: u8 = 0x03;
const IF: u8 = 0x04;
const ELSE: u8 = 0x05;
const END: u8 = 0x0B;
const BR: u8 = 0x0C;
const BR_IF: u8 = 0x0D;
const CALL: u8 = 0x10;
const DROP: u8 = 0x1A;
const LOCAL_GET: u8 = 0x20;
const LOCAL_SET: u8 = 0x21;
const LOCAL_TEE: u8 = 0x22;
const I32_LOAD: u8 = 0x28;
const I32_LOAD8_U: u8 = 0x2D;
const I32_STORE: u8 = 0x36;
const I32_STORE8: u8 = 0x3A;
const MEMORY_GROW: u8 = 0x40;
const UNREACHABLE: u8 = 0x00;
const BR_TABLE: u8 = 0x0E;
const FUNCREF: u8 = 0x70;
const EXTERNREF: u8 = 0x6F;
const I32_EQZ: u8 = 0x45;
const I32_EQ: u8 = 0x46;
const I32_GE_U: u8 = 0x4F;
const I32_ADD: u8 = 0x6A;
const I32_MUL: u8 = 0x6C;
const I32_DIV_S: u8 = 0x6D;
const I64_OR: u8 = 0x84;
const I64_SHL: u8 = 0x86;
const I64_EXTEND_I32_U: u8 = 0xAD;

macro_rules! asm {
    ($($part:expr),* $(,)?) => {{
        let mut out: Vec<u8> = Vec::new();
        $( out.extend_from_slice(AsRef::<[u8]>::as_ref(&$part)); )*
        out
    }};
}

fn uleb(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn sleb(mut value: i64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0) {
            out.push(byte);
            return out;
        }
        out.push(byte | 0x80);
    }
}

fn i32c(value: i32) -> Vec<u8> {
    asm![[0x41], sleb(i64::from(value))]
}

fn i64c(value: i64) -> Vec<u8> {
    asm![[0x42], sleb(value)]
}

fn vector(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = uleb(items.len() as u64);
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

fn name(text: &str) -> Vec<u8> {
    asm![uleb(text.len() as u64), text.as_bytes()]
}

#[derive(Default)]
struct Builder {
    types: Vec<Vec<u8>>,
    imports: Vec<Vec<u8>>,
    funcs: Vec<Vec<u8>>,
    tables: Vec<Vec<u8>>,
    memory: Option<Vec<u8>>,
    exports: Vec<Vec<u8>>,
    start: Option<u32>,
    elems: Vec<Vec<u8>>,
    codes: Vec<Vec<u8>>,
    datas: Vec<Vec<u8>>,
    imported: u32,
}

impl Builder {
    fn ty(&mut self, params: &[u8], results: &[u8]) -> u32 {
        let params: Vec<Vec<u8>> = params.iter().map(|&t| vec![t]).collect();
        let results: Vec<Vec<u8>> = results.iter().map(|&t| vec![t]).collect();
        self.types
            .push(asm![[0x60], vector(&params), vector(&results)]);
        self.types.len() as u32 - 1
    }

    fn import(&mut self, module: &str, field: &str, params: &[u8], results: &[u8]) -> u32 {
        let ty = self.ty(params, results);
        self.imports
            .push(asm![name(module), name(field), [0], uleb(u64::from(ty))]);
        self.imported += 1;
        self.imported - 1
    }

    fn wasi(&mut self, field: &str, params: &[u8]) -> u32 {
        self.import("wasi_snapshot_preview1", field, params, &[I32])
    }

    /// Adds a function; the body gets its final `end`.
    fn func(&mut self, params: &[u8], results: &[u8], locals: &[(u32, u8)], body: &[u8]) -> u32 {
        let ty = self.ty(params, results);
        self.funcs.push(uleb(u64::from(ty)));
        let locals: Vec<Vec<u8>> = locals
            .iter()
            .map(|&(count, t)| asm![uleb(u64::from(count)), [t]])
            .collect();
        let code = asm![vector(&locals), body, [END]];
        self.codes.push(asm![uleb(code.len() as u64), code]);
        self.imported + self.funcs.len() as u32 - 1
    }

    fn export(&mut self, field: &str, kind: u8, index: u32) {
        self.exports
            .push(asm![name(field), [kind], uleb(u64::from(index))]);
    }

    fn memory(&mut self, min: u32, max: Option<u32>) {
        self.memory = Some(match max {
            Some(max) => asm![[1], uleb(u64::from(min)), uleb(u64::from(max))],
            None => asm![[0], uleb(u64::from(min))],
        });
        self.export("memory", 2, 0);
    }

    fn data(&mut self, offset: i32, bytes: &[u8]) {
        self.datas
            .push(asm![[0], i32c(offset), [END], name_bytes(bytes)]);
    }

    fn table_with(&mut self, funcs: &[u32]) {
        self.tables.push(asm![[0x70, 0], uleb(funcs.len() as u64)]);
        let items: Vec<Vec<u8>> = funcs.iter().map(|&f| uleb(u64::from(f))).collect();
        self.elems.push(asm![[0], i32c(0), [END], vector(&items)]);
    }

    fn build(&self) -> Vec<u8> {
        let section = |id: u8, items: &[Vec<u8>]| {
            if items.is_empty() {
                return Vec::new();
            }
            let body = vector(items);
            asm![[id], uleb(body.len() as u64), body]
        };
        let memory: Vec<Vec<u8>> = self.memory.iter().cloned().collect();
        let start = self.start.map_or_else(Vec::new, |func| {
            let body = uleb(u64::from(func));
            asm![[8], uleb(body.len() as u64), body]
        });
        asm![
            b"\0asm",
            [1, 0, 0, 0],
            section(1, &self.types),
            section(2, &self.imports),
            section(3, &self.funcs),
            section(4, &self.tables),
            section(5, &memory),
            section(7, &self.exports),
            start,
            section(9, &self.elems),
            section(10, &self.codes),
            section(11, &self.datas),
        ]
    }
}

fn name_bytes(bytes: &[u8]) -> Vec<u8> {
    asm![uleb(bytes.len() as u64), bytes]
}

fn context() -> Context {
    Context::new(Box::new(PureHost::default()))
}

fn run_with(wasm: &[u8], input: &[u8], limits: &WasmFilterLimits) -> ModuleOutput {
    let args: Vec<Text> = vec!["filter.wasm".into(), "html".into()];
    let env: Vec<(Text, Text)> = vec![
        ("PANDOC_VERSION".into(), "3.14".into()),
        ("PANDOC_READER_OPTIONS".into(), "{}".into()),
    ];
    run_module(wasm, input, &args, &env, limits, &context())
}

fn run(wasm: &[u8]) -> ModuleOutput {
    run_with(wasm, b"", &WasmFilterLimits::default())
}

/// The status of a module whose `_start` runs `body`.
fn start_status(
    body: &[u8],
    locals: &[(u32, u8)],
    memory: Option<u32>,
) -> std::result::Result<i32, WasmError> {
    let mut b = Builder::default();
    if let Some(pages) = memory {
        b.memory(pages, None);
    }
    let start = b.func(&[], &[], locals, body);
    b.export("_start", 0, start);
    run(&b.build()).status
}

/// Calls the exported function `f` of a module with arguments.
fn call(b: &Builder, args: &[u64]) -> std::result::Result<Vec<u64>, WasmError> {
    let wasm = b.build();
    let ctx = context();
    let mut poller = Poller::new(&ctx);
    let module = decode::parse(&wasm, &mut poller)?;
    let codes = validate::compile(&module, &mut poller)?;
    let wasi = wasi::Wasi::new(b"", &[], &[], 1 << 20);
    let mut instance =
        exec::Instance::new(&module, &codes, &WasmFilterLimits::default(), wasi, &ctx)?;
    instance.initialize()?;
    let func = module.export_func("f").expect("f is exported");
    instance.invoke(func, args)
}

/// A function `(ptr, len) -> i64` that changes each `!` to `?` and gives
/// `(ptr << 32) | len`.
fn add_map(b: &mut Builder) -> u32 {
    let body = asm![
        [BLOCK, VOID, LOOP, VOID],
        [LOCAL_GET, 2, LOCAL_GET, 1, I32_GE_U, BR_IF, 1],
        [LOCAL_GET, 0, LOCAL_GET, 2, I32_ADD],
        [LOCAL_GET, 0, LOCAL_GET, 2, I32_ADD, I32_LOAD8_U, 0, 0],
        [LOCAL_TEE, 3],
        i32c(33),
        [I32_EQ, IF, I32],
        i32c(63),
        [ELSE, LOCAL_GET, 3, END],
        [I32_STORE8, 0, 0],
        [LOCAL_GET, 2],
        i32c(1),
        [I32_ADD, LOCAL_SET, 2, BR, 0, END, END],
        [LOCAL_GET, 0, I64_EXTEND_I32_U],
        i64c(32),
        [I64_SHL, LOCAL_GET, 1, I64_EXTEND_I32_U, I64_OR],
    ];
    b.func(&[I32, I32], &[I64], &[(2, I32)], &body)
}

fn reactor_filter() -> Vec<u8> {
    let mut b = Builder::default();
    b.memory(4, None);
    let alloc = b.func(&[I32], &[I32], &[], &i32c(1024));
    let map = add_map(&mut b);
    b.export("weavon_filter_alloc", 0, alloc);
    b.export("weavon_filter_run", 0, map);
    b.build()
}

/// A WASI command that reads standard input, changes `!` to `?`, and writes
/// standard output.
fn wasi_filter() -> Vec<u8> {
    let mut b = Builder::default();
    let fd_read = b.wasi("fd_read", &[I32; 4]);
    let fd_write = b.wasi("fd_write", &[I32; 4]);
    b.memory(4, None);
    let map = add_map(&mut b);
    let body = asm![
        [BLOCK, VOID, LOOP, VOID],
        i32c(0),
        [LOCAL_GET, 0],
        i32c(1024),
        [I32_ADD, I32_STORE, 2, 0],
        i32c(4),
        i32c(65536),
        [I32_STORE, 2, 0],
        i32c(0),
        i32c(0),
        i32c(1),
        i32c(8),
        [CALL, fd_read as u8, BR_IF, 1],
        i32c(8),
        [I32_LOAD, 2, 0, LOCAL_TEE, 1, I32_EQZ, BR_IF, 1],
        [
            LOCAL_GET, 0, LOCAL_GET, 1, I32_ADD, LOCAL_SET, 0, BR, 0, END, END
        ],
        i32c(1024),
        [LOCAL_GET, 0, CALL, map as u8, DROP],
        i32c(0),
        i32c(1024),
        [I32_STORE, 2, 0],
        i32c(4),
        [LOCAL_GET, 0, I32_STORE, 2, 0],
        i32c(1),
        i32c(0),
        i32c(1),
        i32c(8),
        [CALL, fd_write as u8, DROP],
    ];
    let start = b.func(&[], &[], &[(2, I32)], &body);
    b.export("_start", 0, start);
    b.build()
}

fn hello_doc() -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![Inline::Str("Hello!".into())])],
    }
}

fn filter(wasm: &[u8]) -> Result<Pandoc> {
    let args: Vec<Text> = vec!["filter.wasm".into(), "html".into()];
    let limits = WasmFilterLimits::default();
    run_wasm_filter(wasm, &hello_doc(), &args, &[], &limits, &mut context())
}

#[test]
fn a_reactor_filter_changes_the_document() {
    let doc = filter(&reactor_filter()).expect("the filter runs");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("Hello?".into())])]
    );
}

#[test]
fn a_wasi_filter_changes_the_document() {
    let doc = filter(&wasi_filter()).expect("the filter runs");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("Hello?".into())])]
    );
}

#[test]
fn a_wasi_filter_gets_only_the_given_arguments_and_environment() {
    let mut b = Builder::default();
    let args_sizes = b.wasi("args_sizes_get", &[I32; 2]);
    let environ_sizes = b.wasi("environ_sizes_get", &[I32; 2]);
    let environ_get = b.wasi("environ_get", &[I32; 2]);
    let fd_write = b.wasi("fd_write", &[I32; 4]);
    let exit = b.import("wasi_snapshot_preview1", "proc_exit", &[I32], &[]);
    b.memory(1, None);
    let body = asm![
        i32c(0),
        i32c(4),
        [CALL, args_sizes as u8, DROP],
        i32c(8),
        i32c(12),
        [CALL, environ_sizes as u8, DROP],
        i32c(100),
        i32c(200),
        [CALL, environ_get as u8, DROP],
        // The iovec at 16: the environment strings at 200.
        i32c(16),
        i32c(200),
        [I32_STORE, 2, 0],
        i32c(20),
        i32c(12),
        [I32_LOAD, 2, 0, I32_STORE, 2, 0],
        i32c(1),
        i32c(16),
        i32c(1),
        i32c(24),
        [CALL, fd_write as u8, DROP],
        i32c(0),
        [I32_LOAD, 2, 0],
        i32c(100),
        [I32_MUL],
        i32c(8),
        [I32_LOAD, 2, 0, I32_ADD, CALL, exit as u8],
    ];
    let start = b.func(&[], &[], &[], &body);
    b.export("_start", 0, start);
    let output = run(&b.build());
    assert_eq!(output.status, Ok(202));
    assert_eq!(
        output.stdout,
        b"PANDOC_VERSION=3.14\0PANDOC_READER_OPTIONS={}\0"
    );
}

#[test]
fn a_non_zero_exit_status_is_a_filter_error() {
    let mut b = Builder::default();
    let exit = b.import("wasi_snapshot_preview1", "proc_exit", &[I32], &[]);
    let start = b.func(&[], &[], &[], &asm![i32c(3), [CALL, exit as u8]]);
    b.export("_start", 0, start);
    let error = filter(&b.build()).expect_err("the status is 3");
    assert_eq!(
        error.to_string(),
        "Error running filter 'filter.wasm':\nFilter returned error status 3"
    );
}

#[test]
fn the_host_file_system_is_not_reachable() {
    let mut b = Builder::default();
    let prestat = b.wasi("fd_prestat_get", &[I32; 2]);
    let path_open = b.wasi("path_open", &[I32, I32, I32, I32, I32, I64, I64, I32, I32]);
    let exit = b.import("wasi_snapshot_preview1", "proc_exit", &[I32], &[]);
    b.memory(1, None);
    let preopen = b.func(
        &[],
        &[],
        &[],
        &asm![i32c(3), i32c(0), [CALL, prestat as u8, CALL, exit as u8]],
    );
    let open = b.func(
        &[],
        &[],
        &[],
        &asm![
            i32c(3),
            i32c(0),
            i32c(0),
            i32c(4),
            i32c(0),
            i64c(-1),
            i64c(-1),
            i32c(0),
            i32c(8),
            [CALL, path_open as u8, CALL, exit as u8]
        ],
    );
    b.export("_start", 0, preopen);
    let wasm = b.build();
    assert_eq!(run(&wasm).status, Ok(8), "fd_prestat_get gives EBADF");
    b.exports.pop();
    b.export("_start", 0, open);
    assert_eq!(run(&b.build()).status, Ok(2), "path_open gives EACCES");
}

#[test]
fn an_infinite_loop_uses_all_fuel_quickly() {
    let mut b = Builder::default();
    let start = b.func(&[], &[], &[], &[LOOP, VOID, BR, 0, END]);
    b.export("_start", 0, start);
    let limits = WasmFilterLimits {
        max_fuel: 1_000_000,
        ..WasmFilterLimits::default()
    };
    let started = Instant::now();
    let status = run_with(&b.build(), b"", &limits).status;
    assert!(
        matches!(&status, Err(WasmError::Limit(m)) if m.contains("fuel")),
        "{status:?}"
    );
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}

#[test]
fn the_memory_limit_applies_before_allocation() {
    let status = start_status(&[], &[], Some(1000));
    assert!(
        matches!(&status, Err(WasmError::Limit(m)) if m.contains("initial memory")),
        "{status:?}"
    );
    // memory.grow above the limit gives -1; the program then traps.
    let grow = asm![
        i32c(1000),
        [MEMORY_GROW, 0],
        i32c(-1),
        [I32_EQ, IF, VOID, 0x00, END]
    ];
    let status = start_status(&grow, &[], Some(1));
    assert!(
        matches!(&status, Err(WasmError::Limit(m)) if m.contains("memory limit")),
        "{status:?}"
    );
    // A grow inside the limit gives the old size.
    let grow = asm![
        i32c(10),
        [MEMORY_GROW, 0],
        i32c(1),
        [I32_EQ, I32_EQZ, IF, VOID, 0x00, END]
    ];
    assert_eq!(start_status(&grow, &[], Some(1)), Ok(0));
}

#[test]
fn infinite_recursion_reaches_the_call_depth_limit() {
    let mut b = Builder::default();
    let start = b.func(&[], &[], &[], &[CALL, 0]);
    b.export("_start", 0, start);
    let status = run(&b.build()).status;
    assert!(
        matches!(&status, Err(WasmError::Limit(m)) if m.contains("call depth")),
        "{status:?}"
    );
}

#[test]
fn too_many_values_reach_the_value_stack_limit() {
    let status = start_status(&[], &[(5000, I32)], None);
    assert!(
        matches!(&status, Err(WasmError::Limit(m)) if m.contains("value stack")),
        "{status:?}"
    );
}

#[test]
fn traps_stop_the_filter() {
    let division = asm![i32c(1), i32c(0), [I32_DIV_S, DROP]];
    assert_eq!(
        start_status(&division, &[], None),
        Err(WasmError::Trap("integer divide by zero".into()))
    );
    let load = asm![i32c(65534), [I32_LOAD, 0, 0, DROP]];
    let oob = Err(WasmError::Trap("out of bounds memory access".into()));
    assert_eq!(start_status(&load, &[], Some(1)), oob);
    let store = asm![i32c(-1), i32c(7), [I32_STORE8, 0, 0]];
    assert_eq!(start_status(&store, &[], Some(1)), oob);
    assert_eq!(
        start_status(&[0x00], &[], None),
        Err(WasmError::Trap("unreachable".into()))
    );
}

#[test]
fn malformed_bytes_are_rejected() {
    let wasm = wasi_filter();
    for cut in [0, 3, 9, 20, wasm.len() / 2, wasm.len() - 1] {
        let status = run(wasm.get(..cut).unwrap()).status;
        assert!(
            matches!(status, Err(WasmError::Malformed(_))),
            "{cut}: {status:?}"
        );
    }
    assert!(matches!(
        run(b"\0asx\x01\0\0\0").status,
        Err(WasmError::Malformed(_))
    ));
    assert!(matches!(
        run(b"\0asm\x01\0\0\0").status,
        Err(WasmError::Abi(_))
    ));
    // A type error: `i32.add` on an empty stack.
    assert!(matches!(
        start_status(&[I32_ADD, DROP], &[], None),
        Err(WasmError::Invalid(_))
    ));
}

#[test]
fn unsupported_proposals_are_reported_as_such() {
    let simd = start_status(&[0xFD, 0x0C], &[], None);
    assert!(
        matches!(simd, Err(WasmError::UnsupportedFeature(_))),
        "{simd:?}"
    );
    let component = run(b"\0asm\x0d\0\x01\0").status;
    assert!(matches!(component, Err(WasmError::UnsupportedFeature(_))));
    let mut b = Builder::default();
    b.import("wasi:cli/stdin@0.2.0", "get-stdin", &[], &[I32]);
    let start = b.func(&[], &[], &[], &[]);
    b.export("_start", 0, start);
    assert!(matches!(
        run(&b.build()).status,
        Err(WasmError::UnsupportedFeature(_))
    ));
    let mut b = Builder::default();
    b.import("env", "host", &[], &[]);
    let start = b.func(&[], &[], &[], &[]);
    b.export("_start", 0, start);
    assert!(matches!(run(&b.build()).status, Err(WasmError::Link(_))));
}

#[test]
fn the_cancel_token_stops_an_infinite_loop() {
    let mut b = Builder::default();
    let start = b.func(&[], &[], &[], &[LOOP, VOID, BR, 0, END]);
    b.export("_start", 0, start);
    let wasm = b.build();
    let limits = WasmFilterLimits {
        max_fuel: u64::MAX,
        ..WasmFilterLimits::default()
    };
    let mut ctx = context();
    let token = CancelToken::new();
    ctx.set_cancel_token(Some(token.clone()));
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        token.cancel();
    });
    let started = Instant::now();
    let output = run_module(&wasm, b"", &[], &[], &limits, &ctx);
    canceller.join().expect("the thread ends");
    assert_eq!(
        output.status,
        Err(WasmError::Interrupted(weavon_core::Error::Cancelled))
    );
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(started.elapsed() < Duration::from_secs(2));
    }
    // A deadline in the past stops the run before it starts.
    let mut ctx = context();
    ctx.set_deadline(Some(Instant::now()));
    let output = run_module(&wasm, b"", &[], &[], &limits, &ctx);
    assert!(matches!(output.status, Err(WasmError::Interrupted(_))));
}

#[test]
fn the_output_limit_applies() {
    let limits = WasmFilterLimits {
        max_output_bytes: 10,
        ..WasmFilterLimits::default()
    };
    for wasm in [wasi_filter(), reactor_filter()] {
        let status = run_with(&wasm, b"more than ten bytes", &limits).status;
        assert!(
            matches!(&status, Err(WasmError::Limit(m)) if m.contains("output")),
            "{status:?}"
        );
    }
}

#[test]
fn numeric_operations_follow_the_specification() {
    let unary = |param: u8, result: u8, body: &[u8], arg: u64| {
        let mut b = Builder::default();
        let f = b.func(&[param], &[result], &[], &asm![[LOCAL_GET, 0], body]);
        b.export("f", 0, f);
        call(&b, &[arg])
    };
    let binary = |param: u8, result: u8, op: u8, a: u64, c: u64| {
        let mut b = Builder::default();
        let f = b.func(
            &[param, param],
            &[result],
            &[],
            &[LOCAL_GET, 0, LOCAL_GET, 1, op],
        );
        b.export("f", 0, f);
        call(&b, &[a, c])
    };
    let neg = |v: i32| u64::from(v as u32);
    // i32.rem_s, i32.shr_s, i32.rotr, i64.div_u, i32.lt_s.
    assert_eq!(binary(I32, I32, 0x6F, neg(-7), 2), Ok(vec![neg(-1)]));
    assert_eq!(binary(I32, I32, 0x75, neg(-8), 33), Ok(vec![neg(-4)]));
    assert_eq!(binary(I32, I32, 0x78, 1, 1), Ok(vec![0x8000_0000]));
    assert_eq!(binary(I64, I64, 0x80, u64::MAX, 2), Ok(vec![u64::MAX / 2]));
    assert_eq!(binary(I32, I32, 0x48, neg(-1), 0), Ok(vec![1]));
    assert_eq!(
        binary(I32, I32, I32_DIV_S, 0x8000_0000, neg(-1)),
        Err(WasmError::Trap("integer overflow".into()))
    );
    // f32.min of -0 and 0, f64.max with NaN, f32.nearest of 2.5.
    let min = binary(
        F32,
        F32,
        0x96,
        u64::from((-0.0f32).to_bits()),
        u64::from(0.0f32.to_bits()),
    );
    assert_eq!(min, Ok(vec![u64::from((-0.0f32).to_bits())]));
    let max = binary(F64, F64, 0xA5, f64::NAN.to_bits(), 1.0f64.to_bits()).unwrap();
    assert!(f64::from_bits(max[0]).is_nan());
    assert_eq!(
        unary(F32, F32, &[0x90], u64::from(2.5f32.to_bits())),
        Ok(vec![u64::from(2.0f32.to_bits())])
    );
    // i32.trunc_f64_s traps out of range; the saturating form clamps.
    let big = 3e9f64.to_bits();
    assert_eq!(
        unary(F64, I32, &[0xAA], big),
        Err(WasmError::Trap("integer overflow".into()))
    );
    assert_eq!(unary(F64, I32, &[0xFC, 2], big), Ok(vec![0x7FFF_FFFF]));
    assert_eq!(unary(F64, I32, &[0xFC, 2], f64::NAN.to_bits()), Ok(vec![0]));
    // Sign extension.
    assert_eq!(unary(I32, I32, &[0xC0], 0x80), Ok(vec![0xFFFF_FF80]));
    assert_eq!(
        unary(I64, I64, &[0xC4], 0x8000_0000),
        Ok(vec![0xFFFF_FFFF_8000_0000])
    );
    // f64.convert_i64_u and i64.reinterpret_f64.
    assert_eq!(
        unary(I64, F64, &[0xBA], u64::MAX),
        Ok(vec![18_446_744_073_709_551_616.0f64.to_bits()])
    );
    assert_eq!(
        unary(F64, I64, &[0xBD], 1.5f64.to_bits()),
        Ok(vec![1.5f64.to_bits()])
    );
}

#[test]
fn control_flow_and_tables_work() {
    // br_table: 0 -> 10, 1 -> 20, other -> 30.
    let mut b = Builder::default();
    let body = asm![
        [
            BLOCK, VOID, BLOCK, VOID, BLOCK, VOID, LOCAL_GET, 0, 0x0E, 2, 0, 1, 2, END
        ],
        i32c(10),
        [0x0F, END],
        i32c(20),
        [0x0F, END],
        i32c(30),
    ];
    let f = b.func(&[I32], &[I32], &[], &body);
    b.export("f", 0, f);
    for (arg, expected) in [(0, 10), (1, 20), (7, 30)] {
        assert_eq!(call(&b, &[arg]), Ok(vec![expected]));
    }
    // A multi-value block with a parameter: (a, b) -> (b, a) through a block type index.
    let mut b = Builder::default();
    let swap = b.ty(&[I32, I32], &[I32, I32]);
    let body = asm![
        [LOCAL_GET, 0, LOCAL_GET, 1, BLOCK],
        uleb(u64::from(swap)),
        [LOCAL_SET, 2, LOCAL_SET, 3, LOCAL_GET, 2, LOCAL_GET, 3, END]
    ];
    let f = b.func(&[I32, I32], &[I32, I32], &[(2, I32)], &body);
    b.export("f", 0, f);
    assert_eq!(call(&b, &[1, 2]), Ok(vec![2, 1]));
    // call_indirect through a table of two functions.
    let mut b = Builder::default();
    let ten = b.func(&[], &[I32], &[], &i32c(10));
    let twenty = b.func(&[], &[I32], &[], &i32c(20));
    let ty = b.ty(&[], &[I32]);
    b.table_with(&[ten, twenty]);
    let f = b.func(
        &[I32],
        &[I32],
        &[],
        &asm![[LOCAL_GET, 0, 0x11], uleb(u64::from(ty)), [0]],
    );
    b.export("f", 0, f);
    assert_eq!(call(&b, &[1]), Ok(vec![20]));
    assert_eq!(
        call(&b, &[2]),
        Err(WasmError::Trap("undefined element".into()))
    );
}

#[test]
fn bulk_memory_operations_work() {
    let mut b = Builder::default();
    b.memory(1, None);
    b.data(0, b"abc");
    // memory.fill(10, 'x', 3); memory.copy(11, 0, 3); then load the word at 10.
    let body = asm![
        i32c(10),
        i32c(120),
        i32c(3),
        [0xFC, 11, 0],
        i32c(11),
        i32c(0),
        i32c(3),
        [0xFC, 10, 0, 0],
        i32c(10),
        [I32_LOAD, 2, 0],
    ];
    let f = b.func(&[], &[I32], &[], &body);
    b.export("f", 0, f);
    assert_eq!(
        call(&b, &[]),
        Ok(vec![u64::from(u32::from_le_bytes(*b"xabc"))])
    );
}

fn is_limit(status: &std::result::Result<i32, WasmError>, text: &str) -> bool {
    matches!(status, Err(WasmError::Limit(m)) if m.contains(text))
}

fn limits_with_fuel(max_fuel: u64) -> WasmFilterLimits {
    WasmFilterLimits {
        max_fuel,
        ..WasmFilterLimits::default()
    }
}

/// A module whose `_start` is empty, with `tables` as the table section.
fn tables_module(tables: &[u32]) -> Vec<u8> {
    let mut b = Builder::default();
    for &min in tables {
        b.tables.push(asm![[FUNCREF, 0], uleb(u64::from(min))]);
    }
    let start = b.func(&[], &[], &[], &[]);
    b.export("_start", 0, start);
    b.build()
}

#[test]
fn one_table_budget_covers_all_tables() {
    // 2048 tables of 65,536 elements: the decoder stops before allocation.
    let started = Instant::now();
    let status = run(&tables_module(&[65_536; 2048])).status;
    assert!(is_limit(&status, "number of tables"), "{status:?}");
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    // 64 tables are allowed, but their sizes share one budget.
    let status = run(&tables_module(&[2048; 64])).status;
    assert!(is_limit(&status, "all tables"), "{status:?}");
    assert_eq!(run(&tables_module(&[1024; 64])).status, Ok(0));
    let status = run(&tables_module(&[30_000; 3])).status;
    assert!(is_limit(&status, "all tables"), "{status:?}");
    // table.grow of table 1 counts the elements of table 0.
    let grow = |delta: i32| {
        let mut b = Builder::default();
        b.tables.push(asm![[FUNCREF, 0], uleb(60_000)]);
        b.tables.push(asm![[FUNCREF, 0], uleb(0)]);
        let body = asm![[0xD0, FUNCREF], i32c(delta), [0xFC, 15, 1]];
        let f = b.func(&[], &[I32], &[], &body);
        b.export("f", 0, f);
        call(&b, &[])
    };
    assert_eq!(grow(5_000), Ok(vec![0]));
    assert_eq!(grow(10_000), Ok(vec![u64::from(u32::MAX)]));
}

#[test]
fn element_segments_have_one_item_budget() {
    let segments = |sizes: &[usize]| {
        let mut b = Builder::default();
        let start = b.func(&[], &[], &[], &[]);
        b.export("_start", 0, start);
        for &size in sizes {
            // A passive segment of function 0.
            b.elems
                .push(asm![[1, 0], uleb(size as u64), vec![0u8; size]]);
        }
        run(&b.build()).status
    };
    let max = decode::MAX_ELEM_ITEMS;
    assert_eq!(segments(&[max]), Ok(0));
    let status = segments(&[max + 1]);
    assert!(is_limit(&status, "elements"), "{status:?}");
    let status = segments(&[max / 2 + 1, max / 2]);
    assert!(is_limit(&status, "elements"), "{status:?}");
}

#[test]
fn br_table_targets_have_one_budget() {
    let tables = |sizes: &[u64]| {
        let mut b = Builder::default();
        for &size in sizes {
            let body = asm![
                i32c(0),
                [BR_TABLE],
                uleb(size - 1),
                vec![0u8; size as usize]
            ];
            b.func(&[], &[], &[], &body);
        }
        b.export("_start", 0, 0);
        run(&b.build()).status
    };
    let max = validate::MAX_BR_TABLE_TARGETS;
    assert_eq!(tables(&[max]), Ok(0));
    let status = tables(&[max + 1]);
    assert!(is_limit(&status, "br_table targets"), "{status:?}");
    let status = tables(&[max / 2 + 1, max / 2]);
    assert!(is_limit(&status, "br_table targets"), "{status:?}");
}

#[test]
fn compiled_operations_have_one_budget() {
    let half = validate::MAX_COMPILED_OPS as usize / 2;
    let body: Vec<u8> = [0x41, 0, DROP].repeat(half);
    let status = start_status(&body, &[], None);
    assert!(is_limit(&status, "compiled operations"), "{status:?}");
}

#[test]
fn validation_work_has_a_limit() {
    // Each `block` of a type with 1000 parameters and 1000 results pushes
    // and pops 4000 operand types in 4 bytes.
    let mut b = Builder::default();
    let wide = b.ty(&[I32; 1000], &[I32; 1000]);
    let block = asm![[BLOCK], uleb(u64::from(wide)), [END]];
    let body = asm![[UNREACHABLE], block.repeat(10_000)];
    let start = b.func(&[], &[], &[], &body);
    b.export("_start", 0, start);
    let started = Instant::now();
    let status = run(&b.build()).status;
    assert!(is_limit(&status, "validation work"), "{status:?}");
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}

#[test]
fn decoding_and_validation_check_the_cancel_token() {
    let wasm = wasi_filter();
    let cancelled = context();
    let token = CancelToken::new();
    token.cancel();
    let mut cancelled = cancelled;
    cancelled.set_cancel_token(Some(token));
    let interrupted = Err(WasmError::Interrupted(weavon_core::Error::Cancelled));
    let decoded = decode::parse(&wasm, &mut Poller::new(&cancelled)).map(drop);
    assert_eq!(decoded, interrupted);
    let ctx = context();
    let module = decode::parse(&wasm, &mut Poller::new(&ctx)).expect("the module decodes");
    let compiled = validate::compile(&module, &mut Poller::new(&cancelled)).map(drop);
    assert_eq!(compiled, interrupted);
}

#[test]
fn table_init_needs_the_element_type_of_the_table() {
    let module = |table: u8| {
        let mut b = Builder::default();
        b.tables.push(asm![[table, 0], uleb(4)]);
        let body = asm![i32c(0), i32c(0), i32c(1), [0xFC, 12, 0, 0]];
        let start = b.func(&[], &[], &[], &body);
        b.export("_start", 0, start);
        // A passive funcref segment of function 0.
        b.elems.push(asm![[1, 0], vector(&[uleb(0)])]);
        run(&b.build()).status
    };
    assert_eq!(module(FUNCREF), Ok(0));
    assert!(matches!(module(EXTERNREF), Err(WasmError::Invalid(_))));
}

#[test]
fn ref_func_needs_a_declared_function() {
    let module = |declare: bool| {
        let mut b = Builder::default();
        let start = b.func(&[], &[], &[], &[0xD2, 1, DROP]);
        b.func(&[], &[], &[], &[]);
        b.export("_start", 0, start);
        if declare {
            // A declarative segment of function 1.
            b.elems.push(asm![[3, 0], vector(&[uleb(1)])]);
        }
        run(&b.build()).status
    };
    assert_eq!(module(true), Ok(0));
    assert_eq!(
        module(false),
        Err(WasmError::Invalid("undeclared function reference".into()))
    );
}

#[test]
fn br_table_in_unreachable_code_checks_each_target_alone() {
    // The targets have types [i32] and [f32]. The operands are unknown, so
    // the module is valid.
    let body = |selector: &[u8]| {
        asm![
            [BLOCK, F32, BLOCK, I32],
            selector,
            [BR_TABLE, 1, 0, 1, END, DROP, 0x43, 0, 0, 0, 0, END, DROP]
        ]
    };
    assert_eq!(
        start_status(&body(&[UNREACHABLE]), &[], None),
        Err(WasmError::Trap("unreachable".into()))
    );
    // Known operands must match each target.
    let known = asm![i32c(1), i32c(0)];
    assert!(matches!(
        start_status(&body(&known), &[], None),
        Err(WasmError::Invalid(_))
    ));
}

#[test]
fn memory_grow_and_data_segments_use_fuel() {
    // 100 pages are 6,553,600 zero bytes: 102,400 fuel units.
    let grow = asm![i32c(100), [MEMORY_GROW, 0, DROP]];
    let mut b = Builder::default();
    b.memory(1, None);
    let start = b.func(&[], &[], &[], &grow);
    b.export("_start", 0, start);
    let wasm = b.build();
    let status = run_with(&wasm, b"", &limits_with_fuel(10_000)).status;
    assert!(is_limit(&status, "fuel"), "{status:?}");
    assert_eq!(
        run_with(&wasm, b"", &limits_with_fuel(200_000)).status,
        Ok(0)
    );
    // An active data segment of 1 MiB: 16,384 fuel units.
    let mut b = Builder::default();
    b.memory(16, None);
    b.data(0, &vec![7u8; 1 << 20]);
    let start = b.func(&[], &[], &[], &[]);
    b.export("_start", 0, start);
    let wasm = b.build();
    let status = run_with(&wasm, b"", &limits_with_fuel(10_000)).status;
    assert!(is_limit(&status, "fuel"), "{status:?}");
    assert_eq!(
        run_with(&wasm, b"", &limits_with_fuel(20_000)).status,
        Ok(0)
    );
}

#[test]
fn wasi_copies_use_fuel() {
    // One fd_read of 64 KiB: 1,024 fuel units.
    let mut b = Builder::default();
    let fd_read = b.wasi("fd_read", &[I32; 4]);
    b.memory(2, None);
    let body = asm![
        i32c(0),
        i32c(1024),
        [I32_STORE, 2, 0],
        i32c(4),
        i32c(65_536),
        [I32_STORE, 2, 0],
        i32c(0),
        i32c(0),
        i32c(1),
        i32c(8),
        [CALL, fd_read as u8, DROP],
    ];
    let start = b.func(&[], &[], &[], &body);
    b.export("_start", 0, start);
    let wasm = b.build();
    let input = vec![b' '; 1 << 17];
    let status = run_with(&wasm, &input, &limits_with_fuel(500)).status;
    assert!(is_limit(&status, "fuel"), "{status:?}");
    assert_eq!(
        run_with(&wasm, &input, &limits_with_fuel(2_000)).status,
        Ok(0)
    );
    // environ_get of a 64 KiB value: 1,025 fuel units.
    let mut b = Builder::default();
    let environ_get = b.wasi("environ_get", &[I32; 2]);
    b.memory(2, None);
    let body = asm![i32c(0), i32c(16), [CALL, environ_get as u8, DROP]];
    let start = b.func(&[], &[], &[], &body);
    b.export("_start", 0, start);
    let wasm = b.build();
    let env: Vec<(Text, Text)> = vec![("BIG".into(), " ".repeat(1 << 16).into())];
    let status =
        |fuel| run_module(&wasm, b"", &[], &env, &limits_with_fuel(fuel), &context()).status;
    assert!(is_limit(&status(500), "fuel"), "{:?}", status(500));
    assert_eq!(status(2_000), Ok(0));
}

/// A reactor filter. `edit` changes the builder before the build.
fn reactor_with(edit: impl FnOnce(&mut Builder)) -> std::result::Result<i32, WasmError> {
    let mut b = Builder::default();
    b.memory(4, None);
    let alloc = b.func(&[I32], &[I32], &[], &i32c(1024));
    let map = add_map(&mut b);
    b.export("weavon_filter_alloc", 0, alloc);
    b.export("weavon_filter_run", 0, map);
    edit(&mut b);
    run(&b.build()).status
}

#[test]
fn the_reactor_abi_checks_its_exports() {
    // An unexported memory is not enough.
    let status = reactor_with(|b| {
        b.exports.remove(0);
    });
    assert!(
        matches!(&status, Err(WasmError::Abi(m)) if m.contains("exported memory")),
        "{status:?}"
    );
    // _initialize and weavon_filter_free must have their types.
    let status = reactor_with(|b| {
        let init = b.func(&[I32], &[], &[], &[]);
        b.export("_initialize", 0, init);
    });
    assert_eq!(
        status,
        Err(WasmError::Abi("_initialize must have type [] -> []".into()))
    );
    let status = reactor_with(|b| {
        let free = b.func(&[I32], &[], &[], &[]);
        b.export("weavon_filter_free", 0, free);
    });
    assert_eq!(
        status,
        Err(WasmError::Abi(
            "weavon_filter_free must have type [i32, i32] -> []".into()
        ))
    );
    let status = reactor_with(|b| {
        let init = b.func(&[], &[], &[], &[]);
        let free = b.func(&[I32, I32], &[], &[], &[]);
        b.export("_initialize", 0, init);
        b.export("weavon_filter_free", 0, free);
    });
    assert_eq!(status, Ok(0));
}

#[test]
fn a_label_depth_of_u32_max_is_invalid() {
    let body = asm![[BR], uleb(u64::from(u32::MAX))];
    assert_eq!(
        start_status(&body, &[], None),
        Err(WasmError::Invalid("unknown label".into()))
    );
}

mod bounds;
mod plugin;
