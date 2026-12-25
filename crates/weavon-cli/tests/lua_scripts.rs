//! The Lua entrances of the program: `pandoc.read` and `pandoc.write` in a
//! filter, a custom reader (`-f FILE.lua`), a custom writer
//! (`-t FILE.lua`) and the interpreter (`pandoc lua`). In compat mode each
//! expected result is the output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for the same command line
//! (`tools/oracle_tests.py lua_scripts`). The tests of the native mode and of
//! the Weavon limits have no Pandoc result.

#![cfg(feature = "lua")]
#![allow(clippy::expect_used, reason = "a failed program start stops the test")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(unix)]
mod tool_path;

const READ_WRITE_FILTER: &str = r"function Pandoc(doc)
  local read = pandoc.read('*a* `b`', 'markdown')
  return pandoc.Pandoc{
    pandoc.Para(pandoc.Str(pandoc.write(read, 'html'))),
    pandoc.Para(pandoc.Str(pandoc.write(read, 'latex'))),
  }
end
";

const READER: &str = r"function Reader(input, opts)
  local paras = {}
  for _, source in ipairs(input) do
    paras[#paras + 1] = pandoc.Para(pandoc.Str(source.name .. '=' .. source.text))
  end
  return pandoc.Pandoc(paras)
end
";

const WRITER: &str = r"function Writer(doc, opts)
  return 'W:' .. pandoc.utils.stringify(doc) .. ':' .. opts.columns
end
";

const ARGS: &str = "print(arg[-1], arg[0], #arg, ...)\n";

/// A writer with a `Template` function, `Extensions` and a counter that
/// shows that the top-level code runs one time.
const TEMPLATE_WRITER: &str = r#"io.stderr:write("loaded\n")
local calls = 0
Extensions = { smart = true, foo = false, zeta = true }
function Template() calls = calls + 1; return "<$body$>" end
function Writer(doc, opts)
  calls = calls + 1
  local body = pandoc.utils.stringify(doc) .. ":" .. table.concat(opts.extensions, ",")
  if opts.template then
    body = pandoc.template.apply(opts.template, { body = body }):render()
  end
  return body .. ":" .. calls
end
"#;

/// A binary reader that counts its calls.
const BINARY_READER: &str = r##"local n = 0
function ByteStringReader(input, opts)
  n = n + 1
  local text = tostring(input):gsub("%s+$", "")
  return pandoc.Pandoc({ pandoc.Para(text .. "#" .. n) }, { title = text, count = tostring(n) })
end
"##;

/// A folder with the scripts, removed at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("weavon-cli-{name}-{}", std::process::id()));
        std::fs::create_dir_all(path.join("data/custom")).expect("the folder is made");
        for (file, text) in [
            ("rw.lua", READ_WRITE_FILTER),
            ("r.lua", READER),
            ("w.lua", WRITER),
            ("args.lua", ARGS),
            ("my-Writer.lua", TEMPLATE_WRITER),
            ("bin.lua", BINARY_READER),
            ("m.tpl", "$title$|$count$\n$body$"),
            ("c.txt", "c"),
            ("data/custom/c.lua", WRITER),
            ("b.txt", "b\n"),
            ("e.txt", ""),
        ] {
            std::fs::write(path.join(file), text).expect("the file is written");
        }
        Folder(path)
    }

    /// Runs the program in the folder and returns the exit code, the
    /// standard output and the standard error.
    fn run(&self, args: &[&str], stdin: &str) -> (i32, String, String) {
        run_in(&self.0, &program(), args, stdin)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn program() -> std::ffi::OsString {
    std::env::var_os("WEAVON_TEST_PROGRAM").unwrap_or_else(|| env!("CARGO_BIN_EXE_weavon").into())
}

fn run_in(
    folder: &Path,
    program: &std::ffi::OsStr,
    args: &[&str],
    stdin: &str,
) -> (i32, String, String) {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(folder)
        .env_clear()
        // ADR 28: the expected results are the results of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
        .env("WEAVON_COMPAT", "pandoc-3.14")
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the program starts");
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(stdin.as_bytes());
    }
    let output = child.wait_with_output().expect("the program ends");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
    )
}

fn ok(stdout: &str) -> (i32, String, String) {
    (0, stdout.to_owned(), String::new())
}

#[test]
fn a_filter_reads_and_writes_with_each_registered_format() {
    let folder = Folder::new("lua-read-write");
    assert_eq!(
        folder.run(&["-t", "native", "-L", "rw.lua"], "x\n"),
        ok("[ Para [ Str \"<p><em>a</em> <code>b</code></p>\" ]\n\
             , Para [ Str \"\\\\emph{a} \\\\texttt{b}\" ]\n\
             ]\n")
    );
}

#[test]
fn a_custom_reader_gets_each_source_with_two_final_line_ends() {
    let folder = Folder::new("lua-reader");
    assert_eq!(
        folder.run(&["-f", "r.lua", "-t", "native"], "a"),
        ok("[ Para [ Str \"=a\\n\\n\" ] ]\n")
    );
    assert_eq!(
        folder.run(&["-f", "r.lua", "-t", "native", "b.txt", "e.txt"], ""),
        ok("[ Para [ Str \"b.txt=b\\n\\n\" ] , Para [ Str \"e.txt=\\n\" ] ]\n")
    );
    assert_eq!(
        folder.run(&["-f", "r.lua+smart", "-t", "native"], ""),
        (
            23,
            String::new(),
            "The extension 'smart' is not supported for r.lua.\n\
             Use --list-extensions=r.lua to list supported extensions.\n"
                .to_owned()
        )
    );
    assert_eq!(
        folder.run(&["-f", "nosuch.lua"], ""),
        (
            84,
            String::new(),
            "Error running Lua:\ncannot open nosuch.lua: No such file or directory\n".to_owned()
        )
    );
}

#[test]
fn a_custom_writer_gets_the_writer_options() {
    let folder = Folder::new("lua-writer");
    assert_eq!(
        folder.run(&["-t", "w.lua", "--columns=50"], "hello *world*"),
        ok("W:hello world:50\n")
    );
    // A script that is not in the working folder comes from `custom/` of
    // the user data folder.
    assert_eq!(
        folder.run(&["--data-dir=data", "-t", "c.lua"], "hi"),
        ok("W:hi:72\n")
    );
    assert_eq!(
        folder.run(&["-t", "w.lua", "-s"], "hello"),
        (
            87,
            String::new(),
            "No template defined in 'w.lua'\n".to_owned()
        )
    );
}

/// The script runs one time, and Pandoc calls its `Template` each time;
/// with `-s` the result gives `opts.template`, and `--template` replaces
/// it. The name keeps its case and its `-`, and the extension changes
/// follow `Extensions`.
#[test]
fn a_custom_writer_has_one_state_a_template_and_extensions() {
    let folder = Folder::new("lua-writer-template");
    let loaded = "loaded\n".to_owned();
    assert_eq!(
        folder.run(&["-t", "my-Writer.lua+foo-smart"], "hi"),
        (0, "hi:foo,zeta:2\n".to_owned(), loaded.clone())
    );
    assert_eq!(
        folder.run(&["-t", "my-Writer.lua", "-s"], "hi"),
        (0, "<hi:smart,zeta>:2".to_owned(), loaded.clone())
    );
    assert_eq!(
        folder.run(&["-t", "my-Writer.lua", "-s", "--template=m.tpl"], "hi"),
        (0, "|\nhi:smart,zeta:2".to_owned(), loaded.clone())
    );
    assert_eq!(
        folder.run(&["-t", "my-Writer.lua+bar"], "hi"),
        (
            23,
            String::new(),
            "loaded\nThe extension 'bar' is not supported for my-Writer.lua.\n\
             Use --list-extensions=my-Writer.lua to list supported extensions.\n"
                .to_owned()
        )
    );
}

#[test]
fn the_template_of_a_writer_script_takes_partials_from_the_data_folder_only() {
    let folder = Folder::new("lua-writer-partials");
    let write = |name: &str, text: &str| std::fs::write(folder.0.join(name), text).unwrap();
    std::fs::create_dir_all(folder.0.join("data/templates")).unwrap();
    write(
        "partial.lua",
        "Template = '${p.txt()}$body$'\n\
         function Writer(doc, opts) return pandoc.write(doc, 'plain', opts) end\n",
    );
    write("p.txt", "NEAR\n");
    assert_eq!(
        folder.run(&["-s", "-t", "partial.lua"], "a\n"),
        (
            97,
            String::new(),
            "Could not find data file 'templates/p.txt'\n".to_owned()
        )
    );
    write("data/templates/p.txt", "DATA\n");
    assert_eq!(
        folder.run(&["-s", "--data-dir=data", "-t", "partial.lua"], "a\n"),
        ok("DATAa\n")
    );
}

#[test]
fn a_filter_sees_no_extra_extension_of_a_lua_format() {
    let folder = Folder::new("lua-format-extensions");
    let write = |name: &str, text: &str| std::fs::write(folder.0.join(name), text).unwrap();
    write(
        "reader.lua",
        "function Reader(input) return pandoc.read(tostring(input), 'markdown') end\n",
    );
    write(
        "seen.lua",
        "function Pandoc(doc)\n\
         local function names(options) return table.concat(options.extensions, ',') end\n\
         return pandoc.Pandoc{pandoc.Plain('R=' .. names(PANDOC_READER_OPTIONS) .. \
         ' W=' .. names(PANDOC_WRITER_OPTIONS))}\nend\n",
    );
    let run =
        |from: &str, input: &str| folder.run(&["-f", from, "-t", "w.lua", "-L", "seen.lua"], input);
    assert_eq!(run("reader.lua", "a\n"), ok("W:R= W=:72\n"));
    let empty = r#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[]}"#;
    assert_eq!(run("json", empty), ok("W:R=auto_identifiers W=:72\n"));
}

/// A binary reader reads each input in one state; the metadata of a later
/// input wins, also without `--file-scope`.
#[test]
fn a_binary_reader_reads_each_input() {
    let folder = Folder::new("lua-binary-reader");
    for scope in [&[][..], &["--file-scope"][..]] {
        let mut args = vec!["-f", "bin.lua", "-t", "plain", "-s", "--template=m.tpl"];
        args.extend_from_slice(scope);
        args.extend(["b.txt", "c.txt"]);
        assert_eq!(folder.run(&args, ""), ok("c|2\nb#1\n\nc#2\n"), "{scope:?}");
    }
}

#[test]
fn the_interpreter_runs_a_script_with_its_arguments() {
    let folder = Folder::new("lua-interpreter");
    assert_eq!(
        folder.run(&["lua", "args.lua", "a", "b"], ""),
        ok("pandoc lua\targs.lua\t2\ta\tb\n")
    );
    assert_eq!(
        folder.run(&["lua", "-", "x", "y"], ARGS),
        ok("pandoc lua\t-\t2\tx\ty\n")
    );
    // Standard input is the chunk `stdin`.
    assert_eq!(
        folder.run(&["lua", "-"], "error('boom')\n"),
        (
            84,
            String::new(),
            "Error running Lua:\nstdin:1: boom\nstack traceback:\n\tstdin:1: in main chunk\n"
                .to_owned()
        )
    );
    assert_eq!(
        folder.run(&["lua"], "print(arg[0], arg[-1])\n"),
        ok("pandoc lua\tnil\n")
    );
    // Pandoc 3.14: the arguments before the script have negative indices.
    let script = "print(arg[-2], arg[-1], arg[0], arg[1], ...)\n";
    assert_eq!(
        folder.run(&["lua", "--", "-", "x"], script),
        ok("pandoc lua\t--\t-\tx\tx\n")
    );
}

#[test]
fn the_interpreter_supports_cli_flags_and_interactive_repl() {
    let folder = Folder::new("lua-interpreter-flags");
    std::fs::write(folder.0.join("mymod.lua"), "return { val = 42 }\n").expect("write mod");
    let banner = "Lua 5.4.8  Copyright (C) 1994-2025 Lua.org, PUC-Rio\n\
                  Embedded in pandoc 3.14  Copyright (C) 2006-2024 John MacFarlane\n";

    assert_eq!(folder.run(&["lua", "-v"], ""), ok(banner));
    assert_eq!(folder.run(&["lua", "-e", "print(1+2)"], ""), ok("3\n"));
    assert_eq!(folder.run(&["lua", "-eprint(1+2)"], ""), ok("3\n"));
    assert_eq!(
        folder.run(&["lua", "-e", "x=10", "-e", "print(x*2)"], ""),
        ok("20\n")
    );
    assert_eq!(
        folder.run(&["lua", "-v", "-e", "print('hi')"], ""),
        ok(&format!("hi\n{banner}"))
    );
    assert_eq!(
        folder.run(&["lua", "-l", "mymod", "-e", "print(mymod.val)"], ""),
        ok("42\n")
    );
    assert_eq!(
        folder.run(&["lua", "-l", "m=mymod", "-e", "print(m.val, mymod)"], ""),
        ok("42\tnil\n")
    );
    assert_eq!(
        folder.run(&["lua", "-W", "-e", "warn('hello')"], ""),
        (
            0,
            String::new(),
            "Lua warning: hello\n\
             [WARNING] Scripting warning at [string \"warn('hello')\"] line 1 column 1: hello\n"
                .to_owned()
        )
    );
    assert_eq!(
        folder.run(&["lua", "-i", "-e", "x=7"], "x+1\n"),
        ok(&format!("8\n{banner}"))
    );
    let (code, stdout, stderr) = folder.run(&["lua", "-z"], "");
    assert_eq!(code, 1);
    assert!(stdout.is_empty());
    assert!(
        stderr.contains("unrecognized option `-z'"),
        "stderr={stderr}"
    );

    let (code, _, stderr) = folder.run(&["lua", "-e"], "");
    assert_eq!(code, 1);
    assert!(
        stderr.contains("option `-e' requires an argument stat"),
        "stderr={stderr}"
    );

    let (code, _, stderr) = folder.run(&["lua", "-l"], "");
    assert_eq!(code, 1);
    assert!(
        stderr.contains("option `-l' requires an argument mod"),
        "stderr={stderr}"
    );
}

#[cfg(unix)]
#[test]
fn the_interpreter_starts_interactive_prompt_on_a_terminal() {
    // Use Python's pty module to allocate a real PTY and interact with `weavon lua`.
    let output = Command::new("python3")
        .args([
            "-c",
            r#"
import os, pty, select, subprocess, sys, time
bin_path = sys.argv[1]
master, slave = pty.openpty()
p = subprocess.Popen([bin_path, "lua"], stdin=slave, stdout=slave, stderr=slave, close_fds=True)
os.close(slave)
out = b""
time.sleep(0.2)
os.write(master, b"6 * 7\n\n")
deadline = time.time() + 10
while time.time() < deadline:
    r, _, _ = select.select([master], [], [], 0.1)
    if r:
        try:
            chunk = os.read(master, 4096)
            if not chunk:
                break
            out += chunk
        except OSError:
            break
    if p.poll() is not None:
        while True:
            r, _, _ = select.select([master], [], [], 0.05)
            if not r:
                break
            try:
                chunk = os.read(master, 4096)
                if not chunk:
                    break
                out += chunk
            except OSError:
                break
        break
os.close(master)
rc = p.wait()
sys.stdout.write(f"RC={rc}\n{out.decode(errors='replace')}")
"#,
        ])
        .arg(program())
        .output()
        .expect("python3 pty runner");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.starts_with("RC=0\n"), "pty output={text}");
    assert!(
        text.contains("Embedded in pandoc 3.14") && text.contains("> ") && text.contains("42"),
        "pty output={text}"
    );
}

#[cfg(unix)]
#[test]
fn a_program_called_pandoc_lua_is_the_interpreter() {
    let folder = Folder::new("lua-program-name");
    let link = folder.0.join("pandoc-lua");
    std::os::unix::fs::symlink(program(), &link).expect("the link is made");
    assert_eq!(
        run_in(&folder.0, link.as_os_str(), &["args.lua", "q"], ""),
        ok("pandoc-lua\targs.lua\t1\tq\n")
    );
}

#[test]
fn saved_pandoc_read_write_string_template_userdata_partials_extensions_and_dag_budget() {
    let folder = Folder::new("lua-hardening");

    // 1. Saved top-level `local read = pandoc.read` / `pandoc.write` survives past load.
    std::fs::write(
        folder.0.join("saved_rw.lua"),
        r#"
local read = pandoc.read
local write = pandoc.write
function Writer(doc, opts)
  local inner = read("*ok*", "markdown")
  return write(inner, "html")
end
"#,
    )
    .expect("write saved_rw.lua");
    assert_eq!(
        folder.run(&["-t", "saved_rw.lua"], "ignored\n"),
        ok("<p><em>ok</em></p>\n")
    );

    // 2. String global `Template = '<$body$>'`, compiled `opts.template` userdata, and resolved partials.
    std::fs::write(folder.0.join("part.txt"), "PARTIAL($title$)").expect("write part.txt");
    std::fs::write(folder.0.join("main.txt"), "MAIN[$part.txt()$:$body$]").expect("write main.txt");
    std::fs::write(
        folder.0.join("str_tpl.lua"),
        r#"
Template = "<$body$>"
function Writer(doc, opts)
  local t = opts.template
  if not t then return "NO_TPL" end
  local rendered = pandoc.template.apply(t, { body = pandoc.utils.stringify(doc), title = "Hi" }):render()
  return type(t) .. ":" .. rendered
end
"#,
    )
    .expect("write str_tpl.lua");
    assert_eq!(
        folder.run(&["-t", "str_tpl.lua", "-s"], "hello\n"),
        ok("userdata:<hello>")
    );
    assert_eq!(
        folder.run(
            &["-t", "str_tpl.lua", "-s", "--template=main.txt"],
            "hello\n"
        ),
        ok("userdata:MAIN[PARTIAL(Hi):hello]")
    );

    // 3. Extensions table `'enable'`/`'disable'` and repeated toggles `+other-other`.
    std::fs::write(
        folder.0.join("ext_tbl.lua"),
        r#"
Extensions = { a = 'enable', b = 'disable', other = false }
function Writer(doc, opts)
  return table.concat(opts.extensions, ",") .. "\n"
end
"#,
    )
    .expect("write ext_tbl.lua");
    assert_eq!(folder.run(&["-t", "ext_tbl.lua"], "hi\n"), ok("a\n"));
    assert_eq!(
        folder.run(&["-t", "ext_tbl.lua+other-other"], "hi\n"),
        ok("a,other\n")
    );
    assert_eq!(folder.run(&["-t", "ext_tbl.lua-a+a-a"], "hi\n"), ok("a\n"));
    std::fs::write(
        folder.0.join("ext_bad.lua"),
        "Extensions = { a = 'default' }\nfunction Writer(doc, opts) return '' end\n",
    )
    .expect("write ext_bad.lua");
    let (code, _, stderr) = folder.run(&["-t", "ext_bad.lua"], "hi\n");
    assert_eq!(code, 84);
    assert!(
        stderr.contains("expected 'disable' or 'enable'"),
        "stderr={stderr}"
    );

    // 4. `pandoc.template.apply` rejects exponential DAG table expansion without OOM.
    std::fs::write(
        folder.0.join("dag_tpl.lua"),
        r#"
function Writer(doc, opts)
  local x = { "a" }
  for i = 1, 30 do x = { x, x } end
  local ok, err = pcall(function() return pandoc.template.apply("$x$", { x = x }) end)
  return tostring(ok) .. ":" .. tostring(err)
end
"#,
    )
    .expect("write dag_tpl.lua");
    let (code, stdout, stderr) = folder.run(&["-t", "dag_tpl.lua"], "hi\n");
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stdout.starts_with("false:") && stdout.contains("exceeded size limit"),
        "stdout={stdout}"
    );
}

#[test]
fn compile_resolves_partials_with_the_host_and_apply_bounds_rendering() {
    let folder = Folder::new("lua-template-limits");
    std::fs::create_dir_all(folder.0.join("local")).unwrap();
    std::fs::write(folder.0.join("local/part.txt"), "SIBLING").unwrap();
    std::fs::create_dir_all(folder.0.join("data/templates")).unwrap();
    std::fs::write(folder.0.join("data/templates/part.txt"), "DATA").unwrap();
    std::fs::write(folder.0.join("compile.lua"), r#"
function Writer()
  local tpl = pandoc.template.compile("$part()$", "./local/main.txt")
  local fallback = pandoc.template.compile("$part()$", "./absent/main.txt")
  return pandoc.template.apply(tpl, {}):render() .. ":" .. pandoc.template.apply(fallback, {}):render()
end
"#).unwrap();
    assert_eq!(
        folder.run(&["-t", "compile.lua", "--data-dir=data"], ""),
        (0, "SIBLING:DATA\n".into(), String::new())
    );
    assert_eq!(
        folder.run(&["-t", "compile.lua", "--data-dir=data", "--sandbox"], ""),
        (0, "SIBLING:DATA\n".into(), String::new())
    );

    std::fs::write(folder.0.join("bound.lua"), r#"
function Writer()
  local a, b = {}, {}
  local value = string.rep("x", 100)
  for i = 1, 1000 do a[i] = value; b[i] = value end
  local ok, message = pcall(pandoc.template.apply, "$for(a)$$for(b)$$b$$endfor$$endfor$", {a = a, b = b})
  assert(not ok and message == "template render exceeded size limit", tostring(message))
  return pandoc.template.apply("OK:$x$", {x = "yes"}):render()
end
"#).unwrap();
    assert_eq!(
        folder.run(&["-t", "bound.lua"], ""),
        (0, "OK:yes\n".into(), String::new())
    );
}

#[test]
fn custom_extensions_coerce_numeric_keys_and_reject_non_tables() {
    let folder = Folder::new("lua-extension-types");
    let writer = folder.0.join("ext.lua");
    let script = "function Writer(doc, opts) return table.concat(opts.extensions, ',') end";
    std::fs::write(
        &writer,
        format!("Extensions = {{[1] = 'enable', [1.5] = true}}\n{script}"),
    )
    .unwrap();
    assert_eq!(
        folder.run(&["-t", "ext.lua-1"], ""),
        (0, "1.5\n".into(), String::new())
    );
    std::fs::write(&writer, format!("Extensions = 'foo'\n{script}")).unwrap();
    assert_eq!(
        folder.run(&["-t", "ext.lua"], ""),
        (
            84,
            String::new(),
            "Error running Lua:\ntable expected, got string\n".into()
        )
    );
}

#[test]
fn citeproc_uses_document_metadata_and_the_cli_data_directory() {
    let folder = Folder::new("lua-citeproc");
    let locale = include_str!("../../weavon-citeproc/tests/replay/document-locale.xml");
    let style = r#"<style xmlns="http://purl.org/net/xbiblio/csl" version="1.0" class="in-text">
      <info><title>Test</title><id>test</id></info>
      <citation><layout prefix="(" suffix=")"><text variable="title"/></layout></citation>
      </style>"#;
    std::fs::create_dir_all(folder.0.join("data/csl/locales")).unwrap();
    std::fs::write(folder.0.join("data/csl/locales/locales-en-US.xml"), locale).unwrap();
    std::fs::write(folder.0.join("data/csl/test.csl"), style).unwrap();
    std::fs::write(folder.0.join("data/default.csl"), style).unwrap();
    std::fs::write(
        folder.0.join("cites.lua"),
        r#"
function Pandoc(doc)
  local out = pandoc.utils.citeproc(doc, "ignored")
  assert(out.meta.csl and out.meta.references and pandoc.utils.stringify(out.meta.marker) == "text")
  assert(pandoc.utils.stringify(doc.blocks[1]) == "See [@a].")
  assert(pandoc.utils.stringify(out.blocks[1]) == "See (Alpha).")
  return out
end
"#,
    )
    .unwrap();
    let input = "---\ncsl: test\nmarker: text\nreferences: [{id: a, type: book, title: Alpha}]\n---\n\nSee [@a].\n";
    for sandbox in [false, true] {
        let mut args = vec!["--data-dir=data", "--lua-filter=cites.lua", "-t", "plain"];
        if sandbox {
            args.push("--sandbox");
        }
        assert_eq!(
            folder.run(&args, input),
            (0, "See (Alpha).\n".into(), String::new())
        );
    }
    assert_eq!(
        folder.run(
            &[
                "--data-dir=data",
                "--lua-filter=cites.lua",
                "-t",
                "markdown"
            ],
            input
        ),
        (0, "See [@a].\n".into(), String::new())
    );
    let args = ["--data-dir=data", "--lua-filter=cites.lua", "-t", "plain"];
    let missing = "---\ncsl: test\nbibliography: missing.bib\n---\n\n[@a]\n";
    let (status, _, error) = folder.run(&args, missing);
    assert_eq!(status, 83);
    assert!(
        error.contains("File 'missing.bib' not found in resource path\nstack traceback:"),
        "{error}"
    );
    std::fs::write(
        folder.0.join("cites.lua"),
        "function Pandoc() return pandoc.utils.citeproc({}) end",
    )
    .unwrap();
    let (status, _, error) = folder.run(&args, input);
    assert_eq!(status, 83);
    assert!(error.contains("Pandoc expected, got table\n\twhile retrieving Pandoc\n\twhile retrieving function argument doc\n\twhile retrieving arguments for function citeproc"), "{error}");

    std::fs::write(
        folder.0.join("writer-options.lua"),
        r#"
function Pandoc(doc)
  for _, ext in ipairs(PANDOC_WRITER_OPTIONS.extensions) do
    assert(ext ~= "citations")
  end
end
"#,
    )
    .unwrap();
    for writer in [
        "markdown",
        "markdown+citations",
        "markdown-citations+citations",
        "gfm",
    ] {
        for filter_order in [
            ["-C", "--lua-filter=writer-options.lua"],
            ["--lua-filter=writer-options.lua", "-C"],
        ] {
            let args = [
                "--data-dir=data",
                "-t",
                writer,
                filter_order[0],
                filter_order[1],
            ];
            assert_eq!(
                folder.run(&args, input),
                (0, "See (Alpha).\n".into(), String::new()),
                "{writer}"
            );
        }
    }
    let (status, _, error) = folder.run(&["-C", "-t", "gfm+citations"], input);
    assert_eq!(status, 23);
    assert!(
        error.contains("The extension 'citations' is not supported for gfm."),
        "{error}"
    );
}

#[test]
fn latex_writer_accepts_the_lhs_alias() {
    let folder = Folder::new("latex-lhs");
    let input = "~~~{.haskell .literate}\nx = 1\n~~~\n";
    for format in ["latex+lhs", "latex+lhs-lhs", "latex+literate_haskell"] {
        assert_eq!(
            folder.run(&["-t", format], input),
            (
                0,
                "\\begin{code}\nx = 1\n\\end{code}\n".into(),
                String::new()
            )
        );
    }
    let (status, output, error) = folder.run(&["-t", "latex-lhs"], input);
    assert_eq!(status, 0, "{error}");
    assert!(!output.contains("\\begin{code}"), "{output}");
}

#[cfg(unix)]
#[test]
fn lua_runs_a_json_filter_and_collects_bibliography_references() {
    let folder = Folder::new("filter-and-references");
    let script = format!(
        "local sh = '{}'\n{}",
        tool_path::sh().display(),
        r#"function Pandoc(doc)
  local args = {'-c', 'test "$1" = marker && cat', 'filter', 'marker'}
  doc = pandoc.utils.run_json_filter(doc, sh, args)
  local refs = pandoc.utils.references(doc)
  doc.blocks:insert(pandoc.Para{pandoc.Str(refs[1].id .. ': ' .. pandoc.utils.stringify(refs[1].title))})
  return doc
end"#
    );
    std::fs::write(folder.0.join("hooks.lua"), script).expect("the filter is written");
    std::fs::write(
        folder.0.join("refs.json"),
        r#"[{"id":"sample","type":"book","title":"Sample title"}]"#,
    )
    .expect("the bibliography is written");
    let args = ["-L", "hooks.lua", "--bibliography=refs.json", "-t", "plain"];
    for extra in [&[][..], &["--sandbox"][..]] {
        let args: Vec<_> = extra.iter().chain(&args).copied().collect();
        assert_eq!(
            folder.run(&args, "[@sample]\n"),
            ok("[@sample]\n\nsample: Sample title\n")
        );
    }
}

#[test]
fn compat_mode_matches_pandoc_3_14_traceback_template_and_command_bytes() {
    let folder = Folder::new("lua-compat-3-14");
    std::fs::write(
        folder.0.join("traceback_print.lua"),
        "print((select(2, xpcall(function() local x = nil; return x.y end, debug.traceback))))\n",
    )
    .unwrap();
    let (rc, stdout, stderr) = folder.run(
        &[
            "--compat=pandoc-3.14",
            "-f",
            "native",
            "-t",
            "native",
            "--lua-filter",
            "traceback_print.lua",
        ],
        "[]\n",
    );
    assert_eq!((rc, stderr), (0, String::new()));
    assert_eq!(
        stdout,
        "traceback_print.lua:1: attempt to index a nil value (local 'x')\n\
stack traceback:\n\
\ttraceback_print.lua:1: in function <traceback_print.lua:1>\n\
\t[C]: in function 'xpcall'\n\
\ttraceback_print.lua:1: in main chunk\n\
[]\n"
    );

    std::fs::write(
        folder.0.join("tpl_bad.lua"),
        "print(pcall(pandoc.template.compile, \"$if(x)$\"))\n",
    )
    .unwrap();
    let (rc, stdout, stderr) = folder.run(
        &[
            "--compat=pandoc-3.14",
            "-f",
            "native",
            "-t",
            "native",
            "--lua-filter",
            "tpl_bad.lua",
        ],
        "[]\n",
    );
    assert_eq!((rc, stderr), (0, String::new()));
    assert_eq!(
        stdout,
        "false\t\"templates/default\" (line 1, column 8):\n\
unexpected end of input\n\
expecting \"\\n\", \"\\r\\n\", \"\\r\", \"$--\", \"$\", \"${\" or \"$$\"\n\
[]\n"
    );

    std::fs::write(
        folder.0.join("s_cmd_missing.lua"),
        "print(pcall(pandoc.system.command, \"no-such-cmd-zz\", {}))\n",
    )
    .unwrap();
    let (rc, stdout, stderr) = folder.run(
        &[
            "--compat=pandoc-3.14",
            "-f",
            "native",
            "-t",
            "native",
            "--lua-filter",
            "s_cmd_missing.lua",
        ],
        "[]\n",
    );
    assert_eq!((rc, stdout), (1, String::new()));
    #[cfg(unix)]
    assert_eq!(
        stderr,
        concat!(
            "pandoc: no-such-cmd-zz: readCreateProcessWithExitCode: posix_spawnp: does not exist (No such file or directory)\n",
            "HasCallStack backtrace:\n",
            "  collectBacktraces, called at libraries/ghc-internal/src/GHC/Internal/Exception.hs:169:13 in ghc-internal:GHC.Internal.Exception\n",
            "  toExceptionWithBacktrace, called at libraries/ghc-internal/src/GHC/Internal/IO.hs:260:11 in ghc-internal:GHC.Internal.IO\n",
            "  throwIO, called at libraries/ghc-internal/src/GHC/Internal/IO/Exception.hs:315:19 in ghc-internal:GHC.Internal.IO.Exception\n",
            "  ioException, called at libraries/ghc-internal/src/GHC/Internal/IO/Exception.hs:319:20 in ghc-internal:GHC.Internal.IO.Exception\n\n\n",
        )
    );
    #[cfg(not(unix))]
    assert!(stderr.starts_with(
        "pandoc: no-such-cmd-zz: readCreateProcessWithExitCode: posix_spawnp: does not exist ("
    ));
}

#[test]
fn sandbox_write_loop_on_deep_div_stops_within_budget() {
    let folder = Folder::new("lua-sandbox-write-loop");
    std::fs::write(
        folder.0.join("t_inside_write.lua"),
        "local b = {}\n\
         for i = 1, 3000 do\n\
           b[i] = pandoc.Div({})\n\
           if i > 1 then b[i].content = {b[i - 1]} end\n\
         end\n\
         local d = pandoc.Pandoc{b[3000]}\n\
         while true do pandoc.write(d, 'html') end\n",
    )
    .unwrap();
    let (rc, _stdout, stderr) = folder.run(
        &[
            "--compat=native",
            "--sandbox",
            "-f",
            "native",
            "-t",
            "native",
            "--lua-filter",
            "t_inside_write.lua",
        ],
        "[]\n",
    );
    assert_eq!(rc, 83, "expected Lua error exit 83, got {rc}: {stderr}");
    assert!(
        stderr.contains("Lua instruction limit"),
        "expected instruction limit message, got: {stderr}"
    );
}

#[test]
fn native_sandbox_hides_host_paths_env_vars_and_non_input_files_while_compat_matches_pandoc() {
    let folder = Folder::new("lua-sandbox-isolation");
    let secret_sub = folder.0.join("secret_sub");
    let data_dir = folder.0.join("data");
    std::fs::create_dir_all(&secret_sub).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();

    let input_path = secret_sub.join("input.md");
    let other_path = secret_sub.join("other.txt");
    let out_path = secret_sub.join("out.txt");
    let abbrev_path = data_dir.join("abbreviations");
    let filter_path = secret_sub.join("probe.lua");

    std::fs::write(&input_path, "hello input\n").unwrap();
    std::fs::write(&other_path, "SECRET_SIBLING\n").unwrap();
    std::fs::write(&abbrev_path, "Mr.\n").unwrap();

    let secret_marker = folder.0.to_string_lossy().replace('\\', "/");
    let other_str = other_path.to_string_lossy().replace('\\', "/");
    let abbrev_str = abbrev_path.to_string_lossy().replace('\\', "/");
    let filter_src = format!(
        r#"
function Pandoc(doc)
  local W = PANDOC_WRITER_OPTIONS
  local S = PANDOC_STATE
  assert(W.variables.curdir == nil, "curdir leaked: " .. tostring(W.variables.curdir))
  assert(S.user_data_dir == nil, "user_data_dir leaked: " .. tostring(S.user_data_dir))
  assert(#S.resource_path == 1 and S.resource_path[1] == ".", "resource_path leaked: " .. table.concat(S.resource_path, ","))
  assert(#S.input_files == 1 and S.input_files[1] == "input.md", "input_files leaked: " .. table.concat(S.input_files, ","))
  assert(S.output_file == "out.txt", "output_file leaked: " .. tostring(S.output_file))
  assert(tostring(W.variables.sourcefile[1]) == "input.md", "sourcefile leaked: " .. tostring(W.variables.sourcefile[1]))
  assert(tostring(W.variables.outputfile) == "out.txt", "outputfile leaked: " .. tostring(W.variables.outputfile))
  assert(PANDOC_SCRIPT_FILE == "probe.lua", "PANDOC_SCRIPT_FILE leaked: " .. tostring(PANDOC_SCRIPT_FILE))
  local ok, err = pcall(function() error("boom") end)
  assert(not ok and tostring(err):find("probe.lua:", 1, true), "expected basename in error: " .. tostring(err))
  assert(not tostring(err):find({secret_marker:?}, 1, true), "host path leaked in error: " .. tostring(err))
  assert(os.getenv("PATH") == nil, "PATH leaked: " .. tostring(os.getenv("PATH")))
  assert(os.getenv("HOME") == nil, "HOME leaked: " .. tostring(os.getenv("HOME")))
  assert(io.open("/etc/hosts", "r") == nil, "/etc/hosts opened in sandbox")
  assert(io.open({other_str:?}, "r") == nil, "non-input sibling file opened in sandbox")
  assert(io.open({abbrev_str:?}, "r") == nil, "data-dir abbreviations opened in sandbox")
  local cited = pandoc.Pandoc({{}}, {{ bibliography = {other_str:?} }})
  assert(not pcall(pandoc.utils.citeproc, cited), "citeproc read a non-input file")
  assert(not pcall(pandoc.template.compile, "${{other()}}", {other_str:?}), "a template partial read a non-input file")
  local f = assert(io.open("input.md", "r"), "user input should be readable by basename")
  local text = f:read("a")
  f:close()
  assert(text:find("hello input", 1, true), "unexpected input content: " .. tostring(text))
  return pandoc.Pandoc({{pandoc.Para({{pandoc.Str("SANDBOX_OK")}})}})
end
"#
    );
    std::fs::write(&filter_path, filter_src).unwrap();

    let data_arg = format!("--data-dir={}", data_dir.display());
    let res_arg = format!("--resource-path={}", secret_sub.display());
    let filter_arg = filter_path.to_string_lossy().into_owned();
    let input_arg = input_path.to_string_lossy().into_owned();
    let out_arg = out_path.to_string_lossy().into_owned();

    let (rc, _stdout, stderr) = folder.run(
        &[
            "--compat=native",
            "--sandbox",
            &data_arg,
            &res_arg,
            "-f",
            "markdown",
            "-t",
            "plain",
            "--lua-filter",
            &filter_arg,
            "-o",
            &out_arg,
            &input_arg,
        ],
        "",
    );
    assert_eq!(rc, 0, "native --sandbox failed (rc={rc}): {stderr}");
    let expected = if cfg!(windows) {
        "SANDBOX_OK\r\n"
    } else {
        "SANDBOX_OK\n"
    };
    assert_eq!(std::fs::read_to_string(&out_path).unwrap(), expected);

    // In compat mode with --sandbox, curdir matches Pandoc 3.14 (real cwd).
    let compat_filter = secret_sub.join("compat_curdir.lua");
    std::fs::write(
        &compat_filter,
        "function Pandoc(doc) print(tostring(PANDOC_WRITER_OPTIONS.variables.curdir)) return doc end\n",
    )
    .unwrap();
    let compat_arg = compat_filter.to_string_lossy().into_owned();
    let (rc, stdout, stderr) = folder.run(
        &[
            "--sandbox",
            "-f",
            "markdown",
            "-t",
            "plain",
            "--lua-filter",
            &compat_arg,
        ],
        "hi\n",
    );
    assert_eq!(rc, 0, "compat --sandbox failed: {stderr}");
    let expected_cwd = std::fs::canonicalize(&folder.0)
        .unwrap_or_else(|_| folder.0.clone())
        .to_string_lossy()
        .into_owned();
    let got_curdir = stdout.lines().next().unwrap_or("");
    let got_canon = std::fs::canonicalize(got_curdir)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| got_curdir.to_owned());
    assert_eq!(got_canon, expected_cwd);
}

/// The expected text is the result of the oracle, except for the
/// differences of row I-LUA-36 in `docs/ISSUES.md`.
#[test]
fn a_script_gets_the_debug_results_of_pandoc_and_an_error_for_a_c_upvalue() {
    let folder = Folder::new("lua-debug");
    for (script, expected) in [
        (
            "print(pcall(debug.setupvalue, math.random, 1, 0)) print(math.type(math.random(3)))",
            "false\tbad argument #1 to 'debug.setupvalue' (Lua function expected)\ninteger\n",
        ),
        (
            "print(select('#', debug.getupvalue(math.random, 1)), \
             type(select(2, debug.getupvalue(math.random, 1))))",
            "2\tuserdata\n",
        ),
        (
            "print(debug.getupvalue(math.random, 2), debug.upvalueid(math.random, 2))",
            "nil\tnil\n",
        ),
        ("print(type(getmetatable(lpeg.P'a').__gc))", "nil\n"),
        (
            "local p = lpeg.P'a' debug.setuservalue(p, io.stdout, 2) print(pcall(lpeg.match, p, 'a'))",
            "false\tthe pattern has no valid code\n",
        ),
    ] {
        assert_eq!(folder.run(&["lua", "-"], script), ok(expected), "{script}");
    }
}

#[test]
fn a_sandboxed_filter_uses_the_clock_and_the_streams_of_the_host() {
    let folder = Folder::new("lua-sandbox-host");
    std::fs::write(
        folder.0.join("host.lua"),
        "function Pandoc(doc)\n\
           local first, n = os.clock(), 0\n\
           local later = first\n\
           for _ = 1, 100 do\n\
             for i = 1, 200000 do n = n + i end\n\
             later = os.clock()\n\
             if later > first then break end\n\
           end\n\
           print('clock', later > first)\n\
           io.stderr:write('e\\27[31m\\n')\n\
           return doc\n\
         end\n",
    )
    .unwrap();
    let result = folder.run(
        &[
            "--compat=native",
            "--sandbox",
            "-f",
            "native",
            "-t",
            "native",
            "-o",
            "out.native",
            "--lua-filter",
            "host.lua",
        ],
        "[]\n",
    );
    assert_eq!(
        result,
        (0, "clock\ttrue\n".to_owned(), "e\u{241b}[31m\n".to_owned())
    );
}

#[cfg(unix)]
const DIRECTORY_FILTER: &str = r"function Pandoc(doc)
  local root = pandoc.system.get_working_directory()
  local function marker(name) return pandoc.path.join({ root, name }) end
  local function wait_for(name)
    for _ = 1, 200 do
      if pandoc.path.exists(marker(name)) then return true end
      pandoc.pipe('sleep', { '0.05' }, '')
    end
    return false
  end
  local note
  if PANDOC_STATE.input_files[1]:match('a%.md$') then
    note = pandoc.system.with_environment({ TAG_ENV = 'a', PATH = os.getenv('PATH') }, function()
      return pandoc.system.with_working_directory('sub', function()
        io.open(marker('entered'), 'w'):close()
        local seen = wait_for('checked')
        local tag = pandoc.pipe('./tag.sh', {}, '')
        local file = io.open('data.txt')
        local data = file:read('l')
        file:close()
        return tostring(seen) .. ' ' .. tag .. ' ' .. data
      end)
    end)
  else
    local seen = wait_for('entered')
    local tag = pandoc.pipe('./tag.sh', {}, '')
    local same = pandoc.system.get_working_directory() == root
    io.open(marker('checked'), 'w'):close()
    note = tostring(seen) .. ' ' .. tag .. ' ' .. tostring(same)
  end
  return pandoc.Pandoc({ pandoc.Plain(pandoc.Str(note)) })
end
";

#[cfg(unix)]
#[test]
fn a_parallel_worker_keeps_its_working_directory_and_environment_to_itself() {
    use std::os::unix::fs::PermissionsExt as _;
    let folder = Folder::new("parallel-directory");
    std::fs::create_dir_all(folder.0.join("sub")).expect("the folder is made");
    for (file, text) in [
        ("a.md", "a\n"),
        ("b.md", "b\n"),
        ("f.lua", DIRECTORY_FILTER),
        (
            "tag.sh",
            tool_path::sh_script("printf root${TAG_ENV}\n").as_str(),
        ),
        (
            "sub/tag.sh",
            tool_path::sh_script("printf sub${TAG_ENV}\n").as_str(),
        ),
        ("sub/data.txt", "inner\n"),
    ] {
        let path = folder.0.join(file);
        std::fs::write(&path, text).expect("the file is written");
        if file.ends_with(".sh") {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("the script is executable");
        }
    }
    let output = Command::new(program())
        .args([
            "build",
            "-j",
            "2",
            "--no-cache",
            "a.md",
            "b.md",
            "-L",
            "f.lua",
            "-t",
            "plain",
            "--output-dir",
            "out",
        ])
        .current_dir(&folder.0)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", &folder.0)
        .output()
        .expect("the program runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let read = |file: &str| std::fs::read_to_string(folder.0.join(file)).unwrap_or_default();
    assert_eq!(
        (
            read("out/a.txt"),
            read("out/b.txt"),
            folder.0.join("sub/out").exists()
        ),
        (
            "true suba inner\n".to_owned(),
            "true root true\n".to_owned(),
            false
        )
    );
}
