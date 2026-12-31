use super::Work;
#[cfg(unix)]
use super::converts;

#[cfg(unix)]
const UNRECORDED: &str = "and 'weavon trust' did not record it. 'weavon trust' records each filter, interpreter and PDF engine of weavon.yaml";

#[cfg(unix)]
pub(super) fn executable(work: &Work, name: &str, text: &str) {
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
        &crate::tool_path::sh_script(&format!(
            ": > '{}'\ncat\n",
            work.path("FILTER-RAN").display()
        )),
    );
    executable(
        &work,
        "p/bin/pdflatex",
        &crate::tool_path::sh_script(&format!(
            ": > '{}'\nexit 1\n",
            work.path("ENGINE-RAN").display()
        )),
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
        &crate::tool_path::sh_script(&format!(": > '{}'\n", work.path("ENGINE-RAN").display())),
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
        executable(
            &work,
            &format!("{folder}/{program}"),
            &crate::tool_path::sh_script("cat\n"),
        );
        work.write(
            &format!("{folder}/changed"),
            &crate::tool_path::sh_script(&format!(
                ": > '{}'\ncat\n",
                work.path("CHANGED-RAN").display()
            )),
        );
        executable(
            &work,
            &format!("{folder}/first.sh"),
            &crate::tool_path::sh_script(&format!("cat changed > {program}\ncat\n")),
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
        &crate::tool_path::sh_script(&format!(
            "# {version}\n: > '{}'\ncat\n",
            work.path("FILTER-RAN").display()
        )),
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
        &crate::tool_path::sh_script(&format!(": > '{}'\n", work.path("ENGINE-RAN").display())),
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

#[cfg(unix)]
const CAUSED: [(&str, &str, &[&str], &str); 3] = [
    (
        "interpreter",
        "filters: [filt.py]\nto: plain\n",
        &["doc.md"],
        "python",
    ),
    (
        "profile",
        "profiles:\n  ctx:\n    to: context\n    output-file: out.pdf\n",
        &["--profile", "ctx", "doc.md"],
        "context",
    ),
    (
        "fragment",
        "pdf-fallback: fragment\n",
        &["doc.md", "-o", "out.pdf"],
        "lualatex",
    ),
];

#[cfg(unix)]
fn caused_project(work: &Work, config: &str) {
    work.write("p/weavon.yaml", config);
    work.write(
        "p/doc.md",
        "word\n\n```{=latex}\n\\begin{tikzpicture}\\draw (0,0) -- (1,1);\\end{tikzpicture}\n```\n",
    );
    work.write(
        "p/filt.py",
        "import sys\nsys.stdout.write(sys.stdin.read())\n",
    );
}

#[cfg(unix)]
fn marking_program(work: &Work, program: &str) {
    executable(
        work,
        &format!("p/bin/{program}"),
        &crate::tool_path::sh_script(&format!(": > '{}'\ncat\n", work.path("RAN").display())),
    );
}

#[cfg(unix)]
#[test]
fn a_program_in_the_project_that_trust_did_not_record_does_not_start() {
    for (name, config, args, program) in CAUSED {
        let work = Work::new(&format!("caused-{name}"));
        caused_project(&work, config);
        let trust = work.run("p", &["trust"]);
        assert_eq!(trust.code, 0, "{name}: {}", trust.stderr);
        marking_program(&work, program);
        let system = std::env::var("PATH").unwrap_or_default();
        let absolute = work.run_with_path("p", args, &path_with(&work, "p/bin"));
        assert!(!work.path("RAN").exists(), "{name}: {}", absolute.stderr);
        assert!(
            absolute.stderr.contains(UNRECORDED) && !absolute.stderr.contains("weavon.yaml.."),
            "{name}: {}",
            absolute.stderr
        );
        let relative = work.run_with_path("p", args, &format!("bin:.:{system}"));
        assert!(!work.path("RAN").exists(), "{name}: {}", relative.stderr);
    }
}

#[cfg(unix)]
#[test]
fn a_trusted_lua_script_starts_no_program_of_the_project_that_trust_did_not_record() {
    let system = std::env::var("PATH").unwrap_or_default();
    let relative = format!(".:{system}");
    let missing = "tool: createProcess: posix_spawnp: does not exist";
    let cases = [
        (
            "pipe",
            "pandoc.pipe('./tool', {}, '')",
            "p/tool",
            83,
            UNRECORDED,
        ),
        (
            "command",
            "pandoc.system.command('./tool', {})",
            "p/tool",
            1,
            UNRECORDED,
        ),
        (
            "cwd",
            "pandoc.system.command('./tool', {}, '', {cwd = 'sub'})",
            "p/sub/tool",
            1,
            UNRECORDED,
        ),
        (
            "relative-path",
            "pandoc.pipe('tool', {}, '')",
            "p/tool",
            83,
            missing,
        ),
    ];
    for (name, call, tool, code, message) in cases {
        let path = if name == "relative-path" {
            &relative
        } else {
            &system
        };
        let work = Work::new(&format!("lua-start-{name}"));
        work.write("p/weavon.yaml", "lua-filters: [start.lua]\nto: plain\n");
        work.write("p/start.lua", &format!("{call}\n"));
        work.write("p/doc.md", "word\n");
        let trust = work.run_with_path("p", &["trust"], path);
        assert_eq!(trust.code, 0, "{name}: {}", trust.stderr);
        executable(
            &work,
            tool,
            &crate::tool_path::sh_script(&format!(": > '{}'\n", work.path("RAN").display())),
        );
        let run = work.run_with_path("p", &["doc.md"], path);
        assert!(!work.path("RAN").exists(), "{name}: {}", run.stderr);
        assert_eq!(run.code, code, "{name}: {}", run.stderr);
        assert!(run.stderr.contains(message), "{name}: {}", run.stderr);
    }
}

#[cfg(unix)]
#[test]
fn a_trusted_lua_script_starts_a_program_outside_the_project() {
    let work = Work::new("lua-start-outside");
    work.write("p/weavon.yaml", "lua-filters: [start.lua]\nto: plain\n");
    work.write(
        "p/start.lua",
        "assert(pandoc.pipe('cat', {}, 'x') == 'x')\n\
         local code = pandoc.system.command('./tool', {}, '', {cwd = '../outside'})\n\
         assert(code == false)\n",
    );
    work.write("p/doc.md", "word\n");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    executable(
        &work,
        "outside/tool",
        &crate::tool_path::sh_script(&format!(": > '{}'\n", work.path("RAN").display())),
    );
    converts(&work.run("p", &["doc.md"]), "word\n");
    assert!(work.path("RAN").exists());
}

#[cfg(unix)]
#[test]
fn a_fetch_in_a_trusted_project_starts_no_curl_of_the_project_folder() {
    let work = Work::new("caused-curl");
    work.write("p/weavon.yaml", "metadata:\n  header-includes: x\n");
    work.write("p/doc.md", "![](http://93.184.215.14/a.png)\n");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    marking_program(&work, "curl");
    let absolute = path_with(&work, "p/bin");
    for path in [absolute.as_str(), "bin:."] {
        let run = work.run_with_path("p", &["doc.md", "-o", "out.docx"], path);
        assert!(!work.path("RAN").exists(), "{path}: {}", run.stderr);
        assert!(
            run.stderr.contains("Could not fetch resource"),
            "{path}: {}",
            run.stderr
        );
    }
}

#[cfg(unix)]
#[test]
fn trust_records_a_program_in_the_project_that_the_project_starts() {
    for (name, config, args, program) in CAUSED {
        let work = Work::new(&format!("caused-recorded-{name}"));
        caused_project(&work, config);
        marking_program(&work, program);
        let path = path_with(&work, "p/bin");
        let trust = work.run_with_path("p", &["trust"], &path);
        assert_eq!(trust.code, 0, "{name}: {}", trust.stderr);
        let script = format!("Script: bin/{program}\n");
        assert!(trust.stdout.contains(&script), "{name}: {}", trust.stdout);
        let run = work.run_with_path("p", args, &path);
        assert!(work.path("RAN").exists(), "{name}: {}", run.stderr);
        std::fs::remove_file(work.path("RAN")).expect("the mark is removed");
        work.write(
            &format!("p/bin/{program}"),
            &crate::tool_path::sh_script("exit 0\n"),
        );
        let changed = work.run_with_path("p", args, &path);
        assert!(
            changed.stderr.contains("changed after 'weavon trust'"),
            "{name}: {}",
            changed.stderr
        );
    }
}

#[cfg(unix)]
#[test]
fn trust_shows_a_relative_script_path_when_path_uses_a_folder_link() {
    let work = Work::new("caused-alias-path");
    caused_project(&work, "filters: [filt.py]\nto: plain\n");
    marking_program(&work, "python");
    let alias = work.path("alias");
    std::os::unix::fs::symlink(work.path("p"), &alias).expect("the project link is made");
    let path = format!(
        "{}:{}",
        alias.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let trust = work.run_with_path("p", &["trust"], &path);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    assert!(
        trust.stdout.contains("Script: bin/python\n"),
        "{}",
        trust.stdout
    );
}

#[cfg(unix)]
fn set_mode(work: &Work, name: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(work.path(name), std::fs::Permissions::from_mode(mode))
        .expect("the mode is set");
}

#[cfg(unix)]
#[test]
fn a_folder_that_each_user_can_write_stops_trust_and_the_start() {
    let work = Work::new("open-folder");
    work.write("p/weavon.yaml", "filters: [bin/mark.sh]\nto: plain\n");
    work.write("p/doc.md", "word\n");
    marking_filter(&work, "p/bin/mark.sh", "1");
    let message = "/p/bin is writable by all users. Remove that permission, for example with 'chmod o-w', or move the program.";
    set_mode(&work, "p/bin", 0o777);
    let trust = work.run("p", &["trust"]);
    assert_ne!(trust.code, 0, "{}", trust.stdout);
    assert!(trust.stderr.contains(message), "{}", trust.stderr);
    set_mode(&work, "p/bin", 0o755);
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    set_mode(&work, "p/bin", 0o777);
    let run = work.run("p", &["doc.md"]);
    assert_ne!(run.code, 0, "{}", run.stdout);
    assert!(run.stderr.contains(message), "{}", run.stderr);
    assert!(!work.path("FILTER-RAN").exists(), "{}", run.stderr);
    set_mode(&work, "p/bin", 0o1777);
    converts(&work.run("p", &["doc.md"]), "word\n");
    assert!(work.path("FILTER-RAN").exists());
}

/// The second user runs a loop that replaces the program in a folder of
/// group `shared` with a copy that writes `EVIL-RAN`, and back.
/// `scripts/gate.py --check trust-second-user` makes the users and the loop
/// in a container and gives the folder in `WEAVON_SWAP_FOLDER`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a second user, which the trust-second-user check of scripts/gate.py makes"]
fn a_second_user_cannot_change_a_trusted_program() {
    use std::os::unix::fs::PermissionsExt;
    let good = crate::tool_path::sh_script("cat\n");
    let folder = std::path::PathBuf::from(
        std::env::var("WEAVON_SWAP_FOLDER").expect("WEAVON_SWAP_FOLDER names the folder"),
    );
    let evil = folder.with_file_name("EVIL-RAN");
    let program = folder.join("prog");
    std::fs::create_dir(&folder).expect("the folder is made");
    let chgrp = std::process::Command::new("chgrp")
        .arg("shared")
        .arg(&folder)
        .status()
        .expect("chgrp runs");
    assert!(chgrp.success());
    std::fs::write(&program, &good).expect("the program is written");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
        .expect("the program is executable");
    let work = Work::new("second-user");
    work.write(
        "p/weavon.yaml",
        &format!("filters: ['{}']\nto: plain\n", program.display()),
    );
    work.write("p/doc.md", "word\n");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    converts(&work.run("p", &["doc.md"]), "word\n");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o2775))
        .expect("group shared can write the folder");
    let message = format!("{} is writable by group shared.", folder.display());
    let mut swapped = false;
    let mut refused = 0;
    for _ in 0..200 {
        let run = work.run("p", &["doc.md"]);
        if run.code == 0 {
            assert!(
                run.stderr.contains("changed after 'weavon trust'"),
                "{}",
                run.stderr
            );
            assert!(
                run.stderr.contains("'filters' needs trust and was skipped"),
                "{}",
                run.stderr
            );
        } else {
            assert!(run.stderr.contains(&message), "{}", run.stderr);
            refused += 1;
        }
        assert!(!evil.exists(), "{}", run.stderr);
        swapped |= std::fs::read(&program).is_ok_and(|bytes| bytes != good.as_bytes());
    }
    let trust = work.run("p", &["trust"]);
    assert!(trust.stderr.contains(&message), "{}", trust.stderr);
    assert!(refused > 0, "no run reached the start of the program");
    assert!(swapped, "the second user did not replace the program");
}

#[cfg(windows)]
#[test]
fn a_folder_that_everyone_can_change_stops_trust() {
    let work = Work::new("open-folder-windows");
    work.write("p/weavon.yaml", "filters: [bin/filter.exe]\nto: plain\n");
    work.write("p/doc.md", "word\n");
    work.write("p/bin/filter.exe", "not run\n");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    let grant = std::process::Command::new("icacls")
        .arg(work.path("p").join("bin"))
        .args(["/grant", "*S-1-1-0:(M)"])
        .output()
        .expect("icacls runs");
    assert!(grant.status.success(), "{grant:?}");
    let trust = work.run("p", &["trust"]);
    assert_ne!(trust.code, 0, "{}", trust.stdout);
    assert!(
        trust.stderr.contains(r"\p\bin is writable by ")
            && trust.stderr.contains("through its access control list."),
        "{}",
        trust.stderr
    );
}

#[cfg(windows)]
fn refused_on_windows(work: &Work, entry: &str) {
    let trust = work.run("p", &["trust"]);
    assert_ne!(trust.code, 0, "{}", trust.stdout);
    assert!(
        trust.stderr.contains(&format!("{entry} is writable by "))
            && trust.stderr.contains("through its access control list."),
        "{}",
        trust.stderr
    );
}

#[cfg(windows)]
#[test]
fn a_windows_link_that_everyone_can_change_stops_trust() {
    let work = Work::new("open-link-windows");
    work.write("p/weavon.yaml", "filters: [bin/link.exe]\nto: plain\n");
    work.write("p/doc.md", "word\n");
    work.write("p/bin/filter.exe", "not run\n");
    let link = std::os::windows::fs::symlink_file(
        work.path("p").join("bin").join("filter.exe"),
        work.path("p").join("bin").join("link.exe"),
    );
    if link
        .as_ref()
        .is_err_and(|error| error.raw_os_error() == Some(1314))
    {
        eprintln!("Windows did not grant permission to create a symbolic link.");
        return;
    }
    link.expect("the link is made");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    let grant = std::process::Command::new("icacls")
        .arg(work.path("p").join("bin").join("link.exe"))
        .args(["/grant", "*S-1-1-0:(M)", "/L"])
        .output()
        .expect("icacls runs");
    assert!(grant.status.success(), "{grant:?}");
    refused_on_windows(&work, r"\p\bin\link.exe");
}

#[cfg(windows)]
#[test]
fn a_folder_where_everyone_can_add_a_file_next_to_the_program_stops_trust() {
    let work = Work::new("add-file-windows");
    work.write("p/weavon.yaml", "filters: [bin/filter.exe]\nto: plain\n");
    work.write("p/doc.md", "word\n");
    work.write("p/bin/filter.exe", "not run\n");
    let grant = std::process::Command::new("icacls")
        .arg(work.path("p").join("bin"))
        .args(["/grant", "*S-1-1-0:(WD)"])
        .output()
        .expect("icacls runs");
    assert!(grant.status.success(), "{grant:?}");
    refused_on_windows(&work, r"\p\bin");
}

#[cfg(windows)]
#[test]
fn a_program_with_no_access_control_list_stops_trust() {
    let work = Work::new("null-dacl-windows");
    work.write("p/weavon.yaml", "filters: [bin/filter.exe]\nto: plain\n");
    work.write("p/doc.md", "word\n");
    work.write("p/bin/filter.exe", "not run\n");
    let program = work.path("p").join("bin").join("filter.exe");
    let script = format!(
        "$ErrorActionPreference='Stop';$a=[IO.File]::GetAccessControl('{0}');$a.SetSecurityDescriptorSddlForm('D:PNO_ACCESS_CONTROL','Access');[IO.File]::SetAccessControl('{0}',$a)",
        program.display()
    );
    let set = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script.as_str()])
        .output()
        .expect("PowerShell runs");
    assert!(set.status.success(), "{set:?}");
    refused_on_windows(&work, r"\p\bin\filter.exe");
}
