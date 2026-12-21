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

const SUBCOMMANDS: [&[&str]; 4] = [
    &["chunk", "doc.md"],
    &["diff", "doc.md", "new.md"],
    &["redact", "doc.md"],
    &["redact", "doc.md", "--verify"],
];

#[cfg(unix)]
#[test]
fn each_subcommand_writes_o_only_to_a_new_or_a_regular_file() {
    use std::io::Read as _;
    use std::os::unix::fs::{FileTypeExt as _, OpenOptionsExt as _, symlink};

    let work = Work::new("regular");
    work.write("doc.md", b"# Title\n\nWrite to jane@example.org now.\n");
    work.write("new.md", b"# Title\n\nChanged.\n");
    work.write("target.md", b"kept");
    std::fs::create_dir_all(work.path("real")).expect("the folder is made");
    work.write("real/x.md", b"* a\n");
    std::fs::create_dir(work.path("folder")).expect("the folder is made");
    nix::unistd::mkfifo(&work.path("fifo.md"), nix::sys::stat::Mode::S_IRWXU)
        .expect("the FIFO is made");
    let mut reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits())
        .open(work.path("fifo.md"))
        .expect("the FIFO opens");
    symlink("target.md", work.path("live.md")).expect("the link is made");
    symlink("elsewhere.md", work.path("dangling.md")).expect("the link is made");
    symlink("real", work.path("linkdir")).expect("the link is made");
    let mut accepted = Vec::new();
    for command in SUBCOMMANDS {
        for output in [
            "fifo.md",
            "live.md",
            "dangling.md",
            "linkdir/out.md",
            "linkdir/new/out.md",
            "folder",
            "/dev/null",
            "newdot/.",
            "newdot2/..",
        ] {
            let args = [command, &["-o", output]].concat();
            let out = work.run(&args);
            if out.status.code() != Some(6)
                || !stderr(&out).contains("-o takes a new file or a regular file")
                || !out.stdout.is_empty()
            {
                accepted.push(format!("{args:?} {:?}", out.status.code()));
            }
        }
    }
    for input in [
        "fifo.md",
        "live.md",
        "linkdir/x.md",
        "folder",
        "/dev/null",
        "newdot/.",
    ] {
        let out = work.run(&["fmt", "--write", input]);
        if out.status.code() != Some(6)
            || !stderr(&out).contains("--write takes a new file or a regular file")
        {
            accepted.push(format!("fmt --write {input} {:?}", out.status.code()));
        }
    }
    assert!(accepted.is_empty(), "{accepted:#?}");
    assert_eq!(work.read("real/x.md"), b"* a\n");
    let mut leaked = Vec::new();
    reader.read_to_end(&mut leaked).expect("the FIFO reads");
    assert!(leaked.is_empty(), "{}", String::from_utf8_lossy(&leaked));
    let fifo = std::fs::symlink_metadata(work.path("fifo.md")).expect("the FIFO stays");
    assert!(fifo.file_type().is_fifo());
    assert_eq!(work.read("target.md"), b"kept");
    assert!(!work.path("elsewhere.md").exists());
    let real: Vec<_> = std::fs::read_dir(work.path("real"))
        .expect("the folder reads")
        .collect();
    assert_eq!(real.len(), 1);
    assert!(
        std::fs::read_dir(work.path("folder"))
            .expect("the folder reads")
            .next()
            .is_none()
    );
    assert!(!work.path("newdot").exists());
    assert!(!work.path("newdot2").exists());
}

#[cfg(unix)]
#[test]
fn each_subcommand_replaces_a_regular_o_file_in_one_step() {
    let work = Work::new("replace");
    work.write("doc.md", b"# Title\n\nWrite to jane@example.org now.\n");
    work.write("new.md", b"# Title\n\nChanged.\n");
    for command in SUBCOMMANDS {
        let to_stdout = work.run(command);
        assert_eq!(to_stdout.status.code(), Some(0), "{command:?}");
        assert!(!to_stdout.stdout.is_empty(), "{command:?}");
        let dash = work.run(&[command, &["-o", "-"]].concat());
        assert_eq!(dash.status.code(), Some(0), "{command:?}");
        assert_eq!(dash.stdout, to_stdout.stdout, "{command:?}");

        work.write("out.md", b"old");
        std::fs::hard_link(work.path("out.md"), work.path("old.md")).expect("the link is made");
        for output in ["out.md", "made/out.md"] {
            let args = [command, &["-o", output]].concat();
            let out = work.run(&args);
            assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
            assert_eq!(work.read(output), to_stdout.stdout, "{args:?}");
        }
        assert_eq!(work.read("old.md"), b"old", "{command:?}");
        std::fs::remove_file(work.path("old.md")).expect("the link is removed");
        std::fs::remove_dir_all(work.path("made")).expect("the folder is removed");
    }
    let mut names: Vec<String> = std::fs::read_dir(&work.0)
        .expect("the folder reads")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, ["doc.md", "new.md", "out.md"]);
}
