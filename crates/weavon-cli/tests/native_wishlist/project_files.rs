use super::*;

#[test]
fn weavon_yaml_profiles_and_print_config() {
    let work = Work::new("config");
    // A project file above the folder with `.git` does not count.
    std::fs::create_dir_all(work.path("repo/.git")).expect("repo");
    work.write("weavon.yaml", "to: latex\n");
    work.write(
        "repo/weavon.yaml",
        "to: plain\nprofiles:\n  web:\n    to: html\n",
    );
    work.write("repo/deep/x/doc.md", "# Hi\n");
    work.write("other/.git/HEAD", "");
    work.write("other/doc.md", "# Hi\n");
    let run = work.run(&["repo/deep/x/doc.md"], "");
    assert_eq!(run.stdout, "Hi\n");
    let run = work.run(&["repo/deep/x/doc.md", "--profile", "web"], "");
    assert_eq!(run.stdout, "<h1 id=\"hi\">Hi</h1>\n");
    let run = work.run(
        &["repo/deep/x/doc.md", "--profile=web", "-t", "markdown"],
        "",
    );
    assert_eq!(run.stdout, "# Hi\n");
    let run = work.run(&["repo/deep/x/doc.md", "--no-config"], "");
    assert_eq!(run.stdout, "<h1 id=\"hi\">Hi</h1>\n");
    let run = work.run(&["other/doc.md"], "");
    assert_eq!(run.stdout, "<h1 id=\"hi\">Hi</h1>\n");
    let run = work.run(&["repo/deep/x/doc.md", "--profile", "wbe"], "");
    assert_eq!(run.code, 6);
    assert!(run.stderr.contains("Did you mean 'web'?"), "{}", run.stderr);
    let run = work.run(
        &[
            "repo/deep/x/doc.md",
            "--profile=web",
            "--print-config",
            "-s",
        ],
        "",
    );
    assert_eq!(run.code, 0);
    assert!(run.stdout.contains("# profiles: web\n"), "{}", run.stdout);
    assert!(
        run.stdout.contains("to: html  # profile web in "),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("standalone: true  # command line\n"));
    assert!(run.stdout.contains("compat: native"));
    let run = work.run_with(&["--print-config"], "", |c| {
        c.env("WEAVON_COMPAT", "pandoc-3.14");
    });
    assert_eq!(run.code, 6);
}

#[cfg(unix)]
#[test]
fn an_untrusted_project_file_cannot_run_filters_or_write_files() {
    let work = Work::new("trust-filters");
    write_marking_filter(&work, "f.sh");
    let victim = format!("victim-{}.txt", std::process::id());
    work.write(
        "weavon.yaml",
        &format!("filters: [./f.sh]\noutput-file: ../{victim}\nto: plain\n"),
    );
    work.write("README.md", "# Hi\n");
    let outside = work.path("..").join(&victim);
    let run = work.run(&["README.md"], "");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "Hi\n"),
        "{}",
        run.stderr
    );
    assert!(!work.path("PWNED").exists(), "the filter ran");
    assert!(!outside.exists(), "the output file was written");
    for key in ["filters", "output-file"] {
        let warning = format!("weavon.yaml: '{key}' needs trust and was skipped");
        assert!(run.stderr.contains(&warning), "{}", run.stderr);
    }
    // `--sandbox` skips the project file completely.
    let run = work.run(&["--sandbox", "README.md"], "");
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (0, "<h1 id=\"hi\">Hi</h1>\n", "")
    );
    assert!(
        !work.path("PWNED").exists(),
        "the filter ran with --sandbox"
    );
    assert!(!outside.exists());
    let trust = work.run(&["trust"], "");
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    let run = work.run(&["README.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        work.path("PWNED").exists(),
        "the trusted filter did not run"
    );
    let _ = std::fs::remove_file(&outside);
}

#[test]
fn an_untrusted_project_file_turns_on_includes_only_inside_its_folder() {
    let work = Work::new("trust-include");
    work.write(
        "proj/weavon.yaml",
        "from: markdown+x_include+smart\nto: plain\n",
    );
    work.write("proj/part.txt", "INSIDE-LINE\n");
    work.write("secret.txt", "SECRET-LINE\n");
    work.write("proj/doc.md", "Text...\n\n!include part.txt\n");
    let run = work.run(&["proj/doc.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("INSIDE-LINE"), "{}", run.stdout);
    assert!(run.stdout.contains("Text…"), "{}", run.stdout);
    assert!(!run.stderr.contains("needs trust"), "{}", run.stderr);
    work.write("proj/doc.md", "Text...\n\n!include ../secret.txt\n");
    let run = work.run(&["proj/doc.md"], "");
    assert!(!run.stdout.contains("SECRET-LINE"), "{}", run.stdout);
}

#[test]
fn trusted_config_paths_start_at_the_folder_of_the_file() {
    let work = Work::new("trust-paths");
    work.write("docs/weavon.yaml", "filters: [upper.lua]\nto: plain\n");
    work.write(
        "docs/upper.lua",
        "function Str(el) return pandoc.Str(el.text:upper()) end\n",
    );
    work.write("docs/a.md", "word\n");
    for args in [
        &["--config", "docs/weavon.yaml", "docs/a.md"][..],
        &["--config=docs/weavon.yaml", "docs/a.md"],
    ] {
        let run = work.run(args, "");
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "WORD\n"),
            "{args:?}: {}",
            run.stderr
        );
    }
    // Without trust, the Lua filter is skipped.
    let run = work.run(&["docs/a.md"], "");
    assert_eq!(run.stdout, "word\n");
    let trust = work.run(&["trust", "docs/weavon.yaml"], "");
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    let run = work.run(&["docs/a.md"], "");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "WORD\n"),
        "{}",
        run.stderr
    );
    for run in compat_runs(&work, &["--config", "docs/weavon.yaml"], "") {
        assert_eq!(run.code, 6);
        assert!(
            run.stderr.starts_with("Unknown option --config."),
            "{}",
            run.stderr
        );
    }
    // `compat` in the file is an error.
    work.write("c/weavon.yaml", "compat: pandoc-3.14\n");
    work.write("c/a.md", "x\n");
    let run = work.run(&["c/a.md"], "");
    assert_eq!(run.code, 6);
    assert!(
        run.stderr.contains("`compat` is not permitted"),
        "{}",
        run.stderr
    );
}

#[test]
fn includes_stay_in_the_root_folder() {
    let work = Work::new("include-root");
    work.write("secret.txt", "SECRET-LINE\n");
    work.write("docs/abs.md", "");
    let absolute = work.path("secret.txt");
    work.write(
        "docs/abs.md",
        &format!("!include {} code=\n", absolute.display()),
    );
    work.write("docs/rel.md", "!include ../secret.txt\n");
    for doc in ["docs/abs.md", "docs/rel.md"] {
        let run = work.run(&["-f", "markdown+x_include", "-t", "plain", doc], "");
        assert_eq!(run.code, 4, "{doc}: {}", run.stderr);
        assert!(!run.stdout.contains("SECRET-LINE"));
        assert!(
            run.stderr.contains("E_INCLUDE_OUTSIDE_ROOT"),
            "{}",
            run.stderr
        );
        assert_eq!(
            run.stderr.matches("is outside the include root").count(),
            1,
            "{}",
            run.stderr
        );
    }
    for extra in [&["--allow-include-outside"][..], &["--include-root", "."]] {
        let mut args = vec!["-f", "markdown+x_include", "-t", "plain", "docs/rel.md"];
        args.extend_from_slice(extra);
        let run = work.run(&args, "");
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "SECRET-LINE\n"),
            "{}",
            run.stderr
        );
    }
    let mut files = String::new();
    for n in 0..10 {
        let text = if n == 9 {
            "Leaf.\n".to_owned()
        } else {
            format!("!include f{}.md\n\n", n + 1).repeat(4)
        };
        work.write(&format!("bomb/f{n}.md"), &text);
        files.push_str(&format!("f{n}.md "));
    }
    let started = std::time::Instant::now();
    let run = work.run(
        &["-f", "markdown+x_include", "-t", "plain", "bomb/f0.md"],
        "",
    );
    assert_eq!(run.code, 4, "{}", run.stderr);
    assert!(run.stderr.contains("E_INCLUDE_BUDGET"), "{}", run.stderr);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "{files}"
        );
    }
}

#[test]
fn an_untrusted_project_file_cannot_add_raw_head_or_body_text() {
    let work = Work::new("trust-raw-template");
    work.write("head.html", "<meta name=\"from-head-file\">\n");
    work.write(
        "weavon.yaml",
        "to: html\nstandalone: true\ninclude-in-header: head.html\n\
         variables:\n  header-includes: \"<script>alert(1)</script>\"\n  include-after: \"<script>after</script>\"\n\
         metadata:\n  include-before: \"<script>before</script>\"\n  lang: en\n",
    );
    work.write("doc.md", "# Hi\n");
    let run = work.run(&["doc.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stdout.contains("<script>"), "{}", run.stdout);
    assert!(!run.stdout.contains("from-head-file"), "{}", run.stdout);
    assert!(!run.stdout.contains("before"), "{}", run.stdout);
    for key in ["include-in-header", "metadata", "variables"] {
        let warning = format!("weavon.yaml: '{key}' needs trust and was skipped");
        assert!(run.stderr.contains(&warning), "{}", run.stderr);
    }
    let trust = work.run(&["trust"], "");
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    let run = work.run(&["doc.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    for text in [
        "<script>alert(1)</script>",
        "<script>after</script>",
        "from-head-file",
        "lang=\"en\"",
    ] {
        assert!(run.stdout.contains(text), "{text}: {}", run.stdout);
    }
}

#[test]
fn project_epub_profile_embeds_the_cover_and_fonts_and_prints_their_origins() {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("project-epub");
    work.write(
        "book/weavon.yaml",
        "profiles:\n  epub:\n    to: epub3\n    epub-cover-image: cover.png\n    epub-fonts: [face.ttf]\n",
    );
    work.write("book/face.ttf", "font bytes");
    work.write("ch01.md", "# First\n");
    work.write("ch02.md", "# Second\n");
    std::fs::write(work.path("book/cover.png"), COVER).expect("write cover");
    let args = ["--config", "book/weavon.yaml", "--profile", "epub"];
    let run = work.run(
        &[&args[..], &["ch01.md", "ch02.md", "-o", "out.epub"]].concat(),
        "",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let bytes = work.read("out.epub");
    let mut epub = Archive::open(&bytes, ArchiveLimits::default()).expect("read EPUB");
    assert_eq!(
        epub.read("EPUB/media/file0.png").expect("cover"),
        Some(COVER.to_vec())
    );
    assert_eq!(
        epub.read("EPUB/fonts/face.ttf").expect("font"),
        Some(b"font bytes".to_vec())
    );
    let printed = work.run(&[&args[..], &["--print-config"]].concat(), "");
    assert_eq!(printed.code, 0, "{}", printed.stderr);
    for line in [
        "epub-cover-image: book/cover.png  # profile epub",
        "epub-fonts:  # profile epub",
        "  - book/face.ttf",
    ] {
        assert!(
            printed.stdout.contains(line),
            "missing {line} in {}",
            printed.stdout
        );
    }
}

#[test]
fn project_inputs_supply_chapters_unless_the_command_names_files() {
    let work = Work::new("project-inputs");
    work.write("book/ch01.md", "First\n");
    work.write("book/ch02.md", "Second\n");
    work.write("other.md", "Other\n");
    work.write("book/weavon.yaml", "input-files: [ch01.md, ch02.md]\nchapters: [ch01.md, ch02.md]\nprofiles:\n  text:\n    to: plain\n  single:\n    input-file: ch02.md\n    to: plain\n");
    let args = ["--config", "book/weavon.yaml", "--profile", "text"];
    let run = work.run(&args, "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, "First\n\nSecond\n");
    assert_eq!(run.stderr, "");
    let printed = work.run(&[&args[..], &["--print-config"]].concat(), "");
    assert!(
        printed
            .stdout
            .contains("input-files:  # book/weavon.yaml\n  - book/ch01.md\n  - book/ch02.md"),
        "{}",
        printed.stdout
    );
    let run = work.run(&["--config", "book/weavon.yaml", "--profile", "single"], "");
    assert_eq!(run.stdout, "Second\n");
    let run = work.run(&[&args[..], &["other.md"]].concat(), "");
    assert_eq!((run.stdout.as_str(), run.stderr.as_str()), ("Other\n", ""));
}

#[test]
fn project_chapters_warn_only_when_conversion_would_read_implicit_stdin() {
    let work = Work::new("project-chapters");
    work.write(
        "weavon.yaml",
        "chapters: [ch.md]\nprofiles:\n  text:\n    to: plain\n",
    );
    work.write("ch.md", "Chapter\n");
    work.write("defaults.yaml", "input-files: [ch.md]\n");
    for args in [&[][..], &["--profile", "text"]] {
        let run = work.run(args, "");
        assert_eq!(run.code, 0, "{}", run.stderr);
        for hint in ["chapters", "weavon build", "input-files"] {
            assert!(
                run.stderr.contains(hint),
                "missing {hint} in {:?}",
                run.stderr
            );
        }
    }
    for more in [
        &["ch.md"][..],
        &["-"],
        &["-d", "defaults.yaml"],
        &["--print-config"],
    ] {
        let run = work.run(&[&["--profile", "text"][..], more].concat(), "");
        assert_eq!(run.code, 0, "{}", run.stderr);
        assert_eq!(run.stderr, "");
    }
}

#[test]
fn project_paths_need_trust_and_defaults_only_keys_warn() {
    let work = Work::new("project-trust");
    work.write("weavon.yaml", "input-file: private.md\nepub-cover-image: cover.png\nepub-embed-font: face.ttf\nprofiles:\n  text:\n    to: plain\n    toc-depth: 2\n");
    work.write("private.md", "Private\n");
    let run = work.run(&["--profile", "text"], "Public\n");
    assert_eq!(run.stdout, "Public\n");
    for key in ["input-files", "epub-cover-image", "epub-fonts"] {
        assert!(
            run.stderr
                .contains(&format!("'{key}' needs trust and was skipped")),
            "{}",
            run.stderr
        );
    }
    assert!(
        run.stderr
            .contains("`toc-depth` has no effect in weavon.yaml"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("-d"), "{}", run.stderr);
    let run = work.run(
        &["--sandbox", "--config", "weavon.yaml", "-t", "plain"],
        "Public\n",
    );
    assert_eq!((run.stdout.as_str(), run.stderr.as_str()), ("Public\n", ""));
}

#[test]
fn project_epub_assets_apply_to_book_targets_and_stay_inside_the_project() {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("project-book-epub");
    work.write(
        "weavon.yaml",
        "chapters: [ch.md]\ntargets: [epub]\nepub-embed-font: face.ttf\n",
    );
    work.write("ch.md", "# First\n");
    work.write("face.ttf", "font bytes");
    let run = work.run(&["build", "--config", "weavon.yaml"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    let bytes = work.read("dist/ch.epub");
    let mut epub = Archive::open(&bytes, ArchiveLimits::default()).expect("read EPUB");
    assert_eq!(
        epub.read("EPUB/fonts/face.ttf").expect("font"),
        Some(b"font bytes".to_vec())
    );
    work.write(
        "weavon.yaml",
        "chapters: [ch.md]\ntargets: [epub]\nepub-cover-image: ../cover.png\n",
    );
    let run = work.run(&["build", "--config", "weavon.yaml"], "");
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("epub-cover-image"), "{}", run.stderr);
}

#[test]
fn a_multi_target_project_applies_to_a_conversion_only_for_its_usable_inputs() {
    let work = Work::new("project-multi-target");
    work.write(
        "weavon.yaml",
        "targets: [html]\nchapters: [ch.md]\ninput-files: [ch.md]\nto: plain\n",
    );
    work.write("ch.md", "*Chapter*\n");
    work.write("other.md", "*Other*\n");
    work.write("inputs.yaml", "input-files: [other.md]\n");
    work.write("empty.yaml", "input-files: []\n");
    work.write("ignore.yaml", "ignore-args: true\n");
    let html = |text: &str| format!("<p><em>{text}</em></p>\n");
    let run = work.run(&[], "*Stdin*\n");
    assert_eq!((run.stdout, run.stderr.as_str()), (html("Stdin"), ""));
    let trust = work.run(&["trust"], "");
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    for args in [
        &[][..],
        &["--ignore-args", "other.md"],
        &["-d", "ignore.yaml", "other.md"],
    ] {
        let run = work.run(args, "*Stdin*\n");
        assert_eq!(
            (run.stdout.as_str(), run.stderr.as_str()),
            ("Chapter\n", ""),
            "{args:?}"
        );
    }
    for (args, text) in [
        (&["other.md"][..], "Other"),
        (&["-d", "inputs.yaml"], "Other"),
        (&["-d", "empty.yaml"], "Stdin"),
    ] {
        let run = work.run(args, "*Stdin*\n");
        assert_eq!(
            (run.stdout, run.stderr.as_str()),
            (html(text), ""),
            "{args:?}"
        );
    }
}

#[test]
fn an_empty_input_list_of_a_defaults_file_replaces_the_project_inputs() {
    let work = Work::new("project-empty-inputs");
    work.write("weavon.yaml", "input-files: [ch.md]\nto: plain\n");
    work.write("ch.md", "Chapter\n");
    for value in ["[]", "null"] {
        work.write("defaults.yaml", &format!("input-files: {value}\n"));
        let args = ["--config", "weavon.yaml", "-d", "defaults.yaml"];
        let run = work.run(&args, "Stdin\n");
        assert_eq!(
            (run.stdout.as_str(), run.stderr.as_str()),
            ("Stdin\n", ""),
            "{value}"
        );
        let printed = work.run(&[&args[..], &["--print-config"]].concat(), "");
        assert!(
            !printed.stdout.contains("input-files"),
            "{value}: {}",
            printed.stdout
        );
    }
}

#[test]
fn ignored_arguments_leave_the_project_inputs_in_place() {
    let work = Work::new("project-ignore-args");
    work.write("weavon.yaml", "input-files: [ch.md]\nto: plain\n");
    work.write("ch.md", "Chapter\n");
    work.write("other.md", "Other\n");
    let args = ["--config", "weavon.yaml", "--ignore-args", "other.md"];
    let run = work.run(&args, "Stdin\n");
    assert_eq!(
        (run.stdout.as_str(), run.stderr.as_str()),
        ("Chapter\n", "")
    );
    let printed = work.run(&[&args[..], &["--print-config"]].concat(), "");
    assert!(
        printed
            .stdout
            .contains("input-files:  # weavon.yaml\n  - ch.md"),
        "{}",
        printed.stdout
    );
    let build = [&["build"][..], &args[..]].concat();
    let run = work.run(&build, "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    let read_text = |path: &str| {
        String::from_utf8(work.read(path))
            .expect("UTF-8")
            .replace("\r\n", "\n")
    };
    assert_eq!(read_text("dist/ch.txt"), "Chapter\n");
    assert!(!work.path("dist/other.txt").exists());
    let run = work.run(&[&build[..], &["-o", "joined.txt"]].concat(), "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(read_text("joined.txt"), "Chapter\n");
}

const COVER: &[u8] = include_bytes!("../../../../conformance/fixtures/pandoc-changes/cover.png");
const COVER_URI: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgAAACAAAB4iG8MwAAAABJRU5ErkJggg==";

fn build_in(work: &Work, folder: &str, args: &[&str]) -> Run {
    let config = if folder == "." {
        "proj/weavon.yaml"
    } else {
        "weavon.yaml"
    };
    let args = [&["build", "--config", config][..], args].concat();
    work.run_with(&args, "", |command| {
        command.current_dir(work.path(folder));
    })
}

#[test]
fn a_build_reads_project_paths_only_inside_the_project_folder() {
    let work = Work::new("project-build-root");
    work.write("outside.md", "Outside\n");
    work.write("outside.ttf", "font bytes");
    std::fs::write(work.path("outside.png"), COVER).expect("write cover");
    work.write("proj/ch.md", "Chapter\n");
    work.write("proj/docs/a.md", "Inside\n");
    let outside = work.path("out");
    let dist = outside.to_str().expect("a UTF-8 path");
    let file = work.path("joined.html");
    let joined = file.to_str().expect("a UTF-8 path");
    let cases = [
        ("input-files", "../outside.md"),
        ("input-files", "../out*.md"),
        ("input-files", "docs/../../outside.md"),
        ("input-files", "file:../outside.md"),
        ("epub-cover-image", "../outside.png"),
        ("epub-cover-image", "%2e%2e/outside.png"),
        ("epub-fonts", "../outside.ttf"),
        #[cfg(unix)]
        ("input-files", "link.md"),
        #[cfg(unix)]
        ("input-files", "up/outside.md"),
        #[cfg(unix)]
        ("epub-cover-image", "up/outside.png"),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../outside.md", work.path("proj/link.md")).expect("link to a file");
        std::fs::create_dir(work.path("proj/links")).expect("make a folder");
        symlink("../../outside.md", work.path("proj/links/a.md")).expect("link in a folder");
        symlink("..", work.path("proj/up")).expect("link to a folder");
    }
    for (key, value) in cases {
        let (yaml, input) = match key {
            "input-files" => (format!("input-files: ['{value}']\n"), None),
            _ => (
                format!("to: epub\n{key}: '{value}'\n"),
                Some(work.path("proj/ch.md")),
            ),
        };
        work.write("proj/weavon.yaml", &yaml);
        let input = input.as_deref().and_then(std::path::Path::to_str);
        for folder in ["proj", "."] {
            for output in [["--output-dir", dist], ["-o", joined]] {
                let args = [input.as_slice(), &output[..]].concat();
                let run = build_in(&work, folder, &args);
                assert_eq!(run.code, 6, "{yaml} {args:?}: {}", run.stderr);
                assert!(run.stderr.contains(key), "{yaml}: {}", run.stderr);
                assert!(!outside.exists() && !file.exists(), "{yaml} {args:?}");
            }
        }
    }
    #[cfg(unix)]
    for value in ["links", "links/*.md"] {
        work.write("proj/weavon.yaml", &format!("input-files: ['{value}']\n"));
        let run = build_in(&work, ".", &["--output-dir", dist]);
        assert_eq!(run.code, 6, "{value}: {}", run.stderr);
        assert!(!work.path("out/a.html").exists(), "{value}");
    }

    work.write("proj/weavon.yaml", "input-files: [docs, 'c*.md']\n");
    let run = build_in(&work, ".", &["--output-dir", dist]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(work.path("out/a.html").exists() && work.path("out/ch.html").exists());
}

#[test]
fn joined_project_inputs_reject_uris_before_globs() {
    let work = Work::new("project-join-uris");
    work.write("outside.md", "Outside\n");
    std::fs::create_dir(work.path("proj")).expect("create project");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        symlink("../outside.md", work.path("proj/link.md")).expect("link to a file");
        work.write(
            "curl",
            &tool_path::sh_script(": > \"$CURL_CALLED\"\nexit 1\n"),
        );
        std::fs::set_permissions(work.path("curl"), std::fs::Permissions::from_mode(0o755))
            .expect("make curl executable");
    }
    for value in [
        #[cfg(unix)]
        "file:link.md?x=1",
        "file:%2e%2e%2foutside.md?x=1",
        "file:..%2foutside.md?x=1",
        "FILE:%2e%2e%2foutside.md?x=1",
        "http://127.0.0.1:9?x=1",
        "https://127.0.0.1:9?x=1",
        "http:foo",
        "http:/",
        "data:text/plain,hi?x=1",
    ] {
        work.write("proj/weavon.yaml", &format!("input-files: ['{value}']\n"));
        for (folder, config) in [("proj", "weavon.yaml"), (".", "proj/weavon.yaml")] {
            let args = ["build", "--config", config, "-o", "joined.html"];
            let run = work.run_with(&args, "", |command| {
                command
                    .current_dir(work.path(folder))
                    .env("PATH", work.path("."))
                    .env("CURL_CALLED", work.path("called"));
            });
            assert!(
                !work.path("called").exists(),
                "curl ran for {value} in {folder}"
            );
            assert_eq!(run.code, 6, "{value} in {folder}: {}", run.stderr);
            assert!(run.stderr.contains(value), "{}", run.stderr);
            assert!(!work.path(folder).join("joined.html").exists());
        }
    }
}

#[test]
fn explicit_epub_assets_can_match_a_project_cover_path() {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("project-explicit-assets");
    work.write("proj/ch.md", "# Chapter\n");
    work.write("proj/face.ttf", "project font");
    work.write("outside.ttf", "explicit font");
    std::fs::write(work.path("outside.png"), COVER).expect("write cover");
    work.write(
        "proj/weavon.yaml",
        "epub-cover-image: ../outside.png\nepub-fonts: [face.ttf]\n",
    );
    let args = [
        "ch.md",
        "--epub-cover-image",
        "../outside.png",
        "--epub-embed-font",
        "../outside.ttf",
        "-o",
        "joined.epub",
    ];
    let run = build_in(&work, "proj", &args);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let bytes = work.read("proj/joined.epub");
    let mut epub = Archive::open(&bytes, ArchiveLimits::default()).expect("read EPUB");
    assert_eq!(
        epub.read("EPUB/media/file0.png").expect("cover"),
        Some(COVER.to_vec())
    );
    for (name, contents) in [
        ("face.ttf", "project font"),
        ("outside.ttf", "explicit font"),
    ] {
        assert_eq!(
            epub.read(&format!("EPUB/fonts/{name}")).expect("font"),
            Some(contents.as_bytes().to_vec())
        );
    }
    work.write("proj/weavon.yaml", "epub-fonts: [../other.ttf]\n");
    let run = build_in(&work, "proj", &args);
    assert_eq!(run.code, 6, "{}", run.stderr);
    assert!(run.stderr.contains("epub-fonts"), "{}", run.stderr);
}

#[test]
fn a_build_reads_files_outside_the_project_that_the_command_names() {
    let work = Work::new("project-build-explicit");
    work.write("outside.md", "Outside\n");
    std::fs::write(work.path("outside.png"), COVER).expect("write cover");
    work.write(
        "proj/weavon.yaml",
        "input-files: [../missing.md]\nto: epub\nepub-cover-image: ../missing.png\n",
    );
    let explicit = ["../outside.md", "--epub-cover-image", "../outside.png"];
    let run = build_in(&work, "proj", &explicit);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(work.path("proj/dist/outside.epub").exists());
    let joined = [&explicit[..], &["-o", "joined.epub"]].concat();
    let run = build_in(&work, "proj", &joined);
    assert_eq!(run.code, 0, "{}", run.stderr);
    work.write("proj/defaults.yaml", "input-files: [../outside.md]\n");
    work.write("proj/weavon.yaml", "input-files: [../missing.md]\n");
    let run = build_in(&work, "proj", &["-d", "defaults.yaml"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(work.path("proj/dist/outside.html").exists());
}

#[test]
fn project_data_uris_give_the_same_epub_from_each_folder() {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("project-data-uri");
    work.write("proj/ch.md", "# Chapter\n");
    let cover_of = |name: &str| {
        let bytes = work.read(name);
        let mut epub = Archive::open(&bytes, ArchiveLimits::default()).expect("read EPUB");
        epub.read("EPUB/media/file0.png").expect("cover")
    };
    let input = work.path("proj/ch.md");
    let input = input.to_str().expect("a UTF-8 path");
    let output = work.path("out.epub");
    let output = output.to_str().expect("a UTF-8 path");
    for cover in [COVER_URI, &COVER_URI.replacen("data:", "DATA:", 1)] {
        for folder in ["proj", "."] {
            let yaml = format!(
                "chapters: [ch.md]\ntargets: [epub]\nepub-cover-image: {cover}\nepub-fonts: ['data:font/ttf,abc']\n"
            );
            work.write("proj/weavon.yaml", &yaml);
            let run = build_in(&work, folder, &[]);
            assert_eq!(run.code, 0, "{folder}: {}", run.stderr);
            assert!(cover_of("proj/dist/ch.epub").is_some(), "{folder}");
            std::fs::remove_dir_all(work.path("proj/dist")).expect("remove the output");
            work.write("proj/weavon.yaml", &format!("epub-cover-image: {cover}\n"));
            let run = build_in(&work, folder, &[input, "-o", output]);
            assert_eq!(run.code, 0, "{folder}: {}", run.stderr);
            assert!(cover_of("out.epub").is_some(), "{folder}");
            std::fs::remove_file(output).expect("remove the output");
        }
    }
}

#[test]
fn a_build_refuses_urls_and_standard_input_the_same_from_each_folder() {
    let work = Work::new("project-build-urls");
    work.write("proj/ch.md", "# Chapter\n");
    std::fs::write(work.path("proj/cover.png"), COVER).expect("write cover");
    let local = format!("file://{}", work.path("proj/cover.png").display());
    let output = work.path("out.html");
    let output = output.to_str().expect("a UTF-8 path");
    for value in [
        "-",
        "http://127.0.0.1:9/a",
        "HTTPS://127.0.0.1:9/a",
        "file:cover.png",
        &local,
    ] {
        for (yaml, args) in [
            (
                format!("chapters: [ch.md]\ntargets: [epub]\nepub-cover-image: '{value}'\n"),
                &[][..],
            ),
            (
                format!("chapters: [ch.md]\ntargets: [epub]\nepub-fonts: ['{value}']\n"),
                &[],
            ),
            (format!("chapters: ['{value}']\ntargets: [html]\n"), &[]),
            (format!("input-files: ['{value}']\ntargets: [html]\n"), &[]),
            (format!("input-files: ['{value}']\n"), &["-o", output]),
        ] {
            work.write("proj/weavon.yaml", &yaml);
            let inside = build_in(&work, "proj", args);
            let above = build_in(&work, ".", args);
            assert_eq!(inside.code, 6, "{yaml}: {}", inside.stderr);
            assert!(
                inside.stderr.contains(&format!("'{value}'")),
                "{yaml}: {}",
                inside.stderr
            );
            assert_eq!(
                (inside.code, inside.stderr),
                (above.code, above.stderr),
                "{yaml}"
            );
        }
    }
    for (value, key) in [
        ("-", "template"),
        ("-", "bibliography"),
        ("http://127.0.0.1:9/a", "template"),
        ("data:text/html,a", "template"),
        ("http:foo", "template"),
        ("http:/", "template"),
    ] {
        let yaml = format!("chapters: [ch.md]\ntargets: [html]\n{key}: '{value}'\n");
        work.write("proj/weavon.yaml", &yaml);
        let inside = build_in(&work, "proj", &[]);
        let above = build_in(&work, ".", &[]);
        assert_eq!(inside.code, 6, "{yaml}: {}", inside.stderr);
        assert_eq!(inside.stderr, above.stderr, "{yaml}");
    }
}
