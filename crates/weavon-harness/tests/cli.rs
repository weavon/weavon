//! Tests of the `weavon-harness` program.
#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct TestFolder(PathBuf);

impl TestFolder {
    fn new(name: &str) -> TestFolder {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("tmp")).unwrap();
        TestFolder(path)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn program(&self, name: &str, body: &str) -> PathBuf {
        self.write(
            name,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\n{body}\n"
            ),
        );
        let path = self.0.join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn harness(&self, command: &str, program: &Path) -> Command {
        let mut harness = Command::new(env!("CARGO_BIN_EXE_weavon-harness"));
        harness
            .args([command, "--root"])
            .arg(&self.0)
            .arg("--oracle")
            .arg(program)
            .arg("--weavon")
            .arg(program)
            .current_dir(&self.0)
            .env("TMPDIR", "tmp");
        harness
    }

    fn temporary_folders(&self) -> usize {
        fs::read_dir(self.0.join("tmp")).unwrap().count()
    }
}

impl Drop for TestFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn nothing_stays_after(signal: &str, number: i32) {
    let folder = TestFolder::new(&format!("stopped-by-{signal}"));
    folder.write(
        "conformance/cases/s/f.toml",
        "[[case]]\nid = \"a\"\ncmd = [\"x\"]\nfiles = { \"in\" = \"x\" }\n",
    );
    let fifo = folder.0.join("fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    // The program reads its input first, because the harness sends the input
    // only after the cleanup process got the process group.
    // The pipe ends only when no process of the program holds descriptor 3 open.
    let oracle = folder.program(
        "oracle",
        &format!(
            "exec 3>'{}'\ncat >/dev/null\necho started >&3\nfor _ in $(seq 100); do sleep 600 & done\nwait\necho alive >&3",
            fifo.display()
        ),
    );
    // Without a writer, the next open blocks.
    let writer = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&fifo)
        .unwrap();
    let mut programs = BufReader::new(fs::File::open(&fifo).unwrap());

    let mut harness = folder
        .harness("record", &oracle)
        .arg("--register-oracle")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    programs.read_line(&mut line).unwrap();
    assert_eq!(line, "started\n");
    drop(writer);
    assert_eq!(folder.temporary_folders(), 1, "the harness uses no folder");

    let kill = Command::new("kill")
        .args([&format!("-{signal}"), &harness.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    // The cleanup process keeps this pipe open until it is done.
    let mut messages = String::new();
    harness
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut messages)
        .unwrap();
    assert_eq!(harness.wait().unwrap().signal(), Some(number));
    assert_eq!(messages, "");
    assert_eq!(folder.temporary_folders(), 0, "a temporary folder stayed");
    let mut rest = String::new();
    programs.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "", "a process of the program stayed");
}

#[test]
fn nothing_stays_after_sigterm() {
    nothing_stays_after("TERM", 15);
}

#[test]
fn nothing_stays_after_sigkill() {
    nothing_stays_after("KILL", 9);
}

#[test]
fn a_folder_that_the_harness_did_not_make_stays_after_sigkill() {
    let folder = TestFolder::new("folder-of-another-owner");
    folder.write("conformance/cases/s/f.toml", "");
    // The harness starts `perl` for the cleanup, and with more arguments for a
    // program. This `perl` lets the cleanup process get only one message.
    folder.write(
        "bin/perl",
        "#!/bin/sh
if [ $# -gt 2 ]; then
    while kill -0 $PPID; do sleep 0.01; done 2>/dev/null
    exit
fi
exec \"$REAL_PERL\" -e '
    my $message = \"\";
    while (sysread STDIN, my $byte, 1) {
        $message .= $byte;
        last if $byte eq \"\\0\";
    }
    kill \"KILL\", getppid;
    open my $log, \">\", \"$ENV{FIRST_MESSAGE}\" or die $!;
    print $log $message;
    open my $cleanup, \"|-\", $ENV{REAL_PERL}, @ARGV or die $!;
    print $cleanup $message;
' -- \"$@\"
",
    );
    let perl = folder.0.join("bin/perl");
    fs::set_permissions(&perl, fs::Permissions::from_mode(0o755)).unwrap();
    let program = folder.program("program", "cat");
    let first_message = folder.0.join("first-message");
    // `exec` keeps the process identifier of the shell.
    let output = Command::new("sh")
        .args([
            "-c",
            "REAL_PERL=$(command -v perl) && export REAL_PERL && mkdir \"tmp/weavon-harness-$$-0\" && echo text > \"tmp/weavon-harness-$$-0/kept\" && export WEAVON_HARNESS_PATH=\"$PWD/bin\" && exec \"$@\"",
            "sh",
            env!("CARGO_BIN_EXE_weavon-harness"),
            "record",
            "--root",
            ".",
            "--register-oracle",
            "--oracle",
        ])
        .arg(&program)
        .current_dir(&folder.0)
        .env("FIRST_MESSAGE", &first_message)
        .env("TMPDIR", "tmp")
        .output()
        .unwrap();
    assert_eq!(output.status.signal(), Some(9), "{output:?}");
    let folders: Vec<_> = fs::read_dir(folder.0.join("tmp"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path().join("kept")).ok())
        .collect();
    assert_eq!(folders, [Some("text\n".to_owned())]);
    let message = fs::read_to_string(first_message).unwrap();
    assert!(
        message.ends_with("-1\0"),
        "the harness did not try the name of the folder: {message:?}"
    );
}

#[test]
fn the_cleanup_process_closes_each_inherited_file() {
    let folder = TestFolder::new("inherited-file");
    let has_file = |log: &str| {
        format!(
            "if perl -MPOSIX -e 'exit !defined POSIX::dup(300)'; then echo open; else echo closed; fi >> '{}'",
            folder.0.join(log).display()
        )
    };
    let oracle = folder.program(
        "oracle",
        &format!("{}\nkill -KILL \"$HARNESS\"", has_file("program.log")),
    );
    folder.program(
        "bin/rm",
        &format!("{}\nPATH=${{PATH#*:}}\nexec rm \"$@\"", has_file("rm.log")),
    );
    folder.write(
        "case",
        "[[case]]\nid = \"a\"\ncmd = [\"x\"]\nenv = { HARNESS = \"PID\" }\n",
    );
    folder.write("conformance/cases/s/f.toml", "");
    let output = Command::new("sh")
        .args([
            "-c",
            "ulimit -n 1024 && sed \"s/PID/$$/\" case > conformance/cases/s/f.toml && PATH=\"$PWD/bin:$PATH\" && exec perl -MPOSIX -e 'POSIX::dup2(1, 300) or die $!; exec @ARGV' \"$@\"",
            "sh",
            env!("CARGO_BIN_EXE_weavon-harness"),
            "record",
            "--root",
            ".",
            "--register-oracle",
            "--oracle",
        ])
        .arg(&oracle)
        .current_dir(&folder.0)
        .env("TMPDIR", "tmp")
        .output()
        .unwrap();
    assert_eq!(output.status.signal(), Some(9), "{output:?}");
    assert_eq!(folder.temporary_folders(), 0);
    let log = |name: &str| fs::read_to_string(folder.0.join(name)).unwrap();
    assert_eq!(log("program.log"), "open\n");
    assert_eq!(log("rm.log"), "closed\n");
}

#[test]
fn a_run_counts_the_skipped_write_units_and_fails_above_the_limit() {
    let folder = TestFolder::new("writer-skipped");
    let cases = |ids: &[(&str, &str)]| {
        let cases: Vec<String> = ids
            .iter()
            .map(|(id, input)| format!("[[case]]\nid = \"{id}\"\ninput = \"{input}\"\n"))
            .collect();
        format!(
            "from = \"markdown\"\nto = [\"html\", \"rst\"]\n{}",
            cases.concat()
        )
    };
    folder.write(
        "conformance/cases/bad/f.toml",
        &cases(&[("a", "good"), ("b", "x")]),
    );
    folder.write("conformance/cases/good/f.toml", &cases(&[("a", "good")]));
    let program = folder.program(
        "program",
        "input=$(cat)\nif [ \"$2\" = markdown ] && [ \"$input\" = x ]; then exit 64; fi\necho \"$input\"",
    );
    let harness = |command: &str, extra: &[&str]| {
        let output = folder
            .harness(command, &program)
            .args(extra)
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let skips: Vec<String> = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("harness: writer_skipped"))
            .map(str::to_owned)
            .collect();
        (output.status.code(), skips)
    };
    let two_skips = |allowed: usize| {
        [
            format!("=2 of 6 write units, {allowed} allowed"),
            " by suite: bad=2 good=0".to_owned(),
            " by writer: html=1 rst=1".to_owned(),
        ]
    };
    let (code, skips) = harness("record", &["--register-oracle"]);
    assert_eq!((code, skips), (Some(0), two_skips(0).to_vec()));
    for command in ["run", "verify-oracle"] {
        for (allowed, exit_code) in [(0, 1), (1, 1), (2, 0)] {
            let limit = allowed.to_string();
            let extra = ["--allow-writer-skips", limit.as_str()];
            assert_eq!(
                harness(command, &extra[..if allowed == 0 { 0 } else { 2 }]),
                (Some(exit_code), two_skips(allowed).to_vec()),
                "{command} {allowed}"
            );
        }
    }
    let baseline = folder.0.join("spec/baseline.json");
    let update = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert_eq!(harness("run", &update).0, Some(2));
    assert!(!baseline.exists());
    let allowed = [&update[..], &["--allow-writer-skips", "2"]].concat();
    assert_eq!(harness("run", &allowed).0, Some(0));
    let passing = fs::read_to_string(&baseline).unwrap();
    assert!(passing.contains("bad/f/a#write:html"), "{passing}");
    assert!(!passing.contains("bad/f/b#write"), "{passing}");
    fs::write(&baseline, r#"{"passing":["bad/f/b#write:html"]}"#).unwrap();
    let compare = [&update[..2], &["--allow-writer-skips", "2"]].concat();
    assert_eq!(harness("run", &compare).0, Some(1));
    assert_eq!(harness("run", &[]).0, Some(1));

    let report = folder.0.join("target/harness/report.json");
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(report).unwrap()).unwrap();
    assert_eq!(
        report["writer_skipped"],
        serde_json::json!({
            "total": 2,
            "allowed": 0,
            "suites": {
                "bad": {
                    "html": {"units": 2, "writer_skipped": 1},
                    "rst": {"units": 2, "writer_skipped": 1},
                },
                "good": {
                    "html": {"units": 1, "writer_skipped": 0},
                    "rst": {"units": 1, "writer_skipped": 0},
                },
            },
        })
    );

    let (code, skips) = harness("run", &["--filter", "good/"]);
    assert_eq!(code, Some(0));
    assert_eq!(
        skips,
        [
            "=0 of 2 write units, 0 allowed",
            " by suite: good=0",
            " by writer: html=0 rst=0",
        ]
    );
}
