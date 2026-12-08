use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::cases::{self, Outcome};
use super::oracle::{record, verify_oracle};
use super::run::{BaselineFile, RunOutcome, load_baseline, run, run_units, show};
use super::{Selection, Session, check_baseline, parse_config, write_json};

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

/// A temporary repository root with case files, an inventory and programs that are shell scripts.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let root =
            std::env::temp_dir().join(format!("weavon-harness-flow-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let inventory = root.join("spec/inventory");
        fs::create_dir_all(&inventory).unwrap();
        fs::create_dir_all(root.join("conformance/cases/s")).unwrap();
        fs::write(inventory.join("oracle.json"), r#"{"version":"fake 1"}"#).unwrap();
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

    fn program(&self, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = self.root.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A converter that prints its standard input. `--version` prints a version line.
    fn echo(&self, name: &str) -> PathBuf {
        self.program(
            name,
            "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\ncat",
        )
    }

    fn changed(&self, name: &str) -> PathBuf {
        self.program(name, "tr a A")
    }

    fn session(&self, command: &str, extra: &[&str], oracle: &Path, weavon: &Path) -> Session {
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
    assert_eq!(actual.stdout_bytes(), [0x50, 0x4b, 0xff, 0, 0xfe]);
}

#[cfg(unix)]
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
        actual.stdout_bytes(),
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
        serde_json::json!({"passing": 6, "total": 6})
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

/// `conversion` is the shell code of a converter that gives no result. Its `--version` works.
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
fn a_write_unit_is_skipped_when_the_oracle_has_no_tree() {
    let fixture = Fixture::new("skip");
    // The reader fails for input with `x`, so case `b` has no document tree.
    let oracle = fixture.program(
            "oracle",
            "if [ \"$1\" = --version ]; then echo 'fake 1'; exit 0; fi\nif [ \"$2\" = markdown ] && grep -q x; then echo bad >&2; exit 64; fi\ncat",
        );
    assert!(record(fixture.session("record", &[], &oracle, &oracle)).unwrap());
    let stored = cases::load_expected(&fixture.root.join("conformance/expected"), "s/f").unwrap();
    assert!(!stored.units.contains_key("b#write:html"));
    assert_eq!(stored.units["b#read"].exit, 64);

    let baseline = fixture.baseline();
    let extra = [
        "--baseline",
        baseline.to_str().unwrap(),
        "--update-baseline",
    ];
    assert!(run(fixture.session("run", &extra, &oracle, &oracle)).unwrap());
    let statuses = fixture.report_statuses();
    assert_eq!(statuses["s/f/b#write:html"], "skipped");
    assert_eq!(statuses["s/f/b#read"], "pass");
    assert!(
        !load_baseline(&baseline)
            .unwrap()
            .contains("s/f/b#write:html")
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
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new("oracle-version");
    // Add a second suite file so we can run a filtered update on only one file.
    let second_case = fixture.root.join("conformance/cases/s/g.toml");
    fs::write(
        &second_case,
        "from = \"markdown\"\nto = [\"html\"]\n\n[[case]]\nid = \"b\"\ninput = \"second\"\n",
    )
    .unwrap();

    let make_oracle = |name: &str, version: &str, tag: &str| {
        let path = fixture.root.join(name);
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  printf '%s\\n' '{version}'\n  exit 0\nfi\nprintf '%s:' '{tag}'\ncat\n"
        );
        fs::write(&path, script).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    };

    let oracle_v1 = make_oracle("oracle-v1", "pandoc 3.13", "v1");
    let oracle_v2 = make_oracle("oracle-v2", "pandoc 3.14", "v2");

    // 1. Record the whole suite with version A (pandoc 3.13).
    assert!(record(fixture.session("record", &[], &oracle_v1, &oracle_v1)).unwrap());
    let f_json_v1 = fs::read_to_string(fixture.root.join("conformance/expected/s/f.json")).unwrap();
    let g_json_v1 = fs::read_to_string(fixture.root.join("conformance/expected/s/g.json")).unwrap();
    assert!(f_json_v1.contains("\"oracle\": \"pandoc 3.13\""));
    assert!(g_json_v1.contains("\"oracle\": \"pandoc 3.13\""));

    // 2. Filtered record of only `s/g` with version B (pandoc 3.14).
    // `s/g` must re-record (because oracle version changed even though input fingerprints
    // did not) and be relabeled `pandoc 3.14`, while untouched `s/f` MUST keep `pandoc 3.13`.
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
