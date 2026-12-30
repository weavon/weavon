//! Tests of the program with arguments that unit tests cannot give.

#[cfg(unix)]
mod child_stdin;

#[cfg(unix)]
#[test]
fn an_argument_that_is_not_utf8_becomes_a_replacement_character() {
    use std::os::unix::ffi::OsStrExt;
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> gives the metadata value "a\u{fffd}b" and exit code 0.
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["-f", "json", "-t", "json", "-M"])
        // ADR 28: the expected results are the results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
        .env("WEAVON_COMPAT", "pandoc-3.14")
        .arg(std::ffi::OsStr::from_bytes(b"t=a\xffb"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the program starts");
    if let Some(stdin) = child.stdin.take() {
        child_stdin::write(
            stdin,
            br#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[]}"#.as_slice(),
        );
    }
    let output = child.wait_with_output().expect("the program ends");
    assert_eq!(output.status.code(), Some(0));
    let text = String::from_utf8(output.stdout).expect("the output is UTF-8");
    assert!(
        text.contains(r#""t":{"t":"MetaString","c":"a\u{fffd}b"}"#) || text.contains("a\u{fffd}b")
    );
}

#[cfg(unix)]
#[test]
fn a_format_name_that_is_not_utf8_is_an_unknown_format() {
    use std::os::unix::ffi::OsStrExt;
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->: exit 21 and `Unknown input format '\u{fffd}'`.
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["-t", "json", "-f"])
        // ADR 28: the expected results are the results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
        .env("WEAVON_COMPAT", "pandoc-3.14")
        .arg(std::ffi::OsStr::from_bytes(b"\xff"))
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the program runs");
    assert_eq!(output.status.code(), Some(21));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "Unknown input format '\u{fffd}'\n"
    );
}

#[cfg(unix)]
#[test]
fn conversion_uses_the_original_path_bytes() -> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("weavon-args-{}", std::process::id()));
    fs::create_dir(&root)?;
    let input = OsStr::from_bytes(b"doc-\xff.md");
    let output = OsStr::from_bytes(b"out-\xfe.html");
    fs::write(root.join("doc-�.md"), "wrong")?;
    fs::write(root.join("out-�.html"), "untouched")?;
    let run = |args: &[&OsStr]| {
        Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&root)
            .env_remove("WEAVON_COMPAT")
            .args(args)
            .output()
    };
    let dumped = run(&[
        OsStr::new("--compat=pandoc"),
        OsStr::new("--dump-args"),
        input,
        OsStr::from_bytes(b"-oout-\xfe.html"),
    ])?;
    assert!(dumped.status.success(), "{dumped:?}");
    assert_eq!(dumped.stdout, "out-�.html\ndoc-�.md\n".as_bytes());
    match fs::write(root.join(input), "*right*") {
        Ok(()) => {
            let result = run(&[input, OsStr::new("-o"), output])?;
            assert!(result.status.success(), "{result:?}");
            assert_eq!(fs::read(root.join(output))?, b"<p><em>right</em></p>\n");
            let result = run(&[
                OsStr::new("--max-memory=256"),
                input,
                OsStr::new("-o"),
                output,
            ])?;
            assert!(result.status.success(), "{result:?}");
            assert_eq!(fs::read(root.join(output))?, b"<p><em>right</em></p>\n");
            let resources = root.join(OsStr::from_bytes(b"assets-\xfb"));
            fs::create_dir(&resources)?;
            fs::write(resources.join("before.html"), "<div>Included</div>")?;
            let included = run(&[
                input,
                OsStr::from_bytes(b"--resource-path=assets-\xfb"),
                OsStr::new("--include-before-body=before.html"),
            ])?;
            assert!(included.status.success(), "{included:?}");
            assert!(String::from_utf8_lossy(&included.stdout).contains("<div>Included</div>"));
            let defaults = OsStr::from_bytes(b"opts-\xfc.yaml");
            fs::write(root.join(defaults), "to: plain\n")?;
            let convert = [
                OsStr::new("convert"),
                input,
                OsStr::new("--defaults"),
                defaults,
                OsStr::from_bytes(b"--output-dir=dir-\xfd"),
            ];
            for _ in 0..2 {
                let result = run(&convert)?;
                assert!(result.status.success(), "{result:?}");
            }
            assert_eq!(
                fs::read(root.join(OsStr::from_bytes(b"dir-\xfd/doc-\xff.txt")))?,
                b"right\n"
            );
        }
        Err(error) if error.raw_os_error() == Some(nix::errno::Errno::EILSEQ as i32) => {
            assert!(!run(&[input])?.status.success());
            assert!(
                !run(&[OsStr::new("doc-�.md"), OsStr::new("-o"), output])?
                    .status
                    .success()
            );
        }
        Err(error) => return Err(error),
    }
    assert_eq!(fs::read(root.join("out-�.html"))?, b"untouched");
    fs::remove_dir_all(root)
}

#[test]
fn deprecated_highlight_flags_warn_once_when_deep_document_escalates() {
    let root = std::env::temp_dir().join(format!("weavon-deep-warn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    let deep = root.join("deep.md");
    std::fs::write(&deep, format!("{} x\n", ">".repeat(200))).expect("write deep.md");

    let cases: &[(&[&str], &str)] = &[
        (
            &["--no-highlight"],
            "[WARNING] Deprecated: --no-highlight. Use --syntax-highlighting=none instead.",
        ),
        (
            &["--highlight-style=tango"],
            "[WARNING] Deprecated: --highlight-style. Use --syntax-highlighting instead.",
        ),
    ];

    for compat in [None, Some("pandoc")] {
        for (flags, expected) in cases {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_weavon"));
            cmd.current_dir(&root)
                .env_remove("WEAVON_COMPAT")
                .env_remove("WEAVON_CONFIG");
            if let Some(mode) = compat {
                cmd.arg(format!("--compat={mode}"));
            }
            cmd.args(*flags).arg(&deep).args(["-t", "html"]);
            let out = cmd.output().expect("weavon runs");
            assert!(
                out.status.success(),
                "compat={compat:?} flags={flags:?} stderr={}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stderr = String::from_utf8_lossy(&out.stderr);
            let count = stderr.lines().filter(|line| *line == *expected).count();
            assert_eq!(
                count, 1,
                "expected warning once for compat={compat:?} flags={flags:?}, got stderr:\n{stderr}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn shallow_run_blocked_on_full_pipe_exits_on_signal() {
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let root = std::env::temp_dir().join(format!("weavon-shallow-sig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    let mid = root.join("mid.md");
    let mut text = String::new();
    for i in 0..2500 {
        text.push_str(&format!("## H {i}\n\nsome words {i}\n\n"));
    }
    std::fs::write(&mid, text).expect("write mid.md");

    for sig in [
        nix::sys::signal::Signal::SIGTERM,
        nix::sys::signal::Signal::SIGINT,
    ] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(&root)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .arg(&mid)
            .args(["-t", "html"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn weavon");
        let _hold_pipe_open = child.stdout.take();
        std::thread::sleep(Duration::from_millis(300));
        let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).expect("pid fits i32"));
        nix::sys::signal::kill(pid, sig).expect("send signal");

        let mut exited = None;
        for _ in 0..80 {
            if let Some(status) = child.try_wait().expect("poll child") {
                exited = Some(status);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if exited.is_none() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("shallow run remained alive after {sig:?}");
        }
        let status = exited.expect("child exited");
        assert!(
            status.signal() == Some(sig as i32) || status.code() == Some(128 + sig as i32),
            "unexpected exit status for {sig:?}: {status:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
