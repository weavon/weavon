//! Folder builds keep the same files and diagnostics across edits and retries.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Work(PathBuf);

impl Work {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "weavon-receipts-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("docs"))?;
        Ok(Self(root))
    }

    fn write(&self, file: &str, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
        fs::write(self.0.join(file), bytes)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_weavon"));
        cmd.current_dir(&self.0)
            .args(args)
            .env("HOME", self.0.join(".home"))
            .env("XDG_STATE_HOME", self.0.join(".state"))
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn run(&self, args: &[&str], code: i32) -> std::io::Result<Output> {
        let out = self.command(args).output()?;
        assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
        Ok(out)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn skewed_jobs_keep_the_discovery_order_of_indexes_and_errors() -> Result {
    let work = Work::new()?;
    for (name, size) in [("a", 1), ("b", 800), ("c", 40), ("d", 800)] {
        work.write(
            &format!("docs/{name}.md"),
            format!("# {name}\n\n{}", "test ".repeat(size)),
        )?;
    }
    let mut first = None;
    for jobs in ["1", "4", "2"] {
        work.run(&["build", "docs", "--emit-llms-txt", "--jobs", jobs], 0)?;
        let index = fs::read_to_string(work.0.join("dist/llms.txt"))?;
        let full = fs::read(work.0.join("dist/llms-full.txt"))?;
        let errors = work.run(
            &[
                "build",
                "docs",
                "-f",
                "json",
                "--jobs",
                jobs,
                "--keep-going",
            ],
            1,
        )?;
        let message = String::from_utf8(errors.stderr)?;
        for (text, suffix) in [(&index, ".html"), (&message, ".md")] {
            let mut rest = text.as_str();
            for name in ["a", "b", "c", "d"] {
                rest = rest
                    .split_once(&format!("{name}{suffix}"))
                    .ok_or(text.clone())?
                    .1;
            }
        }
        let snapshot = (
            index,
            full,
            message
                .split("Converted ")
                .next()
                .unwrap_or_default()
                .to_owned(),
        );
        assert_eq!(&snapshot, first.get_or_insert_with(|| snapshot.clone()));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_full_stdout_fails_the_process() -> Result {
    let work = Work::new()?;
    work.write("docs/a.md", "# output\n")?;
    let full = std::path::Path::new("/dev/full");
    if full.try_exists()? {
        let run = work
            .command(&["docs/a.md", "-t", "html"])
            .stdout(fs::OpenOptions::new().write(true).open(full)?)
            .output()?;
        assert_eq!(run.status.code(), Some(1), "{run:?}");
        let error = String::from_utf8(run.stderr)?;
        assert!(error.contains("<stdout>"), "{error}");
        assert!(
            error.contains(&std::io::Error::from(nix::errno::Errno::ENOSPC).to_string()),
            "{error}"
        );
    }
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
fn simultaneous_retries_clear_the_stopped_builds_staging_files() -> Result {
    let work = Work::new()?;
    fs::create_dir(work.0.join("docs/sub"))?;
    work.write("docs/sub/a.md", "# first\n")?;
    work.write("docs/b.md", "# second\n")?;
    let args = ["build", "docs", "--jobs", "2"];
    for point in [
        "WEAVON_TEST_STOP_BEFORE_RENAME",
        "WEAVON_TEST_STOP_BEFORE_HASH_LINE",
        "WEAVON_TEST_STOP_BEFORE_RECORD",
    ] {
        work.write("docs/sub/a.md", format!("# {point}\n"))?;
        let stopped = work.command(&args).env(point, "1").output()?;
        assert_eq!(stopped.status.code(), Some(70), "{stopped:?}");
        assert!(work.0.join("dist/.weavon-generated.pending").exists());
        let first = work.command(&args).spawn()?;
        let second = work.command(&args).spawn()?;
        for child in [first, second] {
            let run = child.wait_with_output()?;
            assert!(run.status.success(), "{run:?}");
        }
        assert!(fs::read_to_string(work.0.join("dist/sub/a.html"))?.contains(point));
        let mut dirs = vec![work.0.join("dist"), work.0.join(".weavon-cache")];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    assert!(
                        matches!(
                            path.extension().and_then(|ext| ext.to_str()),
                            Some("html" | "wvc")
                        ) || path.ends_with(".weavon-generated")
                            || path.ends_with(".weavon-output"),
                        "{path:?}"
                    );
                }
            }
        }
    }
    Ok(())
}

fn snapshot(
    root: &std::path::Path,
) -> std::io::Result<std::collections::BTreeMap<PathBuf, Vec<u8>>> {
    let mut files = std::collections::BTreeMap::new();
    let mut dirs = vec![PathBuf::new()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(root.join(&dir))? {
            let entry = entry?;
            let relative = dir.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                dirs.push(relative);
            } else {
                files.insert(relative, fs::read(entry.path())?);
            }
        }
    }
    Ok(files)
}

fn stamp(path: &std::path::Path) -> std::io::Result<std::time::SystemTime> {
    let file = fs::File::options().write(true).open(path)?;
    file.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000),
    )?;
    file.metadata()?.modified()
}

#[test]
fn random_edits_match_uncached_builds_and_only_rewrite_the_changed_page() -> Result {
    let warm = Work::new()?;
    let cold = Work::new()?;
    for work in [&warm, &cold] {
        for n in 0..8 {
            work.write(
                &format!("docs/p{n}.md"),
                format!("# Page {n}\n\n![image](figure.svg)\n"),
            )?;
        }
    }
    let mut seed = 0x2012_1112u32;
    for edit in 0..16 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let changed = seed >> 29;
        let keep = warm.0.join(format!("dist/p{}.html", (changed + 1) % 8));
        let cached = (edit > 0 && edit != 3 && edit != 9)
            .then(|| stamp(&keep))
            .transpose()?;
        for work in [&warm, &cold] {
            work.write(
                &format!("docs/p{changed}.md"),
                format!("# Revision {seed}\n\n![image](figure.svg)\n"),
            )?;
            if edit == 3 || edit == 9 {
                work.write(
                    "docs/figure.svg",
                    format!(
                        "<svg xmlns=\"http://www.w3.org/2000/svg\"><title>{seed}</title></svg>"
                    ),
                )?;
            }
        }
        warm.run(&["build", "docs", "--jobs", "3"], 0)?;
        cold.run(&["build", "docs", "--jobs", "1", "--no-cache"], 0)?;
        assert_eq!(
            snapshot(&warm.0.join("dist"))?,
            snapshot(&cold.0.join("dist"))?,
            "edit {edit}"
        );
        if let Some(old) = cached {
            assert_eq!(fs::metadata(keep)?.modified()?, old, "edit {edit}");
        }
    }
    Ok(())
}

#[test]
fn missing_or_damaged_products_and_a_forced_build_cannot_hit() -> Result {
    for optimize in [false, true] {
        let work = Work::new()?;
        let mut args = vec!["build", "docs"];
        if optimize {
            args.push("--optimize-assets");
        }
        work.write("docs/a.md", "# A\n\n![image](a.svg)\n")?;
        let image = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><title>test</title></svg>";
        work.write("docs/a.svg", image)?;
        work.run(&args, 0)?;
        let folder = work.0.join("dist");
        let products = snapshot(&folder)?;
        let asset = folder.join(
            products
                .keys()
                .find(|p| p.extension().is_some_and(|e| e == "svg"))
                .ok_or("missing image")?,
        );
        let html = folder.join("a.html");
        let old = stamp(&html)?;
        work.run(&args, 0)?;
        assert_eq!(fs::metadata(&html)?.modified()?, old);
        fs::remove_file(&asset)?;
        work.run(&args, 0)?;
        assert_eq!(fs::read(&asset)?, image);
        fs::write(&asset, "damaged")?;
        work.run(&args, 0)?;
        assert_eq!(snapshot(&folder)?, products);
        fs::remove_file(&html)?;
        work.run(&args, 0)?;
        assert_eq!(snapshot(&folder)?, products);
        let old = stamp(&html)?;
        args.push("--force");
        work.run(&args, 0)?;
        assert_ne!(fs::metadata(&html)?.modified()?, old);
    }
    Ok(())
}

#[test]
fn warnings_replay_on_a_hit_and_revoke_the_receipt_on_failure() -> Result {
    let work = Work::new()?;
    work.write("docs/warn.md", b"Text \xff\n")?;
    let args = ["build", "docs"];
    let page = work.0.join("dist/warn.html");
    let cold = work.run(&args, 0)?;
    let old = stamp(&page)?;
    let warm = work.run(&args, 0)?;
    let diagnostic = |out: &Output| {
        String::from_utf8_lossy(&out.stderr)
            .split("Converted ")
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    assert!(diagnostic(&warm).contains("W_NOT_UTF8_ENCODED"));
    assert_eq!(diagnostic(&cold), diagnostic(&warm));
    assert_eq!(fs::metadata(&page)?.modified()?, old);
    let failure = work.run(&["build", "docs", "--fail-if-warnings"], 1)?;
    assert!(
        fs::read_dir(work.0.join(".weavon-cache/receipts"))?
            .next()
            .is_none()
    );
    let uncached = work.run(&["build", "docs", "--fail-if-warnings", "--no-cache"], 1)?;
    assert_eq!(diagnostic(&failure), diagnostic(&uncached));
    assert_eq!(fs::metadata(&page)?.modified()?, old);
    Ok(())
}

#[test]
fn creating_an_earlier_resource_changes_the_embedded_image() -> Result {
    let work = Work::new()?;
    fs::create_dir(work.0.join("fallback"))?;
    work.write("docs/a.md", "# A\n\n![image](figure.svg)\n")?;
    work.write(
        "fallback/figure.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\">fallback</svg>",
    )?;
    let args = [
        "build",
        "docs",
        "--embed-resources",
        "--resource-path=fallback",
    ];
    work.run(&args, 0)?;
    let page = work.0.join("dist/a.html");
    let before = fs::read(&page)?;
    let old = stamp(&page)?;
    work.run(&args, 0)?;
    assert_eq!(fs::metadata(&page)?.modified()?, old);
    work.write(
        "docs/figure.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\">priority</svg>",
    )?;
    work.run(&args, 0)?;
    let after = fs::read(&page)?;
    assert_ne!(before, after);
    work.run(&[args.as_slice(), &["--no-cache"]].concat(), 0)?;
    assert_eq!(after, fs::read(&page)?);
    Ok(())
}

#[test]
fn corrupt_receipts_and_changes_to_settings_require_a_conversion() -> Result {
    let work = Work::new()?;
    work.write("docs/a.md", "# A\n")?;
    let args = ["build", "docs"];
    work.run(&args, 0)?;
    let root = work.0.join(".weavon-cache");
    let pc = weavon::cache::PersistentCache::open(&root).ok_or("invalid cache root")?;
    let receipt = fs::read_dir(root.join("receipts"))?
        .next()
        .ok_or("missing receipt")??
        .path();
    let key = receipt
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("missing key")?;
    let page = work.0.join("dist/a.html");
    let valid = pc.receipt(key).ok_or("not a receipt")?;
    for malformed in [
        String::new(),
        format!("{valid}\0"),
        format!("{valid}trailing"),
        valid.replace("docs/a.md", "docs/other.md"),
    ] {
        let old = stamp(&page)?;
        pc.put_receipt(key, &malformed)?;
        work.run(&args, 0)?;
        assert_ne!(fs::metadata(&page)?.modified()?, old);
        assert_eq!(pc.receipt(key).as_ref(), Some(&valid));
    }
    fs::write(&receipt, b"bad checksum")?;
    work.run(&args, 0)?;
    assert_eq!(pc.receipt(key).as_ref(), Some(&valid));
    let before = fs::read(&page)?;
    work.run(&["build", "docs", "--section-divs"], 0)?;
    assert_ne!(before, fs::read(&page)?);
    work.run(&["build", "docs", "-f", "json"], 1)?;
    assert!(!receipt.exists());
    Ok(())
}

#[test]
fn a_build_prunes_old_cache_entries_automatically() -> Result {
    let work = Work::new()?;
    work.write("docs/a.md", "# A\n")?;
    let dir = work.0.join(".weavon-cache/ast");
    fs::create_dir_all(&dir)?;
    let old = dir.join(format!("{}.wvc", "a".repeat(64)));
    let file = fs::File::create(&old)?;
    file.set_len(256 << 20)?;
    file.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000),
    )?;
    drop(file);
    work.run(&["build", "docs"], 0)?;
    assert!(!old.exists());
    assert!(
        fs::read_dir(work.0.join(".weavon-cache/receipts"))?
            .next()
            .is_some()
    );
    Ok(())
}

#[test]
fn shared_indexes_and_chunked_pages_match_uncached_builds_without_receipts() -> Result {
    for flags in [&["--emit-llms-txt"][..], &["-t", "chunkedhtml"]] {
        let warm = Work::new()?;
        let cold = Work::new()?;
        for revision in ["First", "Second"] {
            for work in [&warm, &cold] {
                work.write("docs/a.md", format!("# Chapter\n\n{revision}\n"))?;
                work.write("docs/b.md", "# Other\n")?;
                if flags.contains(&"chunkedhtml") && work.0.join("dist").is_dir() {
                    fs::remove_dir_all(work.0.join("dist"))?;
                }
            }
            let args = [&["build", "docs"][..], flags].concat();
            warm.run(&args, 0)?;
            cold.run(&[args.as_slice(), &["--no-cache"]].concat(), 0)?;
            assert_eq!(
                snapshot(&warm.0.join("dist"))?,
                snapshot(&cold.0.join("dist"))?
            );
            assert!(!warm.0.join(".weavon-cache/receipts").exists());
        }
    }
    Ok(())
}

#[test]
fn recreating_an_output_keeps_transitive_dependencies_in_the_receipt() -> Result {
    let work = Work::new()?;
    let args = [
        "build",
        "docs/a.md",
        "-f",
        "markdown+x_include",
        "--cache-dir",
        "cache",
    ];
    work.write("docs/a.md", "# Hello\n\n!include snippet.txt\n")?;
    work.write("docs/snippet.txt", "first\n")?;
    work.run(&args, 0)?;
    let page = work.0.join("dist/a.html");
    fs::remove_file(&page)?;
    work.run(&args, 0)?;
    work.write("docs/snippet.txt", "other\n")?;
    work.run(&args, 0)?;
    assert_eq!(
        fs::read_to_string(page)?.replace("\r\n", "\n"),
        "<h1 id=\"hello\">Hello</h1>\n<p>other</p>\n"
    );
    Ok(())
}

#[test]
fn a_mix_of_hits_and_misses_replays_warnings_in_discovery_order() -> Result {
    let work = Work::new()?;
    for (name, size) in [("a", 3), ("b", 5000), ("c", 20)] {
        let mut input = vec![b'a'; size];
        input.extend_from_slice(b"\n\nBad byte \xff\n");
        work.write(&format!("docs/{name}.md"), input)?;
    }
    let args = ["build", "docs", "--jobs", "3"];
    let diagnostics = |output: Output| -> Result<String> {
        let stderr = String::from_utf8(output.stderr)?;
        Ok(stderr
            .split("Converted ")
            .next()
            .unwrap_or_default()
            .to_owned())
    };
    let first = diagnostics(work.run(&args, 0)?)?;
    assert_eq!(first.matches("W_NOT_UTF8_ENCODED").count(), 3, "{first}");
    assert!(first.find("a.md").ok_or("missing a")? < first.find("b.md").ok_or("missing b")?);
    assert!(first.find("b.md").ok_or("missing b")? < first.find("c.md").ok_or("missing c")?);
    let page = work.0.join("dist/a.html");
    let old = stamp(&page)?;
    fs::remove_file(work.0.join("dist/b.html"))?;
    assert_eq!(diagnostics(work.run(&args, 0)?)?, first);
    assert_eq!(fs::metadata(page)?.modified()?, old);
    for flag in ["--no-cache", "--emit-llms-txt"] {
        let run = work.run(&[args.as_slice(), &[flag]].concat(), 0)?;
        assert_eq!(diagnostics(run)?, first);
    }
    Ok(())
}

#[test]
fn an_unchanged_page_still_reserves_its_copied_image() -> Result {
    let work = Work::new()?;
    fs::create_dir(work.0.join("other"))?;
    work.write("docs/a.md", "![first](image.svg)\n")?;
    work.write("docs/image.svg", "<svg>first</svg>")?;
    work.write("other/b.md", "# Other\n")?;
    work.write("other/image.svg", "<svg>second</svg>")?;
    let args = ["build", "docs", "other", "--jobs", "1"];
    work.run(&args, 0)?;
    work.write("other/b.md", "![second](image.svg)\n")?;
    for extra in [&[][..], &["--no-cache"]] {
        let run = work.run(&[args.as_slice(), extra].concat(), 1)?;
        assert!(String::from_utf8(run.stderr)?.contains("colliding assets"));
        assert_eq!(
            fs::read(work.0.join("dist/image.svg"))?,
            b"<svg>first</svg>"
        );
    }
    Ok(())
}
