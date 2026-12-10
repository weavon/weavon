//! The programs of a trusted project file: a JSON filter and a
//! `pdf-engine`.

use super::{Work, converts};

#[cfg(unix)]
fn executable(work: &Work, name: &str, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    work.write(name, text);
    std::fs::set_permissions(work.path(name), std::fs::Permissions::from_mode(0o755))
        .expect("the file is executable");
}

#[cfg(unix)]
#[test]
fn script_paths_start_at_the_folder_of_the_project_file() {
    let work = Work::new("paths");
    work.write(
        "p/weavon.yaml",
        "to: w.lua\nfilters: [mark.sh]\npdf-engine: bin/pdflatex\n",
    );
    work.write(
        "p/w.lua",
        "function Writer(doc, opts) return 'WRITER\\n' end\n",
    );
    executable(
        &work,
        "p/mark.sh",
        &format!(
            "#!/bin/sh\n: > '{}'\ncat\n",
            work.path("FILTER-RAN").display()
        ),
    );
    executable(
        &work,
        "p/bin/pdflatex",
        &format!(
            "#!/bin/sh\n: > '{}'\nexit 1\n",
            work.path("ENGINE-RAN").display()
        ),
    );
    work.write("p/sub/doc.md", "word\n");
    let trust = work.run("", &["trust", "p/weavon.yaml"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    for script in [
        "Script: p/w.lua\n",
        "Script: p/mark.sh\n",
        "Script: p/bin/pdflatex\n",
    ] {
        assert!(
            trust.stdout.contains(script),
            "{script:?} not in {}",
            trust.stdout
        );
    }
    converts(&work.run("p/sub", &["doc.md"]), "WRITER\n");
    assert!(work.path("FILTER-RAN").exists());
    let pdf = work.run("p/sub", &["doc.md", "-t", "latex", "-o", "out.pdf"]);
    assert!(work.path("ENGINE-RAN").exists(), "{}", pdf.stderr);
}

#[cfg(unix)]
#[test]
fn a_named_project_file_records_a_program_next_to_it() {
    let work = Work::new("named-engine");
    work.write("p/weavon.yaml", "pdf-engine: ./pdflatex\n");
    work.write("p/doc.md", "word\n");
    executable(
        &work,
        "p/pdflatex",
        &format!("#!/bin/sh\n: > '{}'\n", work.path("ENGINE-RAN").display()),
    );
    let trust = work.run("p", &["trust", "weavon.yaml"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    assert!(
        trust.stdout.contains("Script: pdflatex"),
        "{}",
        trust.stdout
    );
    let output = work.run("p", &["doc.md", "-t", "latex", "-o", "out.pdf"]);
    assert!(!output.stderr.contains("WARNING"), "{}", output.stderr);
    assert!(work.path("ENGINE-RAN").exists(), "{}", output.stderr);
}

#[cfg(unix)]
#[test]
fn a_program_that_changes_after_the_check_does_not_start() {
    let work = Work::new("changed-at-start");
    for (folder, config, program) in [
        ("filter", "filters: [./first.sh, ./next]\n", "next"),
        (
            "engine",
            "filters: [./first.sh]\npdf-engine: ./bin/pdflatex\n",
            "bin/pdflatex",
        ),
    ] {
        work.write(&format!("{folder}/weavon.yaml"), config);
        work.write(&format!("{folder}/doc.md"), "word\n");
        executable(&work, &format!("{folder}/{program}"), "#!/bin/sh\ncat\n");
        work.write(
            &format!("{folder}/changed"),
            &format!(
                "#!/bin/sh\n: > '{}'\ncat\n",
                work.path("CHANGED-RAN").display()
            ),
        );
        executable(
            &work,
            &format!("{folder}/first.sh"),
            &format!("#!/bin/sh\ncat changed > {program}\ncat\n"),
        );
        let trust = work.run(folder, &["trust"]);
        assert_eq!(trust.code, 0, "{}", trust.stderr);
        let output = work.run(folder, &["doc.md", "-t", "latex", "-o", "out.pdf"]);
        assert!(
            !work.path("CHANGED-RAN").exists(),
            "{folder}: {}",
            output.stderr
        );
        assert_ne!(output.code, 0, "{folder}");
        let message = format!("{program} changed after 'weavon trust'");
        assert!(
            output.stderr.contains(&message),
            "{folder}: {}",
            output.stderr
        );
    }
}

#[cfg(unix)]
fn path_with(work: &Work, folder: &str) -> String {
    format!(
        "{}:{}",
        work.path(folder).display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

#[cfg(unix)]
fn marking_filter(work: &Work, name: &str, version: &str) {
    executable(
        work,
        name,
        &format!(
            "#!/bin/sh\n# {version}\n: > '{}'\ncat\n",
            work.path("FILTER-RAN").display()
        ),
    );
}

#[cfg(unix)]
#[test]
fn a_filter_that_only_the_path_finds_runs_after_one_trust_and_after_an_update() {
    let work = Work::new("path-filter");
    work.write("p/weavon.yaml", "filters: [pandoc-crossref]\nto: plain\n");
    work.write("p/doc.md", "word\n");
    marking_filter(&work, "bin/pandoc-crossref", "1");
    let path = path_with(&work, "bin");
    let trust = work.run_with_path("p", &["trust"], &path);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    for version in ["1", "2"] {
        marking_filter(&work, "bin/pandoc-crossref", version);
        let _ = std::fs::remove_file(work.path("FILTER-RAN"));
        let run = work.run_with_path("p", &["doc.md"], &path);
        converts(&run, "word\n");
        assert!(
            work.path("FILTER-RAN").exists(),
            "{version}: {}",
            run.stderr
        );
    }
}

#[cfg(unix)]
#[test]
fn a_program_that_the_path_finds_in_the_project_needs_its_hash() {
    let work = Work::new("path-in-project");
    work.write(
        "p/weavon.yaml",
        "filters: [pandoc-crossref]\npdf-engine: pdflatex\nto: plain\n",
    );
    work.write("p/doc.md", "word\n");
    marking_filter(&work, "p/bin/pandoc-crossref", "1");
    executable(
        &work,
        "p/bin/pdflatex",
        &format!("#!/bin/sh\n: > '{}'\n", work.path("ENGINE-RAN").display()),
    );
    let path = path_with(&work, "p/bin");
    let trust = work.run_with_path("p", &["trust"], &path);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    for script in ["bin/pandoc-crossref\n", "bin/pdflatex\n"] {
        assert!(
            trust.stdout.contains(script),
            "{script:?}: {}",
            trust.stdout
        );
    }
    converts(&work.run_with_path("p", &["doc.md"], &path), "word\n");
    let pdf = work.run_with_path("p", &["doc.md", "-t", "latex", "-o", "out.pdf"], &path);
    assert!(work.path("ENGINE-RAN").exists(), "{}", pdf.stderr);
    marking_filter(&work, "p/bin/pandoc-crossref", "2");
    let _ = std::fs::remove_file(work.path("FILTER-RAN"));
    let changed = work.run_with_path("p", &["doc.md"], &path);
    assert!(!work.path("FILTER-RAN").exists(), "{}", changed.stderr);
    assert!(
        changed.stderr.contains("changed after 'weavon trust'"),
        "{}",
        changed.stderr
    );
    assert!(
        changed.stderr.contains("run 'weavon trust'"),
        "{}",
        changed.stderr
    );
}
