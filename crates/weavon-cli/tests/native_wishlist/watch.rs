use super::*;

#[test]
fn watch_once_builds_the_output_and_reports_the_tracked_files() {
    let work = Work::new("watch-once");
    work.write("input.md", "# Title\n\n!include child.md\n");
    work.write("child.md", "Child text.\n");
    let child = spawn_watch(
        &work,
        &[
            "input.md",
            "-o",
            "out.html",
            "--once",
            "-f",
            "markdown+x_include",
        ],
    );
    let (code, stderr) = finish_watch(child);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stderr.starts_with("Built out.html in ") && stderr.contains("(2 tracked files)"),
        "{stderr}"
    );
    let html = String::from_utf8(work.read("out.html")).expect("UTF-8");
    assert!(html.contains("<p>Child text.</p>"), "{html}");
    let child = spawn_watch(&work, &["child.md", "-o", "one.html", "--once"]);
    let (code, stderr) = finish_watch(child);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains("(1 tracked file)"), "{stderr}");
    let leftovers: Vec<_> = std::fs::read_dir(&work.0)
        .expect("the folder is read")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains("weavon-watch"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let missing = work.run(&["watch", "input.md", "--once"], "");
    assert_eq!(missing.code, 6);
    assert!(missing.stderr.contains("-o OUTPUT"), "{}", missing.stderr);
    let help = work.run(&["watch", "--help"], "");
    assert!(
        help.stdout
            .starts_with("Usage: weavon watch INPUT -o OUTPUT")
    );
}

#[test]
fn watch_rebuilds_after_a_change_of_an_included_file() {
    let work = Work::new("watch-live");
    work.write("input.md", "# Title\n\n!include child.md\n");
    work.write("child.md", "First version.\n");
    let child = spawn_watch(
        &work,
        &[
            "input.md",
            "-o",
            "out.html",
            "-f",
            "markdown+x_include",
            "--interval",
            "50",
            "--max-rebuilds",
            "1",
        ],
    );
    assert!(wait_for_text(&work.path("out.html"), "First version."));
    let input_before = work.read("input.md");
    work.write("child.md", "Second, longer version.\n");
    let (code, stderr) = finish_watch(child);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stderr.contains("Rebuilt out.html in "), "{stderr}");
    assert_eq!(work.read("input.md"), input_before);
    let html = String::from_utf8(work.read("out.html")).expect("UTF-8");
    assert!(html.contains("<p>Second, longer version.</p>"), "{html}");
}

#[test]
fn a_failed_watch_pass_keeps_the_last_good_output() {
    let work = Work::new("watch-error");
    work.write("input.md", "# Title\n\n!include child.md\n");
    work.write("child.md", "Good text.\n");
    let child = spawn_watch(
        &work,
        &[
            "input.md",
            "-o",
            "out.html",
            "-f",
            "markdown+x_include",
            "--interval",
            "50",
            "--max-rebuilds",
            "1",
        ],
    );
    assert!(wait_for_text(&work.path("out.html"), "Good text."));
    let good = work.read("out.html");
    work.write("input.md", "# Title\n\n!include missing.md\n");
    let (code, stderr) = finish_watch(child);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("Watch error (kept previous out.html): "),
        "{stderr}"
    );
    assert_eq!(work.read("out.html"), good);
    // `--once` gives a failure exit code and writes no output.
    let once = work.run(
        &[
            "watch",
            "input.md",
            "-o",
            "new.html",
            "--once",
            "-f",
            "markdown+x_include",
        ],
        "",
    );
    assert_eq!(once.code, 1, "{}", once.stderr);
    assert!(!work.path("new.html").exists());
}

#[test]
fn compat_mode_treats_watch_as_an_input_file() {
    let work = Work::new("watch-compat");
    for run in compat_runs(&work, &["watch"], "") {
        assert_eq!(run.code, 1);
        assert!(
            run.stderr
                .ends_with("watch: withBinaryFile: does not exist (No such file or directory)\n"),
            "{}",
            run.stderr
        );
    }
    work.write("watch", "# Watch\n");
    for run in compat_runs(&work, &["watch", "-t", "html"], "") {
        assert_eq!(run.code, 0, "{}", run.stderr);
        assert_eq!(run.stdout, "<h1 id=\"watch\">Watch</h1>\n");
    }
    let help: Vec<Run> = compat_runs(&work, &["--help"], "");
    for run in &help {
        assert_eq!(run.code, 0);
        assert_eq!(run.stdout, help[0].stdout);
        assert!(!run.stdout.contains("watch"));
    }
    let native = work.run(&["--help-all"], "");
    let (_, pandoc_options) = help[0].stdout.split_once('\n').expect("a usage line");
    assert!(native.stdout.ends_with(pandoc_options));
    assert!(native.stdout.contains("--watch"));
    assert!(
        work.run(&["help", "old"], "")
            .stdout
            .contains("watch  ->  convert")
    );
}
