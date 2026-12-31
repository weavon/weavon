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
fn wait_for_signal_exit(
    mut child: std::process::Child,
    sig: nix::sys::signal::Signal,
    label: &str,
) -> Result<(), String> {
    use std::os::unix::process::ExitStatusExt as _;
    use std::time::Duration;

    let raw_pid = i32::try_from(child.id()).map_err(|err| format!("{label}: {err}"))?;
    let pid = nix::unistd::Pid::from_raw(raw_pid);
    nix::sys::signal::kill(pid, sig).map_err(|err| format!("{label}: kill {sig:?}: {err}"))?;
    for _ in 0..80 {
        if let Some(status) = child
            .try_wait()
            .map_err(|err| format!("{label}: try_wait: {err}"))?
        {
            if status.signal() == Some(sig as i32) || status.code() == Some(128 + sig as i32) {
                return Ok(());
            }
            return Err(format!(
                "unexpected exit status for {label} ({sig:?}): {status:?}"
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(format!("{label} remained alive after {sig:?}"))
}

#[cfg(unix)]
#[test]
fn shallow_run_blocked_on_full_pipe_exits_on_signal() {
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
        nix::sys::signal::Signal::SIGHUP,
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
        wait_for_signal_exit(child, sig, "shallow run on full stdout pipe")
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn deep_fifo_markdown_input_converts_without_losing_data() {
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("weavon-fifo-deep-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    let deep = root.join("deep.md");
    let payload = format!("{} x\n", ">".repeat(36));
    std::fs::write(&deep, &payload).expect("write deep.md");

    for compat in [None, Some("pandoc")] {
        let mut expected_cmd = Command::new(env!("CARGO_BIN_EXE_weavon"));
        expected_cmd
            .current_dir(&root)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG");
        if let Some(mode) = compat {
            expected_cmd.arg(format!("--compat={mode}"));
        }
        let expected = expected_cmd
            .arg(&deep)
            .args(["-t", "html"])
            .output()
            .expect("regular file run");
        assert!(expected.status.success(), "{expected:?}");

        let fifo = root.join(format!("in-{}.md", compat.unwrap_or("native")));
        let _ = std::fs::remove_file(&fifo);
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("mkfifo");
        let fifo_writer = fifo.clone();
        let data = payload.clone();
        let writer = std::thread::spawn(move || {
            std::fs::write(&fifo_writer, data).expect("write fifo");
        });

        let mut fifo_cmd = Command::new(env!("CARGO_BIN_EXE_weavon"));
        fifo_cmd
            .current_dir(&root)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG");
        if let Some(mode) = compat {
            fifo_cmd.arg(format!("--compat={mode}"));
        }
        let actual = fifo_cmd
            .arg(&fifo)
            .args(["-t", "html"])
            .output()
            .expect("fifo run");
        writer.join().expect("writer thread");
        assert!(
            actual.status.success(),
            "compat={compat:?} stderr={}",
            String::from_utf8_lossy(&actual.stderr)
        );
        assert_eq!(actual.stdout, expected.stdout, "compat={compat:?}");
    }

    let stdin_link = root.join("stdin-link.md");
    let _ = std::fs::remove_file(&stdin_link);
    std::os::unix::fs::symlink("/dev/stdin", &stdin_link).expect("symlink /dev/stdin");
    let mut link_child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&root)
        .env_remove("WEAVON_COMPAT")
        .env_remove("WEAVON_CONFIG")
        .arg(&stdin_link)
        .args(["-t", "html"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn stdin symlink run");
    {
        use std::io::Write as _;
        link_child
            .stdin
            .take()
            .expect("stdin pipe")
            .write_all(payload.as_bytes())
            .expect("write stdin");
    }
    let link_out = link_child.wait_with_output().expect("wait stdin symlink");
    assert!(
        link_out.status.success(),
        "stdin symlink stderr={}",
        String::from_utf8_lossy(&link_out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&link_out.stdout).contains("<blockquote>"),
        "stdin symlink stdout={}",
        String::from_utf8_lossy(&link_out.stdout)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn shallow_run_blocked_on_stderr_or_stalled_input_exits_on_signal() {
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let root = std::env::temp_dir().join(format!("weavon-shallow-sig2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");

    let warn_md = root.join("warn.md");
    let mut text = String::new();
    for i in 0..3000 {
        text.push_str(&format!("[a{i}]: x\n[a{i}]: y\n\n"));
    }
    std::fs::write(&warn_md, text).expect("write warn.md");

    let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&root)
        .env_remove("WEAVON_COMPAT")
        .env_remove("WEAVON_CONFIG")
        .arg(&warn_md)
        .args(["-t", "html"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn warn weavon");
    let _hold_stderr = child.stderr.take();
    std::thread::sleep(Duration::from_millis(400));
    wait_for_signal_exit(
        child,
        nix::sys::signal::Signal::SIGTERM,
        "shallow run on full stderr pipe",
    )
    .unwrap_or_else(|err| panic!("{err}"));

    let fifo = root.join("stalled.md");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).expect("mkfifo");
    let _holder = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&fifo)
        .expect("open fifo read-write");
    let stalled = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&root)
        .env_remove("WEAVON_COMPAT")
        .env_remove("WEAVON_CONFIG")
        .arg(&fifo)
        .args(["-t", "html"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn stalled weavon");
    std::thread::sleep(Duration::from_millis(300));
    wait_for_signal_exit(
        stalled,
        nix::sys::signal::Signal::SIGTERM,
        "stalled FIFO input",
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn escalation_emits_latin1_and_unknown_output_warnings_once() {
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("weavon-escalate-warn-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");

    let latin1 = root.join("l1.md");
    let mut bytes = b"caf\xe9\n\n".to_vec();
    bytes.extend(std::iter::repeat_n(b'>', 40));
    bytes.extend_from_slice(b" x\n");
    std::fs::write(&latin1, bytes).expect("write l1.md");

    let out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&root)
        .env_remove("WEAVON_COMPAT")
        .env_remove("WEAVON_CONFIG")
        .args(["--compat=pandoc", "l1.md", "-t", "html"])
        .output()
        .expect("run compat latin1");
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let count = stderr
        .lines()
        .filter(|line| line.contains("is not UTF-8 encoded: falling back to latin1."))
        .count();
    assert_eq!(count, 1, "expected one latin1 warning, got:\n{stderr}");

    let native_out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&root)
        .env_remove("WEAVON_COMPAT")
        .env_remove("WEAVON_CONFIG")
        .args(["l1.md", "-t", "html"])
        .output()
        .expect("run native latin1");
    assert!(native_out.status.success(), "{native_out:?}");
    let native_stderr = String::from_utf8_lossy(&native_out.stderr);
    assert!(
        !native_stderr.contains("[WARNING] l1.md is not UTF-8 encoded"),
        "native mode should not duplicate compat warning:\n{native_stderr}"
    );

    let unknown_out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&root)
        .env_remove("WEAVON_COMPAT")
        .env_remove("WEAVON_CONFIG")
        .args(["--compat=pandoc", "l1.md", "-o", "out.unknownext"])
        .output()
        .expect("run unknown ext");
    assert!(unknown_out.status.success(), "{unknown_out:?}");
    let unknown_stderr = String::from_utf8_lossy(&unknown_out.stderr);
    let ext_count = unknown_stderr
        .lines()
        .filter(|line| line.contains("Could not deduce format from file extension .unknownext"))
        .count();
    assert_eq!(
        ext_count, 1,
        "expected one unknown-extension warning, got:\n{unknown_stderr}"
    );
    let l1_count = unknown_stderr
        .lines()
        .filter(|line| line.contains("is not UTF-8 encoded: falling back to latin1."))
        .count();
    assert_eq!(
        l1_count, 1,
        "expected one latin1 warning with unknown ext, got:\n{unknown_stderr}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn nested_math_braces_do_not_overflow_small_stack() {
    use std::process::Command;

    let root = std::env::temp_dir().join(format!("weavon-math-stack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    let sub = root.join("sub.md");
    let doc = format!("${}x{}$\n", "x_{".repeat(200), "}".repeat(200));
    std::fs::write(&sub, doc).expect("write sub.md");

    let bin = env!("CARGO_BIN_EXE_weavon");
    for mode in ["", "--compat=pandoc"] {
        let out = Command::new("bash")
            .current_dir(&root)
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_CONFIG")
            .args([
                "-c",
                &format!("ulimit -s 256; \"{bin}\" {mode} sub.md -t html"),
            ])
            .output()
            .expect("run nested math under 256 KiB stack");
        assert!(
            out.status.success(),
            "mode={mode:?} status={:?} stderr={}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("<msub>"),
            "mode={mode:?} stdout={}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
