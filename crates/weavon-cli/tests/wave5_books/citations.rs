use std::path::Path;

use super::{Work, run_in, run_in_env};

const OUTSIDE_TITLE: &str = "Parentsecretmark";
const OUTSIDE_STYLE: &str = "OUTSIDE-CSL-MARKER";
const INSIDE_TITLE: &str = "Insidemark";
const RESOURCE_TITLE: &str = "Resourcemark";
const ABBREVIATION: &str = "Abbrevmark";
const PARENT_STYLE: &str = "PARENT-CSL-MARKER";

fn style(info: &str, layout: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <style xmlns=\"http://purl.org/net/xbiblio/csl\" class=\"in-text\" version=\"1.0\">\
         <info><title>Style</title><id>style</id>{info}<updated>2020-01-01T00:00:00+00:00</updated></info>\
         {layout}</style>\n"
    )
}

fn marker_style(marker: &str) -> String {
    style(
        "",
        &format!(
            "<citation><layout><text value=\"{marker}\"/></layout></citation>\
             <bibliography><layout><text variable=\"title\"/></layout></bibliography>"
        ),
    )
}

fn dependent_style(parent: &str) -> String {
    style(
        &format!("<link rel=\"independent-parent\" href=\"{parent}\"/>"),
        "",
    )
}

fn citation_work(name: &str) -> Work {
    let work = Work::new(name);
    work.write(
        "parent.bib",
        format!("@book{{leak, author={{Secret, Parent}}, title={{{{{OUTSIDE_TITLE}}}}}, year={{1999}}}}\n"),
    );
    work.write("outside.csl", marker_style(OUTSIDE_STYLE));
    work.write(
        "proj/refs.bib",
        format!("@book{{inside, author={{Inside, Author}}, title={{{{{INSIDE_TITLE}}}}}, year={{2001}}}}\n"),
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink("../parent.bib", work.path("proj/link.bib")).expect("make a link");
    work
}

#[cfg(unix)]
fn markdown_escaped_path(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('-', r"\-"))
}

fn build_folder(work: &Work, front_matter: &str, cite: &str, extra: &[&str]) -> (i32, String) {
    let body = format!("See [@{cite}].");
    build_folder_env(work, front_matter, &body, extra, &[])
}

fn build_folder_env(
    work: &Work,
    front_matter: &str,
    body: &str,
    extra: &[&str],
    env: &[(&str, &Path)],
) -> (i32, String) {
    let _ = std::fs::remove_dir_all(work.path("out"));
    work.write("proj/doc.md", format!("---\n{front_matter}---\n\n{body}\n"));
    let fixed = [
        "build",
        "proj",
        "--output-dir",
        "out",
        "-t",
        "html",
        "--citeproc",
        "--no-cache",
    ];
    let run = run_in_env(&work.0, &[&fixed[..], extra].concat(), env);
    let html = std::fs::read_to_string(work.path("out/doc.html")).unwrap_or_default();
    (run.code, format!("{html}\n{}", run.stderr))
}

#[test]
fn a_folder_build_reads_no_bibliography_or_style_outside_its_folders() {
    let work = citation_work("cite-outside");
    let refused = [
        ("bibliography: ../parent.bib\n".to_owned(), "leak"),
        (
            "bibliography: refs.bib\ncsl: ../outside.csl\n".to_owned(),
            "inside",
        ),
        #[cfg(unix)]
        ("bibliography: link.bib\n".to_owned(), "leak"),
        #[cfg(unix)]
        (
            format!(
                "bibliography: {}\n",
                markdown_escaped_path(&work.path("parent.bib"))
            ),
            "leak",
        ),
        #[cfg(unix)]
        (
            format!(
                "bibliography: refs.bib\ncsl: {}\n",
                markdown_escaped_path(&work.path("outside.csl"))
            ),
            "inside",
        ),
    ];
    for extra in [&[][..], &["--sandbox"]] {
        for (front_matter, cite) in &refused {
            let (code, text) = build_folder(&work, front_matter, cite, extra);
            assert_ne!(code, 0, "{extra:?} {front_matter}: {text}");
            assert!(
                !text.contains(OUTSIDE_TITLE),
                "{extra:?} {front_matter}: {text}"
            );
            assert!(
                !text.contains(OUTSIDE_STYLE),
                "{extra:?} {front_matter}: {text}"
            );
        }
    }
    work.write("proj/weavon.yaml", "title: Project\n");
    let trust = run_in(&work.path("proj"), &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    for (front_matter, cite) in &refused {
        let (code, text) = build_folder(&work, front_matter, cite, &[]);
        assert_ne!(code, 0, "weavon.yaml {front_matter}: {text}");
        assert!(
            !text.contains(OUTSIDE_TITLE),
            "weavon.yaml {front_matter}: {text}"
        );
        assert!(
            !text.contains(OUTSIDE_STYLE),
            "weavon.yaml {front_matter}: {text}"
        );
    }
}

#[test]
fn a_folder_build_reads_the_bibliography_of_its_folder_and_of_an_option() {
    let work = citation_work("cite-allowed");
    let (code, text) = build_folder(&work, "bibliography: refs.bib\n", "inside", &[]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(INSIDE_TITLE), "{text}");
    let options = ["--bibliography", "parent.bib", "--csl", "outside.csl"];
    let (code, text) = build_folder(&work, "", "leak", &options);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains(OUTSIDE_TITLE), "{text}");
    assert!(text.contains(OUTSIDE_STYLE), "{text}");
}

#[test]
fn a_folder_build_reads_the_extensionless_files_that_an_option_names() {
    let work = citation_work("cite-extensionless");
    work.write(
        "abbr.json",
        format!(
            "{{\"default\":{{\"container-title\":{{\"Long Journal\":\"{ABBREVIATION}\"}}}}}}\n"
        ),
    );
    work.write(
        "short.csl",
        style(
            "",
            "<citation><layout><text variable=\"container-title\" form=\"short\"/></layout></citation>",
        ),
    );
    work.write(
        "proj/journal.bib",
        "@article{jour, author={Some, Author}, title={Title}, journal={Long Journal}, year={2000}}\n",
    );
    work.write(
        "defaults.yaml",
        "csl: short\ncitation-abbreviations: abbr\n",
    );
    let journal = "bibliography: journal.bib\n";
    let refs = "bibliography: refs.bib\n";
    let short = ["--csl", "short.csl"];
    for (front_matter, cite, extra, mark) in [
        (
            journal,
            "jour",
            [&short[..], &["--citation-abbreviations", "abbr"]].concat(),
            ABBREVIATION,
        ),
        (
            journal,
            "jour",
            [&short[..], &["-M", "citation-abbreviations=abbr"]].concat(),
            ABBREVIATION,
        ),
        (journal, "jour", vec!["-d", "defaults.yaml"], ABBREVIATION),
        (refs, "inside", vec!["-M", "csl=outside"], OUTSIDE_STYLE),
        (
            refs,
            "inside",
            vec!["-M", "citation-style=outside"],
            OUTSIDE_STYLE,
        ),
    ] {
        let (code, text) = build_folder(&work, front_matter, cite, &extra);
        assert_eq!(code, 0, "{extra:?}: {text}");
        assert!(text.contains(mark), "{extra:?}: {text}");
    }
}

#[test]
fn a_sandboxed_folder_build_reads_the_bibliography_of_its_folders() {
    let work = citation_work("cite-sandbox");
    work.write(
        "res/res.bib",
        format!(
            "@book{{res, author={{Res, Author}}, title={{{{{RESOURCE_TITLE}}}}}, year={{2002}}}}\n"
        ),
    );
    for extra in [&[][..], &["--sandbox"]] {
        let (code, text) = build_folder(&work, "bibliography: refs.bib\n", "inside", extra);
        assert_eq!(code, 0, "{extra:?}: {text}");
        assert!(text.contains(INSIDE_TITLE), "{extra:?}: {text}");
        let resources = [extra, &["--resource-path", "res"]].concat();
        let (code, text) = build_folder(&work, "bibliography: res.bib\n", "res", &resources);
        assert_eq!(code, 0, "{extra:?}: {text}");
        assert!(text.contains(RESOURCE_TITLE), "{extra:?}: {text}");
    }
}

#[test]
fn a_sandboxed_folder_build_reads_no_style_of_the_ambient_data_folders() {
    let work = citation_work("cite-data");
    work.write("xdg/pandoc/csl/home.csl", marker_style(OUTSIDE_STYLE));
    work.write("dirs/csl/shared.csl", marker_style(OUTSIDE_STYLE));
    let (xdg, dirs) = (work.path("xdg"), work.path("dirs"));
    let env = [
        ("XDG_DATA_HOME", xdg.as_path()),
        ("PANDOC_DATA_DIRS", dirs.as_path()),
    ];
    let body = "See [@inside].";
    for style in ["home", "shared"] {
        let front_matter = format!("bibliography: refs.bib\ncsl: {style}\n");
        let (code, text) = build_folder_env(&work, &front_matter, body, &[], &env);
        assert_eq!(code, 0, "{style}: {text}");
        assert!(text.contains(OUTSIDE_STYLE), "{style}: {text}");
        let (code, text) = build_folder_env(&work, &front_matter, body, &["--sandbox"], &env);
        assert_ne!(code, 0, "--sandbox {style}: {text}");
        assert!(!text.contains(OUTSIDE_STYLE), "--sandbox {style}: {text}");
    }
    let named = ["--sandbox", "--data-dir", "xdg/pandoc"];
    let front_matter = "bibliography: refs.bib\ncsl: home\n";
    let (code, text) = build_folder_env(&work, front_matter, body, &named, &env);
    assert_eq!(code, 0, "--data-dir: {text}");
    assert!(text.contains(OUTSIDE_STYLE), "--data-dir: {text}");
}

#[test]
fn a_folder_build_reads_the_parent_of_a_dependent_style_only_in_its_folders() {
    let work = citation_work("cite-dependent");
    work.write("proj/styles/parent.csl", marker_style(PARENT_STYLE));
    work.write(
        "proj/styles/inside.csl",
        dependent_style("proj/styles/parent.csl"),
    );
    work.write("proj/styles/leak.csl", dependent_style("outside.csl"));
    for extra in [&[][..], &["--sandbox"]] {
        let front_matter = "bibliography: refs.bib\ncsl: styles/inside.csl\n";
        let (code, text) = build_folder(&work, front_matter, "inside", extra);
        assert_eq!(code, 0, "{extra:?}: {text}");
        assert!(text.contains(PARENT_STYLE), "{extra:?}: {text}");
        let front_matter = "bibliography: refs.bib\ncsl: styles/leak.csl\n";
        let (code, text) = build_folder(&work, front_matter, "inside", extra);
        assert_ne!(code, 0, "{extra:?}: {text}");
        assert!(!text.contains(OUTSIDE_STYLE), "{extra:?}: {text}");
    }
}

#[test]
fn a_sandboxed_folder_build_keeps_the_sandbox_after_the_citations() {
    let work = citation_work("cite-restore");
    work.write("proj/pic.png", b"\x89PNG\r\n\x1a\n");
    let body = "See [@inside]. ![](pic.png)";
    for (extra, embedded) in [
        (&["--embed-resources"][..], true),
        (&["--embed-resources", "--sandbox"], false),
    ] {
        let front_matter = "bibliography: refs.bib\n";
        let (code, text) = build_folder_env(&work, front_matter, body, extra, &[]);
        assert_eq!(code, 0, "{extra:?}: {text}");
        assert!(text.contains(INSIDE_TITLE), "{extra:?}: {text}");
        assert_eq!(
            text.contains("data:image/png"),
            embedded,
            "{extra:?}: {text}"
        );
    }
}

#[test]
fn a_book_reads_no_bibliography_or_style_outside_the_project() {
    let work = citation_work("cite-book");
    let proj = work.path("proj");
    work.write(
        "proj/weavon.yaml",
        "title: Book\nchapters: [doc.md]\ntargets: [html]\n",
    );
    let trust = run_in(&proj, &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    for (front_matter, cite) in [
        ("bibliography: ../parent.bib\n", "leak"),
        ("bibliography: refs.bib\ncsl: ../outside.csl\n", "inside"),
        ("bibliography: refs.bib\n", "inside"),
    ] {
        work.write(
            "proj/doc.md",
            format!("---\n{front_matter}---\n\nSee [@{cite}].\n"),
        );
        let run = run_in(&proj, &["build", "--force", "--no-cache"]);
        let html = std::fs::read_to_string(proj.join("dist/index.html")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(proj.join("dist"));
        assert!(!html.contains(OUTSIDE_TITLE), "{front_matter}: {html}");
        assert!(!html.contains(OUTSIDE_STYLE), "{front_matter}: {html}");
        let inside = cite == "inside" && !front_matter.contains("csl");
        assert_eq!(run.code == 0, inside, "{front_matter}: {}", run.stderr);
        assert_eq!(
            html.contains(INSIDE_TITLE),
            inside,
            "{front_matter}: {html}"
        );
    }
}
