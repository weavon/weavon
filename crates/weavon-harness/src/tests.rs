use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Session;
#[cfg(unix)]
use super::cases::{self, Outcome};
#[cfg(unix)]
use super::check_baseline;
#[cfg(unix)]
use super::oracle::{record, verify_oracle};
use super::run::{BaselineFile, load_baseline};
#[cfg(unix)]
use super::run::{RunOutcome, run, run_units, show};
use super::{Selection, parse_config, write_json};

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn parses_commands_and_options() {
    let config = parse_config(&args(&[
        "run",
        "--filter",
        "a",
        "--filter",
        "b",
        "--baseline",
        "spec/baseline.json",
        "--update-baseline",
        "--matrix",
        "m.json",
        "--jobs",
        "0",
        "--timeout",
        "5",
        "--weavon",
        "bin/weavon",
        "--root",
        "repo",
        "--report",
        "r.json",
        "--all",
    ]))
    .unwrap();
    assert_eq!(config.command, "run");
    assert_eq!(config.selection, Selection::Filters(args(&["a", "b"])));
    assert_eq!(
        config.baseline.as_deref(),
        Some(Path::new("spec/baseline.json"))
    );
    assert!(config.update_baseline && config.all);
    assert_eq!(config.matrix.as_deref(), Some(Path::new("m.json")));
    assert_eq!(config.report.as_deref(), Some(Path::new("r.json")));
    assert_eq!(config.jobs, 1);
    assert_eq!(config.timeout, Duration::from_secs(5));
    assert_eq!(config.weavon.as_deref(), Some(Path::new("bin/weavon")));
    assert_eq!(config.root, Path::new("repo"));

    let show = parse_config(&args(&["show", "s/f/c#read"])).unwrap();
    assert_eq!(show.selection, Selection::Exact("s/f/c#read".to_owned()));
}

#[test]
fn the_default_weavon_is_the_debug_build_with_the_executable_suffix() {
    let root = Path::new("repo");
    assert_eq!(
        super::default_weavon(root, None, ""),
        root.join("target").join("debug").join("weavon")
    );
    assert_eq!(
        super::default_weavon(root, None, ".exe"),
        root.join("target").join("debug").join("weavon.exe")
    );
    assert_eq!(
        super::default_weavon(root, Some(PathBuf::from("out")), ".exe"),
        Path::new("out").join("debug").join("weavon.exe")
    );
    assert_eq!(
        super::default_weavon(root, Some(PathBuf::from("")), ""),
        root.join("target").join("debug").join("weavon")
    );
    assert_eq!(
        super::default_weavon(root, Some(PathBuf::from("")), ".exe"),
        root.join("target").join("debug").join("weavon.exe")
    );
}

#[test]
fn rejects_bad_arguments() {
    assert!(parse_config(&[]).is_err());
    assert!(parse_config(&args(&["run", "--nosuch"])).is_err());
    assert!(parse_config(&args(&["run", "--jobs"])).is_err());
    assert!(parse_config(&args(&["run", "--jobs", "many"])).is_err());
    assert!(parse_config(&args(&["run", "--timeout", "x"])).is_err());
    assert!(parse_config(&args(&["show", "a", "b"])).is_err());
}

#[test]
fn the_selection_follows_the_filters_and_the_unit_identifier() {
    let whole = parse_config(&args(&["run"])).unwrap();
    assert!(whole.whole_suite());
    assert!(whole.selects("any/unit#read"));

    let filtered = parse_config(&args(&["run", "--filter", "md/", "--filter", "cli/"])).unwrap();
    assert!(!filtered.whole_suite());
    assert!(filtered.selects("md/a/b#read"));
    assert!(filtered.selects("cli/a/b#cmd"));
    assert!(!filtered.selects("json/a/b#read"));

    let single = parse_config(&args(&["show", "md/a/b#read"])).unwrap();
    assert!(!single.whole_suite());
    assert!(single.selects("md/a/b#read"));
    assert!(!single.selects("md/a/b#read2"));
}

#[test]
fn a_baseline_that_is_missing_or_not_valid_is_an_error() {
    let dir = std::env::temp_dir().join(format!("weavon-harness-main-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    assert!(load_baseline(&dir.join("none.json")).is_err());
    let path = dir.join("baseline.json");
    write_json(
        &path,
        &BaselineFile {
            passing: vec!["b".into(), "a".into()],
        },
    )
    .unwrap();
    let baseline = load_baseline(&path).unwrap();
    assert_eq!(baseline.into_iter().collect::<Vec<_>>(), ["a", "b"]);
    for bad in [
        "not json",
        "{}",
        r#"{"passing":"invalid"}"#,
        r#"{"passing":[12]}"#,
        r#"{"passing":[],"x":1}"#,
    ] {
        fs::write(&path, bad).unwrap();
        assert!(load_baseline(&path).is_err(), "{bad}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// A temporary repository root with case files, an inventory and programs.
struct Fixture {
    root: PathBuf,
}

#[cfg_attr(
    not(unix),
    allow(
        dead_code,
        reason = "most tests that use a program body run only on Unix"
    )
)]
impl Fixture {
    fn new(name: &str) -> Fixture {
        let root =
            std::env::temp_dir().join(format!("weavon-harness-flow-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let inventory = root.join("spec/inventory");
        fs::create_dir_all(&inventory).unwrap();
        fs::create_dir_all(root.join("conformance/cases/s")).unwrap();
        fs::write(
            inventory.join("oracle.json"),
            r#"{"version":"fake 1","sha256":""}"#,
        )
        .unwrap();
        fs::write(inventory.join("input-formats.json"), r#"["markdown"]"#).unwrap();
        fs::write(inventory.join("output-formats.json"), r#"["html"]"#).unwrap();
        fs::write(inventory.join("extensions.json"), r#"{"extensions":[]}"#).unwrap();
        fs::write(inventory.join("options.json"), "[]").unwrap();
        let fixture = Fixture { root };
        fixture.cases("from = \"markdown\"\nto = [\"html\"]\n[[case]]\nid = \"a\"\ninput = \"abc\\n\"\n[[case]]\nid = \"b\"\ninput = \"xyz\\n\"\n");
        fixture
    }

    fn cases(&self, text: &str) {
        fs::write(self.root.join("conformance/cases/s/f.toml"), text).unwrap();
    }

    #[cfg(unix)]
    fn program(&self, name: &str, body: &str) -> PathBuf {
        let path = self.root.join(name);
        let sh =
            super::exec::find_tool(&std::env::var_os("PATH").unwrap_or_default(), "sh").unwrap();
        let script = format!("#!{}\n{body}\n", sh.display());
        super::exec::stage_file(&path, script.as_bytes()).unwrap();
        path
    }

    #[cfg(windows)]
    fn program(&self, name: &str, body: &str) -> PathBuf {
        let path = self.root.join(format!("{name}.cmd"));
        fs::write(
            &path,
            format!("@echo off\r\n{}\r\n", body.replace('\n', "\r\n")),
        )
        .unwrap();
        path
    }

    /// A converter that prints its standard input. `--version` prints a version line.
    fn echo(&self, name: &str) -> PathBuf {
        #[cfg(unix)]
        let body = "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\ncat";
        #[cfg(windows)]
        let body = "if \"%~1\"==\"--version\" (echo fake 1& exit /b 0)\nfindstr \"^\"";
        self.program(name, body)
    }

    #[cfg(unix)]
    fn changed(&self, name: &str) -> PathBuf {
        self.program(name, "tr a A")
    }

    /// Declares `oracle` as the official oracle, as `record --register-oracle` does.
    fn declare(&self, oracle: &Path) {
        let output = std::process::Command::new(oracle)
            .arg("--version")
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let declared = super::oracle::DeclaredOracle {
            version: stdout.lines().next().unwrap_or("").to_owned(),
            sha256: weavon_core::shared::sha256_hex(&fs::read(oracle).unwrap()),
            data_files: BTreeMap::new(),
        };
        write_json(&self.root.join("spec/inventory/oracle.json"), &declared).unwrap();
    }

    /// Opens a session. For `record` and `verify-oracle` it first declares `oracle`.
    fn session(&self, command: &str, extra: &[&str], oracle: &Path, weavon: &Path) -> Session {
        if matches!(command, "record" | "verify-oracle") {
            self.declare(oracle);
        }
        self.open(command, extra, oracle, weavon)
    }

    fn open(&self, command: &str, extra: &[&str], oracle: &Path, weavon: &Path) -> Session {
        let mut list = vec![
            command.to_owned(),
            "--root".to_owned(),
            self.root.to_str().unwrap().to_owned(),
            "--oracle".to_owned(),
            oracle.to_str().unwrap().to_owned(),
            "--weavon".to_owned(),
            weavon.to_str().unwrap().to_owned(),
            "--timeout".to_owned(),
            "20".to_owned(),
            "--report".to_owned(),
            self.root.join("report.json").to_str().unwrap().to_owned(),
        ];
        list.extend(extra.iter().map(|s| (*s).to_owned()));
        Session::open(parse_config(&list).unwrap()).unwrap()
    }

    fn baseline(&self) -> PathBuf {
        self.root.join("spec/baseline.json")
    }

    fn report_statuses(&self) -> BTreeMap<String, String> {
        let text = fs::read_to_string(self.root.join("report.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| {
                (
                    u["id"].as_str().unwrap().to_owned(),
                    u["status"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
#[test]
fn stages_binary_fixtures_for_command_and_option_arguments() {
    let fixture = Fixture::new("binary-fixtures");
    fixture.cases(
        r#"
args = ["conformance/fixtures/input.bin"]
[[case]]
id = "binary"
cmd = ["--reference-doc=conformance/fixtures/docs/reference.docx"]
"#,
    );
    let fixtures = fixture.root.join("conformance/fixtures");
    fs::create_dir_all(fixtures.join("docs")).unwrap();
    fs::write(fixtures.join("docs/reference.docx"), [0x50, 0x4b, 0xff]).unwrap();
    fs::write(fixtures.join("input.bin"), [0, 0xfe]).unwrap();
    let program = fixture.program(
        "read-fixtures",
        "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\ncat \"${1#*=}\" \"$2\"",
    );

    assert!(record(fixture.session("record", &[], &program, &program)).unwrap());
    let session = fixture.session("run", &[], &program, &program);
    let results = run_units(&session, &session.weavon().unwrap());
    assert_eq!(results.len(), 1);
    assert!(results[0].outcome.passes());
    let RunOutcome::Compared { actual, .. } = &results[0].outcome else {
        panic!("expected a completed comparison");
    };
    assert_eq!(actual.exit, 0);
    assert_eq!(actual.stdout_bytes().unwrap(), [0x50, 0x4b, 0xff, 0, 0xfe]);
}

#[cfg(unix)]
#[test]
fn a_case_sets_environment_variables_for_the_oracle_and_for_weavon() {
    let fixture = Fixture::new("case-env");
    fixture.cases(
        r#"
[[case]]
id = "set"
cmd = ["x"]
env = { PANDOC_USER_DATA_DIR = "ud" }

[[case]]
id = "unset"
cmd = ["x"]
"#,
    );
    let program = fixture.program(
        "print-variable",
        "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\nprintf '[%s]' \"$PANDOC_USER_DATA_DIR\"",
    );
    assert!(record(fixture.session("record", &[], &program, &program)).unwrap());
    assert_eq!(stored_unit(&fixture, "set#cmd")["stdout"], "[ud]");
    assert_eq!(stored_unit(&fixture, "unset#cmd")["stdout"], "[]");
    let session = fixture.session("run", &[], &program, &program);
    let results = run_units(&session, &session.weavon().unwrap());
    assert!(results.iter().all(|result| result.outcome.passes()));
}

/// The harness refuses the argument before it starts the program, on each platform.
#[test]
fn rejects_fixture_arguments_that_escape_the_repository() {
    let fixture = Fixture::new("fixture-escape");
    let program = fixture.echo("echo");
    let session = fixture.session("run", &[], &program, &program);
    let mut unit = session.units[0].clone();
    for arg in [
        "--reference-doc=conformance/fixtures/../secret.docx",
        "../conformance/fixtures/input.bin",
        "/conformance/fixtures/input.bin",
        // Windows path forms: a parent folder, a drive, a UNC share, mixed separators.
        "..\\conformance\\fixtures\\input.bin",
        "--reference-doc=conformance\\fixtures\\..\\..\\secret.docx",
        "C:\\conformance\\fixtures\\input.bin",
        "C:/conformance/fixtures/input.bin",
        "c:conformance/fixtures/input.bin",
        "\\\\server\\share\\conformance\\fixtures\\input.bin",
        "//server/share/conformance/fixtures/input.bin",
        "conformance/fixtures\\..\\..\\secret.docx",
    ] {
        unit.args = args(&[arg]);
        let error = session
            .weavon()
            .unwrap()
            .run_unit(&unit, b"", &session.work_dir(0), &fixture.root)
            .unwrap_err();
        assert!(error.contains("is not a safe relative path"), "{error}");
    }
}

#[cfg(unix)]
#[test]
fn stages_the_epub_writer_baseline_stylesheet() {
    let fixture = Fixture::new("epub-stylesheet");
    let program = fixture.program(
        "read-stylesheet",
        "for arg do\n  case \"$arg\" in --css=*) exec cat \"${arg#*=}\";; esac\ndone\nexit 1",
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let session = Session::open(
        parse_config(&args(&[
            "run",
            "--root",
            root.to_str().unwrap(),
            "--filter",
            "writer-baseline/epub/headings-and-paragraphs#e2e:epub3",
            "--weavon",
            program.to_str().unwrap(),
        ]))
        .unwrap(),
    )
    .unwrap();
    let [unit] = session.units.as_slice() else {
        panic!("Expected one EPUB unit");
    };
    let stdin = session.stdin(unit).unwrap();
    assert!(session.current(unit, &stdin).is_some());
    let actual = session
        .weavon()
        .unwrap()
        .run_unit(unit, &stdin, &session.work_dir(0), &root)
        .unwrap();
    assert_eq!(actual.exit, 0);
    assert_eq!(
        actual.stdout_bytes().unwrap(),
        fs::read(root.join("conformance/fixtures/writer-baseline/style.css")).unwrap()
    );
}

#[cfg(unix)]
#[test]
fn record_then_run_passes_and_writes_the_baseline_and_the_matrix() {
    let fixture = Fixture::new("pass");
    let oracle = fixture.echo("oracle");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());

    let baseline = fixture.baseline();
    let matrix = fixture.root.join("spec/capabilities.json");
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
        "--matrix",
        matrix.to_str().unwrap(),
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());

    let ids: Vec<String> = load_baseline(&baseline).unwrap().into_iter().collect();
    assert_eq!(
        ids,
        [
            "s/f/a#e2e:html",
            "s/f/a#read",
            "s/f/a#write:html",
            "s/f/b#e2e:html",
            "s/f/b#read",
            "s/f/b#write:html"
        ]
    );
    let matrix: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&matrix).unwrap()).unwrap();
    assert_eq!(
        matrix["summary"]["units"],
        serde_json::json!({"passing": 6, "total": 6, "byte_identical": 6, "skipped": 0, "regressions": 0})
    );
    assert_eq!(matrix["output_formats"]["html"]["status"], "passing");
    assert!(verify_oracle(fixture.session("verify-oracle", &[], &oracle, &oracle)).unwrap());
}

#[cfg(unix)]
#[test]
fn a_different_output_fails_and_a_baseline_unit_that_fails_is_a_regression() {
    let fixture = Fixture::new("regress");
    let oracle = fixture.echo("oracle");
    let wrong = fixture.changed("wrong");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());

    let check = ["--baseline", baseline.to_str().unwrap()];
    assert!(!run(fixture.session("run", &check, &oracle, &wrong)).unwrap());
    let statuses = fixture.report_statuses();
    assert_eq!(statuses["s/f/a#read"], "fail");
    assert_eq!(statuses["s/f/a#write:html"], "fail");
    assert_eq!(statuses["s/f/b#read"], "pass");

    let reads = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--filter",
        "#read",
    ];
    assert!(!run(fixture.session("run", &reads, &oracle, &wrong)).unwrap());
    assert_eq!(
        fixture.report_statuses(),
        BTreeMap::from([
            ("s/f/a#read".to_owned(), "fail".to_owned()),
            ("s/f/b#read".to_owned(), "pass".to_owned()),
        ])
    );

    let filtered = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--filter",
        "s/f/b",
    ];
    assert!(run(fixture.session("run", &filtered, &oracle, &wrong)).unwrap());
    assert!(run(fixture.session("run", &extra, &oracle, &wrong)).is_err());
    let update_filtered = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
        "--filter",
        "s/f/b",
    ];
    assert!(run(fixture.session("run", &update_filtered, &oracle, &oracle)).is_err());
    assert_eq!(load_baseline(&baseline).unwrap().len(), 6);
}

#[cfg(unix)]
#[test]
fn an_opted_in_unit_compares_its_work_folder_changes() {
    use crate::files::FileState;

    let fixture = Fixture::new("file-changes");
    fixture.cases(
        r#"[[case]]
id = "changes"
cmd = []
capture_files = {}
[case.files]
"input/keep" = "keep"
"input/change" = "old"
"input/remove" = "remove"
[[case]]
id = "ordinary"
cmd = []
[case.files]
"input/keep" = "keep"
"input/change" = "old"
"input/remove" = "remove"
"#,
    );
    let writes =
        "mkdir -p \"$HOME/empty\"; printf new > input/change; rm input/remove; ln -s /absent link";
    let oracle = fixture.program(
        "oracle",
        &format!("if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\n{writes}"),
    );
    let wrong = fixture.program(
        "wrong",
        &format!("{writes}; printf different > input/change"),
    );
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let good = fixture.session("run", &["--files"], &oracle, &oracle);
    assert_eq!(good.units.len(), 1);
    let unit = &good.units[0];
    let saved = good
        .current(unit, b"")
        .unwrap()
        .file_changes
        .as_ref()
        .unwrap();
    assert_eq!(saved[".home/empty"], Some(FileState::Directory));
    assert_eq!(saved["input/remove"], None);
    assert!(matches!(
        saved["input/change"],
        Some(FileState::File { .. })
    ));
    assert!(matches!(saved["link"], Some(FileState::Link { .. })));
    assert!(!saved.contains_key("input/keep"));
    assert!(run(good).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/changes#cmd"], "pass");
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture.root.join("report.json")).unwrap())
            .unwrap();
    assert_eq!(report["units"][0]["oracle_writes_file"], true);
    assert!(run(fixture.session("run", &["--files"], &oracle, &wrong)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/changes#cmd"], "fail");
    let stopped = fixture.program("stopped", "kill -KILL $$");
    assert!(run(fixture.session("run", &["--files"], &oracle, &stopped)).unwrap());
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fixture.root.join("report.json")).unwrap())
            .unwrap();
    assert_eq!(report["units"][0]["status"], "no_result");
    assert!(report["units"][0]["verdict"].is_null());
    assert_eq!(report["units"][0]["oracle_writes_file"], true);
}

#[cfg(unix)]
#[test]
fn a_changed_or_removed_case_does_not_pass_against_old_results() {
    let fixture = Fixture::new("stale");
    let oracle = fixture.echo("oracle");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());

    fixture
        .cases("from = \"markdown\"\nto = [\"html\"]\n[[case]]\nid = \"a\"\ninput = \"new\\n\"\n");
    let check = ["--baseline", baseline.to_str().unwrap()];
    assert!(!run(fixture.session("run", &check, &oracle, &oracle)).unwrap());
    let statuses = fixture.report_statuses();
    assert_eq!(statuses["s/f/a#read"], "not_recorded");
    assert_eq!(statuses["s/f/a#e2e:html"], "not_recorded");
    assert!(!statuses.contains_key("s/f/b#read"));
    assert!(!verify_oracle(fixture.session("verify-oracle", &[], &oracle, &oracle)).unwrap());

    let filtered = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--filter",
        "s/f/b",
    ];
    assert!(!run(fixture.session("run", &filtered, &oracle, &oracle)).unwrap());

    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let stored = cases::load_expected(&fixture.root.join("conformance/expected"), "s/f").unwrap();
    let keys: Vec<&str> = stored.units.keys().map(String::as_str).collect();
    assert_eq!(keys, ["a#e2e:html", "a#read", "a#write:html"]);
    assert!(!run(fixture.session("run", &check, &oracle, &oracle)).unwrap());
    let statuses = fixture.report_statuses();
    assert_eq!(statuses["s/f/a#read"], "pass");
}

#[cfg(unix)]
#[test]
fn a_changed_input_of_a_failing_unit_fails_the_baseline_run() {
    let fixture = Fixture::new("stale-failing");
    let oracle = fixture.echo("oracle");
    let changed = fixture.changed("changed");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let update = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &update, &oracle, &changed)).unwrap());
    assert!(!load_baseline(&baseline).unwrap().contains("s/f/a#read"));

    fixture.cases("from = \"markdown\"\nto = [\"html\"]\n[[case]]\nid = \"a\"\ninput = \"new\\n\"\n[[case]]\nid = \"b\"\ninput = \"xyz\\n\"\n");
    let check = ["--baseline", baseline.to_str().unwrap()];
    assert!(!run(fixture.session("run", &check, &oracle, &changed)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/a#read"], "not_recorded");

    let mut config = parse_config(&args(&[
        "run",
        "--root",
        fixture.root.to_str().unwrap(),
        "--weavon",
        changed.to_str().unwrap(),
    ]))
    .unwrap();
    config.oracle = Some(oracle.clone());
    let check = super::run::check_config(config).unwrap();
    assert!(!check.passes(), "{check:?}");
}

#[cfg(unix)]
#[test]
fn a_unit_without_a_result_fails_the_baseline_run_and_writes_no_matrix() {
    let fixture = Fixture::new("crash-matrix");
    let oracle = fixture.echo("oracle");
    let crash = fixture.program(
        "crash",
        "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\nkill -9 $$",
    );
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    write_json(
        &baseline,
        &BaselineFile {
            passing: Vec::new(),
        },
    )
    .unwrap();
    let matrix = fixture.root.join("spec/capabilities.json");
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--matrix",
        matrix.to_str().unwrap(),
    ];
    assert!(!run(fixture.session("run", &extra, &oracle, &crash)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/a#read"], "no_result");
    assert!(!matrix.exists());
}

#[cfg(unix)]
#[test]
fn a_stored_unit_with_another_fingerprint_is_a_stale_record() {
    let fixture = Fixture::new("stale-key");
    let oracle = fixture.echo("oracle");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert_eq!(
        super::records::stale_units(&fixture.root).unwrap(),
        Vec::<String>::new()
    );
    let path = fixture.root.join("conformance/expected/s/f.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    value["units"]["a#read"]["key"] = "0000000000003130".into();
    value["units"]["a#read"]["stdout"] = "STALE PANDOC 3.13 OUTPUT".into();
    value["units"]["z#read"] = value["units"]["b#read"].clone();
    fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    assert_eq!(
        super::records::stale_units(&fixture.root).unwrap(),
        [
            "s/f/a#read (the stored fingerprint is not the fingerprint of the case)",
            "s/f/a#write:html (the stored fingerprint is not the fingerprint of the case)",
            "s/f/z#read (no case has this unit)",
        ]
    );
}

#[cfg(unix)]
#[test]
fn the_matrix_needs_the_baseline_check() {
    let fixture = Fixture::new("matrix-baseline");
    let oracle = fixture.echo("oracle");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let matrix = fixture.root.join("spec/capabilities.json");
    let extra = ["--matrix", matrix.to_str().unwrap()];
    let error = run(fixture.session("run", &extra, &oracle, &oracle)).unwrap_err();
    assert!(error.contains("--baseline"), "{error}");
    assert!(!matrix.exists());
}

/// `conversion` is the shell code of a converter that gives no result. Its `--version` works.
#[cfg(unix)]
fn assert_no_result_is_never_recorded_and_never_passes(
    name: &str,
    conversion: &str,
    record_limit: &str,
    run_limit: &str,
) {
    let fixture = Fixture::new(name);
    let oracle = fixture.echo("oracle");
    let broken = fixture.program(
        "broken",
        &format!("if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\n{conversion}"),
    );
    let one_unit = ["--filter", "s/f/a#read", "--timeout"];

    let mut extra = one_unit.to_vec();
    extra.push(record_limit);
    assert!(!record(fixture.session("record", &extra, &broken, &broken)).unwrap());
    let stored = cases::load_expected(&fixture.root.join("conformance/expected"), "s/f").unwrap();
    assert!(stored.units.is_empty());

    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());
    let mut check = vec!["--baseline", baseline.to_str().unwrap()];
    check.extend(one_unit);
    check.push(run_limit);
    assert!(!run(fixture.session("run", &check, &oracle, &broken)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/a#read"], "no_result");
}

#[cfg(unix)]
#[test]
fn a_unit_with_no_result_can_pass_on_the_retry() {
    let fixture = Fixture::new("retry");
    let oracle = fixture.echo("oracle");
    let weavon = fixture.program(
        "weavon",
        "if [ ! -f \"$0.ran\" ]; then touch \"$0.ran\"; kill -KILL $$; fi\ncat",
    );
    let filter = ["--filter", "s/f/a#read"];
    assert!(record(fixture.session("record", &filter, &oracle, &weavon)).unwrap());
    assert!(run(fixture.session("run", &filter, &oracle, &weavon)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/a#read"], "pass");
}

#[cfg(unix)]
#[test]
fn a_program_that_a_signal_stops_is_never_recorded_and_never_passes() {
    assert_no_result_is_never_recorded_and_never_passes("signal", "kill -9 $$", "20", "20");
}

#[cfg(unix)]
#[test]
fn a_program_that_never_ends_is_never_recorded_and_never_passes() {
    // A stopped process never ends, so each limit is reached on any machine. The limit of
    // `record` also applies to its `--version` call, which took at most 0.15 s in 200 runs
    // at a load average of 24. `run` makes no `--version` call.
    assert_no_result_is_never_recorded_and_never_passes("timeout", "kill -STOP $$", "10", "1");
}

#[cfg(unix)]
#[test]
fn the_scratch_directory_is_removed_also_after_an_error() {
    let fixture = Fixture::new("scratch");
    let oracle = fixture.echo("oracle");
    let session = fixture.session("record", &[], &oracle, &oracle);
    let scratch = session.scratch.clone();
    assert!(record(session).unwrap());
    assert!(!scratch.exists());

    // The units run, and then the matrix option fails because of the filter.
    let matrix = fixture.root.join("m.json");
    let extra = ["--filter", "s/f/a", "--matrix", matrix.to_str().unwrap()];
    let session = fixture.session("run", &extra, &oracle, &oracle);
    let scratch = session.scratch.clone();
    assert!(run(session).is_err());
    assert!(!scratch.exists());
}

#[cfg(unix)]
#[test]
fn at_most_two_oracle_processes_run_at_the_same_time() {
    let fixture = Fixture::new("oracle-jobs");
    let running = fixture.root.join("running");
    fs::create_dir_all(&running).unwrap();
    let running = running.to_str().unwrap();
    let oracle = fixture.program(
        "oracle",
        &format!(
            "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\n\
                 touch '{running}/'$$\nls '{running}' | grep -vc '^\\._' >> '{running}.log'\n\
                 sleep 0.3\nrm '{running}/'$$\ncat"
        ),
    );
    // The read phase has four units, so eight jobs without the limit run four oracles together.
    for command in ["record", "verify-oracle"] {
        let session = fixture.session(command, &["--jobs", "8"], &oracle, &oracle);
        let ok = if command == "record" {
            record(session)
        } else {
            verify_oracle(session)
        };
        assert!(ok.unwrap(), "{command}");
    }
    let log = fs::read_to_string(format!("{running}.log")).unwrap();
    let counts: Vec<usize> = log.lines().map(|l| l.trim().parse().unwrap()).collect();
    assert_eq!(counts.len(), 12, "{log}");
    assert!(counts.iter().all(|&n| (1..=2).contains(&n)), "{log}");
    assert!(
        counts.contains(&2),
        "the oracle never ran two times at once: {log}"
    );
}

#[cfg(unix)]
#[test]
fn verify_oracle_runs_the_oracle_only_for_results_that_it_did_not_confirm() {
    let fixture = Fixture::new("verify-cache");
    let calls = fixture.root.join("calls.log");
    let calls_text = calls.to_str().unwrap().to_owned();
    let oracle = fixture.program(
            "oracle",
            &format!(
                "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\necho x >> '{calls_text}'\ncat"
            ),
        );
    let count = || {
        fs::read_to_string(&calls)
            .map(|text| text.lines().count())
            .unwrap_or(0)
    };
    let verify = |extra: &[&str]| {
        verify_oracle(fixture.session("verify-oracle", extra, &oracle, &oracle)).unwrap()
    };
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert_eq!(count(), 6);

    // A record with no change starts no conversion and does not write the expected file:
    // a write would make the compact text of the file pretty again.
    let expected_file = fixture.root.join("conformance/expected/s/f.json");
    let value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&expected_file).unwrap()).unwrap();
    let compact = value.to_string();
    fs::write(&expected_file, &compact).unwrap();
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert_eq!(count(), 6);
    assert_eq!(fs::read_to_string(&expected_file).unwrap(), compact);

    assert!(verify(&[]));
    assert_eq!(count(), 12);
    assert!(verify(&[]));
    assert_eq!(
        count(),
        12,
        "a confirmed result that did not change runs again"
    );
    assert!(verify(&["--all"]));
    assert_eq!(count(), 18);

    // A stored result that changed after the check runs again, and the check finds it. The
    // write unit of the case runs again too, because its input is the changed tree.
    let expected_dir = fixture.root.join("conformance/expected");
    let mut stored = cases::load_expected(&expected_dir, "s/f").unwrap();
    let read = stored.units.get_mut("a#read").unwrap();
    let mut edited = Outcome::new(read.exit, b"edited\n".to_vec(), Vec::new());
    edited.key = read.key.clone();
    *read = edited;
    cases::save_expected(&expected_dir, "s/f", &stored).unwrap();
    assert!(!verify(&[]));
    assert_eq!(count(), 20);
    assert!(!verify(&[]));
    assert_eq!(
        count(),
        22,
        "a result that the oracle did not confirm runs again"
    );

    fs::write(
        fixture.root.join("target/harness/verified-oracle.json"),
        "{",
    )
    .unwrap();
    assert!(!verify(&[]));
    assert_eq!(count(), 28);
}

#[cfg(unix)]
#[test]
fn a_skipped_unit_fails_the_gate_and_names_its_cause() {
    let fixture = Fixture::new("skip");
    // The reader fails for input with `x`, so case `b` has no document tree
    // and its write unit cannot run.
    let oracle = fixture.program(
            "oracle",
            "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\nif [ \"$2\" = markdown ] && grep -q x; then echo bad >&2; exit 64; fi\ncat",
        );
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let stored = cases::load_expected(&fixture.root.join("conformance/expected"), "s/f").unwrap();
    assert!(!stored.units.contains_key("b#write:html"));
    assert_eq!(stored.units["b#read"].exit, 64);

    let baseline = fixture.baseline();
    let mut extra = vec![
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).is_err());
    assert!(!baseline.exists());
    let statuses = fixture.report_statuses();
    assert_eq!(statuses["s/f/b#write:html"], "skipped");
    assert_eq!(statuses["s/f/b#read"], "pass");

    write_json(
        &baseline,
        &BaselineFile {
            passing: Vec::new(),
        },
    )
    .unwrap();
    extra.pop();
    assert!(!run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());
    let check = check_baseline(&fixture.root, &oracle, Duration::from_secs(20)).unwrap();
    assert!(check.regressions.is_empty());
    assert_eq!(
        check.skipped,
        [
            "s/f/b#write:html (skipped: the oracle exits with code 64 for the read unit s/f/b#read, so it has no document tree)"
        ]
    );

    // `reader_error` states that the reader rejects the input: the case has
    // no write unit, so no unit is skipped.
    fixture.cases("from = \"markdown\"\nto = [\"html\"]\n[[case]]\nid = \"a\"\ninput = \"abc\\n\"\n[[case]]\nid = \"b\"\ninput = \"xyz\\n\"\nreader_error = true\n");
    extra.push("--update-baseline");
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());
    extra.pop();
    let statuses = fixture.report_statuses();
    assert!(!statuses.contains_key("s/f/b#write:html"));
    assert_eq!(statuses["s/f/b#e2e:html"], "pass");

    // A wrong `reader_error` fails, because it would remove write units.
    fixture.cases("from = \"markdown\"\nto = [\"html\"]\nreader_error = true\n[[case]]\nid = \"a\"\ninput = \"abc\\n\"\n[[case]]\nid = \"b\"\ninput = \"xyz\\n\"\n");
    assert!(!run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/a#read"], "no_result");
    let check = check_baseline(&fixture.root, &oracle, Duration::from_secs(20)).unwrap();
    assert_eq!(
        check.regressions,
        [
            "s/f/a#read (no result: the case has reader_error, but the oracle reads the input. Remove reader_error from the case)",
            "s/f/a#write:html (the suite has no such unit)"
        ]
    );
}

#[cfg(unix)]
#[test]
fn show_runs_one_unit_and_reports_whether_it_passes() {
    let fixture = Fixture::new("show");
    let oracle = fixture.echo("oracle");
    let wrong = fixture.changed("wrong");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert!(show(fixture.session("show", &["s/f/a#read"], &oracle, &oracle)).unwrap());
    assert!(!show(fixture.session("show", &["s/f/a#read"], &oracle, &wrong)).unwrap());
    let config = parse_config(&args(&[
        "show",
        "--root",
        fixture.root.to_str().unwrap(),
        "s/f/none#read",
    ]))
    .unwrap();
    assert!(Session::open(config).is_err());
}

#[cfg(unix)]
#[test]
fn check_baseline_lists_each_baseline_unit_that_does_not_pass() {
    let fixture = Fixture::new("api");
    let oracle = fixture.echo("oracle");
    let wrong = fixture.changed("wrong");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());
    let limit = Duration::from_secs(20);

    let good = check_baseline(&fixture.root, &oracle, limit).unwrap();
    assert_eq!((good.units, good.passing), (6, 6));
    assert!(good.regressions.is_empty());

    let bad = check_baseline(&fixture.root, &wrong, limit).unwrap();
    assert_eq!((bad.units, bad.passing), (6, 3));
    assert_eq!(bad.regressions.len(), 3);
    assert!(
        bad.regressions[0].starts_with("s/f/a#e2e:html (output"),
        "{:?}",
        bad.regressions
    );

    let local = fixture.root.join("target/harness/local-baseline.json");
    write_json(
        &local,
        &BaselineFile {
            passing: vec!["s/f/gone#read".into()],
        },
    )
    .unwrap();
    let missing = check_baseline(&fixture.root, &oracle, limit).unwrap();
    assert_eq!(
        missing.regressions,
        ["s/f/gone#read (the suite has no such unit)"]
    );

    fs::remove_file(&baseline).unwrap();
    assert!(check_baseline(&fixture.root, &oracle, limit).is_err());
}

#[cfg(unix)]
#[test]
fn filtered_record_with_new_oracle_version_does_not_relabel_unrecorded_files() {
    let fixture = Fixture::new("oracle-version");
    // Add a second suite file so we can run a filtered update on only one file.
    let second_case = fixture.root.join("conformance/cases/s/g.toml");
    fs::write(
        &second_case,
        "from = \"markdown\"\nto = [\"html\"]\n\n[[case]]\nid = \"b\"\ninput = \"second\"\n",
    )
    .unwrap();

    let make_oracle = |name: &str, version: &str, tag: &str| {
        fixture.program(
            name,
            &format!(
                "if [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' '{version}'\n  exit 0\nfi\nprintf '%s:' '{tag}'\ncat"
            ),
        )
    };

    let oracle_v1 = make_oracle("oracle-v1", "pandoc 3.13", "v1");
    let oracle_v2 = make_oracle("oracle-v2", "pandoc 3.14", "v2");

    // 1. Record the whole suite with version A (`oracle_v1`).
    assert!(record(fixture.session("record", &[], &oracle_v1, &oracle_v1)).unwrap());
    let f_json_v1 = fs::read_to_string(fixture.root.join("conformance/expected/s/f.json")).unwrap();
    let g_json_v1 = fs::read_to_string(fixture.root.join("conformance/expected/s/g.json")).unwrap();
    assert!(f_json_v1.contains("\"oracle\": \"pandoc 3.13\""));
    assert!(g_json_v1.contains("\"oracle\": \"pandoc 3.13\""));

    // 2. Filtered record of only `s/g` with version B (pandoc <!-- fact:pandoc_version_num -->3.14<!-- /fact -->).
    // `s/g` must re-record (because oracle version changed even though input fingerprints
    // did not) and be relabeled `pandoc <!-- fact:pandoc_version_num -->3.14<!-- /fact -->`, while untouched `s/f` MUST keep `pandoc 3.13`.
    assert!(
        record(fixture.session("record", &["--filter", "s/g"], &oracle_v2, &oracle_v2)).unwrap()
    );
    let f_json_after =
        fs::read_to_string(fixture.root.join("conformance/expected/s/f.json")).unwrap();
    let g_json_after =
        fs::read_to_string(fixture.root.join("conformance/expected/s/g.json")).unwrap();
    assert!(
        f_json_after.contains("\"oracle\": \"pandoc 3.13\""),
        "untouched file was relabeled: {f_json_after}"
    );
    assert!(
        g_json_after.contains("\"oracle\": \"pandoc 3.14\"") && g_json_after.contains("v2:"),
        "recorded file did not re-record with new oracle: {g_json_after}"
    );

    // 3. Partial single-unit filter on `s/f/a#read` with version B must NOT relabel `s/f`
    // while `s/f/a#e2e:html` still holds a version A outcome.
    assert!(
        record(fixture.session(
            "record",
            &["--filter", "s/f/a#read"],
            &oracle_v2,
            &oracle_v2
        ))
        .unwrap()
    );
    let f_json_partial =
        fs::read_to_string(fixture.root.join("conformance/expected/s/f.json")).unwrap();
    assert!(
        f_json_partial.contains("\"oracle\": \"pandoc 3.13\""),
        "partially recorded file must not claim pandoc 3.14: {f_json_partial}"
    );
}

#[cfg(unix)]
#[test]
fn run_fails_when_a_stored_result_names_another_oracle_version() {
    let fixture = Fixture::new("stale-oracle");
    let oracle = fixture.echo("oracle");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let update = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &update, &oracle, &oracle)).unwrap());

    // Plant a stored result file with the label of an old oracle version.
    let expected_dir = fixture.root.join("conformance/expected");
    let mut stored = cases::load_expected(&expected_dir, "s/f").unwrap();
    stored.oracle = "pandoc 3.13".to_owned();
    cases::save_expected(&expected_dir, "s/f", &stored).unwrap();

    let check = ["--baseline", baseline.to_str().unwrap()];
    let error = run(fixture.session("run", &check, &oracle, &oracle)).expect_err("run must fail");
    assert!(
        error.contains("conformance/expected/s/f.json (pandoc 3.13)")
            && error.contains("other than the declared fake 1"),
        "{error}"
    );
    assert!(show(fixture.session("show", &["s/f/a#read"], &oracle, &oracle)).is_err());
    let error = check_baseline(&fixture.root, &oracle, Duration::from_secs(20))
        .expect_err("the conformance test must fail");
    assert!(error.contains("pandoc 3.13"), "{error}");

    // A record with the declared oracle makes the file current again.
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert!(run(fixture.session("run", &check, &oracle, &oracle)).unwrap());
}

#[cfg(unix)]
#[test]
fn record_runs_only_the_declared_oracle_binary() {
    let fixture = Fixture::new("declared-oracle");
    let oracle = fixture.echo("oracle");
    fixture.declare(&oracle);
    let declared = fs::read_to_string(fixture.root.join("spec/inventory/oracle.json")).unwrap();

    // Same version line, different binary.
    let other = fixture.program(
        "other",
        "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\ncat\n# a different build",
    );
    // A different version line.
    let newer = fixture.program(
        "newer",
        "if [ \"$1\" = --version ]; then echo 'fake 2'; exit 0; fi\ncat",
    );
    for program in [&other, &newer] {
        for command in ["record", "verify-oracle"] {
            let session = fixture.open(command, &[], program, program);
            let outcome = if command == "record" {
                record(session)
            } else {
                verify_oracle(session)
            };
            let error = outcome.expect_err("an undeclared oracle must be refused");
            assert!(
                error.contains("spec/inventory/oracle.json declares fake 1")
                    && error.contains("--register-oracle"),
                "{error}"
            );
        }
    }
    assert_eq!(
        fs::read_to_string(fixture.root.join("spec/inventory/oracle.json")).unwrap(),
        declared
    );
    assert!(!fixture.root.join("conformance/expected/s/f.json").exists());

    // Registering on purpose makes the binary the declared oracle.
    assert!(record(fixture.open("record", &["--register-oracle"], &newer, &newer)).unwrap());
    let now = super::oracle::DeclaredOracle::load(&fixture.root).unwrap();
    assert_eq!(now.version, "fake 2");
    assert_eq!(
        now.sha256,
        weavon_core::shared::sha256_hex(&fs::read(&newer).unwrap())
    );
    let stored = cases::load_expected(&fixture.root.join("conformance/expected"), "s/f").unwrap();
    assert_eq!(stored.oracle, "fake 2");
    assert!(parse_config(&args(&["run", "--register-oracle"])).is_err());
}

#[cfg(unix)]
#[test]
fn record_refuses_weavon_as_the_oracle() {
    let fixture = Fixture::new("weavon-oracle");
    // Weavon under the name `pandoc` prints the Pandoc version line first.
    let weavon = fixture.program(
        "pandoc",
        "if [ \"$1\" = --version ]; then printf 'pandoc 3.14\\nWeavon 0.3.0 (compatible with Pandoc 3.14)\\n'; exit 0; fi\ncat",
    );
    for extra in [&[][..], &["--register-oracle"][..]] {
        let error = record(fixture.open("record", extra, &weavon, &weavon))
            .expect_err("Weavon must be refused as the oracle");
        assert!(error.contains("is Weavon, not Pandoc"), "{error}");
    }
    let declared = super::oracle::DeclaredOracle::load(&fixture.root).unwrap();
    assert_eq!(declared.version, "fake 1");

    // A path with the name in another line of Pandoc is not Weavon.
    let pandoc = fixture.program(
        "oracle",
        "if [ \"$1\" = --version ]; then printf 'fake 1\\nUser data directory: /work/Weavon/data\\n'; exit 0; fi\ncat",
    );
    assert!(record(fixture.session("record", &[], &pandoc, &pandoc)).unwrap());
}

#[cfg(unix)]
#[test]
fn a_regression_leaves_the_matrix_and_the_baseline_unchanged() {
    let fixture = Fixture::new("matrix-regression");
    let oracle = fixture.echo("oracle");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let matrix = fixture.root.join("spec/capabilities.json");
    let mut extra = vec![
        "--baseline",
        baseline.to_str().unwrap(),
        "--matrix",
        matrix.to_str().unwrap(),
    ];
    let mut update = extra.clone();
    update.push("--update-baseline");
    assert!(run(fixture.session("run", &update, &oracle, &oracle)).unwrap());
    let matrix_before = fs::read_to_string(&matrix).unwrap();
    let baseline_before = fs::read_to_string(&baseline).unwrap();

    let changed = fixture.changed("changed");
    assert!(!run(fixture.session("run", &extra, &oracle, &changed)).unwrap());
    assert_eq!(fs::read_to_string(&matrix).unwrap(), matrix_before);
    extra.push("--update-baseline");
    assert!(run(fixture.session("run", &extra, &oracle, &changed)).is_err());
    assert_eq!(fs::read_to_string(&matrix).unwrap(), matrix_before);
    assert_eq!(fs::read_to_string(&baseline).unwrap(), baseline_before);
}

#[test]
fn the_declared_oracle_is_the_pandoc_version_that_weavon_emulates() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let declared = super::oracle::DeclaredOracle::load(&root).unwrap();
    assert_eq!(
        declared.version,
        format!("pandoc {}", weavon_core::PANDOC_VERSION)
    );
    assert_eq!(declared.sha256.len(), 64);
}

#[test]
fn a_unix_only_unit_on_windows_is_neither_a_regression_nor_skipped() {
    use super::run::{RunOutcome, UnitResult, baseline_check, unix_only_on};
    let fixture = Fixture::new("unix-only");
    fixture.cases(
        "from = \"markdown\"\nto = [\"html\"]\n[[case]]\nid = \"devnull\"\ncmd = [\"-o\", \"/dev/null\"]\n[[case]]\nid = \"colon\"\ncmd = [\"--resource-path=.:sub\"]\n[[case]]\nid = \"semicolon\"\ncmd = [\"--resource-path=.;sub\"]\n[[case]]\nid = \"plain\"\ninput = \"abc\\n\"\n",
    );
    let program = fixture.echo("echo");
    let session = fixture.open("run", &[], &program, &program);
    let unit = |id: &str| session.units.iter().find(|u| u.id == id).unwrap();
    let devnull = unit("s/f/devnull#cmd");
    let plain = unit("s/f/plain#read");
    assert!(unix_only_on(false, devnull).is_none());
    assert!(unix_only_on(true, plain).is_none());
    let reason = unix_only_on(true, devnull).unwrap();
    for (id, unix_only) in [("colon", true), ("semicolon", false)] {
        let unit = unit(&format!("s/f/{id}#cmd"));
        assert!(unix_only_on(false, unit).is_none(), "{id}");
        assert_eq!(unix_only_on(true, unit).is_some(), unix_only, "{id}");
    }

    let results = [
        UnitResult {
            unit: devnull,
            outcome: RunOutcome::UnixOnly(reason),
        },
        UnitResult {
            unit: plain,
            outcome: RunOutcome::Skipped("no standard input".to_owned()),
        },
    ];
    let baseline = [devnull.id.clone(), plain.id.clone()].into_iter().collect();
    let config = parse_config(&args(&["run"])).unwrap();
    let check = baseline_check(&config, &baseline, &results);
    assert_eq!(
        check.regressions,
        ["s/f/plain#read (skipped: no standard input)"]
    );
    assert_eq!(
        check.skipped,
        ["s/f/plain#read (skipped: no standard input)"]
    );
}

#[cfg(unix)]
fn oracle_data_fixture(name: &str) -> (Fixture, PathBuf, PathBuf) {
    let fixture = Fixture::new(name);
    fixture.cases("[[case]]\nid = \"d\"\ncmd = [\"x\"]\noracle_data = [\"ref.txt\"]\n");
    let oracle = fixture.program(
        "oracle",
        "case \"$1\" in --version) echo 'fake 1'; exit 0;; --print-default-data-file) [ \"$2\" = ref.txt ] && { printf DATA; exit 0; }; exit 97;; esac\nprintf DATA",
    );
    let weavon = fixture.program(
        "weavon",
        "for a in \"$@\"; do case \"$a\" in --data-dir=*) cat \"${a#--data-dir=}/ref.txt\"; exit 0;; esac; done\nprintf OWN",
    );
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    (fixture, oracle, weavon)
}

#[cfg(unix)]
#[test]
fn a_unit_that_needs_oracle_data_compares_with_the_data_files_of_the_oracle() {
    let (fixture, oracle, weavon) = oracle_data_fixture("oracle-data");
    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &weavon)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/d#cmd"], "pass");
    assert_eq!(load_baseline(&baseline).unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn another_build_of_the_declared_version_gives_the_data_files_when_their_hashes_match() {
    let (fixture, _oracle, weavon) = oracle_data_fixture("oracle-data-build");
    let declared = fs::read_to_string(fixture.root.join("spec/inventory/oracle.json")).unwrap();
    assert!(
        declared.contains(&weavon_core::shared::sha256_hex(b"DATA")),
        "{declared}"
    );
    let build = |name: &str, data: &str| {
        fixture.program(
            name,
            &format!("# {name}\ncase \"$1\" in --version) echo 'fake 1'; exit 0;; --print-default-data-file) printf {data}; exit 0;; esac\nprintf DATA"),
        )
    };
    let other = build("other-build", "DATA");
    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &other, &weavon)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/d#cmd"], "pass");

    let changed = build("changed-data", "OTHER");
    let error = run(fixture.session("run", &[], &changed, &weavon)).unwrap_err();
    assert!(error.contains("ref.txt"), "{error}");
}

#[cfg(unix)]
#[test]
fn a_unit_sees_only_the_data_files_that_it_names() {
    let fixture = Fixture::new("oracle-data-own");
    fixture.cases("[[case]]\nid = \"d\"\ncmd = [\"x\"]\noracle_data = [\"ref.txt\"]\n[[case]]\nid = \"e\"\ncmd = [\"y\"]\noracle_data = [\"other.txt\"]\n");
    let oracle = fixture.program(
        "oracle",
        "case \"$1\" in --version) echo 'fake 1'; exit 0;; --print-default-data-file) printf \"$2\"; exit 0;; esac\nprintf DATA",
    );
    let weavon = fixture.program(
        "weavon",
        "for a in \"$@\"; do case \"$a\" in --data-dir=*) ls \"${a#--data-dir=}\" | grep -qvx -e ref.txt -e other.txt && exit 3; [ \"$(ls \"${a#--data-dir=}\" | wc -l)\" -eq 1 ] && printf DATA; exit 0;; esac; done\nprintf OWN",
    );
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &weavon)).unwrap());
    let statuses = fixture.report_statuses();
    assert_eq!(statuses["s/f/d#cmd"], "pass");
    assert_eq!(statuses["s/f/e#cmd"], "pass");
}

#[cfg(unix)]
#[test]
fn without_the_oracle_a_unit_that_needs_its_data_files_is_skipped_and_fails_the_run() {
    use super::run::check_config;
    let (fixture, _oracle, weavon) = oracle_data_fixture("oracle-data-missing");
    let baseline = fixture.baseline();
    write_json(
        &baseline,
        &BaselineFile {
            passing: vec!["s/f/d#cmd".to_owned()],
        },
    )
    .unwrap();
    let without_oracle = |extra: &[&str]| {
        let mut list = args(&[
            "run",
            "--root",
            fixture.root.to_str().unwrap(),
            "--weavon",
            weavon.to_str().unwrap(),
            "--report",
            fixture.root.join("report.json").to_str().unwrap(),
        ]);
        list.extend(extra.iter().map(|s| (*s).to_owned()));
        let mut config = parse_config(&list).unwrap();
        config.oracle = None;
        config
    };

    let config = without_oracle(&["--baseline", baseline.to_str().unwrap()]);
    assert!(!run(Session::open(config).unwrap()).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/d#cmd"], "skipped");

    let check = check_config(without_oracle(&[])).unwrap();
    assert!(check.regressions.is_empty(), "{:?}", check.regressions);
    assert!(check.skipped.is_empty(), "{:?}", check.skipped);
    assert_eq!(check.without_oracle_data, ["s/f/d#cmd"]);
    assert_eq!(check.needs_oracle_data, ["s/f/d#cmd"]);
}

#[cfg(unix)]
fn check_with(fixture: &Fixture, oracle: Option<&Path>, weavon: &Path) -> super::BaselineCheck {
    if !fixture.baseline().exists() {
        write_json(
            &fixture.baseline(),
            &BaselineFile {
                passing: Vec::new(),
            },
        )
        .unwrap();
    }
    let mut list = args(&[
        "run",
        "--root",
        fixture.root.to_str().unwrap(),
        "--weavon",
        weavon.to_str().unwrap(),
    ]);
    if let Some(oracle) = oracle {
        list.extend(args(&["--oracle", oracle.to_str().unwrap()]));
    }
    let mut config = parse_config(&list).unwrap();
    config.oracle = oracle.map(Path::to_path_buf);
    super::run::check_config(config).unwrap()
}

#[cfg(unix)]
fn stored_unit(fixture: &Fixture, local_id: &str) -> serde_json::Value {
    let path = fixture.root.join("conformance/expected/s/f.json");
    let file: serde_json::Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    file["units"][local_id].clone()
}

#[cfg(unix)]
#[test]
fn the_stored_result_of_a_unit_with_oracle_data_keeps_only_a_digest_of_stdout() {
    let (fixture, _oracle, _weavon) = oracle_data_fixture("oracle-data-digest");
    let text = fs::read_to_string(fixture.root.join("conformance/expected/s/f.json")).unwrap();
    assert!(!text.contains("DATA"), "{text}");
    assert_eq!(
        stored_unit(&fixture, "d#cmd")["stdout"],
        serde_json::json!({
            "sha256": weavon_core::shared::sha256_hex(b"DATA"),
            "bytes": 4,
        })
    );
}

#[cfg(unix)]
#[test]
fn a_wrong_stored_digest_fails_the_unit_and_verify_oracle() {
    let (fixture, oracle, weavon) = oracle_data_fixture("oracle-data-wrong-digest");
    let path = fixture.root.join("conformance/expected/s/f.json");
    let right = fs::read_to_string(&path).unwrap();
    let wrong_hash = right.replace(
        &weavon_core::shared::sha256_hex(b"DATA"),
        &weavon_core::shared::sha256_hex(b"DATB"),
    );
    let wrong_length = right.replace("\"bytes\": 4", "\"bytes\": 5");
    for wrong in [wrong_hash, wrong_length] {
        assert_ne!(wrong, right);
        fs::write(&path, &wrong).unwrap();
        assert!(run(fixture.open("run", &[], &oracle, &weavon)).unwrap());
        assert_eq!(fixture.report_statuses()["s/f/d#cmd"], "fail");
        assert!(
            !verify_oracle(fixture.open("verify-oracle", &["--all"], &oracle, &oracle)).unwrap()
        );
    }
    fs::write(&path, &right).unwrap();
    assert!(run(fixture.open("run", &[], &oracle, &weavon)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/d#cmd"], "pass");
    assert!(verify_oracle(fixture.open("verify-oracle", &["--all"], &oracle, &oracle)).unwrap());
}

#[cfg(unix)]
#[test]
fn record_replaces_stored_output_bytes_of_a_unit_with_oracle_data_by_a_digest() {
    let (fixture, oracle, weavon) = oracle_data_fixture("oracle-data-old-form");
    let path = fixture.root.join("conformance/expected/s/f.json");
    let key = stored_unit(&fixture, "d#cmd")["key"].clone();
    let old_form = serde_json::json!({
        "oracle": "fake 1",
        "units": {"d#cmd": {"key": key, "exit": 0, "stdout": "DATA", "stderr": ""}},
    });
    write_json(&path, &old_form).unwrap();
    assert_eq!(
        super::records::stale_units(&fixture.root).unwrap(),
        [
            "s/f/d#cmd (the stored stdout keeps bytes or a digest against the oracle_data of the case)"
        ]
    );
    assert!(run(fixture.open("run", &[], &oracle, &weavon)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/d#cmd"], "not_recorded");

    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let converted = fs::read_to_string(&path).unwrap();
    assert!(!converted.contains("DATA"), "{converted}");
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), converted);
    assert!(
        super::records::stale_units(&fixture.root)
            .unwrap()
            .is_empty()
    );
    assert!(run(fixture.open("run", &[], &oracle, &weavon)).unwrap());
    assert_eq!(fixture.report_statuses()["s/f/d#cmd"], "pass");
}

#[cfg(unix)]
#[test]
fn the_read_unit_of_a_case_with_oracle_data_runs_without_the_oracle() {
    let fixture = Fixture::new("oracle-data-read");
    fixture.cases("from = \"markdown\"\nto = [\"html\"]\n[[case]]\nid = \"d\"\ninput = \"abc\\n\"\noracle_data = [\"ref.txt\"]\n");
    let oracle = fixture.program(
        "oracle",
        "case \"$1\" in --version) echo 'fake 1'; exit 0;; --print-default-data-file) printf DATA; exit 0;; esac\ncase \"$*\" in *\"-t json\"*) cat; exit 0;; esac\ncat; printf DATA",
    );
    let weavon = fixture.program(
        "weavon",
        "case \"$*\" in *\"-t json\"*) cat; exit 0;; esac\nfor a in \"$@\"; do case \"$a\" in --data-dir=*) cat; cat \"${a#--data-dir=}/ref.txt\"; exit 0;; esac; done\ncat; printf OWN",
    );
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    assert_eq!(stored_unit(&fixture, "d#read")["stdout"], "abc\n");

    let without = check_with(&fixture, None, &weavon);
    assert_eq!(without.passing, 1);
    assert_eq!(
        without.without_oracle_data,
        ["s/f/d#write:html", "s/f/d#e2e:html"]
    );
    assert_eq!(without.needs_oracle_data, without.without_oracle_data);

    let with = check_with(&fixture, Some(&oracle), &weavon);
    assert_eq!(with.passing, 3);
    assert!(with.without_oracle_data.is_empty());
    assert_eq!(
        with.needs_oracle_data,
        ["s/f/d#write:html", "s/f/d#e2e:html"]
    );
}

#[cfg(unix)]
#[test]
fn a_unit_that_passes_without_the_data_files_it_names_has_no_result() {
    let (fixture, oracle, _weavon) = oracle_data_fixture("oracle-data-needless");
    let weavon = fixture.program("weavon-data", "printf DATA");
    let check = check_with(&fixture, Some(&oracle), &weavon);
    assert_eq!(check.passing, 0);
    assert_eq!(
        check.no_result,
        [
            "s/f/d#cmd (no result: the unit passes without the data files of the oracle. Remove oracle_data from the case)"
        ]
    );
}
