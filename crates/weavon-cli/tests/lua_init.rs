//! `init.lua` of the data folder runs at the start of each filter, custom
//! reader and custom writer. Each expected result in compat mode is the
//! output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> for the same command line.

#![cfg(feature = "lua")]
#![allow(clippy::unwrap_used, reason = "a failed step stops the test")]

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

mod eol;

const INIT: &str = "io.stderr:write('init\\n')\ngreeting = function() return 'from init.lua' end\n";
const FILTER: &str =
    "function Pandoc(doc) doc.blocks:insert(pandoc.Para(greeting())) return doc end\n";
const HTML: &str = "<h1 id=\"hi\">Hi</h1>\n<p>from init.lua</p>\n";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Work {
        let dir =
            std::env::temp_dir().join(format!("weavon-lua-init-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let work = Work(dir);
        work.write("in.md", "# Hi\n");
        work.write("filter.lua", FILTER);
        work
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_owned()
    }

    fn run(&self, mode: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_weavon"));
        command
            .args(args)
            .current_dir(&self.0)
            .env("WEAVON_COMPAT", mode)
            .env("HOME", self.0.join("home"))
            .env_remove("APPDATA")
            .env_remove("USERPROFILE")
            .env_remove("XDG_DATA_HOME")
            .env_remove("PANDOC_USER_DATA_DIR")
            .env_remove("PANDOC_DATA_DIRS")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    fn compat(&self, args: &[&str]) -> Output {
        self.run("pandoc", args, &[])
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[test]
fn a_filter_sees_the_globals_of_init_lua() {
    let work = Work::new("filter");
    work.write("dd/init.lua", INIT);
    let output = work.compat(&["--data-dir=dd", "in.md", "-L", "filter.lua", "-t", "html"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), eol::native(HTML));
    assert_eq!(text(&output.stderr), eol::native("init\n"));
}

#[test]
fn each_filter_reader_and_writer_runs_init_lua_in_its_own_state() {
    let work = Work::new("each");
    work.write(
        "dd/init.lua",
        "COUNT = (COUNT or 0) + 1\nio.stderr:write('init ', COUNT, '\\n')\ngreeting = function() return 'g' end\n",
    );
    work.write(
        "reader.lua",
        "function Reader(input) return pandoc.Pandoc({pandoc.Para(greeting())}) end\n",
    );
    work.write(
        "writer.lua",
        "function Writer(doc) return pandoc.utils.stringify(doc) .. greeting() .. '\\n' end\n",
    );
    work.write(
        "nested.lua",
        "function Pandoc(doc) return pandoc.utils.run_lua_filter(doc, 'filter.lua') end\n",
    );
    let output = work.compat(&[
        "--data-dir=dd",
        "-f",
        "reader.lua",
        "in.md",
        "-L",
        "filter.lua",
        "-L",
        "nested.lua",
        "-t",
        "writer.lua",
    ]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), eol::native("gggg\n"));
    assert_eq!(
        text(&output.stderr),
        eol::native("init 1\ninit 1\ninit 1\ninit 1\n")
    );
}

#[test]
fn init_lua_runs_before_format_and_the_options_are_set() {
    let work = Work::new("globals");
    work.write(
        "dd/init.lua",
        "io.stderr:write(tostring(FORMAT), ' ', tostring(PANDOC_SCRIPT_FILE), ' ', tostring(PANDOC_READER_OPTIONS), ' ', tostring(PANDOC_WRITER_OPTIONS), ' ', PANDOC_STATE.user_data_dir, '\\n')\nFORMAT = 'f'\nPANDOC_SCRIPT_FILE = 's'\nPANDOC_STATE = 'state'\nKEPT = 'kept'\n",
    );
    work.write(
        "peek.lua",
        "function Pandoc(doc) io.stderr:write(FORMAT, ' ', PANDOC_SCRIPT_FILE, ' ', PANDOC_STATE, ' ', KEPT, '\\n') end\n",
    );
    let output = work.compat(&["--data-dir=dd", "in.md", "-L", "peek.lua", "-t", "html"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        text(&output.stderr),
        eol::native("nil nil nil nil dd\nhtml peek.lua state kept\n")
    );
}

#[test]
fn init_lua_comes_from_the_first_data_folder_that_has_it() {
    let work = Work::new("folders");
    for folder in ["dd", "home/.local/share/pandoc", "xdg/pandoc", "extra"] {
        work.write(
            &format!("{folder}/init.lua"),
            format!("io.stderr:write('{folder}\\n')\n"),
        );
    }
    work.write("dir/init.lua/x", "");
    let filter = ["in.md", "-L", "filter.lua", "-t", "html"];
    let stderr = |args: &[&str], env: &[(&str, &str)]| {
        let output = work.run("pandoc", args, env);
        text(&output.stderr)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let with = |first: &'static str| [&[first][..], &filter].concat();
    let extra = work.path("extra");
    let xdg = work.path("xdg");
    assert_eq!(stderr(&with("--data-dir=dd"), &[]), "dd");
    assert_eq!(stderr(&filter, &[]), "home/.local/share/pandoc");
    assert_eq!(stderr(&filter, &[("XDG_DATA_HOME", &xdg)]), "xdg/pandoc");
    assert_eq!(
        stderr(&with("--data-dir=none"), &[("PANDOC_DATA_DIRS", &extra)]),
        "extra"
    );
    assert_eq!(
        stderr(&with("--data-dir=dd"), &[("PANDOC_DATA_DIRS", &extra)]),
        "dd"
    );
    assert_eq!(
        stderr(&with("--data-dir=dir"), &[("PANDOC_DATA_DIRS", &extra)]),
        "extra"
    );
}

#[cfg(windows)]
#[test]
fn init_lua_prefers_roaming_data_then_the_user_profile_over_home() {
    let work = Work::new("windows-folders");
    for (folder, name) in [
        ("roaming/pandoc", "roaming"),
        ("profile/.local/share/pandoc", "profile"),
        ("home/.local/share/pandoc", "home"),
    ] {
        work.write(
            &format!("{folder}/init.lua"),
            format!("greeting = function() return '{name}' end"),
        );
    }
    let roaming = work.path("roaming");
    let profile = work.path("profile");
    let filter = ["in.md", "-L", "filter.lua", "-t", "plain"];
    let greeting = |env: &[(&str, &str)]| {
        let output = work.run("pandoc", &filter, env);
        assert!(output.status.success(), "{output:?}");
        text(&output.stdout).lines().next_back().unwrap().to_owned()
    };
    assert_eq!(
        greeting(&[("APPDATA", &roaming), ("USERPROFILE", &profile)]),
        "roaming"
    );
    assert_eq!(greeting(&[("USERPROFILE", &profile)]), "profile");
    assert_eq!(greeting(&[]), "home");
}

#[test]
fn an_error_in_init_lua_stops_the_script_that_runs_it() {
    let work = Work::new("error");
    work.write("dd/init.lua", "error(\"boom\")\n");
    work.write("writer.lua", "function Writer(doc) return '' end\n");
    let output = work.compat(&["--data-dir=dd", "in.md", "-L", "filter.lua", "-t", "html"]);
    assert_eq!(output.status.code(), Some(83));
    assert_eq!(
        text(&output.stderr),
        "Error running filter 'filter.lua':\nCouldn't load 'init.lua':\n[string \"error(\"boom\")...\"]:1: boom\n"
    );
    let output = work.compat(&["--data-dir=dd", "in.md", "-t", "writer.lua"]);
    assert_eq!(output.status.code(), Some(84));
    assert_eq!(
        text(&output.stderr),
        "Error running Lua:\nCouldn't load 'init.lua':\n[string \"error(\"boom\")...\"]:1: boom\n"
    );
}

#[test]
fn a_binary_init_lua_runs_and_a_nul_byte_ends_the_chunk_name() {
    let work = Work::new("bytes");
    work.write("dd/init.lua", "");
    work.write(
        "dump.lua",
        "local f = io.open(arg[1], 'wb') f:write(string.dump(load('INIT_RAN = \\'binary\\''))) f:close()\n",
    );
    work.write(
        "peek.lua",
        "function Pandoc(doc) doc.blocks:insert(pandoc.Para(tostring(INIT_RAN))) return doc end\n",
    );
    let output = work.compat(&["lua", "dump.lua", "dd/init.lua"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let args = ["--data-dir=dd", "in.md", "-L", "peek.lua", "-t", "plain"];
    let output = work.compat(&args);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), eol::native("Hi\n\nbinary\n"));
    work.write("dd/init.lua", b"INIT_RAN = 1 -- a\0b\nerror('boom')\n");
    let output = work.compat(&args);
    assert_eq!(output.status.code(), Some(83));
    assert_eq!(
        text(&output.stderr),
        "Error running filter 'peek.lua':\nCouldn't load 'init.lua':\n[string \"INIT_RAN = 1 -- a\"]:2: boom\n"
    );
}

#[cfg(unix)]
#[test]
fn an_init_lua_that_cannot_be_read_gives_the_error_of_the_oracle() {
    use std::os::unix::fs::PermissionsExt;
    let work = Work::new("unreadable");
    work.write("dd/init.lua", INIT);
    work.write(
        "reader.lua",
        "function Reader(input) return pandoc.Pandoc({}) end\n",
    );
    let init = PathBuf::from(work.path("dd/init.lua"));
    std::fs::set_permissions(&init, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&init).is_ok() {
        return;
    }
    let output = work.compat(&["--data-dir=dd", "in.md", "-L", "filter.lua", "-t", "html"]);
    assert_eq!(output.status.code(), Some(83));
    assert_eq!(
        text(&output.stderr),
        "Error running filter 'filter.lua':\nPandocIOError \"dd/init.lua\" dd/init.lua: withBinaryFile: permission denied (Permission denied)\n"
    );
    let output = work.compat(&["--data-dir=dd", "-f", "reader.lua", "in.md"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        text(&output.stderr),
        "dd/init.lua: withBinaryFile: permission denied (Permission denied)\n"
    );
}

#[test]
fn compat_sandbox_runs_init_lua_and_native_sandbox_does_not() {
    let work = Work::new("sandbox");
    work.write("dd/init.lua", INIT);
    let args = [
        "--data-dir=dd",
        "in.md",
        "--sandbox",
        "-L",
        "filter.lua",
        "-t",
        "html",
    ];
    let output = work.compat(&args);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), eol::native(HTML));
    let output = work.run("native", &args, &[]);
    assert_eq!(output.status.code(), Some(83), "{output:?}");
    assert!(text(&output.stderr).contains("attempt to call a nil value (global 'greeting')"));
}

#[test]
fn native_mode_runs_init_lua() {
    let work = Work::new("native");
    work.write("dd/init.lua", INIT);
    let output = work.run(
        "native",
        &["--data-dir=dd", "in.md", "-L", "filter.lua", "-t", "html"],
        &[],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), eol::native(HTML));
}

#[test]
fn pandoc_lua_does_not_run_init_lua() {
    let work = Work::new("interpreter");
    work.write("home/.local/share/pandoc/init.lua", INIT);
    let output = work.compat(&["lua", "-e", "print(greeting == nil)"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), eol::native("true\n"));
    assert!(output.stderr.is_empty(), "{output:?}");
}
