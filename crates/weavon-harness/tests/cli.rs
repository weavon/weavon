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
