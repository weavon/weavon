//! Tests of sandboxed mode (ADR 30): the `io`, `os` and `package` libraries
//! use only the host of the conversion, and no function escapes it.

use std::io;

use weavon_ast::{MetaValue, Pandoc, Text};
use weavon_core::{
    CapabilityPolicy, Context, Error, Host, LogMessage, PathKind, PolicyHost, PureHost,
    StandardStream, Timestamp,
};

use super::environment;
use crate::{LuaFilter, Mode, RuntimeLimits, apply_filter};

/// A host with files in memory and a fetch that gives the URL as the body.
struct MemoryHost(PureHost);

impl Host for MemoryHost {
    fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>> {
        self.0.read_file(path)
    }
    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        self.0.read_file_limited(path, max_bytes)
    }
    fn file_exists(&mut self, path: &str) -> bool {
        self.0.file_exists(path)
    }
    fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        self.0.write_file(path, contents)
    }
    fn remove_file(&mut self, path: &str) -> io::Result<()> {
        self.0.remove_file(path)
    }
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.0.rename(from, to)
    }
    fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        self.0.path_kind(path, follow_links)
    }
    fn environment_variable(&mut self, name: &str) -> Option<Text> {
        self.0.environment_variable(name)
    }
    fn current_time(&mut self) -> Timestamp {
        self.0.current_time()
    }
    fn random_bytes(&mut self, count: usize) -> Vec<u8> {
        self.0.random_bytes(count)
    }
    fn show_log_message(&mut self, _message: &LogMessage) {}
    // The fetch gives no redirect.
    fn supports_single_hop_fetch(&self) -> bool {
        true
    }
    fn fetch_url(
        &mut self,
        url: &str,
        _headers: &[(Text, Text)],
    ) -> weavon_core::Result<(Vec<u8>, Option<Text>)> {
        Ok((url.as_bytes().to_vec(), Some("image/png".into())))
    }
}

/// A context with a policy host over memory files: reads in `/srv/in` and
/// `/lib`, writes in `/srv/out`, the variable `VISIBLE`, fetches from
/// `allowed.example`. `/secret.txt` and the variable `HIDDEN` exist outside
/// the policy.
fn sandbox_context() -> Context {
    sandbox_context_with(Vec::new())
}

fn sandbox_context_with(files: Vec<(&str, Vec<u8>)>) -> Context {
    let mut pure = PureHost::default();
    for (path, bytes) in files {
        pure.files.insert(path.into(), bytes);
    }
    for (path, text) in [
        ("/secret.txt", "top secret"),
        ("/srv/in/a.txt", "line one\nline two\n42 3.5\n"),
        ("/srv/out/old.txt", "old"),
        (
            "/lib/greet.lua",
            "#!/usr/bin/env lua\nlocal M = {}\nfunction M.hello(n) return 'hello ' .. n end\nreturn M",
        ),
        ("/lib/broken.lua", "return {"),
    ] {
        pure.files.insert(path.into(), text.as_bytes().to_vec());
    }
    pure.environment.insert("VISIBLE".into(), "yes".into());
    pure.environment.insert("HIDDEN".into(), "no".into());
    pure.environment.insert("TMPDIR".into(), "/srv/out".into());
    pure.time = Timestamp {
        unix_seconds: 1_796_341_387,
        nanoseconds: 0,
        utc_offset_minutes: 0,
    };
    let policy = CapabilityPolicy::deny_all()
        .allow_read_root("/srv/in")
        .allow_read_root("/srv/out")
        .allow_read_root("/lib")
        .allow_write_root("/srv/out")
        .allow_env("VISIBLE")
        .allow_env("TMPDIR")
        .allow_network_host("allowed.example");
    Context::new(Box::new(PolicyHost::new(MemoryHost(pure), policy)))
}

/// Runs `body` as the body of a function in a sandboxed filter, and returns
/// the text of its result or the error of the filter.
fn sandboxed(body: &str, context: &mut Context) -> Result<String, Error> {
    sandboxed_with(body, context, RuntimeLimits::for_mode(Mode::Sandboxed))
}

fn sandboxed_with(
    body: &str,
    context: &mut Context,
    limits: RuntimeLimits,
) -> Result<String, Error> {
    filtered_with(Mode::Sandboxed, body, context, limits)
}

fn filtered_with(
    mode: Mode,
    body: &str,
    context: &mut Context,
    limits: RuntimeLimits,
) -> Result<String, Error> {
    let source = say!(
        "local function probe()\n{}\nend\n\
         function Pandoc(d) d.meta.r = pandoc.MetaString(tostring(probe())) return d end",
        body
    );
    let filter = LuaFilter {
        path: "sandbox.lua",
        source: source.as_bytes(),
    };
    let mut environment = environment();
    environment.mode = mode;
    environment.limits = limits;
    let mut doc = Pandoc::default();
    apply_filter(&mut doc, &filter, &environment, context)?;
    match doc.meta.0.get("r") {
        Some(MetaValue::MetaString(text)) => Ok(text.to_string()),
        other => Ok(format!("no result: {other:?}")),
    }
}

fn run(body: &str) -> String {
    sandboxed(body, &mut sandbox_context()).unwrap_or_else(|error| say!("error: {}", error))
}

#[test]
fn a_read_outside_the_policy_fails_with_the_c_message() {
    assert_eq!(
        run(
            "return select('#', io.open('/secret.txt')) .. ' ' .. select(2, io.open('/secret.txt'))"
        ),
        "3 /secret.txt: Permission denied"
    );
    assert_eq!(
        run("return select(3, io.open('/srv/in/../../secret.txt'))"),
        "13"
    );
    assert_eq!(
        run("return select(2, io.open('/srv/in/none.txt'))"),
        "/srv/in/none.txt: No such file or directory"
    );
    let error = run("return io.lines('/secret.txt')");
    assert!(error.contains("/secret.txt: Permission denied"), "{error}");
    let error = run("return dofile('/secret.txt')");
    assert!(
        error.contains("cannot open /secret.txt: Permission denied"),
        "{error}"
    );
    assert_eq!(run("return loadfile('/secret.txt') == nil"), "true");
    // Also a context without a policy has no host files: the pure host.
    let mut pure = Context::pure();
    assert_eq!(
        sandboxed("return select(2, io.open('/etc/passwd'))", &mut pure).unwrap(),
        "/etc/passwd: No such file or directory"
    );
}

#[test]
fn reads_use_the_host_and_give_the_lua_formats() {
    assert_eq!(
        run("local f = assert(io.open('/srv/in/a.txt'))\n\
             local a, b = f:read('l', 'L')\n\
             local n, x = f:read('n', 'n')\n\
             local rest = f:read('a')\n\
             local eof = f:read('l')\n\
             f:close()\n\
             return table.concat({a, b, n, x, rest == '\\n' and 'nl' or rest, tostring(eof), io.type(f)}, '|')"),
        "line one|line two\n|42|3.5|nl|nil|closed file"
    );
    assert_eq!(
        run(
            "local t = {} for line in io.lines('/srv/in/a.txt') do t[#t + 1] = line end return table.concat(t, ',')"
        ),
        "line one,line two,42 3.5"
    );
    assert_eq!(
        run(
            "local f = io.open('/srv/in/a.txt') f:seek('set', 5) local w = f:read(3) \
             local size = f:seek('end') f:close() return w .. size"
        ),
        "one25"
    );
    assert_eq!(
        run(r#"
local path = "/srv/out/numbers.txt"
local file = assert(io.open(path, "w"))
assert(file:write("  -1.25e2 +0x1.fp2 ", string.rep("x", 70000)))
assert(file:close())
file = assert(io.open(path))
local decimal, hex = file:read("n", "n")
return decimal == -125 and hex == 7.75 and file:read(2) == " x"
"#),
        "true"
    );
}

#[test]
fn writes_reach_the_host_on_close_and_at_the_end_of_the_conversion() {
    let mut context = sandbox_context();
    let result = sandboxed(
        "local f = assert(io.open('/srv/out/new.txt', 'w'))\n\
         assert(f:write('hello', ' ', 1, ' ', 2.5) == f)\n\
         assert(f:close())\n\
         local g = assert(io.open('/srv/out/old.txt', 'a'))\n\
         g:write('+more')\n\
         g:close()\n\
         local h = assert(io.open('/srv/out/open.txt', 'w'))\n\
         h:write('not closed')\n\
         local back = io.open('/srv/out/new.txt'):read('a')\n\
         return back .. '|' .. io.open('/srv/out/old.txt'):read('a')",
        &mut context,
    )
    .unwrap();
    assert_eq!(result, "hello 1 2.5|old+more");
    let host = context.host();
    assert_eq!(host.read_file("/srv/out/new.txt").unwrap(), b"hello 1 2.5");
    assert_eq!(host.read_file("/srv/out/open.txt").unwrap(), b"not closed");
    // A write outside the write roots fails at `io.open`.
    assert_eq!(
        run("return select(2, io.open('/srv/in/x.txt', 'w'))"),
        "/srv/in/x.txt: Permission denied"
    );
    assert_eq!(
        run("return select(2, io.open('/srv/in/a.txt', 'r'):write('x'))"),
        "Bad file descriptor"
    );
    assert!(run("return io.open('/srv/in/a.txt', 'rw')").contains("invalid mode"));
}

/// A host whose processor clock reads 1.5 seconds.
struct ClockHost;

impl Host for ClockHost {
    fn processor_time(&mut self) -> io::Result<std::time::Duration> {
        Ok(std::time::Duration::from_millis(1500))
    }
}

#[test]
fn pandoc_system_cputime_reads_the_clock_of_os_clock() {
    let mut context = Context::new(Box::new(ClockHost));
    assert_eq!(sandboxed("return os.clock()", &mut context).unwrap(), "1.5");
    assert_eq!(
        sandboxed(
            "local t = pandoc.system.cputime() return math.type(t) .. ' ' .. t",
            &mut context
        )
        .unwrap(),
        "integer 1500000000000"
    );
}

type StreamWrites = std::sync::Arc<std::sync::Mutex<Vec<(StandardStream, Vec<u8>)>>>;

/// A host that keeps each write to a standard stream.
#[derive(Default)]
struct StreamHost(StreamWrites);

impl Host for StreamHost {
    fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
        self.0.lock().unwrap().push((stream, bytes.to_vec()));
    }
}

#[test]
fn io_stdout_and_io_stderr_write_to_the_host() {
    let host = StreamHost::default();
    let writes = std::sync::Arc::clone(&host.0);
    let mut context = Context::new(Box::new(host));
    sandboxed(
        "io.write('w') io.stdout:flush() io.stderr:write('e\\27') return 1",
        &mut context,
    )
    .unwrap();
    assert_eq!(
        *writes.lock().unwrap(),
        [
            (StandardStream::Output, b"w".to_vec()),
            (StandardStream::Error, b"e\x1b".to_vec())
        ]
    );
}

#[test]
fn os_functions_use_the_host() {
    assert_eq!(
        run("return tostring(os.getenv('VISIBLE')) .. tostring(os.getenv('HIDDEN'))"),
        "yesnil"
    );
    assert_eq!(run("return os.time()"), "1796341387");
    assert_eq!(
        run("return os.time{year = 2026, month = 12, day = 3, hour = 23, min = 43, sec = 7}"),
        "1796341387"
    );
    assert_eq!(
        run("return os.date('!%Y-%m-%d %H:%M:%S', 0)"),
        "1970-01-01 00:00:00"
    );
    assert_eq!(run("return os.date('%c')"), "Thu Dec  3 23:43:07 2026");
    assert_eq!(run("return os.date('*t', 0).year"), "1970");
    assert!(run("return os.date('%Q')").contains("invalid conversion specifier '%Q'"));
    assert!(run("return os.time{year = 2026}").contains("field 'month' missing in date table"));
    assert!(run("return os.time{year = 2026, month = 1}").contains("field 'day' missing"));
    assert_eq!(run("return math.type(os.clock())"), "float");
    let mut context = sandbox_context();
    let name = sandboxed("return os.tmpname()", &mut context).unwrap();
    assert!(name.starts_with("/srv/out/lua_"), "{name}");
    assert!(context.host().file_exists(&name));
    assert_eq!(
        run(
            "assert(os.rename('/srv/out/old.txt', '/srv/out/moved.txt'))\n\
             assert(os.remove('/srv/out/moved.txt'))\n\
             return select(2, os.remove('/srv/out/moved.txt'))"
        ),
        "/srv/out/moved.txt: No such file or directory"
    );
    assert_eq!(
        run("return select(2, os.remove('/secret.txt'))"),
        "/secret.txt: Permission denied"
    );
}

#[test]
fn os_clock_gives_zero_when_the_host_has_no_processor_clock() {
    assert_eq!(run("return os.clock()"), "0.0");
}

#[test]
fn os_tmpname_takes_its_folder_only_from_the_host() {
    let policy = CapabilityPolicy::deny_all()
        .allow_read_root("/tmp")
        .allow_write_root("/tmp");
    let mut context = Context::new(Box::new(PolicyHost::new(
        MemoryHost(PureHost::default()),
        policy,
    )));
    let name = sandboxed("return os.tmpname()", &mut context).unwrap();
    assert!(name.starts_with("/tmp/lua_"), "{name}");
    assert!(context.host().file_exists(&name));
}

#[test]
fn no_function_escapes_the_host() {
    for (code, expected) in [
        ("return type(debug)", "nil"),
        ("return type(package.loadlib)", "nil"),
        ("return type(string.dump)", "nil"),
        ("return package.cpath", ""),
        ("return #package.searchers", "2"),
        ("return os.execute()", "false"),
        ("return os.setlocale()", "C"),
        ("return io.type(io.stdout)", "file"),
        (
            "return select(2, io.stdout:close())",
            "cannot close standard file",
        ),
        ("return io.read()", "nil"),
        ("return type(require('lpeg').match)", "function"),
        ("return type(require('re').compile)", "function"),
        ("return require('string') == string", "true"),
    ] {
        assert_eq!(run(code), expected, "{code}");
    }
    for (code, message) in [
        (
            "return io.popen('id')",
            "io.popen is not available in sandboxed mode",
        ),
        (
            "return os.execute('id')",
            "os.execute is not available in sandboxed mode",
        ),
        (
            "return os.exit(1)",
            "os.exit is not available in sandboxed mode",
        ),
        ("return debug.getinfo(1)", "attempt to index a nil value"),
    ] {
        let result = run(code);
        assert!(result.contains(message), "{code}: {result}");
    }
    for code in [
        "return select(2, load(string.char(27) .. 'Lua'))",
        "return select(2, load(string.char(27) .. 'Lua', 'x', 'b'))",
    ] {
        assert_eq!(
            run(code),
            "attempt to load a binary chunk (mode is 't')",
            "{code}"
        );
    }
}

#[test]
fn require_loads_modules_through_the_host() {
    assert_eq!(
        run("package.path = '/lib/?.lua'\n\
             local greet = require('greet')\n\
             assert(require('greet') == greet)\n\
             return greet.hello('world') .. ' ' .. tostring(package.loaded.greet == greet)"),
        "hello world true"
    );
    let missing = run("package.path = '/lib/?.lua;/secret?.lua' return require('nothing')");
    assert!(missing.contains("module 'nothing' not found:"), "{missing}");
    assert!(
        missing.contains("no field package.preload['nothing']"),
        "{missing}"
    );
    assert!(missing.contains("no file '/lib/nothing.lua'"), "{missing}");
    // `/secret.txt` exists, but the policy hides it from the search.
    let hidden = run("package.path = '/?.txt' return require('secret')");
    assert!(hidden.contains("no file '/secret.txt'"), "{hidden}");
    let broken = run("package.path = '/lib/?.lua' return require('broken')");
    assert!(broken.contains("error loading module 'broken'"), "{broken}");
    assert_eq!(
        run("package.preload.x = function(name) return {name = name} end return require('x').name"),
        "x"
    );
    assert_eq!(
        run("return package.searchpath('a.b', '/lib/?.lua;/srv/in/?.txt')"),
        "nil"
    );
    assert_eq!(
        run("return package.searchpath('a', '/srv/in/?.txt')"),
        "/srv/in/a.txt"
    );
}

#[test]
fn each_sandbox_function_takes_text_longer_than_the_pattern_limit() {
    let result = run(r#"
        local long = ('x'):rep(70000)
        local results = {}
        local f = assert(io.open('/srv/out/big.lua', 'w'))
        f:write('#!' .. long .. '\nreturn 7')
        f:close()
        results[#results + 1] = tostring(loadfile('/srv/out/big.lua')())
        package.path = '/srv/out/?.lua'
        results[#results + 1] = tostring(require('big'))
        local ok, message = pcall(os.date, '%Q' .. long)
        results[#results + 1] = ok and 'dated'
          or (message:find("invalid conversion specifier '%Q" .. long .. "'", 1, true)
            and 'refused' or message:sub(1, 200))
        local g = io.open('/srv/in/a.txt', 'r' .. ('b'):rep(70000))
        results[#results + 1] = g and g:read('*' .. ('l'):rep(70000)) or 'not opened'
        local found, tried = package.searchpath(('m.'):rep(40000) .. 'x', '/srv/out/?.lua')
        results[#results + 1] = found == nil
          and tried:find("no file '/srv/out/" .. ('m/'):rep(40000) .. "x.lua'", 1, true)
          and 'searched' or tostring(found)
        results[#results + 1] =
          package.searchpath('big', ('/nowhere/?.lua;'):rep(5000) .. '/srv/out/?.lua')
        return table.concat(results, ' ')
        "#);
    assert_eq!(result, "7 7 refused line one searched /srv/out/big.lua");
}

fn text_archive(mib: usize) -> Vec<u8> {
    let mut text = Vec::with_capacity((mib + 1) << 20);
    let mut line = 0u64;
    while text.len() < mib << 20 {
        line += 1;
        text.extend_from_slice(format!("line {line}\n").as_bytes());
    }
    let mut writer = weavon_archive::zip::ArchiveWriter::with_input_limit(u64::MAX);
    writer
        .write_smallest_with_time("text.txt", &text, Some(0))
        .unwrap();
    writer.finish().unwrap()
}

fn big_archive() -> Vec<u8> {
    static ARCHIVE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    ARCHIVE.get_or_init(|| text_archive(40)).clone()
}

const READ_BIG_ARCHIVE: &str = "local f = io.open('/srv/in/big.zip', 'rb') \
    local bytes = f:read('a') f:close() f = nil collectgarbage() collectgarbage()";

#[test]
fn zip_work_counts_against_the_instruction_limit() {
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(256 << 20),
    };
    let mut missed = Vec::new();
    for (name, work) in [
        (
            "read",
            say!("{} pandoc.zip.Archive(bytes)", READ_BIG_ARCHIVE),
        ),
        (
            "write",
            "local lines = {} for n = 1, 100000 do lines[n] = 'line ' .. n end \
             local text = table.concat(lines, '\\n'):rep(15) \
             pandoc.zip.Archive({pandoc.zip.Entry('a.txt', text, 0)}):bytestring()"
                .to_string(),
        ),
    ] {
        let result = sandboxed_with(
            &say!("{} return 'done'", work),
            &mut sandbox_context_with(vec![("/srv/in/big.zip", big_archive())]),
            limits,
        );
        let text = format!("{result:?}");
        if !text.contains(crate::INSTRUCTION_LIMIT_MESSAGE) {
            missed.push(say!("{}: {}", name, text));
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

fn noise() -> Vec<u8> {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut bytes = Vec::with_capacity(8 << 20);
    while bytes.len() < 8 << 20 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes
}

#[test]
fn zip_work_counts_its_buffers_against_the_memory_limit() {
    let limits = RuntimeLimits {
        max_instructions: None,
        max_memory: Some(64 << 20),
    };
    let mut missed = Vec::new();
    for (name, file, work) in [
        (
            "read",
            "big.zip",
            "local archive = pandoc.zip.Archive(bytes)",
        ),
        (
            "write",
            "noise.bin",
            "local entries = {} \
             for i = 1, 4 do entries[i] = pandoc.zip.Entry('e' .. i, bytes, 0) end \
             local archive = pandoc.zip.Archive(entries):bytestring()",
        ),
    ] {
        let result = sandboxed_with(
            &say!(
                "local f = io.open('/srv/in/{}', 'rb') local bytes = f:read('a') \
                 f:close() f = nil collectgarbage() collectgarbage() \
                 local ok, message = pcall(function() {} end) \
                 return ok and 'done' or message",
                file,
                work
            ),
            &mut sandbox_context_with(vec![
                ("/srv/in/big.zip", big_archive()),
                ("/srv/in/noise.bin", noise()),
            ]),
            limits,
        );
        if result.as_deref().ok() != Some("not enough memory") {
            missed.push(format!("{name}: {result:?}"));
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn a_zip_read_collects_garbage_before_it_refuses() {
    let limits = RuntimeLimits {
        max_instructions: None,
        max_memory: Some(64 << 20),
    };
    let result = sandboxed_with(
        "local f = io.open('/srv/in/text.zip', 'rb') local bytes = f:read('a') f:close() \
         do local garbage = {} for i = 1, 36 do garbage[i] = ('x'):rep((1 << 20) + i) end end \
         local archive = pandoc.zip.Archive(bytes) return 'done'",
        &mut sandbox_context_with(vec![("/srv/in/text.zip", text_archive(16))]),
        limits,
    );
    assert_eq!(result.as_deref(), Ok("done"));
}

#[test]
fn the_limits_stop_an_endless_loop_and_a_memory_bomb() {
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(16 << 20),
    };
    let error = sandboxed_with("while true do end", &mut sandbox_context(), limits)
        .unwrap_err()
        .to_string();
    assert!(error.contains(crate::INSTRUCTION_LIMIT_MESSAGE), "{error}");
    let error = sandboxed_with(
        "local t = {} for i = 1, 1e9 do t[i] = ('x'):rep(4096) .. i end",
        &mut sandbox_context(),
        RuntimeLimits {
            max_instructions: None,
            max_memory: Some(16 << 20),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("not enough memory"), "{error}");
    // A file that grows in the state also counts.
    let error = sandboxed_with(
        "local f = io.open('/srv/out/big.txt', 'w') for i = 1, 1e9 do f:write(('y'):rep(65536)) end",
        &mut sandbox_context(),
        RuntimeLimits {
            max_instructions: None,
            max_memory: Some(16 << 20),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("not enough memory"), "{error}");
}

#[test]
fn mediabag_fetch_goes_through_the_policy_of_the_host() {
    assert_eq!(
        run(
            "local mime, body = pandoc.mediabag.fetch('https://allowed.example/a.png') \
             return mime .. ' ' .. body"
        ),
        "image/png https://allowed.example/a.png"
    );
    let denied = run("return pandoc.mediabag.fetch('http://169.254.169.254/latest/meta-data')");
    assert!(
        denied.contains("the capability policy does not permit this fetch"),
        "{denied}"
    );
}

#[test]
fn the_libraries_need_a_conversion() {
    let runtime = crate::LuaRuntime::new(Mode::Sandboxed).unwrap();
    let error = runtime
        .run("@x.lua", b"io.open('/etc/passwd')")
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("no file system outside a conversion"),
        "{error}"
    );
    assert_eq!(
        RuntimeLimits::for_mode(Mode::Sandboxed),
        RuntimeLimits::for_mode(Mode::Restricted)
    );
}

#[test]
fn a_script_cannot_change_the_state_of_a_file() {
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(128 << 20),
    };
    let mut context = sandbox_context();
    let result = sandboxed_with(
        "io.stdout.std = 'nonexistent_op' \
         local ok = pcall(io.stdout.write, io.stdout, 'x') \
         local f = io.open('/srv/out/kept.txt', 'w') \
         f.path, f.data, f.pos, f.length = '/srv/out/other.txt', 'stolen', 99, 99 \
         f.writable, f.closed = false, true \
         f:write('kept') f:close() \
         local tail = {} for i = 1, 99999 do tail[i] = '' end tail[100000] = 1 \
         for _ = 1, 100 do \
           local g = io.open('/srv/out/x.txt', 'w') g.dirty = true g.tail = tail \
         end \
         collectgarbage() \
         local h = io.open('/srv/out/h.txt', 'w') \
         local same = h:write('h') == h and h:flush() == h and io.output(h) == h \
           and io.output() == h and io.write('') == h \
         return tostring(ok) .. ' ' .. io.type(f) .. ' ' .. tostring(same)",
        &mut context,
        limits,
    );
    assert_eq!(
        result.as_deref().ok(),
        Some("true closed file true"),
        "{result:?}"
    );
    assert_eq!(
        context.host().read_file("/srv/out/kept.txt").unwrap(),
        b"kept".to_vec()
    );
    assert!(!context.host().file_exists("/srv/out/other.txt"));
}

#[test]
fn each_write_to_the_host_counts_against_the_instruction_limit() {
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(128 << 20),
    };
    for write in [
        "local f = io.open('/srv/out/x.txt', 'w') f:write(text) f:close()",
        "io.write(text)",
        "print(text)",
    ] {
        let error = sandboxed_with(
            &say!(
                "local text = ('x'):rep(1 << 22) \
                 for _ = 1, 200 do {} end \
                 return 'written'",
                write
            ),
            &mut sandbox_context(),
            limits,
        );
        let text = format!("{error:?}");
        assert!(
            text.contains(crate::INSTRUCTION_LIMIT_MESSAGE),
            "{write}: {text}"
        );
    }
}

#[test]
fn a_call_with_many_values_stays_below_the_instruction_limit() {
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(128 << 20),
    };
    for call in [
        "print(table.unpack(numbers))",
        "warn(table.unpack(words))",
        "local f = io.open('/srv/out/x.txt', 'w') f:write(table.unpack(words)) f:close()",
        "local f = io.open('/srv/out/y.txt', 'w') f:write(('l\\n'):rep(N)) f:close() \
         f = io.open('/srv/out/y.txt') f:read(table.unpack(formats)) f:close()",
    ] {
        let result = sandboxed_with(
            &format!(
                "N = 5000 \
                 numbers, words, formats = {{}}, {{}}, {{}} \
                 for i = 1, N do numbers[i], words[i], formats[i] = i, 'w', 'l' end \
                 {call} \
                 return 'done'"
            ),
            &mut sandbox_context(),
            limits,
        );
        assert_eq!(result.as_deref().ok(), Some("done"), "{call}: {result:?}");
    }
}

#[test]
fn a_sandboxed_date_gives_the_results_of_the_c_library() {
    assert_eq!(
        run("return os.date('!a\\255%Yb', 0) == 'a\\2551970b'"),
        "true"
    );
    assert_eq!(run("return os.date('!*tx', 0)"), "*tx");
    assert_eq!(run("return os.date('!*t\\0x', 0).year"), "1970");
    let error = run(
        "local ok, err = pcall(function() local d = os.date('!x%Qabc\\0y', 0) return d end) \
         return type(err) .. ' ' .. err",
    );
    assert!(error.starts_with("string "), "{error}");
    assert!(
        error.ends_with(": bad argument #1 to 'date' (invalid conversion specifier '%Qabc')"),
        "{error}"
    );
}

#[test]
fn a_sandboxed_date_counts_against_the_instruction_limit() {
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(64 << 20),
    };
    let error = sandboxed_with(
        "os.date(('x'):rep(6 << 20)) return 'dated'",
        &mut sandbox_context(),
        limits,
    );
    let text = format!("{error:?}");
    assert!(text.contains(crate::INSTRUCTION_LIMIT_MESSAGE), "{text}");
}

#[test]
fn a_sandboxed_date_counts_against_the_memory_limit() {
    let limits = RuntimeLimits {
        max_instructions: None,
        max_memory: Some(64 << 20),
    };
    let result = sandboxed_with(
        "local ok, err = pcall(os.date, ('%c'):rep(2 << 20)) \
         return ok and 'dated' or type(err) .. ' ' .. err",
        &mut sandbox_context(),
        limits,
    );
    assert_eq!(result.unwrap(), "string not enough memory");
}

#[test]
fn each_warning_and_log_message_counts_against_the_memory_limit() {
    let limits = RuntimeLimits {
        max_instructions: None,
        max_memory: Some(64 << 20),
    };
    let mut missed = Vec::new();
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        for function in ["warn", "pandoc.log.info", "pandoc.log.warn"] {
            for warnings in [
                say!(
                    "local s = ('x'):rep(1 << 20) for _ = 1, 200 do {}(s) end",
                    function
                ),
                say!("for _ = 1, 400000 do {}('x') end", function),
                say!(
                    "local f = load(\"{}('x')\", '=' .. ('n'):rep(1 << 16)) \
                     for _ = 1, 2000 do f() end",
                    function
                ),
            ] {
                let result = filtered_with(
                    mode,
                    &say!("{} return 'warned'", warnings),
                    &mut sandbox_context(),
                    limits,
                );
                let text = format!("{result:?}");
                if !text.contains("not enough memory") {
                    missed.push(format!("{mode:?} {warnings}: {text}"));
                }
            }
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn each_log_message_counts_against_the_instruction_limit() {
    let limits = RuntimeLimits {
        max_instructions: Some(1_000_000),
        max_memory: None,
    };
    let mut missed = Vec::new();
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        for function in ["warn", "pandoc.log.info", "pandoc.log.warn"] {
            let result = filtered_with(
                mode,
                &say!(
                    "local s = ('x'):rep(1 << 20) for _ = 1, 200 do {}(s) end \
                     return 'logged'",
                    function
                ),
                &mut sandbox_context(),
                limits,
            );
            let text = format!("{result:?}");
            if !text.contains(crate::INSTRUCTION_LIMIT_MESSAGE) {
                missed.push(format!("{mode:?} {function}: {text}"));
            }
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn the_instruction_limit_stops_the_loop_of_each_list_function() {
    let limits = RuntimeLimits {
        max_instructions: Some(1_000_000),
        max_memory: Some(64 << 20),
    };
    let mut missed = Vec::new();
    for call in [
        "find(list, 1)",
        "includes(list, 1)",
        "clone(list)",
        "extend({}, list)",
        "__concat({}, list)",
        "__eq(list, list)",
        "map(list, none)",
        "filter(list, none)",
        "find_if(list, none)",
    ] {
        let result = filtered_with(
            Mode::Sandboxed,
            &format!(
                "local none = function() end \
                 local list = setmetatable({{}}, {{ __len = function() return 1 << 40 end }}) \
                 pandoc.List.{call} return 'ended'"
            ),
            &mut sandbox_context(),
            limits,
        );
        let text = format!("{result:?}");
        if !text.contains(crate::INSTRUCTION_LIMIT_MESSAGE) {
            missed.push(say!("{}: {}", call, text));
        }
    }
    assert!(missed.is_empty(), "{}", missed.join("\n"));
}

#[test]
fn a_template_reads_its_partials_through_the_policy() {
    let compile = |path: &str| {
        run(&format!(
            "local ok, t = pcall(pandoc.template.compile, '${{a()}}', '{path}/main.txt') \
             return tostring(ok) .. ' ' .. (ok and pandoc.template.apply(t, {{}}):render() or tostring(t))"
        ))
    };
    assert_eq!(compile("/srv/in"), "true line one\nline two\n42 3.5");
    let secret = compile("");
    assert!(
        secret.starts_with("false ") && !secret.contains("top secret"),
        "{secret}"
    );
}

#[test]
fn a_script_cannot_register_a_finalizer() {
    // Lua runs no hook in a `__gc` function, so an endless finalizer would
    // hang the conversion at the next collection or at the end.
    for body in [
        "setmetatable({}, { __gc = function() while true do end end }) collectgarbage()",
        "setmetatable({}, { __gc = false }) collectgarbage()",
        // A script can add `__gc` to a metatable of the prelude, and the
        // prelude or Rust then sets that metatable on a new list.
        "pandoc.List.__gc = function() while true do end end \
         local list = pandoc.List({1}) collectgarbage()",
        "local doc = pandoc.Pandoc({pandoc.Para('a')}) \
         getmetatable(doc.blocks).__gc = function() while true do end end \
         local blocks = pandoc.Pandoc({pandoc.Para('b')}).blocks collectgarbage()",
    ] {
        let error = sandboxed(body, &mut sandbox_context())
            .unwrap_err()
            .to_string();
        assert!(error.contains(crate::FINALIZER_MESSAGE), "{body}: {error}");
    }
    // A metatable without `__gc` still works.
    assert_eq!(
        run("local t = setmetatable({}, { __index = { a = 7 } }) return t.a"),
        "7"
    );
}

#[test]
fn a_script_cannot_change_the_metatable_of_a_file() {
    assert_eq!(
        run("local f = io.open('/srv/in/a.txt') \
             local mt = getmetatable(f) \
             return tostring(mt) .. ' ' .. io.type(f) .. ' ' .. f:read('l')"),
        "weavon.vfs.file file line one"
    );
    let error = run("local f = io.open('/srv/in/a.txt') return setmetatable(f, nil)");
    assert!(
        error.contains("cannot change a protected metatable"),
        "{error}"
    );
}

#[test]
fn a_list_does_not_replace_a_protected_metatable() {
    for (table, state) in [
        ("io.stdout", "io.type(t)"),
        (
            "io.open('/srv/in/a.txt')",
            "io.type(t) .. ' ' .. t:read('l')",
        ),
        (
            "setmetatable({}, { __metatable = 'locked' })",
            "getmetatable(t)",
        ),
        (
            "setmetatable({}, { __metatable = false })",
            "tostring(getmetatable(t))",
        ),
    ] {
        let before = run(&say!("local t = {} return {}", table, state));
        for call in [
            "pandoc.List(t)",
            "pandoc.List.new(nil, t)",
            "pandoc.List.new({}, t)",
        ] {
            assert_eq!(
                run(&say!(
                    "local t = {} \
                     local ok, message = pcall(function() return {} end) \
                     return tostring(ok) .. ' ' .. tostring(message) .. ' ' .. {}",
                    table,
                    call,
                    state
                )),
                say!(
                    "false sandbox.lua:2: cannot change a protected metatable {}",
                    before
                ),
                "{call} of {table}"
            );
        }
    }
    let error = filtered_with(
        Mode::Restricted,
        "return pandoc.List(setmetatable({}, { __metatable = 'locked' }))",
        &mut sandbox_context(),
        RuntimeLimits::for_mode(Mode::Restricted),
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("cannot change a protected metatable"),
        "{error}"
    );
    assert_eq!(
        run("local t = setmetatable({ 1 }, {}) \
             return tostring(rawequal(pandoc.List(t), t)) .. ' ' .. tostring(t)"),
        "true List {1}"
    );
}

#[test]
fn an_argument_error_from_a_protected_call_names_the_list_function() {
    for mode in [Mode::Restricted, Mode::Sandboxed] {
        for (call, message) in [
            (
                "pandoc.List.includes, 123, 1",
                "bad argument #1 to 'pandoc.List.find' (table expected, got number)",
            ),
            (
                "pandoc.List.map, {}, 1",
                "bad argument #2 to 'pandoc.List.map' (function expected, got number)",
            ),
        ] {
            assert_eq!(
                filtered_with(
                    mode,
                    &say!("return select(2, pcall({}))", call),
                    &mut sandbox_context(),
                    RuntimeLimits::for_mode(mode),
                )
                .unwrap(),
                message,
                "{mode:?}"
            );
        }
    }
}

#[test]
fn the_finalizer_of_a_file_writes_the_bytes_of_the_file() {
    let mut context = sandbox_context();
    let result = sandboxed_with(
        "local f = io.open('/srv/out/n.txt', 'w') f:write('x') \
         f.tail = setmetatable({}, { __index = function() while true do end end }) \
         f = nil collectgarbage() collectgarbage() return 'done'",
        &mut context,
        RuntimeLimits {
            max_instructions: Some(5_000_000),
            max_memory: Some(16 << 20),
        },
    );
    assert_eq!(result.as_deref().ok(), Some("done"), "{result:?}");
    assert_eq!(
        context.host().read_file("/srv/out/n.txt").unwrap(),
        b"x".to_vec()
    );
    let mut context = sandbox_context();
    sandboxed(
        "local f = io.open('/srv/out/gc.txt', 'w') f:write('a', 'b') f = nil \
         collectgarbage() collectgarbage() return 1",
        &mut context,
    )
    .unwrap();
    assert_eq!(
        context.host().read_file("/srv/out/gc.txt").unwrap(),
        b"ab".to_vec()
    );
}

#[test]
fn a_read_stops_at_the_read_limit_of_the_sandbox() {
    let body = "local f, message, code = io.open('/srv/out/big.bin') \
                if f then return #f:read('a') end return message .. ' ' .. code";
    // Half the memory limit of the state: 8 MiB.
    let mut context = sandbox_context();
    let limits = RuntimeLimits {
        max_instructions: Some(5_000_000),
        max_memory: Some(16 << 20),
    };
    let big = vec![b'z'; (8 << 20) + 1];
    context.host().write_file("/srv/out/big.bin", &big).unwrap();
    assert_eq!(
        sandboxed_with(body, &mut context, limits).unwrap(),
        "/srv/out/big.bin: File too large 27"
    );
    // The input limit of the conversion.
    context.limits.max_input_size = 1000;
    context
        .host()
        .write_file("/srv/out/big.bin", &[b'z'; 1001])
        .unwrap();
    assert_eq!(
        sandboxed(body, &mut context).unwrap(),
        "/srv/out/big.bin: File too large 27"
    );
    context
        .host()
        .write_file("/srv/out/big.bin", &[b'z'; 1000])
        .unwrap();
    assert_eq!(sandboxed(body, &mut context).unwrap(), "1000");
    assert_eq!(crate::vfs::MAX_READ_BYTES, 32 << 20);
}

#[cfg(unix)]
#[test]
fn a_read_of_a_fifo_fails_before_the_open() {
    use std::sync::mpsc;
    use std::time::Duration;

    // Some file systems, for example exFAT, have no FIFO.
    let name = format!("weavon-lua-fifo-{}", std::process::id());
    let Some((directory, fifo)) = [std::env::temp_dir(), std::path::PathBuf::from("/tmp")]
        .into_iter()
        .find_map(|parent| {
            let directory = parent.join(&name);
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).ok()?;
            let fifo = directory.join("pipe");
            let made = std::process::Command::new("mkfifo")
                .arg(&fifo)
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if made {
                Some((directory, fifo))
            } else {
                let _ = std::fs::remove_dir_all(&directory);
                None
            }
        })
    else {
        return;
    };
    let path = fifo.to_string_lossy().into_owned();
    let (sender, receiver) = mpsc::channel();
    let body = say!(
        "local f, message, code = io.open('{}') return tostring(f) .. ' ' .. tostring(code)",
        path
    );
    std::thread::spawn(move || {
        let mut context = Context::new(Box::new(weavon_core::NativeHost));
        let _ = sender.send(sandboxed(&body, &mut context));
    });
    let result = receiver.recv_timeout(Duration::from_secs(20));
    if result.is_err() {
        // Free the blocked open before the test fails.
        let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
    }
    let _ = std::fs::remove_dir_all(&directory);
    assert_eq!(result.unwrap().unwrap(), "nil 22");
}

#[test]
fn sandboxed_environment_hides_curdir_and_script_host_paths() {
    let env = crate::FilterEnvironment::sandboxed("html");
    assert!(
        env.writer_options.variables.get("curdir").is_none(),
        "FilterEnvironment::sandboxed must not expose host curdir: {:?}",
        env.writer_options.variables.get("curdir")
    );
    let filter = LuaFilter {
        path: "/secret/host/dir/myfilter.lua",
        source: br#"
function Pandoc(doc)
  assert(PANDOC_WRITER_OPTIONS.variables.curdir == nil, "curdir leaked: " .. tostring(PANDOC_WRITER_OPTIONS.variables.curdir))
  assert(PANDOC_SCRIPT_FILE == "myfilter.lua", "script path leaked: " .. tostring(PANDOC_SCRIPT_FILE))
  local ok, err = pcall(function() error("boom") end)
  assert(not ok)
  local msg = tostring(err)
  assert(msg:find("myfilter.lua:", 1, true), "expected basename in error: " .. msg)
  assert(not msg:find("/secret/host/dir", 1, true), "host directory leaked in error: " .. msg)
  return pandoc.Pandoc({pandoc.Para({pandoc.Str("CLEAN")})})
end
"#,
    };
    let mut doc = Pandoc::default();
    let mut ctx = Context::pure();
    apply_filter(&mut doc, &filter, &env, &mut ctx).unwrap();
    assert_eq!(doc.blocks.len(), 1);
}
