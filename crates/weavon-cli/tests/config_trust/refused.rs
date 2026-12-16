#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use super::Work;

const INTERPRETERS: [(&str, &str); 7] = [
    ("py", "python"),
    ("hs", "runhaskell"),
    ("pl", "perl"),
    ("rb", "ruby"),
    ("php", "php"),
    ("js", "node"),
    ("r", "Rscript"),
];

#[derive(Clone, Copy, Debug)]
enum Change {
    WorldWritable,
    #[cfg(target_os = "macos")]
    EveryoneWriteEntry,
    RewrittenByEarlierFilter,
}

const CHANGES: &[Change] = &[
    Change::WorldWritable,
    #[cfg(target_os = "macos")]
    Change::EveryoneWriteEntry,
    Change::RewrittenByEarlierFilter,
];

fn write_mode(work: &Work, name: &str, text: &str, mode: u32) {
    work.write(name, text);
    std::fs::set_permissions(work.path(name), std::fs::Permissions::from_mode(mode))
        .expect("the mode is set");
}

fn project(work: &Work, filter: &str, mode: u32, change: Change) {
    for (_, interpreter) in INTERPRETERS {
        write_mode(
            work,
            &format!("tools/{interpreter}"),
            &crate::tool_path::sh_script(&format!(
                ": > '{}'\ncat\n",
                work.path("INTERPRETER-RAN").display()
            )),
            0o755,
        );
    }
    let starts_in_the_shell = !filter.contains('.');
    let first_line = if starts_in_the_shell {
        String::new()
    } else {
        crate::tool_path::sh_script("")
    };
    let script = format!(
        "{first_line}: > '{}'\ncat\n",
        work.path("SCRIPT-RAN").display()
    );
    write_mode(work, &format!("p/{filter}"), &script, mode);
    work.write("p/doc.md", "word\n");
    let config = match change {
        Change::RewrittenByEarlierFilter => {
            work.write("p/changed", &script.replace("SCRIPT-RAN", "CHANGED-RAN"));
            write_mode(
                work,
                "p/first.sh",
                &crate::tool_path::sh_script(&format!("cat changed > {filter}\ncat\n")),
                0o755,
            );
            format!("filters: [./first.sh, ./{filter}]\nto: plain\n")
        }
        _ => format!("filters: [./{filter}]\nto: plain\n"),
    };
    work.write("p/weavon.yaml", &config);
}

fn apply(work: &Work, filter: &str, change: Change) {
    let path = work.path(&format!("p/{filter}"));
    match change {
        Change::WorldWritable => {
            let mode = std::fs::metadata(&path)
                .expect("the filter exists")
                .permissions()
                .mode();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode | 0o666))
                .expect("the mode is set");
        }
        #[cfg(target_os = "macos")]
        Change::EveryoneWriteEntry => {
            let status = std::process::Command::new("/bin/chmod")
                .args(["+a", "everyone allow write"])
                .arg(&path)
                .status()
                .expect("chmod runs");
            assert!(status.success());
        }
        Change::RewrittenByEarlierFilter => {}
    }
}

fn path(work: &Work) -> String {
    format!(
        "{}:{}",
        work.path("tools").display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

fn refused(name: &str, filter: &str, mode: u32) {
    for &change in CHANGES {
        let work = Work::new(&format!("refused-{name}-{change:?}"));
        project(&work, filter, mode, change);
        let trust = work.run_with_path("p", &["trust"], &path(&work));
        assert_eq!(trust.code, 0, "{filter} {change:?}: {}", trust.stderr);
        apply(&work, filter, change);
        let run = work.run_with_path("p", &["doc.md"], &path(&work));
        for mark in ["SCRIPT-RAN", "INTERPRETER-RAN", "CHANGED-RAN"] {
            assert!(
                !work.path(mark).exists(),
                "{filter} {change:?}: {mark}\n{}",
                run.stderr
            );
        }
        assert_ne!(run.code, 0, "{filter} {change:?}: {}", run.stderr);
        assert!(
            run.stderr.contains("changed after 'weavon trust'") || run.stderr.contains("writable"),
            "{filter} {change:?}: {}",
            run.stderr
        );
    }
}

#[test]
fn a_refused_executable_filter_starts_in_no_interpreter() {
    for (extension, _) in INTERPRETERS {
        refused(extension, &format!("filt.{extension}"), 0o755);
    }
    refused("no-line", "filt", 0o755);
}

#[test]
fn a_refused_filter_that_is_not_executable_starts_in_no_interpreter() {
    for (extension, _) in INTERPRETERS {
        refused(
            &format!("{extension}-read"),
            &format!("filt.{extension}"),
            0o644,
        );
    }
}

#[test]
fn a_refused_webassembly_filter_is_not_loaded() {
    let work = Work::new("refused-wasm");
    write_mode(&work, "p/filt.wasm", "\0asm\u{1}\0\0\0", 0o644);
    work.write("p/doc.md", "word\n");
    work.write("p/weavon.yaml", "filters: [./filt.wasm]\nto: plain\n");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    apply(&work, "filt.wasm", Change::WorldWritable);
    let run = work.run("p", &["doc.md"]);
    assert_ne!(run.code, 0, "{}", run.stderr);
    assert!(run.stderr.contains("writable"), "{}", run.stderr);
    assert!(!run.stderr.contains("WebAssembly"), "{}", run.stderr);
}
