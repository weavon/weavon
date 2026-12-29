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
        self.run_in(&self.0, args)
    }

    fn run_in(&self, folder: &Path, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .args(args)
            .current_dir(folder)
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

#[cfg(unix)]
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
            if command[0] == "redact" && output == "out.md" {
                assert_eq!(out.status.code(), Some(4));
                assert_eq!(work.read(output), b"old");
                continue;
            }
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

#[cfg(unix)]
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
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
    names
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::symlink_metadata(path)
        .expect("the file is there")
        .permissions()
        .mode()
        & 0o7777
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("the mode is set");
}

#[cfg(unix)]
const DOC: &[u8] = b"# Title\n\nWrite to jane@example.org now.\n";

#[cfg(unix)]
#[test]
fn no_output_goes_up_from_a_folder_that_does_not_exist() {
    use std::os::unix::fs::{FileTypeExt as _, symlink};

    let work = Work::new("updots");
    work.write("doc.md", DOC);
    work.write("new.md", b"# Title\n\nChanged.\n");
    std::fs::create_dir_all(work.path("real")).expect("the folder is made");
    work.write("real/target.md", b"kept");
    std::fs::create_dir(work.path("folder")).expect("the folder is made");
    symlink("real", work.path("linkdir")).expect("the link is made");
    symlink("real/target.md", work.path("live.md")).expect("the link is made");
    symlink("loop", work.path("loop")).expect("the link is made");
    nix::unistd::mkfifo(&work.path("fifo.md"), nix::sys::stat::Mode::S_IRWXU)
        .expect("the FIFO is made");
    let kept_modes = [
        ("ro_file.md", 0o444),
        ("priv_file.md", 0o600),
        ("zero.md", 0o000),
    ];
    for (name, kept) in kept_modes {
        work.write(name, b"kept");
        set_mode(&work.path(name), kept);
    }
    std::fs::hard_link(work.path("doc.md"), work.path("hl_doc.md")).expect("the link is made");
    let before = names(&work.0);

    let mut commands: Vec<Vec<&str>> = SUBCOMMANDS.iter().map(|command| command.to_vec()).collect();
    commands.push(vec!["extract", "doc.md"]);
    let mut runs: Vec<Vec<&str>> = Vec::new();
    for command in &commands {
        for output in [
            "newdir/../linkdir/target.md",
            "real/missing/../../linkdir/target.md",
            "newdir/../linkdir/newsub/out.md",
            "newdir/../live.md",
            "newdir/../fifo.md",
            "newdir/../ro_file.md",
            "newdir/../priv_file.md",
            "newdir/../zero.md",
            "newdir/../folder",
            "newdir/../loop/out.md",
            "newdir/../hl_doc.md",
        ] {
            runs.push([&command[..], &["-o", output]].concat());
        }
    }
    #[cfg(feature = "index")]
    {
        work.write("a.txt", b"Total: 5\n");
        work.write(
            "s.json",
            br#"{"type":"object","properties":{"total":{"type":"number"}}}"#,
        );
        std::fs::create_dir(work.path("docs")).expect("the folder is made");
        work.write("docs/terms.md", b"# Terms\n\nPay in 30 days.\n");
        for output in [
            "newdir/../linkdir/target.md",
            "real/missing/../../linkdir/target.md",
        ] {
            runs.push(vec!["extract", "a.txt", "--schema", "s.json", "-o", output]);
            runs.push(vec!["inspect", "docs", "--citations", "-o", output]);
        }
        runs.push(vec![
            "build",
            "docs",
            "--to",
            "vault",
            "--output-dir",
            "newdir2/../linkdir/vault_sub",
        ]);
    }
    let mut accepted = Vec::new();
    for args in &runs {
        let out = work.run(args);
        let made: Vec<&str> = ["newdir", "newdir2", "real/missing"]
            .into_iter()
            .filter(|folder| work.path(folder).exists())
            .collect();
        if out.status.code() != Some(6) || !out.stdout.is_empty() || !made.is_empty() {
            accepted.push(format!("{args:?} {:?} {made:?}", out.status.code()));
        }
        for folder in made {
            std::fs::remove_dir_all(work.path(folder)).expect("the folder is removed");
        }
    }
    assert!(accepted.is_empty(), "{accepted:#?}");

    let mut after = names(&work.0);
    after.retain(|name| !matches!(name.as_str(), "a.txt" | "s.json" | "docs" | ".weavon"));
    assert_eq!(after, before);
    assert_eq!(names(&work.path("real")), ["target.md"]);
    assert_eq!(work.read("real/target.md"), b"kept");
    assert!(names(&work.path("folder")).is_empty());
    for name in ["linkdir", "live.md", "loop"] {
        let metadata = std::fs::symlink_metadata(work.path(name)).expect("the link stays");
        assert!(metadata.is_symlink(), "{name}");
    }
    let fifo = std::fs::symlink_metadata(work.path("fifo.md")).expect("the FIFO stays");
    assert!(fifo.file_type().is_fifo());
    for (name, kept) in kept_modes {
        assert_eq!(mode(&work.path(name)), kept, "{name}");
        set_mode(&work.path(name), 0o600);
        assert_eq!(work.read(name), b"kept", "{name}");
    }
    assert_eq!(work.read("hl_doc.md"), DOC);
}

#[cfg(unix)]
#[test]
fn an_output_goes_up_from_a_folder_that_exists() {
    use std::os::unix::fs::symlink;

    let work = Work::new("updots-ok");
    work.write("doc.md", DOC);
    work.write("new.md", b"# Title\n\nChanged.\n");
    for folder in ["sub", "inner", "real"] {
        std::fs::create_dir(work.path(folder)).expect("the folder is made");
    }
    symlink("real", work.path("linkdir")).expect("the link is made");
    for command in SUBCOMMANDS {
        let expected = work.run(command).stdout;
        for output in ["sub/../out.md", "./sub/../out.md"] {
            let args = [command, &["-o", output]].concat();
            let out = work.run(&args);
            assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
            assert_eq!(work.read("out.md"), expected, "{args:?}");
            std::fs::remove_file(work.path("out.md")).expect("the output is removed");
        }
        let mut args: Vec<String> = command
            .iter()
            .map(|arg| match arg.ends_with(".md") {
                true => format!("../{arg}"),
                false => (*arg).to_owned(),
            })
            .collect();
        args.extend(["-o".to_owned(), "../out.md".to_owned()]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = work.run_in(&work.path("inner"), &args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
        assert_eq!(work.read("out.md"), expected, "{args:?}");
        std::fs::remove_file(work.path("out.md")).expect("the output is removed");

        let args = [command, &["-o", "sub/../linkdir/out.md"]].concat();
        let out = work.run(&args);
        assert_eq!(out.status.code(), Some(6), "{args:?}: {}", stderr(&out));
        assert!(names(&work.path("real")).is_empty(), "{args:?}");
    }
}

#[cfg(unix)]
#[test]
fn fmt_write_checks_each_file_before_it_writes_one() {
    use std::os::unix::fs::symlink;

    let work = Work::new("fmt-first");
    let messy = b"Title\n=====\n\nText.\n";
    work.write("messy.md", messy);
    let clean = work.run(&["fmt", "messy.md"]).stdout;
    assert_ne!(clean, messy);
    std::fs::create_dir(work.path("real")).expect("the folder is made");
    work.write("real/clean.md", &clean);
    work.write("clean.md", &clean);
    work.write("ro_clean.md", &clean);
    set_mode(&work.path("ro_clean.md"), 0o444);
    symlink("real", work.path("linkdir")).expect("the link is made");
    symlink("clean.md", work.path("live.md")).expect("the link is made");
    nix::unistd::mkfifo(&work.path("fifo.md"), nix::sys::stat::Mode::S_IRWXU)
        .expect("the FIFO is made");
    for bad in ["live.md", "fifo.md", "ro_clean.md", "linkdir/clean.md"] {
        work.write("good.md", messy);
        let out = work.run(&["fmt", "-w", "good.md", bad]);
        assert_ne!(out.status.code(), Some(0), "{bad}: {}", stderr(&out));
        assert_eq!(work.read("good.md"), messy, "{bad}");
    }
    let out = work.run(&["fmt", "-w", "good.md", "clean.md"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(work.read("good.md"), clean);
    set_mode(&work.path("ro_clean.md"), 0o600);
}

#[cfg(unix)]
#[test]
fn a_failed_redact_verify_writes_no_file_and_no_folder() {
    let work = Work::new("verify-fails");
    work.write(
        "page.md",
        b"FALCON.\n\n<img src=\"data:image/svg+xml;base64,PGh0bWwvPg==\" />\n",
    );
    std::fs::create_dir(work.path("kept")).expect("the folder is made");
    for output in ["vnewdir/sub/out.md", "kept/vnew/out.md", "out.md"] {
        let args = [
            "redact", "page.md", "--term", "FALCON", "--verify", "-o", output,
        ];
        let out = work.run(&args);
        assert_eq!(out.status.code(), Some(1), "{output}: {}", stderr(&out));
    }
    assert_eq!(names(&work.0), ["kept", "page.md"]);
    assert!(names(&work.path("kept")).is_empty());
}

#[cfg(unix)]
#[test]
fn each_subcommand_keeps_the_mode_of_the_file_it_replaces() {
    let work = Work::new("modes");
    work.write("doc.md", DOC);
    work.write("new.md", b"# Title\n\nChanged.\n");
    let out = work.run(&["chunk", "doc.md", "-o", "fresh.md"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let fresh = mode(&work.path("fresh.md"));
    let mut commands: Vec<Vec<&str>> = SUBCOMMANDS.iter().map(|command| command.to_vec()).collect();
    commands.push(vec!["extract", "doc.md"]);
    let mut changed = Vec::new();
    for command in &commands {
        for kept in [0o600, 0o640, 0o644] {
            work.write("out.md", b"old");
            set_mode(&work.path("out.md"), kept);
            let args = [&command[..], &["-o", "out.md"]].concat();
            let out = work.run(&args);
            if command[0] == "redact" {
                assert_eq!(out.status.code(), Some(4));
                assert_eq!(work.read("out.md"), b"old");
            } else {
                assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
            }
            if mode(&work.path("out.md")) != kept {
                changed.push(format!(
                    "{args:?} {kept:o} -> {:o}",
                    mode(&work.path("out.md"))
                ));
            }
        }
        std::fs::remove_file(work.path("out.md")).expect("the output is removed");
        let args = [&command[..], &["-o", "made.md"]].concat();
        let out = work.run(&args);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", stderr(&out));
        if mode(&work.path("made.md")) != fresh {
            changed.push(format!("{args:?} new {:o}", mode(&work.path("made.md"))));
        }
        std::fs::remove_file(work.path("made.md")).expect("the output is removed");
    }
    assert!(changed.is_empty(), "{changed:#?}");
}

#[cfg(unix)]
#[test]
fn preflight_writes_each_png_only_to_a_new_or_a_regular_file() {
    use std::os::unix::fs::{FileTypeExt as _, symlink};

    let work = Work::new("preflight");
    work.write("page.md", b"# Title\n\nOne.\n\n\\newpage\n\nTwo.\n");
    work.write("target.png", b"kept");
    std::fs::create_dir(work.path("real")).expect("the folder is made");
    std::fs::create_dir(work.path("folder.png")).expect("the folder is made");
    symlink("real", work.path("linkdir")).expect("the link is made");
    symlink("target.png", work.path("link.png")).expect("the link is made");
    nix::unistd::mkfifo(&work.path("fifo.png"), nix::sys::stat::Mode::S_IRWXU)
        .expect("the FIFO is made");
    let before = names(&work.0);
    let mut accepted = Vec::new();
    let mut refused = |args: &[&str]| {
        let out = work.run(args);
        let made = work.path("newdir").exists();
        if out.status.code() != Some(6) || !out.stdout.is_empty() || made {
            accepted.push(format!("{args:?} {:?} {}", out.status.code(), stderr(&out)));
        }
        if made {
            std::fs::remove_dir_all(work.path("newdir")).expect("the folder is removed");
        }
    };
    for overlay in [
        "linkdir",
        "newdir/../linkdir",
        "link.png",
        "fifo.png",
        "folder.png",
    ] {
        refused(&["check", "--preflight", "--overlay", overlay, "page.md"]);
    }
    for output in [
        "link.png",
        "fifo.png",
        "folder.png",
        "linkdir/out.png",
        "newdir/../linkdir/out.png",
    ] {
        refused(&["page.md", "-o", output]);
    }
    assert!(accepted.is_empty(), "{accepted:#?}");
    assert_eq!(names(&work.0), before);
    assert!(names(&work.path("real")).is_empty());
    assert!(names(&work.path("folder.png")).is_empty());
    assert_eq!(work.read("target.png"), b"kept");
    for name in ["linkdir", "link.png"] {
        let metadata = std::fs::symlink_metadata(work.path(name)).expect("the link stays");
        assert!(metadata.is_symlink(), "{name}");
    }
    let fifo = std::fs::symlink_metadata(work.path("fifo.png")).expect("the FIFO stays");
    assert!(fifo.file_type().is_fifo());
}

#[cfg(unix)]
#[test]
fn preflight_checks_each_page_file_before_it_writes_one() {
    use std::os::unix::fs::symlink;

    let work = Work::new("preflight-pages");
    work.write("page.md", b"# Title\n\nOne.\n\n\\newpage\n\nTwo.\n");
    work.write("target.png", b"kept");
    std::fs::create_dir(work.path("real")).expect("the folder is made");
    for link in ["real/page-2.png", "real/page-2.png.json"] {
        symlink("../target.png", work.path(link)).expect("the link is made");
        let out = work.run(&["check", "--preflight", "--overlay", "real", "page.md"]);
        assert_eq!(out.status.code(), Some(6), "{link}: {}", stderr(&out));
        assert!(stderr(&out).contains(link), "{link}: {}", stderr(&out));
        assert_eq!(names(&work.path("real")).len(), 1, "{link}");
        std::fs::remove_file(work.path(link)).expect("the link is removed");
    }
    symlink("target.png", work.path("out-2.png")).expect("the link is made");
    let out = work.run(&["page.md", "-o", "out.png"]);
    assert_eq!(out.status.code(), Some(6), "{}", stderr(&out));
    assert!(stderr(&out).contains("out-2.png"), "{}", stderr(&out));
    assert!(!work.path("out.png").exists());
    assert_eq!(work.read("target.png"), b"kept");
    std::fs::remove_file(work.path("out-2.png")).expect("the link is removed");

    work.write("out.png", b"old");
    let out = work.run(&["page.md", "-o", "out.png"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    for name in ["out.png", "out-2.png"] {
        assert!(work.read(name).starts_with(b"\x89PNG"), "{name}");
    }
    let out = work.run(&["check", "--preflight", "--overlay", "real", "page.md"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        names(&work.path("real")),
        [
            "page-1.png",
            "page-1.png.json",
            "page-2.png",
            "page-2.png.json"
        ]
    );
}

#[cfg(unix)]
#[test]
fn an_output_below_a_file_that_is_not_a_folder_stops_before_it_writes() {
    use std::os::unix::fs::FileTypeExt as _;

    let work = Work::new("file-parent");
    work.write("doc.md", DOC);
    work.write("new.md", b"# Title\n\nChanged.\n");
    work.write("page.md", b"# Title\n\nOne.\n");
    work.write("afile", b"kept");
    nix::unistd::mkfifo(&work.path("fifo_dir"), nix::sys::stat::Mode::S_IRWXU)
        .expect("the FIFO is made");
    let before = names(&work.0);
    let mut commands: Vec<Vec<&str>> = SUBCOMMANDS.iter().map(|command| command.to_vec()).collect();
    commands.push(vec!["extract", "doc.md"]);
    let mut runs: Vec<Vec<&str>> = Vec::new();
    for parent in ["afile", "fifo_dir"] {
        let outputs: &[&str] = match parent {
            "afile" => &["afile/out.md", "afile/sub/out.md"],
            _ => &["fifo_dir/out.md", "fifo_dir/sub/out.md"],
        };
        for command in &commands {
            for output in outputs {
                runs.push([&command[..], &["-o", output]].concat());
            }
        }
        runs.push(vec!["check", "--preflight", "--overlay", parent, "page.md"]);
    }
    runs.push(vec!["page.md", "-o", "afile/out.png"]);
    runs.push(vec!["page.md", "-o", "fifo_dir/out.png"]);
    let mut accepted = Vec::new();
    for args in &runs {
        let out = work.run(args);
        let parent = if args.iter().any(|arg| arg.starts_with("afile")) {
            "afile is not a folder"
        } else {
            "fifo_dir is not a folder"
        };
        if out.status.code() != Some(6) || !out.stdout.is_empty() || !stderr(&out).contains(parent)
        {
            accepted.push(format!("{args:?} {:?} {}", out.status.code(), stderr(&out)));
        }
    }
    assert!(accepted.is_empty(), "{accepted:#?}");
    assert_eq!(names(&work.0), before);
    assert_eq!(work.read("afile"), b"kept");
    let fifo = std::fs::symlink_metadata(work.path("fifo_dir")).expect("the FIFO stays");
    assert!(fifo.file_type().is_fifo());
}
