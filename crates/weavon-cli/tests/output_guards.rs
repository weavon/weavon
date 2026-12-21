//! A command never writes its output over an input file or over a file
//! that the user already has.

#![allow(clippy::expect_used, reason = "a broken fixture stops the test")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Work {
        let dir = std::env::temp_dir().join(format!(
            "weavon-output-guard-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the work folder is made");
        Work(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.path(name), bytes).expect("the file is written");
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.path(name)).expect("the file is read")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .args(args)
            .current_dir(&self.0)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .output()
            .expect("weavon runs")
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn diff_refuses_an_output_that_is_one_of_its_inputs() {
    let work = Work::new("diff");
    let old = b"# Title\n\nKeep me safe.\n";
    let new = b"# Title\n\nChanged.\n";
    work.write("keep.md", old);
    work.write("new.md", new);
    for (output, kept) in [("keep.md", &old[..]), ("./new.md", &new[..])] {
        let out = work.run(&["diff", "keep.md", "new.md", "-o", output]);
        assert_ne!(out.status.code(), Some(0), "{output}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("The output would replace the input."),
            "{output}: {}",
            stderr(&out)
        );
        assert_eq!(work.read(Path::new(output).to_str().expect("a name")), kept);
    }
    let out = work.run(&["diff", "keep.md", "new.md", "-o", "redline.md"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        String::from_utf8_lossy(&work.read("redline.md")).contains("{~~Keep me safe.~>Changed.~~}")
    );
}

#[test]
fn overlay_refuses_a_file_that_exists() {
    let work = Work::new("overlay");
    work.write("page.md", b"# Title\n\nText.\n");
    work.write("existing.png", b"hello\n");
    let out = work.run(&[
        "check",
        "--preflight",
        "--overlay",
        "existing.png",
        "page.md",
    ]);
    assert_ne!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stderr(&out).contains("existing.png"), "{}", stderr(&out));
    assert_eq!(work.read("existing.png"), b"hello\n");

    let out = work.run(&["check", "--preflight", "--overlay", "fresh.png", "page.md"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(work.read("fresh.png").starts_with(b"\x89PNG"));
    let out = work.run(&["check", "--preflight", "--overlay", "fresh.png", "page.md"]);
    assert_ne!(out.status.code(), Some(0), "{}", stderr(&out));
}
