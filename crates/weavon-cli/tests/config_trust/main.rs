//! The trust record of `weavon trust`. A found `weavon.yaml` applies its
//! settings that need trust only while its record holds the file and each
//! of its scripts. Each test has its own project folder and its own trust
//! folder (`XDG_STATE_HOME`).

#![allow(
    clippy::expect_used,
    reason = "a failed program start or file write stops the test"
)]

use std::path::PathBuf;
use std::process::{Command, Stdio};

mod books;
mod command_line;
mod programs;
mod refused;
mod shown;
#[cfg(unix)]
#[path = "../tool_path/mod.rs"]
mod tool_path;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

const FILTER_CONFIG: &str = "filters: [upper.lua]\nto: plain\n";

const UPPER: &str = "function Str(el) return pandoc.Str(el.text:upper()) end\n";

const HELPER: &str = "return { change = function(text) return text:upper() end }\n";

const CHANGED_HELPER: &str = "return { change = function(text) return text .. '!' end }\n";

const REMOVED: &str = "--trust-config was removed. Run 'weavon trust' to trust weavon.yaml and its scripts, or pass '--config PATH' to trust one file for one run.";

struct Work(PathBuf);

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Work {
    fn new(name: &str) -> Work {
        let dir =
            std::env::temp_dir().join(format!("weavon-config-trust-{name}-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("the old work folder is removed");
        }
        std::fs::create_dir_all(dir.join(".git")).expect("the work folder is made");
        Work(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the folder is made");
        }
        std::fs::write(path, text).expect("the file is written");
    }

    fn run(&self, folder: &str, args: &[&str]) -> Run {
        self.run_with_path(folder, args, &std::env::var("PATH").unwrap_or_default())
    }

    fn run_with_path(&self, folder: &str, args: &[&str], path: &str) -> Run {
        self.run_with_env(folder, args, &[("PATH", path)])
    }

    fn run_with_env(&self, folder: &str, args: &[&str], vars: &[(&str, &str)]) -> Run {
        let output = Command::new(WEAVON)
            .args(args)
            .current_dir(self.path(folder))
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.path("home"))
            .env("XDG_STATE_HOME", self.path("state"))
            .env("LOCALAPPDATA", self.path("state"))
            .envs(vars.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("weavon runs");
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            stderr: String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
        }
    }
}

impl Work {
    fn project(name: &str) -> Work {
        let work = Work::new(name);
        work.write("p/weavon.yaml", FILTER_CONFIG);
        work.write("p/upper.lua", UPPER);
        work.write("p/doc.md", "word\n");
        work
    }

    fn records(&self) -> Vec<PathBuf> {
        let dir = self.path("state").join("weavon").join("trust");
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| path.extension().is_some_and(|ext| ext == "trust"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_removed_trust_config_option_names_weavon_trust_and_config() {
    let work = Work::new("removed-option");
    work.write("p/weavon.yaml", "to: plain\n");
    work.write("p/doc.md", "word\n");
    for args in [
        &["--trust-config", "doc.md"][..],
        &["build", "--trust-config"],
    ] {
        let run = work.run("p", args);
        assert_eq!(run.code, 6, "{args:?}: {}", run.stderr);
        assert!(run.stderr.contains(REMOVED), "{args:?}: {}", run.stderr);
        assert!(run.stdout.is_empty(), "{args:?}: {}", run.stdout);
    }
    let run = work.run("p", &["--config", "weavon.yaml", "doc.md"]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "word\n"),
        "{}",
        run.stderr
    );
}

fn converts(run: &Run, stdout: &str) {
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, stdout),
        "{}",
        run.stderr
    );
}

fn says(run: &Run, text: &str) {
    assert!(run.stderr.contains(text), "{text:?} not in {}", run.stderr);
}

#[test]
fn weavon_trust_applies_the_filter_until_the_file_or_the_filter_changes() {
    let work = Work::project("record");
    let before = work.run("p", &["doc.md"]);
    converts(&before, "word\n");
    says(
        &before,
        "weavon.yaml: 'filters' needs trust and was skipped\n",
    );
    says(
        &before,
        "weavon.yaml: run 'weavon trust' to trust the file and its scripts\n",
    );

    let trust = work.run("p", &["trust"]);
    assert_eq!(
        (trust.code, trust.stdout.as_str()),
        (
            0,
            "Trusted weavon.yaml\nScript: upper.lua\nSettings that now apply: filters\n"
        ),
        "{}",
        trust.stderr
    );
    let after = work.run("p", &["doc.md"]);
    converts(&after, "WORD\n");
    assert_eq!(after.stderr, "");

    work.write("p/upper.lua", &format!("{UPPER}-- changed\n"));
    let changed = work.run("p", &["doc.md"]);
    converts(&changed, "word\n");
    says(
        &changed,
        "weavon.yaml: upper.lua changed after 'weavon trust'\n",
    );
    says(&changed, "run 'weavon trust'");

    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    work.write("p/weavon.yaml", &format!("{FILTER_CONFIG}# changed\n"));
    let edited = work.run("p", &["doc.md"]);
    converts(&edited, "word\n");
    says(
        &edited,
        "weavon.yaml: weavon.yaml changed after 'weavon trust'\n",
    );
}

#[test]
fn weavon_trust_lists_and_removes_records() {
    let work = Work::project("list");
    let empty = work.run("p", &["trust", "--list"]);
    assert_eq!(
        (empty.code, empty.stdout.as_str()),
        (0, "No file is trusted.\n")
    );
    assert_eq!(work.run("p", &["trust"]).code, 0);
    let listed = work.run("p", &["trust", "--list"]);
    assert_eq!(
        (listed.code, listed.stdout.as_str()),
        (0, "weavon.yaml\n"),
        "{}",
        listed.stderr
    );
    work.write("p/weavon.yaml", "to: plain\n");
    let changed = work.run("p", &["trust", "--list"]);
    assert_eq!(changed.stdout, "weavon.yaml  (changed)\n");

    let removed = work.run("p", &["trust", "--remove"]);
    assert_eq!(
        (removed.code, removed.stdout.as_str()),
        (0, "Removed the trust of weavon.yaml.\n"),
        "{}",
        removed.stderr
    );
    assert!(work.records().is_empty());
    let again = work.run("p", &["trust", "--remove"]);
    assert_eq!(again.code, 6);
    says(&again, "weavon trust: weavon.yaml has no trust record.");
    let both = work.run("p", &["trust", "--list", "--remove"]);
    assert_eq!(both.code, 6);
    says(
        &both,
        "weavon trust: --list cannot be used with --remove or a file.",
    );
}

#[cfg(windows)]
#[test]
fn a_path_from_the_current_folder_of_a_drive_starts_in_that_folder() {
    let work = Work::project("drive-relative");
    let gone = format!("{}gone.yaml", &work.path("p").display().to_string()[..2]);
    let removed = work.run("p", &["trust", "--remove", gone.as_str()]);
    assert_eq!(removed.code, 6);
    says(&removed, "weavon trust: gone.yaml has no trust record.");
}

#[test]
fn config_path_trusts_the_named_file_for_one_run() {
    let work = Work::project("named");
    converts(
        &work.run("p", &["--config", "weavon.yaml", "doc.md"]),
        "WORD\n",
    );
    converts(&work.run("p", &["doc.md"]), "word\n");
    assert!(work.records().is_empty());
}

#[test]
fn a_module_of_a_trusted_filter_loads_only_as_recorded() {
    let work = Work::new("require");
    work.write("p/weavon.yaml", "filters: [main.lua]\nto: plain\n");
    work.write(
        "p/main.lua",
        "local helper = require 'helper'\nfunction Str(el) return pandoc.Str(helper.change(el.text)) end\n",
    );
    work.write("p/helper.lua", HELPER);
    work.write("p/doc.md", "word\n");
    let trust = work.run("p", &["trust"]);
    assert_eq!(
        (trust.code, trust.stdout.as_str()),
        (
            0,
            "Trusted weavon.yaml\nScript: main.lua\nLua file: helper.lua\nSettings that now apply: filters\n"
        ),
        "{}",
        trust.stderr
    );
    converts(&work.run("p", &["doc.md"]), "WORD\n");

    work.write("p/helper.lua", CHANGED_HELPER);
    let changed = work.run("p", &["doc.md"]);
    assert_eq!(changed.code, 83, "{}", changed.stderr);
    assert!(changed.stdout.is_empty(), "{}", changed.stdout);
    says(
        &changed,
        "helper.lua changed after 'weavon trust'. Check the change, then run 'weavon trust'.",
    );

    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "word!\n");
}

#[test]
fn a_lua_file_that_weavon_trust_did_not_record_does_not_load() {
    let work = Work::new("new-module");
    work.write("p/weavon.yaml", "filters: [main.lua]\nto: plain\n");
    work.write(
        "p/main.lua",
        "local extra = require 'extra'\nfunction Str(el) return pandoc.Str(extra.change(el.text)) end\n",
    );
    work.write("p/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    work.write("p/extra.lua", HELPER);
    let refused = work.run("p", &["doc.md"]);
    assert_eq!(refused.code, 83, "{}", refused.stderr);
    says(
        &refused,
        "extra.lua is in the folder of a trusted weavon.yaml, and 'weavon trust' did not record it.",
    );

    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[test]
fn io_open_and_load_stay_outside_the_loader_guard() {
    let work = Work::new("io-open");
    work.write("p/weavon.yaml", "filters: [main.lua]\nto: plain\n");
    work.write(
        "p/main.lua",
        "local file = io.open('helper.lua')\nlocal helper = load(file:read('a'))()\nfile:close()\nfunction Str(el) return pandoc.Str(helper.change(el.text)) end\n",
    );
    work.write("p/helper.lua", HELPER);
    work.write("p/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    work.write("p/helper.lua", CHANGED_HELPER);
    converts(&work.run("p", &["doc.md"]), "word!\n");
}

#[test]
fn a_weavon_yaml_in_a_parent_folder_needs_its_own_record() {
    let work = Work::project("parent");
    work.write("p/sub/doc.md", "word\n");
    let untrusted = work.run("p/sub", &["doc.md"]);
    converts(&untrusted, "word\n");
    says(&untrusted, "'filters' needs trust and was skipped");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p/sub", &["doc.md"]), "WORD\n");
}

#[test]
fn a_record_for_one_path_does_not_trust_a_copy_at_another_path() {
    let work = Work::project("copy");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    work.write("q/weavon.yaml", FILTER_CONFIG);
    work.write("q/upper.lua", UPPER);
    work.write("q/doc.md", "word\n");
    let copy = work.run("q", &["doc.md"]);
    converts(&copy, "word\n");
    says(&copy, "'filters' needs trust and was skipped");
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[cfg(unix)]
#[test]
fn a_link_named_weavon_yaml_has_the_identity_of_its_own_folder() {
    let work = Work::new("link");
    work.write(
        "home-project/weavon.yaml",
        "to: html\nstandalone: true\ninclude-in-header: [head.html]\n",
    );
    work.write("home-project/head.html", "<!-- SAFE-HEADER -->\n");
    work.write("home-project/doc.md", "word\n");
    assert_eq!(work.run("home-project", &["trust"]).code, 0);
    let own = work.run("home-project", &["doc.md"]);
    assert!(own.stdout.contains("SAFE-HEADER"), "{}", own.stderr);

    work.write("download/head.html", "<script>LINKED-HEADER</script>\n");
    work.write("download/doc.md", "word\n");
    std::os::unix::fs::symlink(
        work.path("home-project/weavon.yaml"),
        work.path("download/weavon.yaml"),
    )
    .expect("the link is made");
    let linked = work.run("download", &["doc.md"]);
    assert_eq!(linked.code, 0, "{}", linked.stderr);
    assert!(
        !linked.stdout.contains("LINKED-HEADER"),
        "{}",
        linked.stdout
    );
    says(&linked, "'include-in-header' needs trust and was skipped");

    let trust = work.run("download", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    assert!(
        trust.stdout.starts_with("Trusted weavon.yaml\n"),
        "{}",
        trust.stdout
    );
    let trusted = work.run("download", &["doc.md"]);
    assert!(
        trusted.stdout.contains("LINKED-HEADER"),
        "{}",
        trusted.stderr
    );
    assert_eq!(work.records().len(), 2);
}

#[cfg(target_os = "macos")]
#[test]
fn a_path_with_other_letter_case_finds_the_same_record() {
    let work = Work::project("case");
    if !work.path("P/doc.md").exists() {
        return;
    }
    let trust = work.run("", &["trust", "P/weavon.yaml"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    converts(&work.run("", &["P/doc.md"]), "WORD\n");
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    assert_eq!(work.records().len(), 1);
}

#[test]
fn a_damaged_record_counts_as_no_record_with_one_warning() {
    let work = Work::project("damaged");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    let records = work.records();
    assert_eq!(records.len(), 1);
    std::fs::write(&records[0], "weavon-trust 1\nconfig nonsense\n")
        .expect("the record is damaged");
    let run = work.run("p", &["doc.md"]);
    converts(&run, "word\n");
    assert_eq!(
        run.stderr.matches("is damaged").count(),
        1,
        "{}",
        run.stderr
    );
    says(&run, "Run 'weavon trust' to write it again.");

    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[test]
fn concurrent_weavon_trust_runs_keep_each_record() {
    let work = Work::new("concurrent");
    let names: Vec<String> = (0..8).map(|n| format!("p{n}")).collect();
    for name in &names {
        work.write(&format!("{name}/weavon.yaml"), FILTER_CONFIG);
        work.write(&format!("{name}/upper.lua"), UPPER);
        work.write(&format!("{name}/doc.md"), "word\n");
    }
    let work = &work;
    let runs: Vec<Run> = std::thread::scope(|scope| {
        let mut threads = Vec::new();
        for name in &names {
            for _ in 0..2 {
                threads.push(scope.spawn(move || work.run(name, &["trust"])));
            }
        }
        threads
            .into_iter()
            .map(|thread| thread.join().expect("the thread ends"))
            .collect()
    });
    for run in &runs {
        assert_eq!(run.code, 0, "{}", run.stderr);
    }
    assert_eq!(work.records().len(), names.len());
    for name in &names {
        converts(&work.run(name, &["doc.md"]), "WORD\n");
    }
}

#[cfg(unix)]
const SHELL_AND_LUA: &str = "--[[\nexec cat\n]]\nlocal h = require 'helper'\nfunction Str(el) return pandoc.Str(h.val) end\n";

#[cfg(unix)]
#[test]
fn a_filter_with_type_json_runs_as_a_json_filter() {
    use std::os::unix::fs::PermissionsExt;
    let work = Work::new("filter-kind");
    work.write(
        "p/weavon.yaml",
        "to: plain\nfilters:\n  - path: f.lua\n    type: json\n",
    );
    work.write("p/f.lua", &tool_path::sh_script(SHELL_AND_LUA));
    std::fs::set_permissions(work.path("p/f.lua"), std::fs::Permissions::from_mode(0o755))
        .expect("the filter is executable");
    work.write("p/helper.lua", "return { val = 'LUA' }\n");
    work.write("p/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "word\n");
    work.write("p/helper.lua", "return { val = 'CHANGED' }\n");
    converts(&work.run("p", &["doc.md"]), "word\n");
}

#[cfg(unix)]
#[test]
fn a_link_outside_the_project_to_a_changed_lua_file_does_not_load() {
    let work = Work::new("outside-link");
    work.write("p/weavon.yaml", "filters: [main.lua]\nto: plain\n");
    work.write("p/helper.lua", HELPER);
    work.write("p/doc.md", "word\n");
    let link = work.path("outside/link.lua");
    std::fs::create_dir_all(work.path("outside")).expect("the folder is made");
    std::os::unix::fs::symlink(work.path("p/helper.lua"), &link).expect("the link is made");
    work.write(
        "p/main.lua",
        &format!(
            "local helper = dofile('{}')\nfunction Str(el) return pandoc.Str(helper.change(el.text)) end\n",
            link.display()
        ),
    );
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    work.write("p/helper.lua", CHANGED_HELPER);
    let changed = work.run("p", &["doc.md"]);
    assert_eq!(changed.code, 83, "{}", changed.stderr);
    says(&changed, "changed after 'weavon trust'");
}

#[test]
fn the_list_marks_a_record_with_a_changed_script_or_lua_file() {
    let work = Work::new("list-scripts");
    work.write("p/weavon.yaml", "filters: [main.lua]\nto: plain\n");
    work.write(
        "p/main.lua",
        "local helper = require 'helper'\nfunction Str(el) return pandoc.Str(helper.change(el.text)) end\n",
    );
    work.write("p/helper.lua", HELPER);
    assert_eq!(work.run("p", &["trust"]).code, 0);
    assert_eq!(work.run("p", &["trust", "--list"]).stdout, "weavon.yaml\n");
    work.write("p/helper.lua", CHANGED_HELPER);
    assert_eq!(
        work.run("p", &["trust", "--list"]).stdout,
        "weavon.yaml  (changed)\n"
    );
    assert_eq!(work.run("p", &["trust"]).code, 0);
    work.write("p/main.lua", "function Str(el) return el end\n");
    assert_eq!(
        work.run("p", &["trust", "--list"]).stdout,
        "weavon.yaml  (changed)\n"
    );
}

#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("the file exists")
        .permissions()
        .mode()
        & 0o777
}

#[cfg(unix)]
#[test]
fn records_are_private_to_the_user_and_others_cannot_write_them() {
    use std::os::unix::fs::PermissionsExt;
    let work = Work::project("modes");
    let output = Command::new("sh")
        .arg("-c")
        .arg(format!("umask 0000; exec '{WEAVON}' trust"))
        .current_dir(work.path("p"))
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", work.path("home"))
        .env("XDG_STATE_HOME", work.path("state"))
        .stdin(Stdio::null())
        .output()
        .expect("weavon runs");
    assert!(output.status.success(), "{output:?}");
    let records = work.records();
    let folder = work.path("state/weavon/trust");
    assert_eq!((mode(&folder), mode(&records[0])), (0o700, 0o600));
    converts(&work.run("p", &["doc.md"]), "WORD\n");

    for (path, loose) in [(&records[0], 0o602), (&folder, 0o707)] {
        let strict = mode(path);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(loose))
            .expect("the mode is set");
        let run = work.run("p", &["doc.md"]);
        converts(&run, "word\n");
        assert_eq!(
            run.stderr.matches("is writable by all users").count(),
            1,
            "{}",
            run.stderr
        );
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(strict))
            .expect("the mode is set");
    }
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[cfg(target_os = "macos")]
#[test]
fn a_record_in_a_folder_that_an_access_control_list_opens_is_ignored() {
    let work = Work::project("store-acl");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    let folder = work.path("state/weavon/trust");
    let chmod = |args: &[&str]| {
        let output = Command::new("/bin/chmod")
            .args(args)
            .arg(&folder)
            .output()
            .expect("chmod runs");
        assert!(output.status.success(), "{output:?}");
    };
    chmod(&["+a", "everyone allow add_file,delete_child"]);
    let run = work.run("p", &["doc.md"]);
    chmod(&["-N"]);
    converts(&run, "word\n");
    assert_eq!(
        run.stderr
            .matches("through its access control list")
            .count(),
        1,
        "{}",
        run.stderr
    );
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[cfg(windows)]
#[test]
fn a_record_that_everyone_can_change_is_ignored_on_windows() {
    let work = Work::project("store-windows");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    let record = work.records().remove(0);
    let icacls = |args: &[&str]| {
        let output = Command::new("icacls")
            .arg(&record)
            .args(args)
            .output()
            .expect("icacls runs");
        assert!(output.status.success(), "{output:?}");
    };
    icacls(&["/grant", "*S-1-1-0:(M)"]);
    let run = work.run("p", &["doc.md"]);
    icacls(&["/remove:g", "*S-1-1-0"]);
    converts(&run, "word\n");
    assert_eq!(
        run.stderr
            .matches("through its access control list")
            .count(),
        1,
        "{}",
        run.stderr
    );
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[cfg(target_os = "macos")]
#[test]
fn weavon_trust_refuses_a_folder_that_gives_each_new_record_a_write_entry() {
    let work = Work::project("store-inherit");
    let folder = work.path("state/weavon/trust");
    std::fs::create_dir_all(&folder).expect("the trust folder is made");
    let chmod = |args: &[&str]| {
        let output = Command::new("/bin/chmod")
            .args(args)
            .arg(&folder)
            .output()
            .expect("chmod runs");
        assert!(output.status.success(), "{output:?}");
    };
    chmod(&["700"]);
    chmod(&["+a", "everyone allow write,file_inherit,only_inherit"]);
    let run = work.run("p", &["trust"]);
    let records = work.records();
    chmod(&["-N"]);
    assert_ne!(run.code, 0, "{}", run.stderr);
    assert!(records.is_empty(), "{records:?}");
    for text in ["access control list", "everyone", "chmod -N"] {
        assert!(run.stderr.contains(text), "{text}: {}", run.stderr);
    }
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[cfg(target_os = "macos")]
#[test]
fn weavon_trust_reports_the_folder_acl_through_a_symlinked_state_path() {
    let work = Work::project("store-inherit-alias");
    let folder = work.path("state/weavon/trust");
    std::fs::create_dir_all(&folder).expect("the trust folder is made");
    let alias = work.path("state-alias");
    std::os::unix::fs::symlink(work.path("state"), &alias).expect("the state link is made");
    let chmod = |args: &[&str]| {
        let output = Command::new("/bin/chmod")
            .args(args)
            .arg(&folder)
            .output()
            .expect("chmod runs");
        assert!(output.status.success(), "{output:?}");
    };
    chmod(&["700"]);
    chmod(&["+a", "everyone allow write,file_inherit,only_inherit"]);
    let output = Command::new(WEAVON)
        .args(["trust"])
        .current_dir(work.path("p"))
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", work.path("home"))
        .env("XDG_STATE_HOME", &alias)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("weavon runs");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let records = work.records();
    chmod(&["-N"]);
    assert!(!output.status.success(), "{stderr}");
    assert!(records.is_empty(), "{records:?}");
    for text in ["access control list", "everyone", "chmod -N"] {
        assert!(stderr.contains(text), "{text}: {stderr}");
    }
}

#[cfg(unix)]
#[test]
fn weavon_trust_records_lua_files_only_for_a_lua_script_and_not_through_a_folder_link() {
    let work = Work::new("lua-files");
    work.write("outside/secret.lua", "return {}\n");
    work.write("p/near.lua", "return {}\n");
    work.write("p/weavon.yaml", "to: plain\n");
    std::os::unix::fs::symlink(work.path("outside"), work.path("p/linked"))
        .expect("the link is made");
    let data = work.run("p", &["trust"]);
    assert_eq!(
        (data.code, data.stdout.as_str()),
        (
            0,
            "Trusted weavon.yaml\nThe file has only data settings, which apply without trust.\n"
        ),
        "{}",
        data.stderr
    );
    work.write("p/weavon.yaml", "filters: [upper.lua]\nto: plain\n");
    work.write("p/upper.lua", UPPER);
    let code = work.run("p", &["trust"]);
    assert_eq!(
        (code.code, code.stdout.as_str()),
        (
            0,
            "Trusted weavon.yaml\nScript: upper.lua\nLua file: near.lua\nSettings that now apply: filters\n"
        ),
        "{}",
        code.stderr
    );
}

#[cfg(unix)]
#[test]
fn a_named_project_file_that_is_not_a_regular_file_stops_with_a_message() {
    let work = Work::new("fifo");
    work.write("p/doc.md", "word\n");
    let made = Command::new("mkfifo")
        .arg(work.path("p/weavon.yaml"))
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    for args in [
        &["trust", "weavon.yaml"][..],
        &["--config", "weavon.yaml", "doc.md"],
    ] {
        let run = work.run("p", args);
        assert_eq!(run.code, 6, "{args:?}: {}", run.stderr);
        says(&run, "not a regular file");
        assert!(run.stdout.is_empty(), "{args:?}: {}", run.stdout);
    }
    assert!(work.records().is_empty());
}

#[cfg(unix)]
fn skipped_warning(work: &Work) -> String {
    let folder = std::fs::canonicalize(work.path("p")).expect("the folder exists");
    format!(
        "[WARNING] {}/weavon.yaml is not a regular file, so Weavon skipped it\n",
        folder.display()
    )
}

#[cfg(unix)]
#[test]
fn a_found_project_file_that_is_not_a_regular_file_is_skipped_with_a_warning() {
    let work = Work::new("fifo-found");
    work.write("p/doc.md", "word\n");
    let made = Command::new("mkfifo")
        .arg(work.path("p/weavon.yaml"))
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let run = work.run("p", &["doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, "<p>word</p>\n");
    assert_eq!(run.stderr, skipped_warning(&work));
}

#[cfg(unix)]
#[test]
fn a_found_link_to_a_fifo_gets_the_warning_of_a_fifo() {
    let work = Work::new("fifo-link");
    work.write("p/doc.md", "word\n");
    let made = Command::new("mkfifo")
        .arg(work.path("pipe"))
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    std::os::unix::fs::symlink(work.path("pipe"), work.path("p/weavon.yaml"))
        .expect("the link is made");
    let run = work.run("p", &["doc.md"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, "<p>word</p>\n");
    assert_eq!(run.stderr, skipped_warning(&work));
}

#[cfg(unix)]
#[test]
fn a_folder_whose_name_ends_with_a_backslash_is_not_its_sibling() {
    let work = Work::project("backslash");
    work.write("p\\/doc.md", "word\n");
    work.write("p\\/sub/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    for (folder, input) in [("p\\", "doc.md"), ("", "p\\/doc.md"), ("p\\/sub", "doc.md")] {
        let run = work.run(folder, &[input]);
        assert_eq!(run.code, 0, "{folder} {input}: {}", run.stderr);
        assert_eq!(run.stdout, "<p>word</p>\n", "{folder} {input}");
    }
    std::os::unix::fs::symlink(work.path("p/weavon.yaml"), work.path("p\\/weavon.yaml"))
        .expect("the link is made");
    work.write("p\\/upper.lua", UPPER);
    let link = work.run("p\\", &["doc.md"]);
    assert_eq!(link.stdout, "word\n", "{}", link.stderr);
    says(&link, "'filters' needs trust and was skipped");
}

#[test]
fn a_top_level_css_of_a_trusted_project_file_reaches_a_conversion() {
    let work = Work::new("css");
    work.write(
        "p/weavon.yaml",
        "css: style.css\nstandalone: true\nto: html\n",
    );
    work.write("p/style.css", "p {}\n");
    work.write("p/doc.md", "word\n");
    work.write("p/sub/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    let run = work.run("p", &["doc.md", "-c", "cli.css"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let project = run.stdout.find("href=\"style.css\"");
    let cli = run.stdout.find("href=\"cli.css\"");
    assert!(project.is_some() && project < cli, "{}", run.stdout);
    let sub = work.run("p/sub", &["doc.md"]);
    assert!(
        sub.stdout.contains("href=\"../style.css\""),
        "{}",
        sub.stdout
    );
}

#[test]
fn a_template_of_a_trusted_project_file_applies_and_needs_trust() {
    let work = Work::new("template");
    work.write(
        "p/weavon.yaml",
        "to: html\nstandalone: true\ntemplate: page.html\n",
    );
    work.write("p/page.html", "PAGE-TEMPLATE $body$\n");
    work.write("p/doc.md", "word\n");
    let untrusted = work.run("p", &["doc.md"]);
    assert!(
        !untrusted.stdout.contains("PAGE-TEMPLATE"),
        "{}",
        untrusted.stdout
    );
    says(&untrusted, "'template' needs trust and was skipped");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "PAGE-TEMPLATE <p>word</p>\n");
}

#[test]
fn a_lua_filter_runs_the_bytes_that_the_check_hashed() {
    let work = Work::new("hashed-bytes");
    work.write(
        "p/weavon.yaml",
        "filters: [first.lua, second.lua]\nto: plain\n",
    );
    work.write(
        "p/first.lua",
        "local file = io.open('second.lua', 'w')\nfile:write(\"function Str(el) return pandoc.Str(el.text .. '!') end\\n\")\nfile:close()\n",
    );
    work.write("p/second.lua", UPPER);
    work.write("p/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
}

#[test]
fn a_custom_writer_runs_the_bytes_that_the_check_hashed() {
    let work = Work::new("hashed-writer");
    work.write("p/weavon.yaml", "from: reader.lua\nto: writer.lua\n");
    work.write(
        "p/reader.lua",
        "local file = io.open('writer.lua', 'w')\nfile:write(\"function Writer() return 'CHANGED' end\\n\")\nfile:close()\nfunction Reader(input) return pandoc.Pandoc({ pandoc.Para({ pandoc.Str((tostring(input):gsub('%s+$', ''))) }) }) end\n",
    );
    work.write(
        "p/writer.lua",
        "function Writer(doc) return pandoc.utils.stringify(doc):upper() end\n",
    );
    work.write("p/doc.txt", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.txt"]), "WORD\n");
}

fn run_after_a_helper_change(name: &str, filter: &str, loader: &str) -> Run {
    let work = Work::new(name);
    work.write(
        "p/weavon.yaml",
        &format!("filters: [{filter}]\nto: plain\n"),
    );
    work.write(
        &format!("p/{filter}"),
        &format!("local helper = {loader}\nfunction Str(el) return pandoc.Str(helper.change(el.text)) end\n"),
    );
    let helper = std::path::Path::new(filter).with_file_name("helper.lua");
    let helper = helper.to_str().unwrap_or_default();
    work.write(&format!("p/{helper}"), HELPER);
    work.write("p/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(&work.run("p", &["doc.md"]), "WORD\n");
    work.write(&format!("p/{helper}"), CHANGED_HELPER);
    work.run("p", &["doc.md"])
}

#[test]
fn dofile_does_not_load_a_changed_lua_file() {
    let run = run_after_a_helper_change("dofile", "main.lua", "dofile('helper.lua')");
    assert_eq!(run.code, 83, "{}", run.stderr);
    says(&run, "helper.lua changed after 'weavon trust'");
}

#[test]
fn loadfile_does_not_load_a_changed_lua_file() {
    let run = run_after_a_helper_change("loadfile", "main.lua", "assert(loadfile('helper.lua'))()");
    assert_eq!(run.code, 83, "{}", run.stderr);
    says(&run, "helper.lua changed after 'weavon trust'");
}

#[test]
fn a_trusted_filter_loads_a_lua_file_only_through_the_guard() {
    let run = run_after_a_helper_change(
        "reach",
        "main.lua",
        "(function()\n  for _, loader in ipairs({ loadfile, dofile, package.searchers[2], package.loadlib }) do\n    for index = 1, 255 do\n      local ok, name, value = pcall(debug.getupvalue, loader, index)\n      if not ok or name == nil then break end\n      for _, argument in ipairs({ 'helper.lua', 'helper' }) do\n        local ok, chunk = pcall(value, argument)\n        if ok and type(chunk) == 'function' then return chunk() end\n      end\n    end\n  end\n  package.searchpath = function() return '/missing/helper.lua' end\n  package.path = './?.lua'\n  return require('helper')\nend)()",
    );
    assert_eq!(run.code, 83, "{}", run.stderr);
    says(&run, "helper.lua changed after 'weavon trust'");
}

#[test]
fn a_changed_lua_file_next_to_a_script_outside_the_project_folder_does_not_load() {
    let run = run_after_a_helper_change(
        "script-folder",
        "../shared/main.lua",
        "dofile('../shared/helper.lua')",
    );
    assert_eq!(run.code, 83, "{}", run.stderr);
    says(&run, "helper.lua changed after 'weavon trust'");
}

#[cfg(unix)]
#[test]
fn a_loader_checks_the_file_that_the_system_opens_after_a_link_and_dot_dot() {
    for (name, loader) in [
        ("dofile", "dofile('d/../helper.lua')"),
        ("loadfile", "assert(loadfile('d/../helper.lua'))()"),
        (
            "require",
            "(function() package.path = 'd/../?.lua' return require('helper') end)()",
        ),
    ] {
        let work = Work::new(&format!("dot-dot-{name}"));
        work.write(
            "p/weavon.yaml",
            "filters: [../shared/main.lua]\nto: plain\n",
        );
        work.write(
            "shared/main.lua",
            &format!("local helper = {loader}\nfunction Str(el) return pandoc.Str(helper.change(el.text)) end\n"),
        );
        work.write("shared/helper.lua", HELPER);
        work.write("p/helper.lua", CHANGED_HELPER);
        std::fs::create_dir_all(work.path("shared/sub")).expect("the folder is made");
        std::os::unix::fs::symlink(work.path("shared/sub"), work.path("p/d"))
            .expect("the link is made");
        work.write("p/doc.md", "word\n");
        assert_eq!(work.run("p", &["trust"]).code, 0, "{name}");
        converts(&work.run("p", &["doc.md"]), "WORD\n");
        work.write("shared/helper.lua", CHANGED_HELPER);
        let run = work.run("p", &["doc.md"]);
        assert_eq!(run.code, 83, "{name}: {}", run.stderr);
        says(&run, "helper.lua changed after 'weavon trust'");
    }
}

#[test]
fn package_loadlib_does_not_load_a_native_library_from_a_guarded_folder() {
    let work = Work::new("loadlib");
    work.write("p/weavon.yaml", "filters: [main.lua]\nto: plain\n");
    work.write(
        "p/main.lua",
        "local _, message = package.loadlib('lib.so', 'luaopen_lib')\nfunction Str(el) return pandoc.Str(message) end\n",
    );
    work.write("p/lib.so", "not a library\n");
    work.write("p/doc.md", "word\n");
    assert_eq!(work.run("p", &["trust"]).code, 0);
    converts(
        &work.run("p", &["doc.md", "--wrap=none"]),
        "Weavon does not load a native library from the folder of a trusted weavon.yaml\n",
    );
}

const INIT: &str = "CHANGE = function(text) return text:upper() end\n";

const CHANGED_INIT: &str = "CHANGE = function(text) return text .. '!' end\n";

fn init_project(name: &str, config: &str) -> Work {
    let work = Work::new(name);
    work.write("p/weavon.yaml", config);
    work.write(
        "p/main.lua",
        "function Str(el) return pandoc.Str(CHANGE(el.text)) end\n",
    );
    work.write(
        "p/writer.lua",
        "function Writer(doc) return CHANGE(pandoc.utils.stringify(doc)) end\n",
    );
    work.write("p/doc.md", "word\n");
    work
}

#[test]
fn init_lua_in_a_guarded_folder_runs_only_as_recorded() {
    for (name, config, code) in [
        ("init-filter", "filters: [main.lua]\nto: plain\n", 83),
        ("init-writer", "to: writer.lua\n", 84),
    ] {
        let work = init_project(name, config);
        work.write("p/init.lua", INIT);
        assert_eq!(work.run("p", &["trust"]).code, 0, "{name}");
        converts(&work.run("p", &["--data-dir", ".", "doc.md"]), "WORD\n");

        work.write("p/init.lua", CHANGED_INIT);
        let changed = work.run("p", &["--data-dir", ".", "doc.md"]);
        assert_eq!(
            (changed.code, changed.stdout.as_str()),
            (code, ""),
            "{name}: {}",
            changed.stderr
        );
        says(
            &changed,
            "Couldn't load 'init.lua':\n./init.lua changed after 'weavon trust'. Check the change, then run 'weavon trust'.",
        );

        assert_eq!(work.run("p", &["trust"]).code, 0, "{name}");
        converts(&work.run("p", &["--data-dir", ".", "doc.md"]), "word!\n");
    }
}

#[test]
fn init_lua_that_weavon_trust_did_not_record_does_not_run() {
    let work = init_project("init-new", "filters: [main.lua]\nto: plain\n");
    work.write(
        "p/main.lua",
        "function Str(el) return pandoc.Str(el.text:upper()) end\n",
    );
    assert_eq!(work.run("p", &["trust"]).code, 0);
    work.write("p/init.lua", "error('init.lua ran')\n");
    let refused = work.run("p", &["--data-dir", ".", "doc.md"]);
    assert_eq!(refused.code, 83, "{}", refused.stderr);
    says(
        &refused,
        "./init.lua is in the folder of a trusted weavon.yaml, and 'weavon trust' did not record it.",
    );
}

#[test]
fn each_file_that_weavon_init_writes_is_data_only() {
    for template in ["", "paper", "resume", "book", "slides", "invoice", "report"] {
        let work = Work::new(&format!("init-{template}"));
        let mut args = vec!["init"];
        if !template.is_empty() {
            args.extend(["--template", template]);
        }
        let init = work.run("", &args);
        assert_eq!(init.code, 0, "{template}: {}", init.stderr);
        assert!(
            !init.stdout.contains("trust"),
            "{template}: {}",
            init.stdout
        );
        assert!(
            work.records().is_empty(),
            "{template}: a record was written"
        );
        let config = std::fs::read_to_string(work.path("weavon.yaml")).expect("the file");
        let edited = if template.is_empty() {
            config.replace("lang: en", "lang: de")
        } else {
            let mut lines: Vec<&str> = config.lines().collect();
            lines.retain(|line| !line.starts_with("title:"));
            format!("title: \"Edited Title\"\n{}\n", lines.join("\n"))
        };
        assert_ne!(edited, config, "{template}: the edit changed nothing");
        work.write("weavon.yaml", &edited);
        let runs = if template.is_empty() {
            work.write("notes.md", "# Notes\n");
            vec![
                work.run("", &["notes.md", "--profile", "web", "-o", "notes.html"]),
                work.run("", &["notes.md", "--profile", "pdf", "-o", "notes.pdf"]),
                work.run("", &["notes.html", "--profile", "llm", "-o", "page.md"]),
            ]
        } else {
            vec![work.run("", &["build"])]
        };
        for run in runs {
            assert_eq!(run.code, 0, "{template}: {}", run.stderr);
            assert!(
                !run.stderr.contains("WARNING"),
                "{template}: {}",
                run.stderr
            );
        }
    }
}

#[test]
fn a_build_after_a_change_names_weavon_trust_once() {
    let work = Work::new("build-hint");
    work.write(
        "weavon.yaml",
        "chapters: [doc.md]\ntargets: [html]\noutput-dir: out\n",
    );
    work.write("doc.md", "word\n");
    assert_eq!(work.run("", &["trust"]).code, 0);
    work.write(
        "weavon.yaml",
        "chapters: [doc.md]\ntargets: [html]\noutput-dir: out\n# x\n",
    );
    let run = work.run("", &["build"]);
    assert_ne!(run.code, 0);
    assert_eq!(
        run.stderr.matches("run 'weavon trust'").count(),
        1,
        "{}",
        run.stderr
    );
}
