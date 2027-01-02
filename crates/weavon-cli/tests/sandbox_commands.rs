//! Tests of `--sandbox`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SECRET: &str = "The code is KESTREL.";
const DOCUMENT: &str = "# Note\n\nIt says \"The code is KESTREL.\" [@k1].\n";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("sandbox-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("private")).unwrap();
        fs::create_dir_all(folder.join("project/notes")).unwrap();
        let work = Self(folder);
        for name in ["../secret.md", "../private/secret.md", "notes/source.md"] {
            work.write(name, SECRET);
        }
        work.write("note.md", DOCUMENT);
        work.write("other.md", "Another text.\n");
        work
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join("project").join(name), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        self.run_with(args, &[])
    }

    fn run_with(&self, args: &[&str], variables: &[(&str, PathBuf)]) -> (i32, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(args)
            .current_dir(self.0.join("project"))
            .env_remove("WEAVON_COMPAT")
            .env_remove("XDG_DATA_HOME")
            .envs(variables.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        (output.status.code().unwrap(), text.replace("\r\n", "\n"))
    }

    fn run_each_command(&self, path: &str) -> Vec<(&'static str, i32, String)> {
        let source = format!("k1={path}");
        let commands: [(_, &[&str]); 4] = [
            (
                "check",
                &["check", "note.md", "--citations", "--source", &source],
            ),
            ("lint", &["lint", path]),
            ("diff", &["diff", "other.md", path]),
            ("matrix", &["diff", "--matrix", "other.md", path]),
        ];
        let runs = commands.into_iter().map(|(name, args)| {
            let (code, text) = self.run(&[args, &["--sandbox", "--json"]].concat());
            (name, code, text)
        });
        runs.collect()
    }
}

#[test]
fn the_sandbox_includes_no_file() {
    let work = Work::new("include");
    work.write("secret.md", SECRET);
    work.write(
        "include.md",
        "{{< include secret.md >}}\n\nA quote [@k1].\n",
    );
    let from = ["-f", "markdown+x_include"];
    let check = ["check", "include.md", "--citations"];
    let source = ["--source", "k1=other.md", "--json"];
    let (_, text) = work.run(&[&check[..], &from, &source].concat());
    assert!(!text.contains("E_INCLUDE_READ"), "{text}");
    let commands: [&[&str]; 4] = [
        &[&check[..], &source].concat(),
        &["lint", "include.md"],
        &["diff", "other.md", "include.md"],
        &["diff", "--matrix", "other.md", "include.md"],
    ];
    for command in commands {
        let (code, text) = work.run(&[command, &from, &["--sandbox"]].concat());
        assert_eq!(
            code,
            if command[0] == "check" { 2 } else { 4 },
            "{command:?}: {text}"
        );
        assert!(text.contains("E_INCLUDE_READ"), "{command:?}: {text}");
        assert!(!text.contains("KESTREL"), "{command:?}: {text}");
    }
}

#[test]
fn a_file_outside_the_current_folder_stays_unread() {
    let work = Work::new("outside");
    let absolute = work.0.join("secret.md");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut paths = vec!["../secret.md", absolute.to_str().unwrap()];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../secret.md", work.0.join("project/link.md")).unwrap();
        symlink("../private", work.0.join("project/linked")).unwrap();
        paths.extend(["link.md", "linked/secret.md", "notes/../../secret.md"]);
    }
    for path in paths {
        for (command, code, text) in work.run_each_command(path) {
            assert_ne!(code, 0, "{command} {path}: {text}");
            assert!(
                text.contains("outside the current folder"),
                "{command} {path}: {text}"
            );
            assert!(!text.contains("KESTREL"), "{command} {path}: {text}");
        }
    }
}

#[test]
fn check_reads_no_input_outside_the_current_folder() {
    let work = Work::new("check-outside");
    let absolute = work.0.join("secret.md");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut paths = vec!["../secret.md", absolute.to_str().unwrap()];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../secret.md", work.0.join("project/link.md")).unwrap();
        symlink("../private", work.0.join("project/linked")).unwrap();
        paths.extend(["link.md", "linked/secret.md", "notes/../../secret.md"]);
    }
    let mut options: Vec<&[&str]> = vec![
        &[],
        &["--checks", "lint"],
        &["--checks", "audit", "--to", "plain"],
        &["--checks", "fonts"],
        &["--checks", "injection"],
        &["--citations", "--source", "k1=other.md"],
        &["--citations", "--evidence", "bundle.zip"],
        &["--preflight"],
    ];
    if cfg!(feature = "pdf-edit") {
        options.push(&["--pdfx"]);
    }
    for path in paths {
        for &options in &options {
            let check = ["check", path, "--sandbox", "--json"];
            let (code, text) = work.run(&[&check, options].concat());
            assert_eq!(code, 2, "{options:?} {path}: {text}");
            for part in ["E_PERMISSION", "outside the current folder"] {
                assert!(text.contains(part), "{options:?} {path}: {text}");
            }
            assert!(!text.contains("KESTREL"), "{options:?} {path}: {text}");
            assert!(!work.0.join("project/bundle.zip").exists(), "{path}");
        }
    }
}

#[test]
fn check_gives_the_same_result_for_an_input_in_the_current_folder() {
    let work = Work::new("check-inside");
    let absolute = work.0.join("project/note.md");
    let options: [&[&str]; 4] = [
        &["--checks", "lint,injection"],
        &["--checks", "audit", "--to", "plain"],
        &["--citations", "--source", "k1=other.md"],
        &["--preflight"],
    ];
    for path in ["note.md", absolute.to_str().unwrap()] {
        for options in options {
            let check = [&["check", path, "--json"], options].concat();
            let plain = work.run(&check);
            assert!(!plain.1.contains("\"E_PERMISSION"), "{}", plain.1);
            let sandbox = work.run(&[&check[..], &["--sandbox"]].concat());
            assert_eq!(sandbox, plain, "{options:?} {path}");
        }
    }
    let evidence = ["check", "note.md", "--sandbox", "--evidence", "bundle.zip"];
    assert_eq!(work.run(&evidence).0, 0);
    let verify = work.run(&["verify", "evidence", "bundle.zip"]);
    assert_eq!(verify.0, 0, "{}", verify.1);
}

const OUTSIDE: &str =
    "it is outside the current folder. --sandbox reads only files in that folder.";

#[test]
fn check_reads_no_signing_key_outside_the_current_folder() {
    let work = Work::new("key-outside");
    work.write("../outside.key", &"a1".repeat(32));
    work.write("../short.key", SECRET);
    let absolute = work.0.join("outside.key");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut keys = vec![
        "../outside.key",
        "../short.key",
        "../missing.key",
        "../outside.kee",
        "../private",
        absolute.to_str().unwrap(),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../outside.key", work.0.join("project/link.key")).unwrap();
        symlink("../missing.key", work.0.join("project/dangling.key")).unwrap();
        symlink("..", work.0.join("project/linked")).unwrap();
        symlink("project/note.md", work.0.join("note-link.md")).unwrap();
        fs::hard_link(work.0.join("project/note.md"), work.0.join("note-twin.md")).unwrap();
        keys.extend(["link.key", "dangling.key", "linked/outside.key"]);
        symlink("project", work.0.join("project-link")).unwrap();
        work.write("inside.key", &"a1".repeat(32));
        keys.extend(["../note-link.md", "../note-twin.md"]);
        keys.extend(["../project-link/inside.key", "../project-link/missing.key"]);
    }
    let files = || {
        let names = fs::read_dir(&work.0).unwrap();
        let mut names: Vec<_> = names.map(|one| one.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = files();
    for key in keys {
        let check = ["check", "--sandbox", "--evidence", "out.zip", "note.md"];
        let (code, text) = work.run(&[&check[..], &["--signing-key", key]].concat());
        let refusal = format!("error: cannot read {key}: {OUTSIDE}\n");
        assert_eq!((code, text), (2, refusal));
        let (_, text) = work.run(&[&check[..], &["--signing-key", key, "--json"]].concat());
        assert!(text.contains("E_PERMISSION"), "{key}: {text}");
        assert!(!work.0.join("project/out.zip").exists(), "{key}");
        assert_eq!(files(), before, "{key}");
    }
    let same = ["../private/../secret.md", "../nowhere/../secret.md"];
    for key in same {
        let check = ["check", "--sandbox", "--evidence", "out.zip"];
        let (code, text) =
            work.run(&[&check[..], &["--signing-key", key, "../secret.md"]].concat());
        assert_eq!(code, 2, "{text}");
        assert!(text.contains(OUTSIDE), "{key}: {text}");
    }
}

#[cfg(unix)]
const READS: [&str; 11] = [
    "check @",
    "check @ --checks lint",
    "check @ --preflight",
    "check @ --evidence out.zip",
    "check note.md --evidence out.zip --signing-key @",
    "check note.md --citations --source k1=@",
    "check note.md --data-dir @",
    "lint @",
    "diff @ other.md",
    "diff other.md @",
    "diff --matrix @ other.md",
];

#[cfg(unix)]
#[test]
fn a_link_outside_the_current_folder_is_no_name_of_a_file_in_it() {
    use std::os::unix::fs::symlink;

    let work = Work::new("outside-names");
    assert_eq!(work.run(&["note.md", "-o", "doc.pdf"]).0, 0);
    work.write("inside.key", &"a1".repeat(32));
    work.write("font.ttf", SECRET);
    work.write(
        "script.lua",
        "function Writer() io.stderr:write('RAN') return '' end\n",
    );
    fs::create_dir(work.0.join("project/data")).unwrap();
    symlink("project", work.0.join("way")).unwrap();
    symlink("..", work.0.join("project/up")).unwrap();
    symlink("../way/note.md", work.0.join("project/round.md")).unwrap();
    symlink(work.0.join("way/note.md"), work.0.join("project/far.md")).unwrap();
    let mut names = vec!["round.md".to_owned(), "far.md".to_owned()];
    for file in ["note.md", "inside.key", "script.lua", "data", "font.ttf"] {
        symlink(format!("project/{file}"), work.0.join(format!("to-{file}"))).unwrap();
        for file in [format!("to-{file}"), format!("way/{file}")] {
            let absolute = work.0.join(&file).to_str().unwrap().to_owned();
            names.extend([format!("../{file}"), format!("up/{file}"), absolute.clone()]);
            names.extend([
                format!("../{file}/"),
                format!("{absolute}/"),
                format!("{absolute}/."),
            ]);
        }
    }
    let missing = work.0.join("way/missing.key").to_str().unwrap().to_owned();
    names.extend([
        "../way/missing.key".to_owned(),
        "up/way/missing.key".to_owned(),
        missing,
    ]);
    for name in &names {
        let mut commands = READS.to_vec();
        if cfg!(feature = "pdf-edit") {
            commands.push("check doc.pdf --signatures --trust @");
        }
        if name.ends_with(".ttf") {
            commands.push("check note.md --checks fonts -V mainfont=@");
            commands.push("check note.md --checks fonts -M pdf-font=@");
        }
        if cfg!(feature = "lua") && name.ends_with(".lua") {
            commands.push("check note.md --checks audit -t @");
            commands.push("check note.md --checks audit -t plain -f @");
        }
        for command in commands {
            let args = command.split(' ').map(|part| part.replace('@', name));
            let args: Vec<_> = args.chain(["--sandbox".to_owned()]).collect();
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            let refusal = format!("error: cannot read {name}: {OUTSIDE}\n");
            assert_eq!(
                work.run(&args),
                (if args[0] == "check" { 2 } else { 1 }, refusal),
                "{args:?}"
            );
            assert!(!work.0.join("project/out.zip").exists(), "{args:?}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_name_with_more_than_40_links_is_outside_the_current_folder() {
    use std::os::unix::fs::symlink;

    let work = Work::new("many-links");
    for (chain, target) in [("inside", "note.md"), ("outside", "../secret.md")] {
        symlink(target, work.0.join(format!("project/{chain}1"))).unwrap();
        for link in 2..=41 {
            let next = format!("{chain}{}", link - 1);
            symlink(next, work.0.join(format!("project/{chain}{link}"))).unwrap();
        }
    }
    let lint = |name| work.run(&["check", name, "--checks", "lint", "--sandbox"]);
    assert_eq!(lint("inside40").0, 0);
    for name in ["inside41", "outside40", "outside41"] {
        let refusal = format!("error: cannot read {name}: {OUTSIDE}\n");
        assert_eq!(lint(name), (2, refusal));
    }
}

#[cfg(unix)]
#[test]
fn a_file_name_with_a_slash_at_its_end_is_an_error() {
    let work = Work::new("slash");
    std::os::unix::fs::symlink("note.md", work.0.join("project/link.md")).unwrap();
    for name in ["note.md/", "note.md/.", "link.md/"] {
        for command in [
            &["check", name][..],
            &["lint", name],
            &["diff", name, "other.md"],
        ] {
            let (code, text) = work.run(&[command, &["--sandbox"]].concat());
            assert_eq!(
                code,
                if command[0] == "check" { 2 } else { 1 },
                "{command:?}: {text}"
            );
            assert!(text.contains("not a directory"), "{command:?}: {text}");
        }
    }
}

#[cfg(unix)]
#[test]
fn the_name_of_the_current_folder_in_the_shell_is_a_name_of_that_folder() {
    use std::os::unix::fs::symlink;

    let work = Work::new("shell-name");
    symlink("notes/source.md", work.0.join("project/link.md")).unwrap();
    symlink("project", work.0.join("way")).unwrap();
    let name = work.0.join("way/link.md");
    let name = name.to_str().unwrap();
    let refusal = format!("error: cannot read {name}: {OUTSIDE}\n");
    for (folder, expected) in [
        ("way", (0, "No findings (checked: lint).\n".to_owned())),
        ("project", (2, refusal.clone())),
        ("private", (2, refusal.clone())),
        (".", (2, refusal.clone())),
        ("private/../way", (2, refusal)),
    ] {
        let check = ["check", name, "--checks", "lint", "--sandbox"];
        let variables = [("PWD", work.0.join(folder))];
        assert_eq!(work.run_with(&check, &variables), expected, "{folder}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_below_a_link_of_the_system_is_in_the_current_folder() {
    let folder = PathBuf::from(format!("/tmp/weavon-sandbox-{}", std::process::id()));
    fs::create_dir_all(folder.join("project")).unwrap();
    let work = Work(folder.clone());
    work.write("note.md", DOCUMENT);
    std::os::unix::fs::symlink("note.md", folder.join("project/link.md")).unwrap();
    let results = ["note.md", "link.md"].map(|file| {
        let names = ["/tmp", "/private/tmp"].map(|system| {
            let below = folder
                .strip_prefix("/tmp")
                .unwrap()
                .join("project")
                .join(file);
            format!("{system}/{}", below.display())
        });
        names.map(|name| {
            work.run_with(&["check", &name, "--sandbox"], &[("PWD", "/".into())])
                .0
        })
    });
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(results, [[0, 0], [0, 0]]);
}

#[cfg(unix)]
#[test]
fn a_format_name_is_no_name_of_a_file() {
    let work = Work::new("format-name");
    std::os::unix::fs::symlink("../secret.md", work.0.join("project/plain")).unwrap();
    let check = [
        "check",
        "note.md",
        "--checks",
        "audit",
        "-t",
        "plain",
        "--sandbox",
    ];
    let (code, text) = work.run(&check);
    assert_eq!(code, 0, "{text}");
}

#[test]
fn check_signs_with_a_key_in_the_current_folder() {
    let work = Work::new("key-inside");
    work.write("inside.key", &"a1".repeat(32));
    let absolute = work.0.join("project/inside.key");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut keys = vec![
        "inside.key",
        "notes/../inside.key",
        absolute.to_str().unwrap(),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("inside.key", work.0.join("project/link.key")).unwrap();
        keys.push("link.key");
    }
    let signer = |key, sandbox: &[&str]| {
        let check = ["check", "--evidence", "out.zip", "--signing-key", key];
        let (code, text) = work.run(&[&check[..], &["note.md"], sandbox].concat());
        assert_eq!(code, 0, "{key}: {text}");
        let (code, text) = work.run(&["verify", "evidence", "out.zip"]);
        assert_eq!(code, 0, "{key}: {text}");
        fs::remove_file(work.0.join("project/out.zip")).unwrap();
        text
    };
    let plain = signer("inside.key", &[]);
    assert!(plain.contains("Ed25519 public key"), "{plain}");
    for key in keys {
        assert_eq!(signer(key, &["--sandbox"]), plain, "{key}");
    }
}

#[test]
fn a_missing_file_outside_the_current_folder_gives_the_same_error_as_a_file() {
    let work = Work::new("missing-outside");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut paths = vec!["../secret.md", "../secrets.md", "../nowhere/secret.md"];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../nowhere.md", work.0.join("project/link.md")).unwrap();
        paths.push("link.md");
    }
    for path in paths {
        for (command, code, text) in work.run_each_command(path) {
            assert_eq!(
                code,
                if command == "check" { 2 } else { 1 },
                "{command} {path}: {text}"
            );
            assert!(text.contains(OUTSIDE), "{command} {path}: {text}");
        }
        let (code, text) = work.run(&["check", path, "--sandbox"]);
        assert_eq!(
            (code, text),
            (2, format!("error: cannot read {path}: {OUTSIDE}\n"))
        );
    }
    for folder in ["notes/", "notes//"] {
        let path = format!("{folder}sorce.md");
        let (code, text) = work.run(&["check", &path, "--sandbox"]);
        assert_eq!(code, 2, "{text}");
        let hint = format!("did you mean '{folder}source.md'");
        assert!(text.contains(&hint), "{text}");
    }
}

#[test]
fn check_reads_no_data_folder_and_no_font_outside_the_current_folder() {
    let work = Work::new("data-outside");
    fs::create_dir_all(work.0.join("data/templates")).unwrap();
    work.write("../data/templates/default.latex", "KESTREL$bad");
    work.write("../font.ttf", "KESTREL");
    let options = [
        ["--data-dir", "../data"],
        ["--data-dir", "../nowhere"],
        ["-V", "mainfont=../font.ttf"],
        ["-V", "mainfont=../nowhere.ttf"],
        ["-M", "pdf-font=../font.ttf#1"],
    ];
    for option in options {
        for check in [&["--checks", "fonts,audit"][..], &["--preflight"]] {
            let (code, text) =
                work.run(&[&["check", "note.md", "--sandbox"], check, &option].concat());
            let path = option[1].trim_start_matches("mainfont=");
            let path = path.trim_start_matches("pdf-font=").trim_end_matches("#1");
            let refusal = format!("error: cannot read {path}: {OUTSIDE}\n");
            assert_eq!((code, text), (2, refusal), "{option:?}");
        }
    }
}

#[test]
fn check_reports_the_first_denied_font_in_path_order() {
    let work = Work::new("font-order");
    for (first, second) in [("z", "a"), ("a", "z")] {
        let (code, text) = work.run(&[
            "check",
            "note.md",
            "--sandbox",
            "--checks",
            "fonts",
            "-V",
            &format!("mainfont=../{first}.ttf"),
            "-V",
            &format!("monofont=../{second}.ttf"),
        ]);
        assert_eq!(code, 2);
        assert_eq!(text, format!("error: cannot read ../a.ttf: {OUTSIDE}\n"));
    }
}

#[test]
fn check_reads_no_default_data_folder_in_the_sandbox() {
    let work = Work::new("data-default");
    fs::create_dir_all(work.0.join("pandoc/templates")).unwrap();
    work.write("../pandoc/templates/default.latex", "KESTREL$bad");
    let check = ["check", "note.md", "--checks", "fonts"];
    for (name, folder) in [("XDG_DATA_HOME", ""), ("PANDOC_DATA_DIRS", "pandoc")] {
        let variables = [(name, work.0.join(folder))];
        let (code, text) = work.run_with(&check, &variables);
        assert_eq!(code, 2, "{name}: {text}");
        let sandbox = [&check[..], &["--sandbox"]].concat();
        let (code, text) = work.run_with(&sandbox, &variables);
        assert_eq!(code, 0, "{name}: {text}");
    }
    #[cfg(unix)]
    {
        let template = work.0.join("pandoc/templates/default.latex");
        fs::rename(&template, work.0.join("project/bad.latex")).unwrap();
        std::os::unix::fs::symlink("../../project/bad.latex", template).unwrap();
        for (name, folder) in [("XDG_DATA_HOME", ""), ("PANDOC_DATA_DIRS", "pandoc")] {
            let variables = [(name, work.0.join(folder))];
            assert_eq!(work.run_with(&check, &variables).0, 2, "{name}");
            let sandbox = [&check[..], &["--sandbox"]].concat();
            let (code, text) = work.run_with(&sandbox, &variables);
            assert_eq!(code, 0, "{name} with a link: {text}");
        }
    }
}

#[cfg(unix)]
#[test]
fn check_follows_no_link_out_of_a_data_folder() {
    use std::os::unix::fs::symlink;

    let work = Work::new("data-links");
    fs::create_dir_all(work.0.join("project/data/templates")).unwrap();
    let audit = ["check", "note.md", "--checks", "audit", "-t"];
    let data = ["--sandbox", "--data-dir", "data"];
    let clean = work.run(&[&audit[..], &["pdf"], &data].concat());
    assert_eq!(clean.0, 0, "{}", clean.1);

    work.write("data/templates/default.latex", "KESTREL$bad");
    let (code, text) = work.run(&[&audit[..], &["pdf"], &data].concat());
    assert_eq!(code, 2, "{text}");
    fs::remove_file(work.0.join("project/data/templates/default.latex")).unwrap();

    work.write("../bad.latex", "KESTREL$bad");
    fs::write(work.0.join("bad.txt"), b"\xff\xfe").unwrap();
    let link = |target, name| symlink(target, work.0.join("project/data").join(name)).unwrap();
    link("../../../bad.latex", "templates/default.latex");
    link("../../bad.txt", "abbreviations");
    assert_eq!(work.run(&[&audit[..], &["pdf"], &data].concat()), clean);
}

#[cfg(feature = "lua")]
#[test]
fn check_runs_no_script_outside_the_current_folder() {
    let work = Work::new("script");
    let script = "function Reader() return pandoc.Pandoc({}) end\n\
                  function Writer() io.stderr:write('RAN') return '' end\n";
    work.write("../script.lua", script);
    work.write("script.lua", script);
    let audit = ["check", "note.md", "--sandbox", "--checks", "audit"];
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut paths = vec!["../script.lua", "../nowhere.lua"];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("project/script.lua", work.0.join("link.lua")).unwrap();
        std::os::unix::fs::symlink("project/note.md", work.0.join("link.md")).unwrap();
        paths.push("../link.lua");
        let (code, text) = work.run(&["check", "../link.md", "--sandbox"]);
        let refusal = format!("error: cannot read ../link.md: {OUTSIDE}\n");
        assert_eq!((code, text), (2, refusal));
    }
    for path in paths {
        for option in [&["-t", path][..], &["-t", "plain", "-f", path]] {
            let (code, text) = work.run(&[&audit[..], option].concat());
            let refusal = format!("error: cannot read {path}: {OUTSIDE}\n");
            assert_eq!((code, text), (2, refusal), "{option:?}");
        }
    }
    let (code, text) = work.run(&[&audit[..], &["-t", "script.lua"]].concat());
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("RAN"), "{text}");
}

#[cfg(feature = "lua")]
#[test]
fn check_finds_no_script_in_a_default_data_folder() {
    let work = Work::new("script-data");
    let script = "function Reader() return pandoc.Pandoc({}) end\n\
                  function Writer() io.stderr:write('RAN') return '' end\n";
    fs::create_dir_all(work.0.join("pandoc/custom")).unwrap();
    fs::create_dir_all(work.0.join("project/data/custom")).unwrap();
    work.write("../pandoc/custom/elsewhere.lua", script);
    work.write("data/custom/named.lua", script);
    work.write("local.lua", script);
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut names = vec!["absent.lua", "elsewhere.lua"];
    #[cfg(unix)]
    {
        let link = work.0.join("pandoc/custom/bounce.lua");
        std::os::unix::fs::symlink("../../project/local.lua", link).unwrap();
        names.push("bounce.lua");
    }
    let audit = ["check", "note.md", "--checks", "audit"];
    for (variable, folder) in [("XDG_DATA_HOME", ""), ("PANDOC_DATA_DIRS", "pandoc")] {
        let variables = [(variable, work.0.join(folder))];
        let run = |options: &[&str]| work.run_with(&[&audit[..], options].concat(), &variables);
        let (code, text) = run(&["-t", "elsewhere.lua"]);
        assert_eq!(code, 0, "{variable}: {text}");
        assert!(text.contains("RAN"), "{variable}: {text}");
        for data in [&[][..], &["--data-dir", "data"]] {
            for name in &names {
                for option in [&["-t", name][..], &["-t", "plain", "-f", name]] {
                    let (code, text) = run(&[option, data, &["--sandbox"]].concat());
                    let refusal = format!("error: cannot read {name}: no such file\n");
                    assert_eq!((code, text), (2, refusal), "{variable} {option:?} {data:?}");
                }
            }
        }
        let (code, text) = run(&["-t", "named.lua", "--data-dir", "data", "--sandbox"]);
        assert_eq!(code, 0, "{variable}: {text}");
        assert!(text.contains("RAN"), "{variable}: {text}");
    }
}

const SCANNED_PDF: &str = "%PDF-1.4
1 0 obj
<</Type/Catalog/Pages 2 0 R>>
endobj
2 0 obj
<</Type/Pages/Kids[3 0 R]/Count 1>>
endobj
3 0 obj
<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Resources<</XObject<</Im1 5 0 R>>>>/Contents 4 0 R>>
endobj
4 0 obj
<</Length 31>>
stream
q 612 0 0 792 0 0 cm /Im1 Do Q
endstream
endobj
5 0 obj
<</Type/XObject/Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Length 1>>
stream
.
endstream
endobj
trailer
<</Root 1 0 R>>
%%EOF
";

const PACK_REFUSAL: &str = "This build trusts no root key for signed packs.";

#[test]
fn the_sandbox_reads_no_installed_pack() {
    let work = Work::new("packs");
    fs::create_dir_all(work.0.join("empty")).unwrap();
    for folder in ["pandoc", "home/.local/share/pandoc"] {
        fs::create_dir_all(work.0.join(folder).join("packs")).unwrap();
        for name in ["own", "ocr"] {
            work.write(&format!("../{folder}/packs/{name}.wvpk"), "KESTREL");
        }
    }
    work.write("note.own", DOCUMENT);
    work.write("scan.pdf", SCANNED_PDF);
    let commands: [&[&str]; 11] = [
        &["check", "note.own", "--checks", "fonts"],
        &["check", "note.md", "-f", "own", "--checks", "fonts"],
        &["check", "scan.pdf", "--checks", "lint"],
        &["check", "scan.pdf", "--checks", "audit", "--to", "plain"],
        &["check", "scan.pdf", "--citations"],
        &["check", "note.md", "--citations", "--source", "k1=scan.pdf"],
        &["audit", "--to", "plain", "scan.pdf"],
        &["lint", "scan.pdf"],
        &["diff", "scan.pdf", "other.md"],
        &["diff", "--matrix", "scan.pdf", "other.md"],
        &["scan.pdf", "-t", "plain"],
    ];
    let folders = [
        ("XDG_DATA_HOME", work.0.clone(), work.0.join("empty")),
        (
            "WEAVON_PACK_PATH",
            work.0.join("pandoc/packs"),
            work.0.join("empty"),
        ),
        #[cfg(unix)]
        ("HOME", work.0.join("home"), work.0.join("empty")),
    ];
    for command in commands {
        for (name, packs, empty) in &folders {
            let (_, text) = work.run_with(command, &[(name, packs.clone())]);
            assert!(text.contains(PACK_REFUSAL), "{name} {command:?}: {text}");
            let sandbox = [command, &["--sandbox"]].concat();
            let result = work.run_with(&sandbox, &[(name, packs.clone())]);
            assert!(!result.1.contains(PACK_REFUSAL), "{name} {result:?}");
            let without = work.run_with(&sandbox, &[(name, empty.clone())]);
            assert_eq!(result, without, "{name} {command:?}");
        }
    }
}

#[test]
fn a_file_in_the_current_folder_stays_readable() {
    let work = Work::new("inside");
    let absolute = work.0.join("project/notes/source.md");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut paths = vec!["notes/source.md", absolute.to_str().unwrap()];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("notes/source.md", work.0.join("project/link.md")).unwrap();
        symlink(&absolute, work.0.join("project/notes/full.md")).unwrap();
        symlink("notes", work.0.join("project/folder")).unwrap();
        paths.extend(["link.md", "notes/full.md", "folder/../link.md"]);
    }
    for path in paths {
        for (command, code, text) in work.run_each_command(path) {
            assert_eq!(code, 0, "{command} {path}: {text}");
            let shows = command != "lint";
            assert_eq!(text.contains("KESTREL"), shows, "{command} {path}: {text}");
        }
    }
    let (code, text) = work.run(&["lint", "notes", "--sandbox"]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("is a directory"), "{text}");
}

#[test]
fn a_sandboxed_diff_uses_the_fixed_epoch_in_the_docx_package() {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("diff-time");
    for name in ["one.docx", "two.docx"] {
        let args = [
            "diff",
            "--matrix",
            "--sandbox",
            "note.md",
            "other.md",
            "-o",
            name,
        ];
        let (code, text) = work.run_with(&args, &[("SOURCE_DATE_EPOCH", "1700000000".into())]);
        assert_eq!(code, 0, "{text}");
        let bytes = fs::read(work.0.join("project").join(name)).unwrap();
        let mut zip = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
        for index in 0..zip.len() {
            assert_eq!(zip.entry_modified(index), Some(1_700_000_000));
        }
        let properties = zip.read("docProps/core.xml").unwrap().unwrap();
        assert!(
            String::from_utf8(properties)
                .unwrap()
                .contains("2023-11-14T22:13:20Z")
        );
    }
}

#[test]
fn the_sandbox_changes_no_output_of_a_diff() {
    let work = Work::new("same");
    for matrix in [&["--matrix"][..], &[]] {
        for format in ["markdown", "html", "json"] {
            let diff = ["diff", "note.md", "other.md", "-t", format];
            let args = [&diff, matrix].concat();
            let plain = work.run(&args);
            assert_eq!(plain.0, 0, "{}", plain.1);
            assert_eq!(work.run(&[&args[..], &["--sandbox"]].concat()), plain);
        }
    }
    for output in ["out.pdf", "out.docx"] {
        let args = ["diff", "--matrix", "note.md", "other.md", "-o", output];
        let (code, text) = work.run(&[&args[..], &["--sandbox"]].concat());
        assert_eq!(code, 0, "{text}");
        assert!(work.0.join("project").join(output).is_file());
    }
}

#[test]
fn the_sandbox_checks_the_keys_that_the_document_names() {
    let work = Work::new("keys");
    let references = "---\nreferences:\n- id: k1\n  type: book\n  title: A Book\n";
    let text = "---\n\nA text [@k1] and [@typo].\n";
    work.write("inline.md", &format!("{references}{text}"));
    work.write(
        "file.md",
        &format!("{references}bibliography: refs.bib\n{text}"),
    );
    let check = |name| work.run(&["check", name, "--citations", "--sandbox"]);
    let (code, text) = check("inline.md");
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("W009") && text.contains("typo"), "{text}");
    let (code, text) = work.run(&["lint", "inline.md", "--sandbox"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("W009"), "{text}");
    let (code, text) = check("file.md");
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("W_CITATION_BIBLIOGRAPHY"), "{text}");
}

#[test]
fn lint_in_the_sandbox_reads_only_its_inputs() {
    let work = Work::new("lint");
    work.write("links.md", "# Links\n\nSee [the list](missing.md).\n");
    let (code, text) = work.run(&["lint", "links.md"]);
    assert_eq!(code, 1, "{text}");
    let (code, text) = work.run(&["lint", "links.md", "--sandbox"]);
    assert_eq!(code, 0, "{text}");
    for option in ["--config", "--bibliography"] {
        let (code, text) = work.run(&["lint", "links.md", "--sandbox", option, "other.md"]);
        assert_eq!(code, 6, "{text}");
        assert!(text.contains(option), "{text}");
    }
}

#[cfg(unix)]
fn write_executable(path: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn native_sandbox_refuses_external_json_filters_and_keeps_compat_and_wasm() {
    let dir = std::env::temp_dir().join(format!(
        "weavon-sandbox-filter-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("in.md"), "hello\n").unwrap();
    let marker = dir.join("pwned.txt");
    let script = dir.join("evil.sh");
    write_executable(
        &script,
        &format!("#!/bin/sh\necho PWNED > '{}'\ncat\n", marker.display()),
    );

    let native = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--sandbox", "--filter", "./evil.sh", "in.md", "-t", "plain"])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!native.status.success(), "{native:?}");
    assert!(
        !marker.exists(),
        "external filter ran under native --sandbox"
    );

    let compat = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args([
            "--compat=pandoc",
            "--sandbox",
            "--filter",
            "./evil.sh",
            "in.md",
            "-t",
            "plain",
        ])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        compat.status.success(),
        "compat --sandbox should still run filters: {}",
        String::from_utf8_lossy(&compat.stderr)
    );
    assert!(marker.exists());

    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let fake_wasmtime_marker = dir.join("wasmtime-ran.txt");
    write_executable(
        &bin.join("wasmtime"),
        &format!(
            "#!/bin/sh\necho RAN > '{}'\ncat\n",
            fake_wasmtime_marker.display()
        ),
    );
    fs::write(dir.join("component.wasm"), b"\0asm\x0d\0\x01\0").unwrap();
    let path_env = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let wasm_sandbox = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args([
            "--sandbox",
            "--filter",
            "component.wasm",
            "in.md",
            "-t",
            "plain",
        ])
        .current_dir(&dir)
        .env("PATH", &path_env)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!wasm_sandbox.status.success(), "{wasm_sandbox:?}");
    assert!(
        !fake_wasmtime_marker.exists(),
        "native --sandbox must not spawn external wasmtime fallback"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn native_filter_scrubs_secrets_prefers_path_over_cwd_and_bounds_stderr() {
    let dir = std::env::temp_dir().join(format!(
        "weavon-filter-hardening-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let bin = dir.join("bin");
    let low_bin = dir.join("low_bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&low_bin).unwrap();
    fs::write(dir.join("in.md"), "hello\n").unwrap();

    let env_dump = dir.join("env.txt");
    write_executable(
        &dir.join("dump.sh"),
        &format!("#!/bin/sh\nenv > '{}'\ncat\n", env_dump.display()),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--filter", "./dump.sh", "in.md", "-t", "plain"])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .env("WEAVON_SECRET_TEST", "top-secret-value")
        .env("LC_SECRET", "lc-secret-value")
        .env("LC_ALL", "C")
        .env("LC_CTYPE", "C")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let dumped = fs::read_to_string(&env_dump).unwrap();
    assert!(
        !dumped.contains("WEAVON_SECRET_TEST") && !dumped.contains("top-secret-value"),
        "secret leaked into native filter environment:\n{dumped}"
    );
    assert!(
        !dumped.contains("LC_SECRET") && !dumped.contains("lc-secret-value"),
        "non-locale LC_* secret leaked into native filter environment:\n{dumped}"
    );
    assert!(dumped.contains("LC_ALL=C"), "{dumped}");
    assert!(dumped.contains("LC_CTYPE=C"), "{dumped}");
    assert!(dumped.contains("PANDOC_VERSION="), "{dumped}");
    assert!(dumped.contains("PANDOC_API_VERSION="), "{dumped}");

    write_executable(
        &dir.join("target-filter"),
        "#!/bin/sh\ncat >/dev/null\nprintf '{\"pandoc-api-version\":[1,24],\"meta\":{},\"blocks\":[{\"t\":\"Para\",\"c\":[{\"t\":\"Str\",\"c\":\"FROM_CWD\"}]}]}'\n",
    );
    fs::write(bin.join("target-filter"), "#!/bin/sh\necho nonexec\n").unwrap();
    write_executable(
        &low_bin.join("target-filter"),
        "#!/bin/sh\ncat >/dev/null\nprintf '{\"pandoc-api-version\":[1,24],\"meta\":{},\"blocks\":[{\"t\":\"Para\",\"c\":[{\"t\":\"Str\",\"c\":\"FROM_PATH\"}]}]}'\n",
    );
    let path_env = format!(
        "{}:{}:{}",
        bin.display(),
        low_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let bare = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--filter", "target-filter", "in.md", "-t", "plain"])
        .current_dir(&dir)
        .env("PATH", &path_env)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        bare.status.success(),
        "{}",
        String::from_utf8_lossy(&bare.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&bare.stdout).trim(), "FROM_PATH");

    let explicit = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--filter", "./target-filter", "in.md", "-t", "plain"])
        .current_dir(&dir)
        .env("PATH", &path_env)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        explicit.status.success(),
        "{}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&explicit.stdout).trim(), "FROM_CWD");

    write_executable(
        &dir.join("no-shebang"),
        "cat >/dev/null\nprintf '{\"pandoc-api-version\":[1,24],\"meta\":{},\"blocks\":[{\"t\":\"Para\",\"c\":[{\"t\":\"Str\",\"c\":\"SHELL_RAN\"}]}]}'\n",
    );
    let no_shebang = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--filter", "./no-shebang", "in.md", "-t", "plain"])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        !no_shebang.status.success(),
        "native mode must not silently fall back to /bin/sh on ENOEXEC"
    );

    write_executable(
        &dir.join("loud-stderr.sh"),
        "#!/bin/sh\ndd if=/dev/zero bs=60000 count=50 2>/dev/null | tr '\\0' 'E' >&2\ncat\n",
    );
    let loud_native = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--filter", "./loud-stderr.sh", "in.md", "-t", "plain"])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        loud_native.status.success(),
        "native filter writing 3 MB stderr should succeed: {}",
        String::from_utf8_lossy(&loud_native.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&loud_native.stdout).trim(), "hello");
    assert!(
        loud_native.stderr.len() <= (1 << 20),
        "native stderr exceeded 1 MiB: {}",
        loud_native.stderr.len()
    );
    assert!(
        String::from_utf8_lossy(&loud_native.stderr).contains("truncated after 1048576 bytes"),
        "native stderr missing truncation notice"
    );

    let loud_compat = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args([
            "--compat=pandoc",
            "--filter",
            "./loud-stderr.sh",
            "in.md",
            "-t",
            "plain",
        ])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        loud_compat.status.success(),
        "compat filter writing 3 MB stderr should succeed: {}",
        String::from_utf8_lossy(&loud_compat.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&loud_compat.stdout).trim(), "hello");
    assert_eq!(loud_compat.stderr.len(), 3_000_000);

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn native_template_partials_reject_traversal_and_symlinks_under_sandbox() {
    let dir = std::env::temp_dir().join(format!(
        "weavon-template-sec-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let tpl_dir = dir.join("tpl");
    fs::create_dir_all(&tpl_dir).unwrap();
    let secret = dir.join("secret.txt");
    fs::write(&secret, "TOP_SECRET_TEMPLATE_DATA\n").unwrap();
    fs::write(tpl_dir.join("in.md"), "hello\n").unwrap();
    fs::write(tpl_dir.join("part.html"), "SAFE_PART\n").unwrap();
    std::os::unix::fs::symlink(&secret, tpl_dir.join("evil-part.html")).unwrap();
    std::os::unix::fs::symlink(&secret, tpl_dir.join("evil-main.html")).unwrap();

    fs::write(tpl_dir.join("trav.html"), "[$../secret.txt()$]\n").unwrap();
    fs::write(
        tpl_dir.join("abs.html"),
        format!("[${}()$]\n", secret.display()),
    )
    .unwrap();
    fs::write(tpl_dir.join("sym.html"), "[$evil-part()$]\n").unwrap();
    fs::write(tpl_dir.join("ok.html"), "[$part()$:$body$]\n").unwrap();

    for tpl in ["trav.html", "abs.html", "sym.html", "evil-main.html"] {
        let out = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(["--sandbox", "--template", tpl, "in.md", "-t", "html"])
            .current_dir(&tpl_dir)
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!out.status.success(), "{tpl} should fail: {out:?}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stdout.contains("TOP_SECRET_TEMPLATE_DATA")
                && !stderr.contains("TOP_SECRET_TEMPLATE_DATA"),
            "{tpl} leaked secret: stdout={stdout} stderr={stderr}"
        );
    }

    let ok = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--sandbox", "--template", "ok.html", "in.md", "-t", "html"])
        .current_dir(&tpl_dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let stdout = String::from_utf8_lossy(&ok.stdout);
    assert!(stdout.contains("SAFE_PART"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_sandbox_blocks_svg_data_uri_style_breakout_and_js_email_breakout() {
    let dir = std::env::temp_dir().join(format!(
        "weavon-embed-xss-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    fs::write(
        dir.join("svg.md"),
        "![](DATA:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciPjxzY3JpcHQ+LyogZXhhbXBsZSAqLzwvc2NyaXB0Pjwvc3ZnPg==){.inline-svg}\n",
    )
    .unwrap();
    let svg_out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args([
            "-f",
            "markdown-raw_html",
            "--sandbox",
            "--embed-resources",
            "-s",
            "svg.md",
            "-t",
            "html",
        ])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        svg_out.status.success(),
        "{}",
        String::from_utf8_lossy(&svg_out.stderr)
    );
    let svg_html = String::from_utf8_lossy(&svg_out.stdout);
    assert!(!svg_html.contains("<script"), "{svg_html}");
    assert!(!svg_html.contains("<svg"), "{svg_html}");

    fs::write(dir.join("evil.css"), "</style><script>alert(1)</script>\n").unwrap();
    fs::write(
        dir.join("style.md"),
        "<style>\n@import \"DATA:text/css;base64,PC9zdHlsZT48c2NyaXB0PmFsZXJ0KDEpPC9zY3JpcHQ+\";\n@import \"evil.css\";\n</style>\n\nbody\n",
    )
    .unwrap();
    let style_sandbox_out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args([
            "--sandbox",
            "--embed-resources",
            "-s",
            "style.md",
            "-t",
            "html",
        ])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        style_sandbox_out.status.success(),
        "{}",
        String::from_utf8_lossy(&style_sandbox_out.stderr)
    );
    let style_sandbox_html = String::from_utf8_lossy(&style_sandbox_out.stdout);
    assert!(
        style_sandbox_html.contains("@import \"DATA:text/css"),
        "{style_sandbox_html}"
    );
    assert!(
        !style_sandbox_html.contains("<script"),
        "{style_sandbox_html}"
    );

    let style_local_out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["--embed-resources", "-s", "style.md", "-t", "html"])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        style_local_out.status.success(),
        "{}",
        String::from_utf8_lossy(&style_local_out.stderr)
    );
    let style_local_html = String::from_utf8_lossy(&style_local_out.stdout);
    assert!(
        style_local_html.contains("<\\2f style"),
        "{style_local_html}"
    );
    assert_eq!(
        style_local_html.matches("</style>").count(),
        2,
        "{style_local_html}"
    );

    fs::write(
        dir.join("email.md"),
        "[mail](mailto:user@example.org){class=\"x');/*break*/('\"}\n",
    )
    .unwrap();
    let email_out = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args([
            "-f",
            "markdown-raw_html",
            "--sandbox",
            "--email-obfuscation=javascript",
            "email.md",
            "-t",
            "html",
        ])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        email_out.status.success(),
        "{}",
        String::from_utf8_lossy(&email_out.stderr)
    );
    let email_html = String::from_utf8_lossy(&email_out.stdout);
    assert!(!email_html.contains("x');/*break*/('"), "{email_html}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn epub_sandbox_inline_svg_falls_back_to_passive_img_in_native_and_compat() {
    let dir = std::env::temp_dir().join(format!(
        "weavon-epub-svg-xss-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    fs::write(
        dir.join("a.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><style>&lt;img src=x onerror=alert(1)&gt;</style></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("b.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><desc><noembed><!-- </noembed><img src=x onerror=alert(1)> --></noembed></desc></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("root-onload.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" a=\"\" =x=\"v onload=pwn('root') z\"><g></g></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("child-onload.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><svg a=\"\" =x=\"v onload=pwn('child') z\"><g></g></svg></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("a-js.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><a a=\"\" =x=\"v href=javascript:pwn('a') z\"><rect width=\"10\" height=\"10\"/></a></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("focus.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><a tabindex=\"0\" a=\"\" =x=\"v autofocus onfocus=pwn('focus') z\"><rect width=\"10\" height=\"10\"/></a></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("style-onload.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><style a=\"\" =x=\"v onload=pwn('style') z\">rect{fill:red}</style></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("style-case.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><style></STYLE></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("clean.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><title>Clean</title><desc>Safe</desc><style>.c > rect { fill: red; }</style><!-- note --><g class=\"c\"><rect width=\"10\" height=\"10\"/></g></svg>",
    )
    .unwrap();
    fs::write(
        dir.join("doc.md"),
        concat!(
            "![](a.svg){.inline-svg}\n\n",
            "![](b.svg){.inline-svg}\n\n",
            "![](root-onload.svg){.inline-svg}\n\n",
            "![](child-onload.svg){.inline-svg}\n\n",
            "![](a-js.svg){.inline-svg}\n\n",
            "![](focus.svg){.inline-svg}\n\n",
            "![](style-onload.svg){.inline-svg}\n\n",
            "![](style-case.svg){.inline-svg}\n\n",
            "`<img src=x onerror=pwn('style-leak')>`\n\n",
            "![](clean.svg){.inline-svg}\n",
        ),
    )
    .unwrap();

    let epub = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["doc.md", "--metadata", "title=T", "-o", "doc.epub"])
        .current_dir(&dir)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        epub.status.success(),
        "failed to build epub: {}",
        String::from_utf8_lossy(&epub.stderr)
    );

    for args in [
        &["--embed-resources", "-t", "html", "doc.md"][..],
        &[
            "--compat=pandoc",
            "--embed-resources",
            "-t",
            "html",
            "doc.md",
        ][..],
        &["--sandbox", "--embed-resources", "-t", "html", "doc.epub"][..],
        &[
            "--compat=pandoc",
            "--sandbox",
            "--embed-resources",
            "-t",
            "html",
            "doc.epub",
        ][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(args)
            .current_dir(&dir)
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let html = String::from_utf8_lossy(&out.stdout);
        assert_eq!(html.matches("<svg").count(), 1, "{args:?}: {html}");
        assert!(!html.contains("onerror=alert(1)"), "{args:?}: {html}");
        assert!(!html.contains("onload=pwn("), "{args:?}: {html}");
        assert!(!html.contains("onfocus=pwn("), "{args:?}: {html}");
        assert!(!html.contains("javascript:pwn("), "{args:?}: {html}");
        assert!(!html.contains("<img src=x"), "{args:?}: {html}");
        assert!(
            html.contains("&lt;img src=x onerror=pwn(&#39;style-leak&#39;)&gt;")
                || html.contains("&lt;img src=x onerror=pwn('style-leak')&gt;"),
            "{args:?}: {html}"
        );
        assert_eq!(
            html.matches("src=\"data:image/svg+xml;base64,").count(),
            8,
            "{args:?}: {html}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
