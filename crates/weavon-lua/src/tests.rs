//! Tests of the Lua build, the two modes of the state and the depth limits.

mod classic;
#[cfg(unix)]
mod cstack;
mod debug;
mod document_limits;
mod host;
mod lpeg;
mod polls;
mod pool;
mod promise;
mod running_match;
mod sandbox;
mod script;

use mlua::{Function, Value};
use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::{Context, Error};

use crate::{
    FilterEnvironment, INSTRUCTION_LIMIT_MESSAGE, LuaFilter, LuaRuntime, Mode, RuntimeLimits,
    apply_filter,
};

/// A Lua program that prints each compile-time property of the Lua build
/// that a script can observe, and the content of each standard library.
const BUILD_PROBE: &str = r###"local function show(...) local t = table.pack(...) for i = 1, t.n do t[i] = tostring(t[i]) end print(table.concat(t, " ")) end
show("version", _VERSION)
show("compat", math.pow, math.cosh, math.sinh, math.tanh, math.frexp, math.ldexp, math.log10)
show("removed", unpack, loadstring, setfenv, module, bit32)
show("coercion", pcall(string.len, 123))
show("config", (package.config:gsub("\n", "|")))
show("integers", math.maxinteger, math.mininteger, 1 // 1, 7 // 2, 3 | 4, 1 << 62)
show("floats", 1 / 3, 2^53, 1e15, 1e16, 0.1, -0.0, 1 / 0, -1 / 0, 3.0, 100.0, 2^63, 1e100)
show("format", string.format("%d %5.2f %g %a %q", 42, 3.14159, 1e20, 1.0, 1 / 3))
show("pack", string.packsize("j"), string.packsize("n"), string.packsize("i"), string.packsize("T"))
show("tointeger", math.tointeger(3.0), math.tointeger("8"), math.type(1), math.type(1.0), 10 // 0.0)
local a = setmetatable({}, { __lt = function() return true end })
local b = setmetatable({}, { __lt = function() return true end })
show("le via lt", pcall(function() return a <= b end))
local function parens(n) return load("return " .. ("("):rep(n) .. "1" .. (")"):rep(n)) end
show("paren 196", parens(196) ~= nil, "paren 197", parens(197) ~= nil)
local function nested(n) if n == 0 then return 0 end return 1 + nested(n - 1) end
show("lua depth", pcall(nested, 150000))
local function cdepth(n) if n == 0 then return 0 end return select(2, pcall(cdepth, n - 1)) end
show("pcall depth 190", cdepth(190))
show("string coercion", "10" + 5, "3" * "4", 10 .. 20)
show("utf8", utf8.char(228, 8364, 0x10FFFF), utf8.len("häß"), #utf8.charpattern)
show("gc", collectgarbage("isrunning"), type(collectgarbage("count")))
show("load mode", type(load(string.dump(function() return 1 end))))
show("os", type(os.time()), os.getenv("WEAVON_NO_SUCH_VARIABLE"), type(os.tmpname), type(os.execute), type(io.popen))
for _, lib in ipairs { "coroutine", "debug", "io", "math", "os", "package", "string", "table", "utf8" } do
  local keys = {}
  for k in pairs(_G[lib]) do keys[#keys + 1] = k end
  table.sort(keys)
  show(lib, table.concat(keys, ","))
end
show("searchers", #package.searchers, type(package.loadlib))
show("path", package.path)
show("cpath", package.cpath)
"###;

/// The output of `pandoc lua build_probe2.lua` with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
const BUILD_PROBE_ORACLE: &str = r###"version Lua 5.4
compat nil nil nil nil nil nil nil
removed nil nil nil nil nil
coercion true 3
config /|;|?|!|-|
integers 9223372036854775807 -9223372036854775808 1 3 7 4611686018427387904
floats 0.33333333333333 9.007199254741e+15 1e+15 1e+16 0.1 -0.0 inf -inf 3.0 100.0 9.2233720368548e+18 1e+100
format 42  3.14 1e+20 0x1p+0 0x1.5555555555555p-2
pack 8 8 4 8
tointeger 3 8 integer float inf
le via lt false build_probe2.lua:14: attempt to compare two table values
paren 196 true paren 197 false
lua depth true 150000
pcall depth 190 0
string coercion 15 12 1020
utf8 ä€􏿿 3 14
gc true number
load mode function
os number nil function function function
coroutine close,create,isyieldable,resume,running,status,wrap,yield
debug debug,gethook,getinfo,getlocal,getmetatable,getregistry,getupvalue,getuservalue,setcstacklimit,sethook,setlocal,setmetatable,setupvalue,setuservalue,traceback,upvalueid,upvaluejoin
io close,flush,input,lines,open,output,popen,read,stderr,stdin,stdout,tmpfile,type,write
math abs,acos,asin,atan,ceil,cos,deg,exp,floor,fmod,huge,log,max,maxinteger,min,mininteger,modf,pi,rad,random,randomseed,sin,sqrt,tan,tointeger,type,ult
os clock,date,difftime,execute,exit,getenv,remove,rename,setlocale,time,tmpname
package config,cpath,loaded,loadlib,path,preload,searchers,searchpath
string byte,char,dump,find,format,gmatch,gsub,len,lower,match,pack,packsize,rep,reverse,sub,unpack,upper
table concat,insert,move,pack,remove,sort,unpack
utf8 char,charpattern,codepoint,codes,len,offset
searchers 5 function
path /usr/local/share/lua/5.4/?.lua;/usr/local/share/lua/5.4/?/init.lua;/usr/local/lib/lua/5.4/?.lua;/usr/local/lib/lua/5.4/?/init.lua;./?.lua;./?/init.lua
cpath /usr/local/lib/lua/5.4/?.so;/usr/local/lib/lua/5.4/loadall.so;./?.so
"###;

/// Replaces `print` with a function that collects the lines in the global
/// `OUTPUT`. The function formats its arguments as `print` does.
const CAPTURE_PRINT: &str = r#"
OUTPUT = {}
print = function(...)
  local parts = table.pack(...)
  for i = 1, parts.n do parts[i] = tostring(parts[i]) end
  OUTPUT[#OUTPUT + 1] = table.concat(parts, "\t")
end
"#;

/// The limits of each Lua state of a test. A test must not use much
/// memory, so each state has a small memory limit before any code runs.
const TEST_LIMITS: RuntimeLimits = RuntimeLimits {
    max_instructions: Some(2_000_000_000),
    max_memory: Some(64 << 20),
};

fn state(mode: Mode) -> LuaRuntime {
    LuaRuntime::with_limits(mode, TEST_LIMITS).unwrap()
}

/// The environment of a filter in a test: the defaults of Pandoc and the
/// limits of a test.
fn environment() -> FilterEnvironment {
    let mut environment = FilterEnvironment::new("json");
    environment.limits = TEST_LIMITS;
    environment
}

fn run(runtime: &LuaRuntime, code: &str) -> Result<(), Error> {
    runtime.run("@test.lua", code.as_bytes())
}

fn eval(runtime: &LuaRuntime, code: &str) -> String {
    let value: Value = runtime
        .lua()
        .load(code)
        .set_name("@test.lua")
        .eval()
        .unwrap();
    value.to_string().unwrap()
}

fn stack_or_rust_min_stack(default: usize, largest: usize) -> usize {
    std::env::var("RUST_MIN_STACK")
        .ok()
        .and_then(|value| value.parse().ok())
        .map_or(default, |size: usize| size.clamp(default, largest))
}

fn error_text(result: Result<(), Error>) -> String {
    match result {
        Err(Error::Lua(message)) => message.into_string(),
        other => panic!("expected a Lua error, got {other:?}"),
    }
}

#[test]
fn the_build_has_the_properties_of_the_oracle_build() {
    let runtime = state(Mode::Full);
    run(&runtime, CAPTURE_PRINT).unwrap();
    runtime
        .run("@build_probe2.lua", BUILD_PROBE.as_bytes())
        .unwrap();
    let output = eval(&runtime, r#"return table.concat(OUTPUT, "\n") .. "\n""#);
    for (ours, theirs) in output.lines().zip(BUILD_PROBE_ORACLE.lines()) {
        #[cfg(not(unix))]
        if ours.starts_with("config ") {
            assert_eq!(ours, r"config \|;|?|!|-|");
            continue;
        } else if ours.starts_with("path ") || ours.starts_with("cpath ") {
            assert!(ours.contains("?."));
            continue;
        } else if ours.starts_with("format ") {
            assert!(ours.starts_with("format 42  3.14 1e+20 0x1"), "{ours}");
            continue;
        }
        assert_eq!(ours, theirs);
    }
    #[cfg(unix)]
    assert_eq!(output, BUILD_PROBE_ORACLE);
    #[cfg(not(unix))]
    assert_eq!(output.lines().count(), BUILD_PROBE_ORACLE.lines().count());
}

#[test]
fn full_mode_has_the_libraries_that_need_the_unsafe_constructor() {
    let runtime = state(Mode::Full);
    assert_eq!(runtime.mode(), Mode::Full);
    let libraries = eval(
        &runtime,
        "return type(debug.sethook) .. ' ' .. type(package.loadlib) .. ' ' .. type(io.open) \
         .. ' ' .. type(os.execute) .. ' ' .. #package.searchers .. ' ' .. type(dofile)",
    );
    assert_eq!(libraries, "function function function function 5 function");
    // The fifth searcher finds no module, so `require` reports each place
    // that it searched and does not fail in the searcher.
    let message = error_text(run(&runtime, "require('weavon_no_such_module')"));
    assert!(
        message.contains("module 'weavon_no_such_module' not found"),
        "{message}"
    );
}

#[test]
fn restricted_mode_removes_each_way_to_the_system() {
    let runtime = state(Mode::Restricted);
    assert_eq!(runtime.mode(), Mode::Restricted);
    let absent = eval(
        &runtime,
        "local names = {} \
         for _, name in ipairs { 'io', 'os', 'package', 'debug', 'require', 'dofile', 'loadfile' } do \
           names[#names + 1] = name .. '=' .. type(_G[name]) \
         end \
         names[#names + 1] = 'string.dump=' .. type(string.dump) \
         return table.concat(names, ' ')",
    );
    assert_eq!(
        absent,
        "io=nil os=nil package=nil debug=nil require=nil dofile=nil loadfile=nil string.dump=nil"
    );
    let present = eval(
        &runtime,
        "return type(string.format) .. type(table.concat) .. type(math.floor) \
         .. type(utf8.char) .. type(coroutine.wrap) .. type(load) .. type(pcall)",
    );
    assert_eq!(present, "function".repeat(7));
}

#[test]
fn restricted_mode_loads_text_and_refuses_a_binary_chunk() {
    let full = state(Mode::Full);
    let dump: Function = full
        .lua()
        .load("return string.dump(function() return 42 end)")
        .into_function()
        .unwrap();
    let binary: mlua::LuaString = dump.call(()).unwrap();
    let restricted = state(Mode::Restricted);
    let lua = restricted.lua();
    lua.globals()
        .set("BINARY", lua.create_string(binary.as_bytes()).unwrap())
        .unwrap();
    assert_eq!(
        eval(&restricted, "return tostring(select(2, load(BINARY)))"),
        "attempt to load a binary chunk (mode is 't')"
    );
    assert_eq!(
        eval(
            &restricted,
            "return tostring(select(2, load(BINARY, 'name', 'b')))"
        ),
        "attempt to load a binary chunk (mode is 't')"
    );
    assert_eq!(eval(&restricted, "return load('return 1 + 1')()"), "2");
    assert_eq!(
        eval(
            &restricted,
            "return load('return x', 'chunk', 't', { x = 'from env' })()"
        ),
        "from env"
    );
    // An explicit `nil` environment is not the same as no environment.
    assert_eq!(
        eval(
            &restricted,
            "return tostring(pcall(load('return x', 'chunk', 't', nil)))"
        ),
        "false"
    );
    // Full mode keeps the behaviour of Pandoc.
    full.lua()
        .globals()
        .set(
            "BINARY",
            full.lua().create_string(binary.as_bytes()).unwrap(),
        )
        .unwrap();
    assert_eq!(eval(&full, "return load(BINARY)()"), "42");
}

fn limited(max_instructions: u64) -> LuaRuntime {
    let limits = RuntimeLimits {
        max_instructions: Some(max_instructions),
        max_memory: TEST_LIMITS.max_memory,
    };
    LuaRuntime::with_limits(Mode::Restricted, limits).unwrap()
}

#[test]
fn the_instruction_limit_stops_a_loop_in_the_main_thread() {
    let runtime = limited(100_000);
    let message = error_text(run(&runtime, "while true do end"));
    assert!(message.contains(INSTRUCTION_LIMIT_MESSAGE), "{message}");
}

#[test]
fn the_instruction_limit_stops_a_loop_that_catches_each_error() {
    let runtime = limited(100_000);
    let message = error_text(run(
        &runtime,
        "while true do pcall(function() while true do end end) end",
    ));
    assert!(message.contains(INSTRUCTION_LIMIT_MESSAGE), "{message}");
}

#[test]
fn the_instruction_limit_stops_a_coroutine_that_was_made_before_the_limit() {
    let runtime = limited(100_000);
    let message = error_text(run(
        &runtime,
        "local worker = coroutine.wrap(function() \
           coroutine.yield() \
           while true do pcall(function() while true do end end) end \
         end) \
         worker() \
         pcall(function() while true do end end) \
         worker()",
    ));
    assert!(message.contains(INSTRUCTION_LIMIT_MESSAGE), "{message}");
}

#[test]
fn a_script_below_the_instruction_limit_ends() {
    let runtime = limited(10_000_000);
    run(&runtime, "local n = 0 for i = 1, 100000 do n = n + i end").unwrap();
    let full = state(Mode::Full);
    run(&full, "local n = 0 for i = 1, 3000000 do n = n + i end").unwrap();
}

#[test]
fn the_memory_limit_stops_an_allocation() {
    let limits = RuntimeLimits {
        max_instructions: None,
        max_memory: Some(8 << 20),
    };
    let runtime = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
    let message = error_text(run(
        &runtime,
        "local t = {} for i = 1, 10000000 do t[i] = ('x'):rep(1000) .. i end",
    ));
    assert!(message.contains("not enough memory"), "{message}");
    run(&runtime, "local t = {} for i = 1, 1000 do t[i] = i end").unwrap();
}

#[test]
fn each_mode_has_default_limits() {
    let full = RuntimeLimits::for_mode(Mode::Full);
    assert_eq!(full.max_instructions, Some(100_000_000_000));
    assert_eq!(full.max_memory, Some(1 << 30));
    let restricted = RuntimeLimits::for_mode(Mode::Restricted);
    assert_eq!(restricted.max_instructions, Some(500_000_000));
    assert_eq!(restricted.max_memory, Some(256 << 20));
    // The default state has the memory limit before any script runs. One
    // string of 1.5 GiB is above each default limit; the allocator of the
    // state refuses it and allocates nothing.
    for mode in [Mode::Full, Mode::Restricted] {
        let runtime = LuaRuntime::new(mode).unwrap();
        let message = error_text(run(&runtime, "local s = ('x'):rep(1500 << 20)"));
        assert!(message.contains("not enough memory"), "{message}");
    }
}

#[test]
fn the_sandboxed_filter_environment_selects_the_sandboxed_host_and_limits() {
    let environment = FilterEnvironment::sandboxed("html");
    assert_eq!(environment.format, "html");
    assert_eq!(environment.mode, Mode::Sandboxed);
    assert!(environment.sandbox);
    assert_eq!(environment.limits, RuntimeLimits::for_mode(Mode::Sandboxed));
}

#[test]
fn limited_modes_bound_all_four_lua_pattern_functions() {
    use std::time::{Duration, Instant};

    for mode in [Mode::Restricted, Mode::Sandboxed] {
        let runtime = state(mode);
        let start = Instant::now();
        let error = error_text(run(
            &runtime,
            r#"string.find(string.rep("a", 20000), ".-.-.-.-.-b")"#,
        ));
        assert!(error.contains(crate::PATTERN_LIMIT_MESSAGE), "{error}");
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(start.elapsed() < Duration::from_millis(500));
        }
        run(
            &runtime,
            r#"
local subject = ("a"):rep(20000)
local pattern = ".-.-.-.-.-b"
assert(string.find(subject .. pattern, pattern, 1, true) == 20001)
for _, call in ipairs {
    function() return subject:match(pattern) end,
    function() return subject:gmatch(pattern) end,
    function() return subject:gsub(pattern, "") end,
    function() return ("x"):rep(65537):find(".") end,
    function() return ("x"):match(("x"):rep(257)) end,
} do
    local ok, err = pcall(call)
    assert(not ok and err:find("the Lua string pattern exceeds the work limit", 1, true))
end
assert(("abc123"):match("^(%a+)(%d+)$") == "abc")
assert(("a+b"):find("%+") == 2)
assert(("%+*-"):gsub("[%%+*%-]", "") == "")
assert(("abc"):gmatch("%a+")() == "abc")
assert(("one one"):gsub("one", "two", 1) == "two one")
"#,
        )
        .unwrap();
    }
}

#[test]
fn a_filter_in_restricted_mode_runs_and_has_no_system_access() {
    let mut doc = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![Inline::Str("a".into())])],
    };
    let filter = LuaFilter {
        path: "restricted.lua",
        source: b"function Str(el) return pandoc.Str(el.text .. type(io) .. type(os) .. type(require)) end",
    };
    let mut environment = environment();
    environment.mode = Mode::Restricted;
    apply_filter(&mut doc, &filter, &environment, &mut Context::pure()).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("anilnilnil".into())])]
    );
    // The instruction limit also stops a filter function.
    environment.limits.max_instructions = Some(50_000);
    let endless = LuaFilter {
        path: "endless.lua",
        source: b"function Str(el) while true do end end",
    };
    let error = apply_filter(&mut doc, &endless, &environment, &mut Context::pure()).unwrap_err();
    assert_eq!(error.exit_code(), 83);
    assert!(
        error.to_string().contains(INSTRUCTION_LIMIT_MESSAGE),
        "{error}"
    );
}

#[test]
fn the_instruction_limit_counts_only_the_work_of_the_filter() {
    let filter = LuaFilter {
        path: "count.lua",
        source: b"function Pandoc(d) local s = 0 for i = 1, 3000 do s = s + i end return d end",
    };
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let mut environment = environment();
        environment.mode = mode;
        environment.limits.max_instructions = Some(20_000);
        let mut doc = Pandoc::default();
        let result = apply_filter(&mut doc, &filter, &environment, &mut Context::pure());
        assert!(result.is_ok(), "{mode:?}: {result:?}");
    }
}

/// A binary chunk of `string.dump`, made in full mode.
fn binary_chunk(code: &str) -> Vec<u8> {
    let runtime = state(Mode::Full);
    let dump: mlua::LuaString = runtime
        .lua()
        .load(format!("return string.dump(load({code:?}))"))
        .eval()
        .unwrap();
    dump.as_bytes().to_vec()
}

#[test]
fn restricted_mode_refuses_a_binary_chunk_and_full_mode_runs_it() {
    let script = binary_chunk("RAN = true");
    let restricted = state(Mode::Restricted);
    let text = error_text(restricted.run("@bin.luac", &script));
    assert!(
        text.contains("attempt to load a binary chunk (mode is 't')"),
        "{text}"
    );
    assert_eq!(eval(&restricted, "return tostring(RAN)"), "nil");
    let full = state(Mode::Full);
    full.run("@bin.luac", &script).unwrap();
    assert_eq!(eval(&full, "return tostring(RAN)"), "true");

    let filter_source = binary_chunk("function Str(s) return pandoc.Str('B') end");
    let filter = LuaFilter {
        path: "bin.luac",
        source: &filter_source,
    };
    let para = || Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![Inline::Str("a".into())])],
    };
    let mut doc = para();
    let mut environment = environment();
    environment.mode = Mode::Restricted;
    let error = apply_filter(&mut doc, &filter, &environment, &mut Context::pure()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("attempt to load a binary chunk (mode is 't')"),
        "{error}"
    );
    assert_eq!(doc, para());
    let mut doc = para();
    apply_filter(
        &mut doc,
        &filter,
        &self::environment(),
        &mut Context::pure(),
    )
    .unwrap();
    assert_eq!(doc.blocks, vec![Block::Para(vec![Inline::Str("B".into())])]);
}

#[test]
fn restricted_load_keeps_a_mode_without_text() {
    let runtime = state(Mode::Restricted);
    assert_eq!(
        eval(&runtime, "return select(2, load('return 1', 'x', 'b'))"),
        "attempt to load a text chunk (mode is 'b')"
    );
    assert_eq!(eval(&runtime, "return load('return 1', 'x', 'bt')()"), "1");
    assert_eq!(
        eval(&runtime, "return select(2, load('\\27Lua', 'x', 'b'))"),
        "attempt to load a binary chunk (mode is 't')"
    );
    assert_eq!(
        eval(
            &runtime,
            "local done = false \
             return select(2, load(function() if done then return nil end done = true return 'return 1' end, 'x', 'b'))"
        ),
        "attempt to load a text chunk (mode is '')"
    );
}

/// Applies `source` to a document with one `Div` and one `Str`, in `mode`.
fn filter_in_mode(mode: Mode, source: &str) -> Result<Pandoc, Error> {
    let mut doc = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::div(
            Attr::default(),
            vec![Block::Para(vec![Inline::Str("a".into())])],
        )],
    };
    let filter = LuaFilter {
        path: "cycle.lua",
        source: source.as_bytes(),
    };
    let mut environment = environment();
    environment.mode = mode;
    apply_filter(&mut doc, &filter, &environment, &mut Context::pure()).map(|()| doc)
}

#[test]
fn lpeg_and_re_load_in_both_modes() {
    for mode in [Mode::Full, Mode::Restricted] {
        let runtime = state(mode);
        assert_eq!(
            eval(
                &runtime,
                "return table.concat({lpeg.version, \
                 lpeg.match(lpeg.C(lpeg.R'az'^1), 'abc1'), \
                 re.match('k=v', '{%a} \"=\" {%a}') == 'k' and 'k' or 'no', \
                 re.gsub('a.b', '%p', '-')}, ' ')"
            ),
            "LPeg 1.1.0 abc k a-b"
        );
    }
    let restricted = state(Mode::Restricted);
    assert_eq!(
        eval(&restricted, "return tostring(require) .. tostring(package)"),
        "nilnil"
    );
    let full = state(Mode::Full);
    assert_eq!(
        eval(
            &full,
            "package.loaded.re = nil \
             return tostring(require('re') ~= re and package.loaded.lpeg == lpeg)"
        ),
        "true"
    );
}

/// The checks of the safety argument of `lpeg::lpeg_opener`: an error of
/// LPeg, an error of a Rust function that a capture calls, a yield inside a
/// capture and the memory limit each give a Lua error, and the state works
/// after each one.
#[test]
fn lpeg_errors_cross_the_c_boundary_as_lua_errors() {
    let limits = RuntimeLimits {
        max_instructions: Some(100_000_000),
        max_memory: Some(16 << 20),
    };
    let runtime = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
    let fail = runtime
        .lua()
        .create_function(|_, _: mlua::MultiValue| Err::<(), _>(mlua::Error::runtime("from rust")))
        .unwrap();
    runtime.lua().globals().set("FAIL", fail).unwrap();
    let works = "lpeg.match(lpeg.C(1), 'z')";
    for (code, expected) in [
        (
            "return lpeg.P(lpeg.P'')^0",
            "loop body may accept empty string",
        ),
        ("return lpeg.match(lpeg.P(1) / FAIL, 'x')", "from rust"),
        (
            "return coroutine.wrap(function() \
               return lpeg.match(lpeg.P(1) / coroutine.yield, 'x') end)()",
            "attempt to yield across a C-call boundary",
        ),
        (
            "return lpeg.match(lpeg.Ct(lpeg.C(1)^0), ('a'):rep(1 << 20))",
            "not enough memory",
        ),
    ] {
        let text = eval(
            &runtime,
            &format!(
                "local ok, e = pcall(function() {code} end) return tostring(ok) .. ' ' .. tostring(e)"
            ),
        );
        assert!(
            text.starts_with("false ") && text.contains(expected),
            "{code}: {text}"
        );
        assert_eq!(eval(&runtime, &format!("return {works}")), "z");
    }
}

#[test]
fn log_holds_and_live_reads_work_in_both_modes() {
    let source = br"
local log = pandoc.log
if require then assert(log == require 'pandoc.log') end
assert(#PANDOC_STATE.log == 0)
warn('before')
local before = PANDOC_STATE.log
assert(#before == 1 and before[1].message:match(': before$'))
assert(pandoc.utils.type(before[1]) == 'LogMessage')
assert(getmetatable(before[1]) == true)

local held, a, b, c = log.silence(function(x, y)
  warn('first')
  local inner = log.silence(function()
    warn('inner')
    assert(#PANDOC_STATE.log == 1)
  end)
  assert(#inner == 1 and inner[1].message:match(': inner$'))
  warn('second')
  return x, nil, y
end, 10, 20)
assert(a == 10 and b == nil and c == 20)
assert(#held == 2 and held[1].message:match(': second$') and held[2].message:match(': first$'))

local marker = {}
local ok, value = pcall(log.silence, function()
  warn('discarded')
  error(marker, 0)
end)
assert(not ok and value ~= marker and pandoc.utils.type(value) == 'PandocError')
warn('after')
local after = PANDOC_STATE.log
assert(#after == 2 and after[1].message:match(': before$') and after[2].message:match(': after$'))
assert(#before == 1 and #PANDOC_STATE.log == 2)
";
    for mode in [Mode::Full, Mode::Restricted] {
        let mut environment = environment();
        environment.mode = mode;
        let mut doc = Pandoc::default();
        let mut context = Context::pure();
        let filter = LuaFilter {
            path: "log.lua",
            source,
        };
        apply_filter(&mut doc, &filter, &environment, &mut context).unwrap();
        assert!(matches!(
            context.log(),
            [weavon_core::LogMessage::ScriptingWarning(before, _), weavon_core::LogMessage::ScriptingWarning(after, _)]
                if before == "before" && after == "after"
        ));
    }
}

/// A filter with an endless loop, also inside `pcall`.
const ENDLESS: LuaFilter = LuaFilter {
    path: "endless.lua",
    source: b"function Pandoc(doc) while true do pcall(function() while true do end end) end end",
};

/// The environment of an endless filter: no instruction limit, so only the
/// interrupt stops it.
fn unlimited(mode: Mode) -> FilterEnvironment {
    let mut environment = environment();
    environment.mode = mode;
    environment.limits.max_instructions = None;
    environment
}

#[test]
fn a_cancel_token_stops_an_endless_filter_without_an_instruction_limit() {
    for mode in [Mode::Full, Mode::Restricted] {
        let token = weavon_core::CancelToken::new();
        let mut context = Context::pure();
        context.set_cancel_token(Some(token.clone()));
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            token.cancel();
        });
        let start = std::time::Instant::now();
        let error = apply_filter(
            &mut Pandoc::default(),
            &ENDLESS,
            &unlimited(mode),
            &mut context,
        )
        .unwrap_err();
        canceller.join().unwrap();
        assert!(matches!(error, Error::Cancelled), "{mode:?}: {error}");
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
        }
    }
}

#[test]
fn the_deadline_stops_an_endless_filter_and_a_custom_script() {
    let deadline = || Some(std::time::Instant::now() + std::time::Duration::from_millis(100));
    let mut context = Context::pure();
    context.set_deadline(deadline());
    let start = std::time::Instant::now();
    let error = apply_filter(
        &mut Pandoc::default(),
        &ENDLESS,
        &unlimited(Mode::Full),
        &mut context,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), crate::DEADLINE_MESSAGE);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
    }
    // The top-level code of a custom reader or writer stops too.
    let mut context = Context::pure();
    context.set_deadline(deadline());
    let script = LuaFilter {
        path: "endless-writer.lua",
        source: b"while true do end",
    };
    let error = crate::CustomScript::load(&script, unlimited(Mode::Restricted), &mut context)
        .err()
        .unwrap();
    assert_eq!(error.to_string(), crate::DEADLINE_MESSAGE);
}

#[test]
fn set_interrupt_adds_the_check_to_a_state_without_an_instruction_limit() {
    let runtime = LuaRuntime::with_limits(
        Mode::Restricted,
        RuntimeLimits {
            max_instructions: None,
            max_memory: None,
        },
    )
    .unwrap();
    let token = weavon_core::CancelToken::new();
    runtime.set_interrupt(None, Some(token.clone())).unwrap();
    run(&runtime, "for i = 1, 100000 do end").unwrap();
    token.cancel();
    let error = error_text(run(&runtime, "for i = 1, 100000 do end"));
    assert!(error.contains(crate::CANCELLED_MESSAGE), "{error}");
    // A fresh state with the check removed runs to its end.
    let runtime = state(Mode::Restricted);
    runtime.set_interrupt(None, Some(token)).unwrap();
    runtime.set_interrupt(None, None).unwrap();
    run(&runtime, "for i = 1, 100000 do end").unwrap();
}

#[test]
fn the_filter_step_limit_of_the_context_caps_the_instruction_limit() {
    let mut context = Context::pure();
    context.limits.max_filter_steps = 50_000;
    let error = apply_filter(
        &mut Pandoc::default(),
        &ENDLESS,
        &unlimited(Mode::Full),
        &mut context,
    )
    .unwrap_err();
    assert_eq!(error.exit_code(), 83);
    assert!(
        error.to_string().contains(INSTRUCTION_LIMIT_MESSAGE),
        "{error}"
    );
}

#[test]
fn tail_calls_to_pandoc_functions_and_walk_preserve_caller_frames() {
    let doc_base = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![Inline::Str("x".into())])],
    };
    let cases = [
        (
            "tail-ctor.lua",
            "function Pandoc() return pandoc.Str() end",
            "tail-ctor.lua:1: in function 'Pandoc'",
        ),
        (
            "tail-getmetatable.lua",
            "function Pandoc() return getmetatable() end",
            "bad argument #1 to 'getmetatable' (value expected)",
        ),
        (
            "nested-walk.lua",
            "function Pandoc(d) return d:walk({ Str = function() error('stop here') end }) end",
            "\t[C]: in ?\n\t[C]: in method 'walk'\n\tnested-walk.lua:1: in function 'Pandoc'\nstack traceback:\n\tnested-walk.lua:1: in function 'Pandoc'",
        ),
    ];
    for (path, source, expected) in cases {
        let mut doc = doc_base.clone();
        let filter = LuaFilter {
            path,
            source: source.as_bytes(),
        };
        let err = apply_filter(&mut doc, &filter, &environment(), &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(err.contains(expected), "{path}: got:\n{err}");
    }
    // Tail-call `getmetatable()` must not invent an extra line location on error (I-LUA-02).
    let mut doc = doc_base.clone();
    let filter = LuaFilter {
        path: "tail-gmt.lua",
        source: b"function Pandoc() return getmetatable() end",
    };
    let err = apply_filter(&mut doc, &filter, &environment(), &mut Context::pure())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(
            "tail-gmt.lua:1: bad argument #1 to 'getmetatable' (value expected)\nstack traceback:\n\ttail-gmt.lua:1: in function 'Pandoc'"
        ),
        "{err}"
    );
}

#[test]
fn pandoc_error_types_and_userdata_parity_match_pandoc_3_14() {
    let script = r#"
function Pandoc(doc)
  local function assert_err(label, fn, expected_type, expected_ptype, expected_sub)
    local ok, err = pcall(fn)
    assert(not ok, label .. ': expected error')
    assert(type(err) == expected_type, label .. ': type=' .. type(err))
    assert(pandoc.utils.type(err) == expected_ptype, label .. ': ptype=' .. pandoc.utils.type(err))
    assert(tostring(err):find(expected_sub, 1, true), label .. ': msg=' .. tostring(err))
  end

  -- I-LUA-10: PandocError userdata vs plain string errors
  assert_err('Attr(123)', function() pandoc.Attr(123) end, 'userdata', 'PandocError', 'Cannot create Attr from TypeNumber')
  assert_err('Str()', function() pandoc.Str() end, 'string', 'string', 'string expected, got no value')
  assert_err('Str.foo=1', function() pandoc.Str('a').foo = 1 end, 'string', 'string', 'Cannot set unknown property.')
  assert_err('Str.tag=1', function() pandoc.Str('a').tag = 'x' end, 'string', 'string', "'tag' is a read-only property.")
  assert_err('RO set', function() PANDOC_READER_OPTIONS.columns = 1 end, 'userdata', 'PandocError', 'This ReaderOptions value is read-only.')
  assert_err('RO tostring', function() return tostring(PANDOC_READER_OPTIONS) end, 'string', 'string', 'ReaderOptions expected, got ReaderOptions (read-only)')
  assert_err('ro.nope=1', function() local r = pandoc.ReaderOptions{}; r.nope = 1 end, 'string', 'string', 'Cannot set unknown property.')
  assert_err('RO ctor nope', function() pandoc.ReaderOptions{nope=1} end, 'userdata', 'PandocError', 'Cannot set unknown property.')
  assert_err('STATE nope', function() return PANDOC_STATE.nope end, 'userdata', 'PandocError', 'Unknown key')
  assert_err('STATE table', function() return PANDOC_STATE[{}] end, 'userdata', 'PandocError', 'string expected, got table')
  assert_err('cli bad', function() pandoc.cli.parse_options({'--nope'}) end, 'userdata', 'PandocError', 'Cannot process info option:')
  assert_err('cli list item', function() pandoc.cli.parse_options({{}}) end, 'string', 'string', 'while retrieving arguments for function parse_options')
  assert_err('stringify nil', function() pandoc.utils.stringify(nil) end, 'userdata', 'PandocError', 'table expected, got nil')
  assert_err('stringify Version', function() pandoc.utils.stringify(pandoc.types.Version('1')) end, 'userdata', 'PandocError', 'table expected, got Version')
  assert_err('doc.nope=1', function() pandoc.layout.empty.nope = 1 end, 'string', 'string', 'Cannot set unknown property.')
  assert_err('log.silence()', function() pandoc.log.silence() end, 'userdata', 'PandocError', 'attempt to index a nil value')

  -- PandocError userdata properties
  local _, pe = pcall(pandoc.Attr, 123)
  assert(getmetatable(pe) == true)
  assert(pe.nope == nil)
  assert_err('pe.nope=1', function() pe.nope = 1 end, 'string', 'string', 'Cannot set unknown property.')

  -- I-LUA-20: with_environment / with_working_directory / with_temporary_directory wrap errors in PandocError
  assert_err('with_env', function() pandoc.system.with_environment({}, function() error('boom') end) end, 'userdata', 'PandocError', 'boom')
  assert_err('with_wd', function() pandoc.system.with_working_directory('.', function() error('boom') end) end, 'userdata', 'PandocError', 'boom')
  assert_err('with_tmp', function() pandoc.system.with_temporary_directory('t', function() error('boom') end) end, 'userdata', 'PandocError', 'boom')

  -- I-LUA-26: os.getenv inside with_environment preserves C function name 'getenv'
  pandoc.system.with_environment({ FOO = 'bar' }, function()
    assert(os.getenv('FOO') == 'bar')
    assert_err('getenv no arg', function() return os.getenv() end, 'string', 'string', "bad argument #1 to 'getenv' (string expected, got no value)")
    assert_err('getenv table', function() return os.getenv({}) end, 'string', 'string', "bad argument #1 to 'getenv' (string expected, got table)")
  end)

  -- Template userdata properties
  local tpl = pandoc.template.compile('hello')
  assert(pandoc.utils.type(tpl) == 'Template')
  assert(getmetatable(tpl) == true)
  assert(tpl.nope == nil)
  assert_err('tpl.nope=1', function() tpl.nope = 1 end, 'string', 'string', 'Cannot set unknown property.')
  assert(tostring(tpl):match('^Template: 0x'))

  -- Version mutable integer indices
  local v = pandoc.types.Version('1.2.3')
  v[1] = 9
  v[4] = 8
  assert(tostring(v) == '9.2.3.8' and #v == 4)
  assert(v == pandoc.types.Version('9.2.3.8'))
  v[2] = nil
  assert(tostring(v) == '9' and #v == 1)
  local v2 = pandoc.types.Version('1.2')
  v2[1] = 'x'
  assert(v2[1] == 'x' and v2[2] == 2)
  assert_err('v2 tostring', function() return tostring(v2) end, 'string', 'string', 'Integral expected, got string')
  assert_err('v.foo=1', function() v.foo = 1 end, 'string', 'string', 'Cannot set unknown property.')

  -- package.loaded scaffolding entries & cli.default_options JSON array metatable
  assert(package.loaded['pandoc.scaffolding.Writer'] == pandoc.scaffolding.Writer)
  assert(package.loaded['pandoc.scaffolding.Writer.Block'] == pandoc.scaffolding.Writer.Block)
  assert(package.loaded['pandoc.scaffolding.Writer.Inline'] == pandoc.scaffolding.Writer.Inline)
  assert(pandoc.utils.type(pandoc.cli.default_options.css) == 'HsLua JSON array')
  assert(getmetatable(pandoc.cli.default_options.metadata) == nil)

  -- utils.stringify on Caption, Citation, TableHead, TableFoot, ListAttributes
  assert(pandoc.utils.stringify(pandoc.Caption({pandoc.Para{pandoc.Str'long'}}, {pandoc.Str'short'})) == 'shortlong')
  assert(pandoc.utils.stringify(pandoc.Citation('id', 'NormalCitation', {pandoc.Str'pre'}, {pandoc.Str'suf'})) == 'presuf')
  assert(pandoc.utils.stringify(pandoc.TableHead{pandoc.Row{pandoc.Cell{pandoc.Para{pandoc.Str'h'}}}}) == 'h')
  assert(pandoc.utils.stringify(pandoc.ListAttributes()) == '')

  return doc
end
"#;
    let mut doc = Pandoc::default();
    let filter = LuaFilter {
        path: "parity.lua",
        source: script.as_bytes(),
    };
    apply_filter(&mut doc, &filter, &environment(), &mut Context::pure()).unwrap();
}

#[test]
fn system_command_and_tmpdir_failures_are_fatal_exit_1_even_in_pcall() {
    let cases: [(&str, &str); 3] = [
        (
            "pcall(pandoc.system.command, '/no/such/prog_xyz', {})",
            "readCreateProcessWithExitCode: posix_spawnp: does not exist",
        ),
        (
            "pcall(pandoc.system.command, 'true', {}, '', {cwd = '/no/such/cwd_xyz'})",
            if cfg!(unix) {
                "readCreateProcessWithExitCode: posix_spawnp: does not exist"
            } else {
                "readCreateProcessWithExitCode: posix_spawnp: "
            },
        ),
        (
            "pcall(pandoc.system.with_temporary_directory, '/no/such/parent_xyz', 't', function() end)",
            if cfg!(unix) {
                "createDirectory: does not exist (No such file or directory)"
            } else {
                "createDirectory: does not exist ("
            },
        ),
    ];
    for (source, expected) in cases {
        let mut doc = Pandoc::default();
        let filter = LuaFilter {
            path: "fatal.lua",
            source: source.as_bytes(),
        };
        let err =
            apply_filter(&mut doc, &filter, &environment(), &mut Context::pure()).unwrap_err();
        assert_eq!(err.exit_code(), 1, "{source}: got {err:?}");
        assert!(matches!(err, Error::Fatal(_)), "{source}: got {err:?}");
        assert!(err.to_string().contains(expected), "{source}: got {err}");
    }
    // Code after a `pcall` wrapping a fatal failure must not continue executing.
    let mut doc = Pandoc::default();
    let filter = LuaFilter {
        path: "fatal-stop.lua",
        source: br#"
            local ran_after = false
            pcall(pandoc.system.command, '/no/such/prog_xyz', {})
            ran_after = true
            error('reached after fatal: ' .. tostring(ran_after))
        "#,
    };
    let err = apply_filter(&mut doc, &filter, &environment(), &mut Context::pure()).unwrap_err();
    assert_eq!(err.exit_code(), 1);
    assert!(!err.to_string().contains("reached after fatal"), "{err}");
    // `pandoc.pipe` missing program stays a catchable PandocError (not fatal).
    let mut doc = Pandoc::default();
    let filter = LuaFilter {
        path: "pipe-catch.lua",
        source: br#"
            local ok, err = pcall(pandoc.pipe, '/no/such/prog_xyz', {}, '')
            assert(not ok and pandoc.utils.type(err) == 'PandocError')
            assert(tostring(err):find('createProcess: posix_spawnp: does not exist', 1, true))
        "#,
    };
    apply_filter(&mut doc, &filter, &environment(), &mut Context::pure()).unwrap();
}

#[cfg(unix)]
#[test]
fn system_filesystem_symlinks_nul_envless_and_pre1970_match_pandoc_3_14() {
    use std::os::unix::fs::symlink;

    let base = std::path::PathBuf::from(format!("/tmp/weavon-lua-sys-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("real_dir")).unwrap();
    std::fs::write(base.join("real_file"), b"hello").unwrap();
    std::fs::write(base.join("real_dir/child"), b"x").unwrap();
    symlink(base.join("real_file"), base.join("link_file")).unwrap();
    symlink(base.join("real_dir"), base.join("link_dir")).unwrap();
    symlink(base.join("does_not_exist"), base.join("link_broken")).unwrap();
    symlink(base.join("link_loop_b"), base.join("link_loop_a")).unwrap();
    symlink(base.join("link_loop_a"), base.join("link_loop_b")).unwrap();
    // Create a file with a pre-1970 timestamp (1965-01-02T03:04:05Z).
    let pre1970 = base.join("pre1970");
    std::fs::write(&pre1970, b"old").unwrap();
    let touch_ok = std::process::Command::new("touch")
        .env("TZ", "UTC")
        .args(["-t", "196501020304.05"])
        .arg(&pre1970)
        .status()
        .is_ok_and(|s| s.success());
    assert!(touch_ok, "touch failed to set pre-1970 mtime");

    let base_str = base.to_str().unwrap();
    let script = format!(
        r#"
local base = {base_str:?}
local P = pandoc.path
local S = pandoc.system

-- I-LUA-16: path.exists(p, 'symlink')
assert(P.exists(base .. '/link_file', 'symlink') == true)
assert(P.exists(base .. '/link_dir', 'symlink') == true)
assert(P.exists(base .. '/link_broken', 'symlink') == false)
assert(P.exists(base .. '/link_loop_a', 'symlink') == false)
assert(P.exists(base .. '/real_file', 'symlink') == false)
assert(P.exists(base .. '/real_dir', 'symlink') == false)
local ok, err = pcall(P.exists, base .. '/missing', 'symlink')
assert(not ok and pandoc.utils.type(err) == 'PandocError')
assert(tostring(err):find('pathIsSymbolicLink:getSymbolicLinkStatus: does not exist', 1, true), tostring(err))
local ok2, err2 = pcall(P.exists, 'a\0b', 'symlink')
assert(not ok2 and pandoc.utils.type(err2) == 'PandocError')
assert(tostring(err2):find('pathIsSymbolicLink:checkForInteriorNuls: invalid argument (POSIX filepaths must not contain internal NUL octets.)', 1, true), tostring(err2))
assert(P.exists('a\0b') == false)

-- I-LUA-17: remove_directory recursive refuses file/symlink without deleting them
for _, target in ipairs {{ '/real_file', '/link_dir', '/link_broken' }} do
  local ok_r, err_r = pcall(S.remove_directory, base .. target, true)
  assert(not ok_r and pandoc.utils.type(err_r) == 'PandocError')
  assert(tostring(err_r):find('removeDirectoryRecursive: inappropriate type (not a directory)', 1, true), tostring(err_r))
end
assert(P.exists(base .. '/real_file', 'file') == true)
assert(P.exists(base .. '/link_dir', 'symlink') == true)
assert(P.exists(base .. '/real_dir/child', 'file') == true)
local ok_m, err_m = pcall(S.remove_directory, base .. '/missing_dir', true)
assert(not ok_m and pandoc.utils.type(err_m) == 'PandocError')
assert(tostring(err_m):find('removeDirectoryRecursive:getSymbolicLinkStatus: does not exist', 1, true), tostring(err_m))

-- I-LUA-18: interior NUL byte messages
local ok_rf, err_rf = pcall(S.read_file, 'a\0b')
assert(not ok_rf and tostring(err_rf) == 'a\0b: withBinaryFile: invalid argument (FilePaths must not contain internal NUL code units.)', tostring(err_rf))
local ok_md, err_md = pcall(S.make_directory, 'a\0b')
assert(not ok_md and tostring(err_md) == 'a\0b: checkForInteriorNuls: invalid argument (POSIX filepaths must not contain internal NUL octets.)', tostring(err_md))
local ok_ls, err_ls = pcall(S.list_directory, 'a\0b')
assert(not ok_ls and tostring(err_ls) == 'a\0b: getDirectoryContents:checkForInteriorNuls: invalid argument (POSIX filepaths must not contain internal NUL octets.)', tostring(err_ls))
local ok_tm, err_tm = pcall(S.times, 'a\0b')
assert(not ok_tm and tostring(err_tm) == 'a\0b: getModificationTime:checkForInteriorNuls: invalid argument (POSIX filepaths must not contain internal NUL octets.)', tostring(err_tm))

-- I-LUA-19: env-less xdg and with_temporary_directory
S.with_environment({{}}, function()
  local cfg = S.xdg('config')
  assert(cfg ~= '/.config' and cfg:sub(-8) == '/.config', cfg)
  local seen
  S.with_temporary_directory('weavon_envless', function(d)
    seen = d
    assert(P.exists(d, 'directory'))
    -- Simulate AppleDouble ._ companion file inside temp dir (I-LUA-24).
    S.write_file(d .. '/._companion', 'appledouble')
  end)
  assert(not P.exists(seen), 'temp dir should be removed: ' .. seen)
end)

-- I-LUA-25: pre-1970 timestamps
local mtime, atime = S.times(base .. '/pre1970')
assert(mtime == '1965-01-02T03:04:05Z', 'got mtime=' .. tostring(mtime))
assert(atime == '1965-01-02T03:04:05Z', 'got atime=' .. tostring(atime))
"#
    );
    let mut doc = Pandoc::default();
    let filter = LuaFilter {
        path: "sys-parity.lua",
        source: script.as_bytes(),
    };
    let result = apply_filter(&mut doc, &filter, &environment(), &mut Context::pure());
    let _ = std::fs::remove_dir_all(&base);
    result.unwrap();
}

#[test]
fn cyclic_meta_and_deep_changed_object_inner_errors_match_pandoc_3_14() {
    let script = r#"
-- I-LUA-12: cyclic Meta tables fail with Pandoc's stack overflow error
local m1 = {}
m1.self = m1
local ok1, err1 = pcall(pandoc.Meta, m1)
assert(not ok1 and pandoc.utils.type(err1) == 'PandocError')
assert(tostring(err1) == 'stack overflow (retrieving key-value pairs)', tostring(err1))

local a, b = {}, {}
a.b = b
b.a = a
local ok2, err2 = pcall(pandoc.Meta, { root = a })
assert(not ok2 and pandoc.utils.type(err2) == 'PandocError')
assert(tostring(err2) == 'stack overflow (retrieving key-value pairs)', tostring(err2))

local l1 = {}
l1[1] = l1
local ok3, err3 = pcall(pandoc.Meta, { list = l1 })
assert(not ok3 and pandoc.utils.type(err3) == 'PandocError')
assert(tostring(err3) == 'stack overflow (retrieving a list)', tostring(err3))

-- Non-cyclic shared table (DAG) in Meta still succeeds
local shared = { k = 'v' }
local meta = pandoc.Meta { first = shared, second = shared }
assert(meta.first.k == 'v' and meta.second.k == 'v')

-- I-LUA-21: chain > 24 changed objects surfaces the exact inner error
local root = pandoc.Div {}
local cur = root
for _ = 1, 30 do
  local nxt = pandoc.Div {}
  cur.content = { nxt }
  cur = nxt
end
cur.content = { 5 }
local ok4, err4 = pcall(tostring, root)
assert(not ok4 and pandoc.utils.type(err4) == 'PandocError')
assert(tostring(err4) == 'table expected, got number', tostring(err4))
"#;
    let mut doc = Pandoc::default();
    let filter = LuaFilter {
        path: "cycle-chain.lua",
        source: script.as_bytes(),
    };
    apply_filter(&mut doc, &filter, &environment(), &mut Context::pure()).unwrap();
}

/// Long C calls in Lua (`string.find`, `string.gsub`, `string.rep`,
/// `table.move`, `table.concat`, `table.sort`) and LPeg (`lpeg.match`,
/// `re.match`) stop promptly on deadline, cancellation, and instruction
/// limits, including inside `pcall` loops, coroutines, and filters.
#[test]
fn long_c_calls_are_interruptible_by_deadline_cancel_and_instructions() {
    use std::time::{Duration, Instant};

    let lpeg_backtrack = "local P, V = lpeg.P, lpeg.V\n\
        local g = P { 'S', S = P('a') * V('S') * P('b') + P('a') * V('S') + P('c') }\n\
        return g:match(('a'):rep(40))";
    let re_backtrack = "local g = re.compile(\"S <- 'a' S 'b' / 'a' S / 'c'\")\n\
        return g:match(('a'):rep(40))";

    let full_cases: [(&str, &str); 6] = [
        (
            "string.find",
            r#"return ("a"):rep(80):find("a*a*a*a*a*a*a*a*b")"#,
        ),
        (
            "string.gsub",
            r#"return ("a"):rep(80):gsub("a*a*a*a*a*a*a*a*b", "")"#,
        ),
        ("string.rep", r#"return (""):rep(1000000000)"#),
        ("table.move", r#"return table.move({}, 1, 1000000000, 1)"#),
        ("lpeg.match", lpeg_backtrack),
        ("re.match", re_backtrack),
    ];

    // 1. Instruction limit interrupts every long C call promptly.
    for (name, script) in full_cases {
        let limits = RuntimeLimits {
            max_instructions: Some(50_000),
            max_memory: TEST_LIMITS.max_memory,
        };
        let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
        let err = error_text(run(&runtime, script));
        assert!(
            err.contains(INSTRUCTION_LIMIT_MESSAGE),
            "{name} (instructions): {err}"
        );
    }

    // 2. Deadline interrupts every long C call with no instruction limit.
    for (name, script) in full_cases {
        let limits = RuntimeLimits {
            max_instructions: None,
            max_memory: TEST_LIMITS.max_memory,
        };
        let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
        runtime
            .set_interrupt(Some(Instant::now() + Duration::from_millis(25)), None)
            .unwrap();
        let err = error_text(run(&runtime, script));
        assert!(
            err.contains(crate::DEADLINE_MESSAGE),
            "{name} (deadline): {err}"
        );
    }

    // 3. CancelToken interrupts every long C call with no instruction limit.
    for (name, script) in full_cases {
        let limits = RuntimeLimits {
            max_instructions: None,
            max_memory: TEST_LIMITS.max_memory,
        };
        let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
        let cancel = weavon_core::CancelToken::new();
        runtime.set_interrupt(None, Some(cancel.clone())).unwrap();
        let trigger = cancel.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(25));
            trigger.cancel();
        });
        let err = error_text(run(&runtime, script));
        thread.join().unwrap();
        assert!(
            err.contains(crate::CANCELLED_MESSAGE),
            "{name} (cancel): {err}"
        );
    }

    // 4. Restricted mode also interrupts lpeg/re/string.rep/table.move.
    for (name, script) in [
        ("restricted string.rep", r#"return (""):rep(1000000000)"#),
        (
            "restricted table.move",
            r#"return table.move({}, 1, 1000000000, 1)"#,
        ),
        ("restricted lpeg.match", lpeg_backtrack),
        ("restricted re.match", re_backtrack),
    ] {
        let limits = RuntimeLimits {
            max_instructions: Some(50_000),
            max_memory: TEST_LIMITS.max_memory,
        };
        let runtime = LuaRuntime::with_limits(Mode::Restricted, limits).unwrap();
        let err = error_text(run(&runtime, script));
        assert!(err.contains(INSTRUCTION_LIMIT_MESSAGE), "{name}: {err}");
    }

    // 5. table.concat and table.sort on large tables stop immediately inside C.
    for (name, setup, op) in [
        (
            "table.concat",
            "T = {} for i = 1, 100000 do T[i] = '' end",
            "return table.concat(T)",
        ),
        (
            "table.sort",
            "S = {} for i = 1, 100000 do S[i] = 100001 - i end",
            "table.sort(S)",
        ),
    ] {
        let limits = RuntimeLimits {
            max_instructions: None,
            max_memory: TEST_LIMITS.max_memory,
        };
        let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
        run(&runtime, setup).unwrap();
        runtime.set_interrupt(Some(Instant::now()), None).unwrap();
        let err = error_text(run(&runtime, op));
        assert!(
            err.contains(crate::DEADLINE_MESSAGE),
            "{name} (deadline): {err}"
        );
    }

    // 6. A pcall loop and a coroutine cannot escape an interrupted C call.
    let limits = RuntimeLimits {
        max_instructions: Some(50_000),
        max_memory: TEST_LIMITS.max_memory,
    };
    let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
    let err = error_text(run(
        &runtime,
        r#"while true do pcall(function() return ("a"):rep(80):find("a*a*a*a*a*a*a*a*b") end) end"#,
    ));
    assert!(err.contains(INSTRUCTION_LIMIT_MESSAGE), "pcall loop: {err}");

    let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
    let err = error_text(run(
        &runtime,
        "local P, V = lpeg.P, lpeg.V\n\
         local g = P { 'S', S = P('a') * V('S') * P('b') + P('a') * V('S') + P('c') }\n\
         local co = coroutine.wrap(function() return g:match(('a'):rep(40)) end)\n\
         pcall(co)\n\
         while true do end",
    ));
    assert!(err.contains(INSTRUCTION_LIMIT_MESSAGE), "coroutine: {err}");

    // 7. Filter context deadline interrupts a filter stuck inside string.find.
    let mut doc = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![Inline::Str("x".into())])],
    };
    let filter = LuaFilter {
        path: "hang.lua",
        source: br#"function Str() return ("a"):rep(80):find("a*a*a*a*a*a*a*a*b") end"#,
    };
    let mut ctx = Context::pure();
    ctx.set_deadline(Some(Instant::now() + Duration::from_millis(30)));
    let mut env = environment();
    env.limits.max_instructions = None;
    let err = apply_filter(&mut doc, &filter, &env, &mut ctx).unwrap_err();
    assert!(
        matches!(err, weavon_core::Error::Timeout),
        "expected Error::Timeout, got {err:?}"
    );
}

#[test]
fn deterministic_zip_times_use_the_epoch_unless_a_time_is_given() {
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(1_700_000_000));
    let filter = LuaFilter {
        path: "epoch.lua",
        source: br"assert(pandoc.zip.Entry('a', 'b').modtime == 1700000000)
                  assert(pandoc.zip.Entry('a', 'b', 5).modtime == 5)",
    };
    for mode in [Mode::Full, Mode::Restricted] {
        let mut env = environment();
        env.mode = mode;
        apply_filter(&mut Pandoc::default(), &filter, &env, &mut context).unwrap();
    }
}

#[test]
fn deterministic_nested_conversions_keep_the_epoch() {
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(1_700_000_000));
    let mut env = environment();
    env.mode = Mode::Restricted;
    env.readers = weavon::formats::reader;
    env.writers = weavon::formats::writer;
    let filter = LuaFilter {
        path: "nested.lua",
        source: br"
          local doc = pandoc.read('%%date', 't2t', nil, {})
          assert(pandoc.utils.stringify(doc) == '2023-11-14')
          local opts = {template = pandoc.template.compile('$pdf-trailer-id$')}
          assert(pandoc.write(doc, 'latex', opts):match('<%x+>'))
        ",
    };
    apply_filter(&mut Pandoc::default(), &filter, &env, &mut context).unwrap();
}

#[test]
fn read_env_sources_list_extensions_and_custom_reader_sources() {
    let mut env = environment();
    env.readers = weavon::formats::reader;
    env.writers = weavon::formats::writer;

    let mut host = weavon_core::PureHost::default();
    host.files.insert("disk.tex".into(), b"FROM_DISK".to_vec());
    host.files.insert("sub/s.tex".into(), b"FROM_SUB".to_vec());

    let code = r#"
function Pandoc(doc)
  local results = {}
  -- 1. read_env virtual map overrides and isolates from disk.
  local d1 = pandoc.read('\\input{a.tex}', 'latex', nil, {['a.tex'] = 'FROM_MAP'})
  results[#results + 1] = 'map=' .. pandoc.utils.stringify(d1)
  local d2 = pandoc.read('\\input{disk.tex}', 'latex', nil, {})
  results[#results + 1] = 'empty=' .. pandoc.utils.stringify(d2)
  local d3 = pandoc.read('\\input{disk.tex}', 'latex', nil, {'disk.tex'})
  results[#results + 1] = 'list=' .. pandoc.utils.stringify(d3)
  local d4 = pandoc.read('\\input{disk.tex}', 'latex', nil, {['disk.tex'] = 'OVR'})
  results[#results + 1] = 'ovr=' .. pandoc.utils.stringify(d4)
  local d5 = pandoc.read('\\input{sub/s.tex}', 'latex', nil, {'sub'})
  results[#results + 1] = 'dir=' .. pandoc.utils.stringify(d5)
  local ok_bad, err_bad = pcall(pandoc.read, 'x', 'markdown', nil, {['a.tex'] = true})
  results[#results + 1] = 'badval=' .. tostring(ok_bad) .. ':' .. tostring(err_bad):match('^[^\n]+')

  -- 2. pandoc.read list of sources: commonmark splits lines, markdown concatenates.
  local cm = pandoc.read({'# a', 'b'}, 'commonmark')
  results[#results + 1] = 'cm=' .. #cm.blocks .. ':' .. cm.blocks[1].t .. ':' .. cm.blocks[2].t
  local md = pandoc.read({'# a', 'b'}, 'markdown')
  results[#results + 1] = 'md=' .. #md.blocks .. ':' .. pandoc.utils.stringify(md)

  -- 3. Format table extensions list checks default-vs-list diff (I-LUA-32).
  local ok_n1, err_n1 = pcall(pandoc.read, '[]', {format = 'native', extensions = {'nosuch'}})
  results[#results + 1] = 'native_bad=' .. tostring(ok_n1) .. ':' .. tostring(err_n1):match('^[^\n]+')
  local ok_n2 = pcall(pandoc.read, '[]', {format = 'native', extensions = {'auto_identifiers'}})
  results[#results + 1] = 'native_ok=' .. tostring(ok_n2)
  local ok_g1, err_g1 = pcall(pandoc.read, 'x', {format = 'gfm', extensions = {'nosuch'}})
  results[#results + 1] = 'gfm_bad=' .. tostring(ok_g1) .. ':' .. tostring(err_g1):match('^[^\n]+')

  return pandoc.Pandoc{pandoc.Para{pandoc.Str(table.concat(results, ' | '))}}
end
"#;
    let mut doc = Pandoc::default();
    let mut ctx = Context::new(Box::new(host));
    let filter = LuaFilter {
        path: "read_env_test.lua",
        source: code.as_bytes(),
    };
    apply_filter(&mut doc, &filter, &env, &mut ctx).unwrap();
    let got = match doc.blocks.first() {
        Some(Block::Para(inlines)) => match inlines.first() {
            Some(Inline::Str(s)) => s.as_str().to_owned(),
            other => panic!("unexpected inline: {other:?}"),
        },
        other => panic!("unexpected block: {other:?}"),
    };
    assert_eq!(
        got,
        "map=FROM_MAP | empty= | list=FROM_DISK | ovr=OVR | dir=FROM_SUB | \
         badval=false:string expected, got boolean | \
         cm=2:Header:Para | md=1:ab | \
         native_bad=false:The extension 'auto_identifiers' is not supported for native. | \
         native_ok=true | \
         gfm_bad=false:The extension 'auto_identifiers' is not supported for gfm."
    );

    // 4. Custom reader receives Sources list containing Source userdata with List methods.
    let reader_src = r#"
function Reader(input, opts)
  local names = input:map(function(s) return s.name end)
  return pandoc.Pandoc{pandoc.Para{pandoc.Str(table.concat({
    type(input),
    pandoc.utils.type(input),
    type(input[1]),
    pandoc.utils.type(input[1]),
    names[1],
    tostring(input[1]),
    tostring(input),
  }, '|'))}}
end
"#;
    let script = LuaFilter {
        path: "reader_sources.lua",
        source: reader_src.as_bytes(),
    };
    let mut reader_ctx = Context::pure();
    let mut custom = crate::CustomScript::load(&script, env.clone(), &mut reader_ctx).unwrap();
    let sources = weavon_core::Sources(vec![weavon_core::Source {
        name: "in.txt".into(),
        text: "hello\n".into(),
    }]);
    let rdoc = custom
        .read_text(&sources, &env.reader_options, &[], &mut reader_ctx)
        .unwrap();
    let rgot = match rdoc.blocks.first() {
        Some(Block::Para(inlines)) => match inlines.first() {
            Some(Inline::Str(s)) => s.as_str().to_owned(),
            other => panic!("unexpected inline: {other:?}"),
        },
        other => panic!("unexpected block: {other:?}"),
    };
    assert_eq!(rgot, "table|Sources|userdata|Source|in.txt|hello\n|hello\n");

    // A missing host file in read_env triggers a fatal error even inside pcall.
    let missing_filter = LuaFilter {
        path: "read_env_missing.lua",
        source: b"function Pandoc(doc) pcall(pandoc.read, 'x', 'latex', nil, {'no_such_file_xyz.tex'}); return doc end",
    };
    let mut doc2 = Pandoc::default();
    let mut ctx2 = Context::pure();
    let err = apply_filter(&mut doc2, &missing_filter, &env, &mut ctx2).unwrap_err();
    assert!(
        matches!(err, weavon_core::Error::Fatal(ref msg) if msg.contains("no_such_file_xyz.tex: withBinaryFile: does not exist")),
        "expected fatal missing-file error, got {err:?}"
    );
}

#[test]
fn text_encodings_round_trip_and_handle_invalid_bytes() {
    let mut env = environment();
    env.readers = weavon::formats::reader;
    env.writers = weavon::formats::writer;

    let code = r#"
function Pandoc(doc)
  local T = pandoc.text
  local function hex(s)
    return (s:gsub('.', function(c) return string.format('%02x', c:byte()) end))
  end

  -- CP1252: euro, invalid byte 0x81, unencodable CJK, //IGNORE, //TRANSLIT
  assert(hex(T.toencoding('€é', 'CP1252')) == '80e9')
  assert(T.fromencoding('\x80\xe9', 'CP1252') == '€é')
  local ok, err = pcall(T.fromencoding, '\x81', 'CP1252')
  assert(not ok and tostring(err) == 'recoverDecode: invalid argument (cannot decode byte sequence starting from 129)', tostring(err))
  assert(T.fromencoding('a\x81b', 'CP1252//IGNORE') == 'ab')
  local ok2, err2 = pcall(T.toencoding, '中', 'CP1252')
  assert(not ok2 and tostring(err2) == "recoverEncode: invalid argument (cannot encode character '\\20013')", tostring(err2))
  assert(T.toencoding('a中b', 'CP1252//IGNORE') == 'ab')
  assert(T.toencoding('a中b', 'CP1252//TRANSLIT') == 'a?b')

  -- KOI8-R / KOI8-U
  assert(hex(T.toencoding('Привет', 'KOI8-R')) == 'f0d2c9d7c5d4')
  assert(T.fromencoding('\xf0\xd2\xc9\xd7\xc5\xd4', 'KOI8-R') == 'Привет')
  assert(T.fromencoding(T.toencoding('Привіт', 'KOI8-U'), 'KOI8-U') == 'Привіт')

  -- GBK / GB2312 / GB18030
  assert(hex(T.toencoding('中文', 'GBK')) == 'd6d0cec4')
  assert(T.fromencoding('\xd6\xd0\xce\xc4', 'GBK') == '中文')
  local ok3, err3 = pcall(T.fromencoding, '\x81\x30', 'GBK')
  assert(not ok3 and tostring(err3) == 'recoverDecode: invalid argument (cannot decode byte sequence starting from 129)', tostring(err3))
  assert(T.fromencoding('\x81\x30', 'GBK//IGNORE') == '0')
  assert(T.fromencoding(T.toencoding('中文😀', 'GB18030'), 'GB18030') == '中文😀')

  -- Shift_JIS / CP932 / EUC-JP / ISO-2022-JP
  assert(hex(T.toencoding('日本語', 'Shift_JIS')) == '93fa967b8cea')
  assert(T.fromencoding('\x93\xfa\x96\x7b\x8c\xea', 'Shift_JIS') == '日本語')
  assert(T.fromencoding(T.toencoding('ｶﾀｶﾅ', 'Shift_JIS'), 'Shift_JIS') == 'ｶﾀｶﾅ')
  local ok4, err4 = pcall(T.fromencoding, '\xff', 'Shift_JIS')
  assert(not ok4 and tostring(err4) == 'recoverDecode: invalid argument (cannot decode byte sequence starting from 255)', tostring(err4))
  assert(T.fromencoding('a\xffb', 'Shift_JIS//IGNORE') == 'ab')
  assert(T.fromencoding(T.toencoding('日本語', 'EUC-JP'), 'EUC-JP') == '日本語')
  assert(T.fromencoding(T.toencoding('日本語abc', 'ISO-2022-JP'), 'ISO-2022-JP') == '日本語abc')
  assert(T.fromencoding(T.toencoding('日本語', 'CP932'), 'CP932') == '日本語')

  -- Big5 / EUC-KR / CP949
  assert(T.fromencoding(T.toencoding('繁體中文', 'Big5'), 'Big5') == '繁體中文')
  assert(T.fromencoding(T.toencoding('한국어', 'EUC-KR'), 'EUC-KR') == '한국어')
  assert(T.fromencoding(T.toencoding('한국어뷁', 'CP949'), 'CP949') == '한국어뷁')

  -- ISO-8859-2..16, CP1250..1258, MacRoman, CP437, CP850, CP852, CP866, CP874, TIS-620
  local pairs_list = {
    {'ISO-8859-2', 'Český'},
    {'ISO-8859-3', 'Ĉu'},
    {'ISO-8859-4', 'Āē'},
    {'ISO-8859-5', 'Привет'},
    {'ISO-8859-6', 'مرحبا'},
    {'ISO-8859-7', 'Ελλάδα'},
    {'ISO-8859-8', 'שלום'},
    {'ISO-8859-9', 'Türkçe'},
    {'ISO-8859-10', 'Āē'},
    {'ISO-8859-11', 'ไทย'},
    {'ISO-8859-13', 'Āē'},
    {'ISO-8859-14', 'Ŵŷ'},
    {'ISO-8859-15', '€œ'},
    {'ISO-8859-16', '€Ș'},
    {'CP1250', 'Český'},
    {'CP1251', 'Привет'},
    {'CP1253', 'Ελλάδα'},
    {'CP1254', 'Türkçe'},
    {'CP1255', 'שלום'},
    {'CP1256', 'مرحبا'},
    {'CP1257', 'Āē'},
    {'CP1258', 'Viê\u{0323}t'},
    {'MACROMAN', 'café—'},
    {'CP437', 'café─'},
    {'CP850', 'café'},
    {'CP852', 'Český'},
    {'CP866', 'Привет'},
    {'CP874', 'ไทย€'},
    {'TIS-620', 'ไทย'},
  }
  for _, p in ipairs(pairs_list) do
    local enc, sample = p[1], p[2]
    local rt = T.fromencoding(T.toencoding(sample, enc), enc)
    assert(rt == sample, enc .. ': got ' .. rt)
  end

  local ok_unk, err_unk = pcall(T.toencoding, 'a', 'NO_SUCH_ENC')
  assert(not ok_unk and tostring(err_unk) == 'mkTextEncoding: does not exist (unknown encoding:NO_SUCH_ENC)', tostring(err_unk))
  return doc
end
"#;
    let mut doc = Pandoc::default();
    let filter = LuaFilter {
        path: "enc_test.lua",
        source: code.as_bytes(),
    };
    apply_filter(&mut doc, &filter, &env, &mut Context::pure()).unwrap();
}

#[test]
fn xpcall_handler_close_and_coroutine_loops_stop_immediately() {
    let cases = [
        (
            "xpcall handler loop",
            r#"print(xpcall(function() error("x") end, function() while true do end end))"#,
        ),
        (
            "xpcall handler c loop",
            r#"print(xpcall(function() error("x") end, function() while true do pcall(string.rep, "", 2^60) end end))"#,
        ),
        (
            "xpcall outer loop",
            r#"while true do xpcall(function() error("x") end, function() while true do end end) end"#,
        ),
        (
            "close metamethod loop",
            r#"do local x <close> = setmetatable({}, {__close=function() while true do end end}); error("x") end"#,
        ),
        (
            "close in pcall loop",
            r#"while true do pcall(function() local x <close> = setmetatable({}, {__close=function() while true do end end}); error("x") end) end"#,
        ),
        (
            "coroutine resume loop",
            r#"while true do local co = coroutine.create(function() while true do end end); coroutine.resume(co) end"#,
        ),
    ];

    for (name, source) in cases {
        let mut doc = Pandoc::default();
        let filter = LuaFilter {
            path: "stop.lua",
            source: source.as_bytes(),
        };
        let mut env = FilterEnvironment::sandboxed("html");
        env.limits.max_instructions = Some(100_000);
        let err = apply_filter(&mut doc, &filter, &env, &mut Context::pure())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(INSTRUCTION_LIMIT_MESSAGE),
            "{name} (instructions): {err}"
        );

        let mut env = FilterEnvironment::sandboxed("html");
        env.limits.max_instructions = None;
        let mut ctx = Context::pure();
        ctx.set_deadline(Some(
            std::time::Instant::now() + std::time::Duration::from_millis(40),
        ));
        let err = apply_filter(&mut doc, &filter, &env, &mut ctx).unwrap_err();
        assert!(
            matches!(err, weavon_core::Error::Timeout),
            "{name} (deadline): got {err:?}"
        );
    }
}

#[test]
fn deep_recursion_in_pcall_loop_stops_within_sandbox_budget() {
    let source = br#"
local function r(n) return 1 + r(n + 1) end
local ok1, err1 = pcall(r, 1)
assert(not ok1 and tostring(err1):find('stack overflow', 1, true), tostring(err1))
while true do pcall(r, 1) end
"#;
    let mut doc = Pandoc::default();
    let filter = LuaFilter {
        path: "rec.lua",
        source,
    };
    let env = FilterEnvironment::sandboxed("html");
    let err = apply_filter(&mut doc, &filter, &env, &mut Context::pure())
        .unwrap_err()
        .to_string();
    assert!(err.contains(INSTRUCTION_LIMIT_MESSAGE), "{err}");

    let mut env = FilterEnvironment::sandboxed("html");
    env.limits.max_instructions = None;
    let mut ctx = Context::pure();
    ctx.set_deadline(Some(
        std::time::Instant::now() + std::time::Duration::from_millis(80),
    ));
    let err = apply_filter(&mut doc, &filter, &env, &mut ctx).unwrap_err();
    assert!(matches!(err, weavon_core::Error::Timeout), "{err:?}");
}

#[test]
fn utf8_and_string_byte_loops_stop_at_deadline_and_instruction_limit() {
    use std::time::{Duration, Instant};

    let cases = [
        (
            "utf8.len",
            r#"local s = ("a"):rep(2 * 1024 * 1024); while true do utf8.len(s) end"#,
        ),
        (
            "utf8.offset",
            r#"local s = ("a"):rep(2 * 1024 * 1024); while true do utf8.offset(s, 2 * 1024 * 1024) end"#,
        ),
        (
            "string.reverse",
            r#"local s = ("a"):rep(2 * 1024 * 1024); while true do s = s:reverse() end"#,
        ),
        (
            "string.lower",
            r#"local s = ("A"):rep(2 * 1024 * 1024); while true do s = s:lower() end"#,
        ),
        (
            "string.upper",
            r#"local s = ("a"):rep(2 * 1024 * 1024); while true do s = s:upper() end"#,
        ),
        (
            "string.sub",
            r#"local s = ("a"):rep(2 * 1024 * 1024); while true do s = s:sub(1, 2 * 1024 * 1024) end"#,
        ),
        (
            "string.format %q",
            r#"local s = ("a"):rep(1024 * 1024); while true do string.format("%q", s) end"#,
        ),
    ];

    for (name, script) in cases {
        let limits = RuntimeLimits {
            max_instructions: None,
            max_memory: Some(128 << 20),
        };
        let runtime = LuaRuntime::with_limits(Mode::Sandboxed, limits).unwrap();
        runtime
            .set_interrupt(Some(Instant::now() + Duration::from_millis(60)), None)
            .unwrap();
        let err = runtime.run("@c_loop.lua", script.as_bytes()).unwrap_err();
        assert!(
            err.to_string().contains(crate::DEADLINE_MESSAGE),
            "{name} (deadline): {err}"
        );

        let limits = RuntimeLimits {
            max_instructions: Some(5_000_000),
            max_memory: Some(128 << 20),
        };
        let runtime = LuaRuntime::with_limits(Mode::Sandboxed, limits).unwrap();
        let err = runtime.run("@c_loop.lua", script.as_bytes()).unwrap_err();
        assert!(
            err.to_string().contains(INSTRUCTION_LIMIT_MESSAGE),
            "{name} (instructions): {err}"
        );
    }
}

#[test]
#[allow(
    unsafe_code,
    reason = "reads the hook of the Lua state through the C API"
)]
fn c_poll_interrupt_preserves_caller_lua_hook() {
    let limits = RuntimeLimits {
        max_instructions: Some(50_000),
        max_memory: TEST_LIMITS.max_memory,
    };
    let runtime = LuaRuntime::with_limits(Mode::Full, limits).unwrap();
    let lua = runtime.lua();
    let snapshot = || {
        lua.exec_raw_lua(|raw| unsafe {
            let s = raw.state();
            (
                mlua::ffi::lua_gethook(s),
                mlua::ffi::lua_gethookmask(s),
                mlua::ffi::lua_gethookcount(s),
            )
        })
    };
    let before = snapshot();
    let err = runtime
        .run(
            "@hook.lua",
            br#"return ("a"):rep(80):find("a*a*a*a*a*a*a*a*b")"#,
        )
        .unwrap_err();
    assert!(err.to_string().contains(INSTRUCTION_LIMIT_MESSAGE), "{err}");
    let after = snapshot();
    assert_eq!(
        before, after,
        "weavon_poll_interrupt must not replace mlua's Lua hook"
    );
}

#[test]
fn allweak_table_metatable_swap_survives_gc() {
    let script = r#"
local function swap(t, round) setmetatable(t, {__mode = "kv", mark = round}) end
local function make() return setmetatable({}, {__mode = "kv"}) end
local function chain(n) local head = {} for _ = 1, n do head = {head} end return head end
collectgarbage("incremental", 1000, 1, 1)
local long = chain(20000)
local bad, first = 0, nil
for round = 1, 60 do
  collectgarbage()
  local t = make()
  for _ = 1, round * 1000 do collectgarbage("step", 0) end
  swap(t, round)
  local n = 0
  repeat n = n + 1 until collectgarbage("step", 0) or n > 400000
  local fill = {}
  for i = 1, 64 do fill[i] = {mark = "reused", x = i} end
  local mt = getmetatable(t)
  if type(mt) ~= "table" or mt.mark ~= round then
    bad = bad + 1
    first = first or (round .. ": " .. type(mt))
  end
end
return "bad rounds " .. bad .. " first " .. tostring(first) .. " chain " .. #long
"#;
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let runtime = state(mode);
        let result = eval(&runtime, script);
        assert!(
            result.starts_with("bad rounds 0 first nil "),
            "{mode:?}: {result}"
        );
    }
}
