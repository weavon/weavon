use weavon_ast::{Block, Inline, MetaValue, Pandoc};
use weavon_core::Context;

use super::environment;
use crate::{LuaFilter, Mode, apply_filter};

const SYSTEM_ACCESS: [&str; 17] = [
    "command",
    "copy",
    "cputime",
    "environment",
    "get_working_directory",
    "list_directory",
    "make_directory",
    "read_file",
    "remove",
    "remove_directory",
    "rename",
    "times",
    "with_environment",
    "with_temporary_directory",
    "with_working_directory",
    "write_file",
    "xdg",
];

/// Runs a filter whose `Pandoc` function stores the text of `code` in the
/// metadata field `r`, and returns that text.
fn system_probe(mode: Mode, code: &str, context: &mut Context) -> String {
    let source = say!(
        "function Pandoc(d) d.meta.r = pandoc.MetaString(tostring(({}))) return d end",
        code
    );
    let filter = LuaFilter {
        path: "system.lua",
        source: source.as_bytes(),
    };
    let mut environment = environment();
    environment.mode = mode;
    let mut doc = Pandoc::default();
    apply_filter(&mut doc, &filter, &environment, context).unwrap();
    match doc.meta.0.get("r") {
        Some(MetaValue::MetaString(text)) => text.to_string(),
        other => panic!("no result: {other:?}"),
    }
}

#[test]
fn restricted_mode_has_no_system_function_with_access() {
    for name in SYSTEM_ACCESS {
        let code = format!("type(pandoc.system.{name})");
        assert_eq!(
            system_probe(Mode::Restricted, &code, &mut Context::pure()),
            "nil",
            "{name}"
        );
        assert_eq!(
            system_probe(Mode::Full, &code, &mut Context::pure()),
            "function",
            "{name}"
        );
    }
    assert_eq!(
        system_probe(
            Mode::Restricted,
            "type(pandoc.system.os) .. type(pandoc.system.arch)",
            &mut Context::pure()
        ),
        "stringstring"
    );
}

/// Row I-CONTRACTS-03 check for full mode, where system functions use a native
/// host of their own even when the conversion has a restricted host like
/// `--sandbox`.
#[test]
fn full_mode_system_functions_do_not_use_the_host_of_the_conversion() {
    let folder = scratch_folder("own-host");
    let file = folder.join("in.txt");
    std::fs::write(&file, "on disk").unwrap();
    let mut host = weavon_core::PureHost::default();
    host.files.insert(
        file.display().to_string().into(),
        b"in the context".to_vec(),
    );
    let mut context = Context::new(Box::new(host));
    let code = format!("pandoc.system.read_file({:?})", file.display().to_string());
    assert_eq!(system_probe(Mode::Full, &code, &mut context), "on disk");
    let code = format!(
        "pandoc.path.exists({:?}, 'file')",
        file.display().to_string()
    );
    assert_eq!(system_probe(Mode::Full, &code, &mut context), "true");
}

#[test]
fn the_system_names_are_the_names_of_ghc() {
    let os = system_probe(Mode::Restricted, "pandoc.system.os", &mut Context::pure());
    let arch = system_probe(Mode::Restricted, "pandoc.system.arch", &mut Context::pure());
    if cfg!(target_os = "macos") {
        assert_eq!(os, "darwin");
    }
    if cfg!(target_arch = "aarch64") {
        assert_eq!(arch, "aarch64");
    }
}

/// The smallest of 5 CPU times of `operation` in a Lua script, for an input
/// of `size` items. `setup` makes the input `x` from `n`.
fn lua_seconds(setup: &str, operation: &str, size: usize) -> f64 {
    let code = say!(
        "(function() local n = {} {} local best = math.huge \
         for _ = 1, 5 do local c = os.clock() {} best = math.min(best, os.clock() - c) end \
         return best end)()",
        size,
        setup,
        operation
    );
    system_probe(Mode::Full, &code, &mut Context::pure())
        .parse()
        .unwrap()
}

/// The steps of `operation` (module `steps`) for an input of `size` items.
fn lua_steps(setup: &str, operation: &str, size: usize) -> u64 {
    let code = say!(
        "(function() local n = {} {} {} return 0 end)()",
        size,
        setup,
        operation
    );
    crate::steps::take();
    system_probe(Mode::Full, &code, &mut Context::pure());
    crate::steps::take()
}

/// Uses a step count in place of wall-clock time so a loaded machine cannot
/// fail the test. A linear algorithm needs at most twice the size factor in
/// steps; a quadratic one needs its square.
#[test]
fn path_and_table_functions_need_linear_steps() {
    let cases = [
        (
            "join",
            "local x = {} for i = 1, n do x[i] = 'a' end",
            "pandoc.path.join(x)",
            5_000,
            8,
        ),
        (
            "make_relative",
            "local x = string.rep('a/', n)",
            "pandoc.path.make_relative(x .. 'b', x)",
            5_000,
            8,
        ),
        (
            "normalize of a wide table",
            "local P = pandoc local specs, cells = {}, {} \
             for i = 1, n do specs[i] = {P.AlignDefault, 0} cells[i] = P.Cell{} end \
             local x = P.Pandoc{P.Table(P.Caption(), specs, P.TableHead{P.Row(cells)}, {}, P.TableFoot())}",
            "x:normalize()",
            500,
            4,
        ),
    ];
    for (name, setup, operation, size, factor) in cases {
        let small = lua_steps(setup, operation, size);
        let large = lua_steps(setup, operation, factor * size);
        assert!(small > 0, "{name}: no steps counted");
        assert!(
            large <= 2 * factor as u64 * small,
            "{name}: {small} steps for {size} items, {large} steps for {factor} times as many"
        );
    }
}

/// The wall-time form of `path_and_table_functions_need_linear_steps`:
/// 4 times the input needs less than 10 times the time, 8 times the input
/// less than 20 times. It fails on a loaded machine, so the gate does not
/// run it.
#[test]
#[ignore = "a time measurement; the gate runs the step count"]
fn path_and_table_functions_need_linear_time() {
    let cases = [
        (
            "join",
            "local x = {} for i = 1, n do x[i] = 'a' end",
            "pandoc.path.join(x)",
            50_000,
            8,
        ),
        (
            "make_relative",
            "local x = string.rep('a/', n)",
            "pandoc.path.make_relative(x .. 'b', x)",
            50_000,
            8,
        ),
        (
            "normalize of a wide table",
            "local P = pandoc local specs, cells = {}, {} \
             for i = 1, n do specs[i] = {P.AlignDefault, 0} cells[i] = P.Cell{} end \
             local x = P.Pandoc{P.Table(P.Caption(), specs, P.TableHead{P.Row(cells)}, {}, P.TableFoot())}",
            "x:normalize()",
            2_000,
            4,
        ),
    ];
    let mut failures = Vec::new();
    for (name, setup, operation, size, factor) in cases {
        let small = lua_seconds(setup, operation, size);
        let large = lua_seconds(setup, operation, factor * size);
        let bound = if factor == 4 { 10.0 } else { 20.0 };
        if large >= bound * small.max(0.001) {
            failures.push(say!(
                "{}: {} s for {} items, {} s for {} times as many",
                name,
                small,
                size,
                large,
                factor
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The name of a file chunk in a Lua message (`luaO_chunkid` with
/// `LUA_IDSIZE` 60): a long path keeps its last 56 characters after `...`.
fn short_source(path: &str) -> String {
    match path.len().checked_sub(56) {
        Some(start) if path.len() > 59 => format!("...{}", &path[start..]),
        _ => path.to_string(),
    }
}

fn scratch_folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join("lua-s5").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// GHC writes `Is` for a write and `is` for a read when opening a directory.
#[test]
fn a_directory_gives_the_error_texts_of_ghc() {
    let folder = scratch_folder("directory-errors");
    let path = folder.display().to_string();
    for (call, text) in [
        (
            "write_file, PATH, 'x'",
            "inappropriate type (Is a directory)",
        ),
        ("read_file, PATH", "inappropriate type (is a directory)"),
    ] {
        let code = say!(
            "select(2, pcall(pandoc.system.{}))",
            call.replace("PATH", &format!("{path:?}"))
        );
        let got = system_probe(Mode::Full, &code, &mut Context::native());
        #[cfg(unix)]
        assert_eq!(got, say!("{}: withBinaryFile: {}", path, text));
        #[cfg(not(unix))]
        assert!(
            got.starts_with(&say!("{}: withBinaryFile: ", path)),
            "expected a directory open error like `{text}` for {call}, got {got}"
        );
    }
}

/// Restricted mode refuses each function with file, directory, environment or
/// process access.
#[test]
fn restricted_mode_refuses_each_system_function() {
    for name in SYSTEM_ACCESS {
        let code = format!("select(2, pcall(pandoc.system.{name}, '.', {{}}, function() end))");
        assert_eq!(
            system_probe(Mode::Restricted, &code, &mut Context::native()),
            "attempt to call a nil value",
            "{name}"
        );
    }
    for name in ["pandoc.pipe", "pandoc.path.exists"] {
        let code = format!("select(2, pcall({name}, 'true', {{}}, ''))");
        assert_eq!(
            system_probe(Mode::Restricted, &code, &mut Context::native()),
            say!("{} needs the system functions of full mode", name),
        );
    }
    assert_eq!(
        system_probe(Mode::Restricted, "type(os)", &mut Context::native()),
        "nil"
    );
}

/// Verifies `--lua-filter` execution against expected outputs from
/// `pandoc -f json -t json --lua-filter FILE ... d.json`.
#[test]
fn filter_files_give_the_results_and_errors_of_pandoc() {
    let folder = scratch_folder("entrance");
    let write = |name: &str, text: &str| {
        let path = folder.join(name);
        std::fs::write(&path, text).unwrap();
        path.display().to_string()
    };
    let a = write(
        "a.lua",
        "function Str(s) return pandoc.Str(s.text .. '1') end\n",
    );
    let b = write(
        "b.lua",
        "function Str(s) return pandoc.Str(s.text .. '2') end\n",
    );
    let bad = write("bad.lua", "function Str(s\n");
    let err = write("err.lua", "function Str(s) error('boom') end\n");
    let missing = folder.join("nope.lua").display().to_string();
    let directory = folder.join("dir.lua");
    std::fs::create_dir_all(&directory).unwrap();
    let directory = directory.display().to_string();
    let run = |paths: &[&str]| {
        let mut doc = Pandoc {
            blocks: vec![Block::Para(vec![Inline::Str("x".into())])],
            ..Pandoc::default()
        };
        let result =
            crate::apply_filter_files(&mut doc, paths, &environment(), &mut Context::pure());
        result
            .map(|()| doc)
            .map_err(|error| (error.exit_code(), error.to_string()))
    };
    let doc = run(&[&a, &b]).unwrap();
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("x12".into())])]
    );
    #[cfg(unix)]
    {
        let failures = [
            (
                vec![missing.as_str()],
                say!(
                    "Error running filter '{}':\ncannot open {}: No such file or directory",
                    missing,
                    missing
                ),
            ),
            (
                vec![directory.as_str()],
                say!(
                    "Error running filter '{}':\ncannot read {}: Is a directory",
                    directory,
                    directory
                ),
            ),
            (
                vec![bad.as_str()],
                say!(
                    "Error running filter '{}':\n{}:2: ')' expected near <eof>",
                    bad,
                    short_source(&bad)
                ),
            ),
            (
                vec![a.as_str(), err.as_str()],
                format!(
                    "Error running filter '{err}':\n{short}:1: boom\nstack traceback:\n\t{short}:1: in function 'Str'",
                    short = short_source(&err)
                ),
            ),
        ];
        for (paths, text) in failures {
            assert_eq!(run(&paths).unwrap_err(), (83, text), "{paths:?}");
        }
    }
    #[cfg(not(unix))]
    {
        for path in [missing.as_str(), directory.as_str()] {
            let (code, msg) = run(&[path]).unwrap_err();
            assert_eq!(code, 83, "{path}: {msg}");
            assert!(
                msg.starts_with(&say!("Error running filter '{}':\ncannot ", path)),
                "{path}: {msg}"
            );
        }
        for (paths, text) in [
            (
                vec![bad.as_str()],
                say!(
                    "Error running filter '{}':\n{}:2: ')' expected near <eof>",
                    bad,
                    short_source(&bad)
                ),
            ),
            (
                vec![a.as_str(), err.as_str()],
                format!(
                    "Error running filter '{err}':\n{short}:1: boom\nstack traceback:\n\t{short}:1: in function 'Str'",
                    short = short_source(&err)
                ),
            ),
        ] {
            assert_eq!(run(&paths).unwrap_err(), (83, text), "{paths:?}");
        }
    }
}

#[test]
fn apply_filter_files_bounds_script_size_and_refuses_sandbox_symlinks() {
    let dir = std::env::temp_dir().join(format!(
        "weavon-lua-filter-bounds-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let big = dir.join("big.lua");
    std::fs::write(&big, format!("-- {}\nreturn {{}}\n", "x".repeat(4096))).unwrap();
    let mut doc = Pandoc::default();
    let mut ctx = Context::pure();
    ctx.limits.max_input_size = 512;
    let err =
        crate::apply_filter_files(&mut doc, &[big.to_str().unwrap()], &environment(), &mut ctx)
            .unwrap_err();
    assert_eq!(err.exit_code(), 83, "{err}");

    #[cfg(unix)]
    {
        let small = dir.join("small.lua");
        let link = dir.join("link.lua");
        std::fs::write(&small, "return {}\n").unwrap();
        std::os::unix::fs::symlink(&small, &link).unwrap();
        let mut env = environment();
        env.mode = crate::Mode::Sandboxed;
        let mut ctx = Context::pure();
        let err = crate::apply_filter_files(&mut doc, &[link.to_str().unwrap()], &env, &mut ctx)
            .unwrap_err();
        assert_eq!(err.exit_code(), 83, "{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs the ignored test `name` of this binary in a child process with the
/// extra environment variable `WEAVON_LUA_CHILD`, so that a test can set
/// environment bytes and read the standard error of the filter without a
/// change of the environment of this process.
#[cfg(unix)]
pub(super) fn run_child_test(
    name: &str,
    extra: &[(&str, &std::ffi::OsStr)],
) -> std::process::Output {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            name,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("WEAVON_LUA_CHILD", "1");
    for (variable, value) in extra {
        command.env(variable, value);
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    output
}

#[cfg(unix)]
pub(super) fn in_child() -> bool {
    std::env::var_os("WEAVON_LUA_CHILD").is_some()
}

/// Runs `source` as a filter on an empty document with a native context,
/// as `pandoc --lua-filter` does.
#[cfg(unix)]
fn run_native_filter(source: &str) {
    let filter = LuaFilter {
        path: "child.lua",
        source: source.as_bytes(),
    };
    let mut doc = Pandoc::default();
    apply_filter(&mut doc, &filter, &environment(), &mut Context::native()).unwrap();
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_reads_an_environment_that_is_not_utf8() {
    if in_child() {
        run_native_filter(
            "local e = pandoc.system.environment() \
             io.stderr:write('[', e.LUAS5_RAW, '][', tostring(os.getenv('LUAS5_RAW') == '\\255'), ']\\n')",
        );
    }
}

/// A non-UTF-8 environment variable must not panic. Matches Pandoc behavior
/// where `environment()` gives one U+FFFD for the byte FF and `os.getenv`
/// returns the raw byte.
#[cfg(unix)]
#[test]
fn an_environment_that_is_not_utf8_gives_the_text_of_pandoc() {
    use std::os::unix::ffi::OsStrExt;
    let raw = std::ffi::OsStr::from_bytes(b"\xFF");
    let output = run_child_test(
        "tests::host::child_reads_an_environment_that_is_not_utf8",
        &[("LUAS5_RAW", raw)],
    );
    let stderr = String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n");
    assert!(stderr.contains("[\u{FFFD}][true]"), "{stderr}");
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_calls_pandoc_from_a_finalizer_at_the_end_of_a_filter() {
    if in_child() {
        run_native_filter(
            "KEEP = setmetatable({}, {__gc = function() \
               io.stderr:write('gc ', pandoc.utils.stringify(pandoc.Str 'a'), '\\n') \
             end})",
        );
        eprintln!("closed");
    }
}

#[cfg(unix)]
#[test]
fn a_finalizer_at_the_end_of_a_filter_can_call_pandoc() {
    let output = run_child_test(
        "tests::host::child_calls_pandoc_from_a_finalizer_at_the_end_of_a_filter",
        &[],
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("gc a\nclosed\n"), "{stderr}");
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_calls_a_clone_of_the_state_after_the_runtime_ends() {
    if !in_child() {
        return;
    }
    for mode in [Mode::Full, Mode::Restricted, Mode::Sandboxed] {
        let runtime = crate::LuaRuntime::new(mode).unwrap();
        let lua = runtime.lua().clone();
        let text = String::from("forty-two");
        let answer = lua.create_function(move |_, ()| Ok(text.clone())).unwrap();
        let collect: mlua::Function = lua
            .load(
                r#"return function(full)
                  local ran = 0
                  if full then
                    for _ = 1, 3 do setmetatable({}, {__gc = function() ran = ran + 1 end}) end
                  end
                  collectgarbage() collectgarbage()
                  return type(collectgarbage('count')) .. ' ' .. ran
                end"#,
            )
            .eval()
            .unwrap();
        drop(runtime);
        let noise: Vec<Box<[u8; 24]>> = (0..10_000).map(|_| Box::new([0xAB; 24])).collect();
        let answer = answer.call::<String>(()).map_err(|error| error.to_string());
        drop(noise);
        let collected = collect
            .call::<String>(mode == Mode::Full)
            .map_err(|error| error.to_string());
        println!("{mode:?} {answer:?} {collected:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_clone_of_the_state_works_after_the_runtime_ends() {
    let output = run_child_test(
        "tests::host::child_calls_a_clone_of_the_state_after_the_runtime_ends",
        &[],
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "Full Ok(\"forty-two\") Ok(\"number 3\")\n",
        "Restricted Ok(\"forty-two\") Ok(\"number 0\")\n",
        "Sandboxed Ok(\"forty-two\") Ok(\"number 0\")\n",
    ] {
        assert!(stdout.contains(expected), "{stdout}");
    }
}

#[cfg(unix)]
#[test]
#[ignore = "runs only as the child of the test below, which the rust-tests check of scripts/gate.py runs"]
fn child_runs_pipe_and_warn() {
    if in_child() {
        run_native_filter(
            "pandoc.pipe('sh', {'-c', 'echo pipe-err >&2'}, '')\n\
             local _, _, e = pandoc.system.command('sh', {'-c', 'echo cmd-err >&2'})\n\
             io.stderr:write('captured ', e)\n\
             warn('@on')\nwarn('two ', 'parts')\nwarn('@off')\nwarn('quiet')\n\
             warn('@on')\nlocal held = pandoc.log.silence(function() warn('held') end)\n\
             assert(#held == 1 and #PANDOC_STATE.log == 2)\n",
        );
    }
}

/// Checks `pandoc --lua-filter` standard error behavior where `pandoc.pipe`
/// lets the child write to stderr, `command` captures it, and `warn` emits a
/// scripting warning at the caller position.
#[cfg(unix)]
#[test]
fn pipe_and_warn_write_the_standard_error_of_pandoc() {
    let output = run_child_test("tests::host::child_runs_pipe_and_warn", &[]);
    let stderr = String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n");
    let expected = "pipe-err\ncaptured cmd-err\nLua warning: two parts\n\
        [WARNING] Scripting warning at child.lua line 5 column 1: two parts\n\
        [WARNING] Scripting warning at child.lua line 7 column 1: quiet\nLua warning: held\n";
    assert!(stderr.contains(expected), "{stderr}");
    assert!(!stderr.contains("column 1: held"), "{stderr}");
}

/// Pandoc gives one U+FFFD for each byte that is not part of a valid sequence
/// (oracle matrix group `lua-text-decoding`).
#[test]
fn each_invalid_byte_gives_one_replacement_character() {
    use crate::peek::text_from_bytes;
    for (bytes, expected) in [
        (&b"\xE2\xA0"[..], "\u{FFFD}\u{FFFD}"),
        (b"\xF0\x9F\x98", "\u{FFFD}\u{FFFD}\u{FFFD}"),
        (b"a\xE2\x82b\xC3", "a\u{FFFD}\u{FFFD}b\u{FFFD}"),
        (b"\xED\xA0\x80", "\u{FFFD}\u{FFFD}\u{FFFD}"),
        (b"\xE2\x82\xAC\xE2", "\u{20AC}\u{FFFD}"),
        (b"plain", "plain"),
    ] {
        assert_eq!(text_from_bytes(bytes), expected, "{bytes:?}");
    }
}

/// Repeated `with_environment` calls with new names must grow linearly in
/// steps (4 times the calls need at most 8 times the steps). Keeping prior
/// environments after each call would produce quadratic growth.
#[test]
fn with_environment_needs_linear_steps() {
    let steps = |count: usize| {
        let code = format!(
            "(function() local S = pandoc.system for i = 1, {count} do \
             S.with_environment({{['X_GROW_' .. i] = 'x'}}, function() end) end \
             return 0 end)()"
        );
        crate::steps::take();
        system_probe(Mode::Full, &code, &mut Context::pure());
        crate::steps::take()
    };
    let small = steps(500);
    let large = steps(2000);
    assert!(small > 0, "no steps counted");
    assert!(
        large <= 8 * small,
        "500 calls {small} steps, 2000 calls {large} steps"
    );
}

/// `io.popen` and `os.execute` in `with_environment` give the environment
/// to the process. The Windows form runs the command with the environment
/// of the process and never puts a value in the command text, so quotes,
/// `&`, `|`, `%NAME%` and `=` in a value stay data. The test runs both forms
/// with `/bin/sh` and compares them.
#[cfg(unix)]
#[test]
fn with_environment_gives_the_environment_to_the_shell_process() {
    let code = r#"(function()
        local S = pandoc.system
        local value = 'a "b" & c | %PATH% $HOME = d'
        local target = os.tmpname()
        local result = S.with_environment({PATH = os.getenv('PATH'), W = value}, function()
          local reader = io.popen('printf %s "$W"')
          local out = reader:read('a')
          local closed = table.concat({tostring(reader:close())}, ',')
          local same = os.execute('test "$W" = ' .. "'" .. value .. "'")
          local failed = table.concat({tostring(os.execute('exit 3'))}, ',')
          local writer = io.popen('cat > ' .. target, 'w')
          writer:write('one ', 'two')
          local written = table.concat({tostring(writer:close())}, ',')
          return table.concat({out, closed, tostring(same), failed, written}, '|')
        end)
        local file = io.open(target, 'rb')
        local copied = file:read('a')
        file:close()
        os.remove(target)
        return result .. '|' .. copied
      end)()"#;
    let expected = r#"a "b" & c | %PATH% $HOME = d|true|true|nil|true|one two"#;
    let stock = system_probe(Mode::Full, code, &mut Context::pure());
    crate::os::EMULATED_SHELL.with(|flag| flag.set(true));
    let emulated = system_probe(Mode::Full, code, &mut Context::pure());
    crate::os::EMULATED_SHELL.with(|flag| flag.set(false));
    assert_eq!(stock, expected);
    assert_eq!(emulated, expected);
}

/// The wall-time form of `with_environment_needs_linear_steps` (order
/// 21a: the minimum of 5 runs at two sizes, a factor 10 for a size factor
/// of 4). It fails on a loaded machine, so the gate does not run it.
#[test]
#[ignore = "a time measurement; the gate runs the step count"]
fn with_environment_needs_linear_time() {
    let seconds = |count: usize| {
        let code = format!(
            "(function() local S, t = pandoc.system, os.clock() for i = 1, {count} do \
             S.with_environment({{['X_GROW_' .. i] = 'x'}}, function() end) end \
             return os.clock() - t end)()"
        );
        (0..5)
            .map(|_| {
                system_probe(Mode::Full, &code, &mut Context::pure())
                    .parse::<f64>()
                    .unwrap()
            })
            .fold(f64::INFINITY, f64::min)
    };
    let small = seconds(2000).max(1e-3);
    let large = seconds(8000);
    assert!(
        large / small < 10.0,
        "2000 calls {small} s, 8000 calls {large} s"
    );
}

/// A host that records each file access of a conversion and answers it
/// with the text `inside`.
#[derive(Default)]
struct WatchedHost {
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl weavon_core::Host for WatchedHost {
    fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
        self.calls.lock().unwrap().push(say!("read_file {}", path));
        Ok(b"inside".to_vec())
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.calls
            .lock()
            .unwrap()
            .push(say!("file_exists {}", path));
        true
    }
}

fn convert_probe(mode: Mode, code: &str) -> (Vec<String>, String) {
    let host = WatchedHost::default();
    let calls = std::sync::Arc::clone(&host.calls);
    let source = say!(
        "function Pandoc(d) d.meta.r = pandoc.MetaString(tostring(({}))) return d end",
        code
    );
    let filter = LuaFilter {
        path: "convert.lua",
        source: source.as_bytes(),
    };
    let mut environment = environment();
    environment.mode = mode;
    environment.readers = weavon::formats::reader;
    environment.writers = weavon::formats::writer;
    let mut doc = Pandoc::default();
    let mut context = Context::new(Box::new(host));
    apply_filter(&mut doc, &filter, &environment, &mut context).unwrap();
    let result = match doc.meta.0.get("r") {
        Some(MetaValue::MetaString(text)) => text.to_string(),
        other => panic!("no result: {other:?}"),
    };
    let calls = calls.lock().unwrap().clone();
    (calls, result)
}

/// ADR 11: in restricted mode `pandoc.read` and `pandoc.write` never call
/// the host of the conversion. A LaTeX `\input` reads its file in full
/// mode and gets an error in restricted mode, as each other file access
/// of a reader or writer does.
#[test]
fn restricted_mode_refuses_the_file_access_of_read_and_write() {
    let read = r"pandoc.write(pandoc.read('\\input{part}', 'latex'), 'plain')";
    let (calls, result) = convert_probe(Mode::Full, read);
    assert_eq!(calls, ["read_file part.tex"]);
    assert_eq!(result, "inside\n");
    let (calls, result) = convert_probe(Mode::Restricted, read);
    assert!(
        calls.is_empty(),
        "restricted mode called the host: {calls:?}"
    );
    assert_ne!(result, "inside\n");
    for code in [
        r"select(2, pcall(pandoc.read, '\\include{part}', 'latex'))",
        r"pandoc.write(pandoc.read('\\input{part}\n\n*a*', 'markdown'), 'latex')",
        r"pandoc.write(pandoc.Pandoc{pandoc.Para{pandoc.Image('', 'part.png')}}, 'html')",
    ] {
        let (calls, _) = convert_probe(Mode::Restricted, code);
        assert!(
            calls.is_empty(),
            "{code}: restricted mode called the host: {calls:?}"
        );
    }
}

/// The messages of a reader in restricted mode reach the log of the
/// conversion.
#[test]
fn restricted_mode_keeps_the_messages_of_read() {
    let host = WatchedHost::default();
    let source =
        br"function Pandoc(d) pandoc.read('[a][b]\n\n[b]: u\n[b]: v', 'markdown') return d end";
    let filter = LuaFilter {
        path: "convert.lua",
        source,
    };
    let mut environment = environment();
    environment.mode = Mode::Restricted;
    environment.readers = weavon::formats::reader;
    let mut doc = Pandoc::default();
    let mut context = Context::new(Box::new(host));
    apply_filter(&mut doc, &filter, &environment, &mut context).unwrap();
    let rendered: Vec<String> = context
        .log()
        .iter()
        .map(|m| m.render().to_string())
        .collect();
    assert!(
        rendered
            .iter()
            .any(|line| line.contains("Duplicate link reference")),
        "{rendered:?}"
    );
}

#[test]
fn pandoc_read_keeps_the_outer_office_shadow() {
    use std::fmt::Write;
    use std::sync::Arc;
    use weavon_core::{CompatMode, OfficeFamily, OfficeShadow, SourcePackage, WriterOptions};

    let mut context = Context::pure().with_compat(CompatMode::Native);
    context.set_preserve_office_shadow(true);
    let package = Arc::new(SourcePackage::default());
    let writer = weavon::formats::writer_with_mode("docx", CompatMode::Native).unwrap();
    let nested = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("Nested".into())])],
        ..Pandoc::default()
    };
    let bytes = writer
        .write(&nested, &WriterOptions::default(), &mut context)
        .unwrap()
        .into_bytes();
    context.set_office_shadow(Some(OfficeShadow::new(
        OfficeFamily::Docx,
        Arc::clone(&package),
    )));

    let mut source = String::from("function Pandoc(d) local nested = pandoc.read('");
    for byte in bytes {
        write!(source, "\\{byte:03}").unwrap();
    }
    source.push_str(concat!(
        "', 'docx') ",
        "assert(nested.blocks[1].content[1].text == 'Nested') ",
        "assert(not pcall(pandoc.read, 'invalid DOCX', 'docx')) ",
        "return d end",
    ));
    let mut environment = environment();
    environment.mode = Mode::Full;
    environment.readers = weavon::formats::reader;
    let filter = LuaFilter {
        path: "office-shadow.lua",
        source: source.as_bytes(),
    };
    apply_filter(&mut Pandoc::default(), &filter, &environment, &mut context).unwrap();
    assert!(context.preserve_office_shadow());
    assert!(Arc::ptr_eq(
        context.office_shadow().unwrap().package(),
        &package
    ));
}

#[test]
fn pandoc_read_isolates_outer_auto_tables_and_lua_round_trip_tracks_table_identity() {
    use weavon_core::{CompatMode, Reader, ReaderOptions, Sources};

    let prose =
        "This is a longer paragraph with many small words to wrap over multiple lines. ".repeat(3);
    let auto_md = format!("| Left | Right |\n| --- | --- |\n| X | {prose} |\n");
    let identical_md = format!(
        "| Left | Right |\n| ---- | ----- |\n| X | {prose} |\n| A | AutoRow |\n\nBetween.\n\n\
         | Left | Right |\n| -------- | ---------- |\n| X | {prose} |\n| E | ExactRow |\n"
    );

    let auto_flags = |blocks: &[Block]| -> Vec<bool> {
        let mut flags = Vec::new();
        for block in blocks {
            weavon_ast::walk::query_blocks(block, |block| {
                if let Block::Table(table) = block {
                    flags.push(table.col_specs.is_automatic());
                }
            });
        }
        flags
    };

    let parse_md = |text: &str, ctx: &mut Context| {
        let mut opts = ReaderOptions::default();
        opts.extensions = weavon::default_extensions("markdown");
        let Reader::Text(reader) =
            weavon::formats::reader_with_mode("markdown", ctx.compat_mode()).unwrap()
        else {
            panic!("markdown reader must be text")
        };
        reader.read(&Sources::from_text(text), &opts, ctx).unwrap()
    };

    let mut env = environment();
    env.mode = Mode::Full;
    env.readers = weavon::formats::reader;

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let md_doc = parse_md(&auto_md, &mut ctx);
    let json_text = weavon_ast::json::to_json(&md_doc);
    let Reader::Text(json_reader) =
        weavon::formats::reader_with_mode("json", ctx.compat_mode()).unwrap()
    else {
        panic!("json reader must be text")
    };
    let mut json_doc = json_reader
        .read(
            &Sources::from_text(&json_text),
            &ReaderOptions::default(),
            &mut ctx,
        )
        .unwrap();
    let nested_md_src = format!(
        "function Pandoc(d) local _ = pandoc.read([[{}]], 'markdown') return d end",
        auto_md.trim_end()
    );
    apply_filter(
        &mut json_doc,
        &LuaFilter {
            path: "nested-md.lua",
            source: nested_md_src.as_bytes(),
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        auto_flags(&json_doc.blocks),
        vec![false],
        "nested markdown read must not leak auto-table sizing into outer JSON document"
    );

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut doc = parse_md(&auto_md, &mut ctx);
    apply_filter(
        &mut doc,
        &LuaFilter {
            path: "nested-plain.lua",
            source: b"function Pandoc(d) local _ = pandoc.read('other', 'markdown') return d end",
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        auto_flags(&doc.blocks),
        vec![true],
        "nested plain markdown read must preserve outer auto-table sizing"
    );

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut doc = parse_md(&identical_md, &mut ctx);
    apply_filter(
        &mut doc,
        &LuaFilter {
            path: "swap.lua",
            source: b"function Pandoc(d) local x=d.blocks[1] d.blocks[1]=d.blocks[3] d.blocks[3]=x return d end",
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    let Block::Table(first) = &doc.blocks[0] else {
        panic!("expected table at 0")
    };
    let Block::Table(second) = &doc.blocks[2] else {
        panic!("expected table at 2")
    };
    assert!(
        !first.col_specs.is_automatic(),
        "swapped explicit table must not be auto"
    );
    assert!(
        second.col_specs.is_automatic(),
        "swapped auto table must stay auto"
    );

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut doc = parse_md(&auto_md, &mut ctx);
    apply_filter(
        &mut doc,
        &LuaFilter {
            path: "edited.lua",
            source: b"function Str(s) if s.text=='X' then return pandoc.Str('Y') end end",
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(auto_flags(&doc.blocks), vec![true]);

    apply_filter(
        &mut doc,
        &LuaFilter {
            path: "inspect.lua",
            source: b"function Table(t) if #t.colspecs == 2 then t.identifier = 'inspected' end return t end",
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(auto_flags(&doc.blocks), vec![true]);

    apply_filter(
        &mut doc,
        &LuaFilter {
            path: "explicit.lua",
            source: b"function Table(t) t.colspecs={{'AlignDefault',0.5},{'AlignDefault',0.5}} return t end",
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        auto_flags(&doc.blocks),
        vec![false],
        "explicit colspecs assignment must clear auto-table sizing"
    );

    let _pool = crate::enable_thread_pool();
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut doc = parse_md(&identical_md, &mut ctx);
    apply_filter(
        &mut doc,
        &LuaFilter {
            path: "swap-pooled.lua",
            source: b"function Pandoc(d) local x=d.blocks[1] d.blocks[1]=d.blocks[3] d.blocks[3]=x return d end",
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    let Block::Table(first) = &doc.blocks[0] else {
        panic!("expected table at 0")
    };
    let Block::Table(second) = &doc.blocks[2] else {
        panic!("expected table at 2")
    };
    assert!(!first.col_specs.is_automatic());
    assert!(second.col_specs.is_automatic());
}

#[test]
fn pandoc_read_preserves_auto_table_sizing_on_returned_and_inserted_tables() {
    use weavon_core::{CompatMode, Reader, ReaderOptions, Sources};

    let prose =
        "This is a longer paragraph with many small words to wrap over multiple lines. ".repeat(3);
    let auto_md = format!("| Left | Right |\n| --- | --- |\n| X | {prose} |\n");
    let identical_md = format!(
        "| Left | Right |\n| ---- | ----- |\n| X | {prose} |\n| A | AutoRow |\n\nBetween.\n\n\
         | Left | Right |\n| -------- | ---------- |\n| X | {prose} |\n| E | ExactRow |\n"
    );

    let auto_flags = |blocks: &[Block]| -> Vec<bool> {
        let mut flags = Vec::new();
        for block in blocks {
            weavon_ast::walk::query_blocks(block, |block| {
                if let Block::Table(table) = block {
                    flags.push(table.col_specs.is_automatic());
                }
            });
        }
        flags
    };

    let parse_md = |text: &str, ctx: &mut Context| {
        let mut opts = ReaderOptions::default();
        opts.extensions = weavon::default_extensions("markdown");
        let Reader::Text(reader) =
            weavon::formats::reader_with_mode("markdown", ctx.compat_mode()).unwrap()
        else {
            panic!("markdown reader must be text")
        };
        reader.read(&Sources::from_text(text), &opts, ctx).unwrap()
    };

    let mut env = environment();
    env.mode = Mode::Full;
    env.readers = weavon::formats::reader;

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut doc = parse_md(&auto_md, &mut ctx);
    let insert_src = format!(
        "function Pandoc(d) local x = pandoc.read([[{}]], 'markdown') d.blocks:insert(x.blocks[1]) return d end",
        auto_md.trim_end()
    );
    apply_filter(
        &mut doc,
        &LuaFilter {
            path: "insert-read.lua",
            source: insert_src.as_bytes(),
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        auto_flags(&doc.blocks),
        vec![true, true],
        "inserting a table from pandoc.read must keep automatic sizing on both tables"
    );

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let md_doc = parse_md(&auto_md, &mut ctx);
    let json_text = weavon_ast::json::to_json(&md_doc);
    let Reader::Text(json_reader) =
        weavon::formats::reader_with_mode("json", ctx.compat_mode()).unwrap()
    else {
        panic!("json reader must be text")
    };
    let mut json_doc = json_reader
        .read(
            &Sources::from_text(&json_text),
            &ReaderOptions::default(),
            &mut ctx,
        )
        .unwrap();
    apply_filter(
        &mut json_doc,
        &LuaFilter {
            path: "insert-into-json.lua",
            source: insert_src.as_bytes(),
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        auto_flags(&json_doc.blocks),
        vec![false, true],
        "inserting pandoc.read table into JSON doc must size only the inserted table automatically"
    );

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut return_doc = parse_md(&auto_md, &mut ctx);
    let return_src = format!(
        "function Pandoc(d) return pandoc.read([[{}]], 'markdown') end",
        auto_md.trim_end()
    );
    apply_filter(
        &mut return_doc,
        &LuaFilter {
            path: "return-read.lua",
            source: return_src.as_bytes(),
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        auto_flags(&return_doc.blocks),
        vec![true],
        "returning pandoc.read directly must keep automatic sizing"
    );

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut swap_doc = parse_md(&auto_md, &mut ctx);
    let swap_src = format!(
        "function Pandoc(d) local x = pandoc.read([[{}]], 'markdown') x.blocks[1], x.blocks[3] = x.blocks[3], x.blocks[1] return x end",
        identical_md.trim_end()
    );
    apply_filter(
        &mut swap_doc,
        &LuaFilter {
            path: "swap-read.lua",
            source: swap_src.as_bytes(),
        },
        &env,
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        auto_flags(&swap_doc.blocks),
        vec![false, true],
        "swapping tables inside a pandoc.read document must preserve per-table sizing"
    );
}

#[test]
fn constructor_errors_and_table_bodies_are_those_of_pandoc_3_14() {
    // Each expected text is the output of `pandoc lua` of Pandoc 3.14.
    let error = |call: &str| {
        system_probe(
            Mode::Full,
            &say!("select(2, pcall({}))", call),
            &mut Context::pure(),
        )
    };
    assert_eq!(
        error("pandoc.Div, {}, 12"),
        "Cannot get Attr from TypeNumber\n\twhile retrieving Attr\n\
         \twhile retrieving function argument attr\n\
         \twhile retrieving arguments for function Div"
    );
    assert_eq!(
        error("pandoc.TableFoot, {5}"),
        "Row or table expected, got number\n\twhile retrieving index 1\n\
         \twhile retrieving list\n\twhile retrieving function argument rows\n\
         \twhile retrieving arguments for function TableFoot"
    );
    assert_eq!(
        error("pandoc.Table, {}, {}, pandoc.TableHead(), {5}, pandoc.TableFoot()"),
        "all choices failed\n\twhile retrieving function argument bodies\n\
         \twhile retrieving arguments for function Table"
    );
    // One table body is a choice before a list of table bodies.
    let count = |bodies: &str| {
        let code = format!(
            "#pandoc.Table({{}}, {{}}, pandoc.TableHead(), {bodies}, pandoc.TableFoot()).bodies"
        );
        system_probe(Mode::Full, &code, &mut Context::pure())
    };
    let body = "{attr = {}, body = {}, head = {}, row_head_columns = 0}";
    assert_eq!(count(body), "1");
    assert_eq!(count(&format!("{{{body}, {body}}}")), "2");
    assert_eq!(
        count("{attr = {}, body = 7, head = {}, row_head_columns = 0}"),
        "0"
    );
}
