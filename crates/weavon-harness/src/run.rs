use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::cases::{Outcome, OutputDigest, Unit, UnitKind};
use crate::compare::{self, Verdict};
use crate::exec::{Program, parallel_map};
use crate::matrix::{self, UnitFact};
use crate::oracle::load_oracle_data;
use crate::skips::WriterSkips;
use crate::{Config, Session, parse_config, write_json};

pub(super) enum RunOutcome<'a> {
    Compared {
        expected: &'a Outcome,
        actual: Outcome,
        verdict: Verdict,
        detail: Option<String>,
    },
    NotRecorded,
    /// The unit cannot run. The text gives the cause.
    Skipped(String),
    /// The unit needs data files of the oracle, and no oracle is set.
    WithoutOracleData(String),
    UnixOnly(&'static str),
    NoResult {
        expected: &'a Outcome,
        error: String,
    },
}

impl RunOutcome<'_> {
    fn name(&self) -> &'static str {
        match self {
            Self::Compared { verdict, .. } if verdict.pass => "pass",
            Self::Compared { .. } => "fail",
            Self::NotRecorded => "not_recorded",
            Self::Skipped(_) | Self::WithoutOracleData(_) => "skipped",
            Self::UnixOnly(_) => "unix_only",
            Self::NoResult { .. } => "no_result",
        }
    }

    pub(super) fn passes(&self) -> bool {
        matches!(self, Self::Compared { verdict, .. } if verdict.pass)
    }

    fn expected(&self) -> Option<&Outcome> {
        match self {
            Self::Compared { expected, .. } | Self::NoResult { expected, .. } => Some(expected),
            Self::NotRecorded
            | Self::Skipped(_)
            | Self::WithoutOracleData(_)
            | Self::UnixOnly(_) => None,
        }
    }
}

pub(super) struct UnitResult<'a> {
    pub(super) unit: &'a Unit,
    pub(super) outcome: RunOutcome<'a>,
}

/// Returns the technical reason why a conformance unit cannot execute on
/// Windows, or `None` when the unit applies to Windows.
///
/// Two Unix-only OS primitives are not present on Windows:
/// 1. Unix device paths `/dev/null` and `/dev/stdin` (Windows uses `NUL` and `CONIN$`).
/// 2. Executable POSIX shell/shebang JSON filter scripts (`#!` or `.sh` staged
///    in the work directory; Windows `CreateProcess` does not interpret shebangs).
///
/// A unit whose `--resource-path` joins entries with the Unix separator `:`
/// does not apply on Windows either, where the separator is `;`.
pub(crate) fn unix_only_reason(unit: &Unit) -> Option<&'static str> {
    let references_unix_device = unit
        .args
        .iter()
        .any(|arg| arg.contains("/dev/null") || arg.contains("/dev/stdin"))
        || unit.files.values().any(|bytes| {
            std::str::from_utf8(bytes)
                .is_ok_and(|text| text.contains("/dev/null") || text.contains("/dev/stdin"))
        });
    if references_unix_device {
        return Some("references Unix device node /dev/null or /dev/stdin");
    }
    let stages_posix_script = unit
        .files
        .iter()
        .any(|(name, bytes)| bytes.starts_with(b"#!") || name.ends_with(".sh"));
    if stages_posix_script {
        return Some("stages a POSIX shebang or .sh filter script");
    }
    // Issue #127: Windows splits a resource path at `;`, so a recorded Unix
    // path such as `.:sub` is one entry there, in Pandoc as in Weavon.
    let unix_resource_path = unit.args.iter().any(|arg| {
        arg.strip_prefix("--resource-path=")
            .is_some_and(|path| path.contains(':'))
    });
    if unix_resource_path {
        return Some("joins the entries of --resource-path with the Unix separator `:`");
    }
    None
}

pub(super) fn unix_only_on(windows: bool, unit: &Unit) -> Option<&'static str> {
    windows.then(|| unix_only_reason(unit)).flatten()
}

pub(super) fn run_units<'a>(session: &'a Session, weavon: &Program) -> Vec<UnitResult<'a>> {
    let run = |worker, unit: &Unit| {
        if let Some(reason) = unix_only_on(cfg!(windows), unit) {
            return RunOutcome::UnixOnly(reason);
        }
        let data_args = match (
            &unit.oracle_data[..],
            session.oracle_data_dirs.get(&unit.oracle_data),
        ) {
            ([], _) => Vec::new(),
            (names, None) => {
                return RunOutcome::WithoutOracleData(format!(
                    "the unit needs the data files {} of the oracle. Set WEAVON_ORACLE_PANDOC or --oracle to the declared Pandoc",
                    names.join(", ")
                ));
            }
            (_, Some(dir)) => vec![format!("--data-dir={}", dir.display())],
        };
        let Some(stdin) = session.stdin(unit) else {
            return RunOutcome::Skipped(session.skip_cause(unit));
        };
        let Some(expected) = session.current(unit, &stdin) else {
            return RunOutcome::NotRecorded;
        };
        // A wrong `reader_error` would remove the write units of a case.
        if unit.reader_error && unit.kind == UnitKind::Read && expected.exit == 0 {
            return RunOutcome::NoResult {
                expected,
                error: "the case has reader_error, but the oracle reads the input. Remove reader_error from the case".to_owned(),
            };
        }
        let needs_data = !data_args.is_empty();
        let with_data;
        let run_as = if needs_data {
            with_data = Unit {
                args: data_args
                    .into_iter()
                    .chain(unit.args.iter().cloned())
                    .collect(),
                ..unit.clone()
            };
            &with_data
        } else {
            unit
        };
        match weavon.run_unit(
            run_as,
            &stdin,
            &session.work_dir(worker),
            &session.config.root,
            expected.random_fixed,
        ) {
            Ok(actual) => {
                let verdict = compare::compare(unit, expected, &actual);
                // A unit that passes without the data files would skip for no
                // cause when no oracle is set.
                if verdict.pass
                    && needs_data
                    && weavon
                        .run_unit(
                            unit,
                            &stdin,
                            &session.work_dir(worker),
                            &session.config.root,
                            expected.random_fixed,
                        )
                        .is_ok_and(|plain| compare::compare(unit, expected, &plain).pass)
                {
                    return RunOutcome::NoResult {
                        expected,
                        error: "the unit passes without the data files of the oracle. Remove oracle_data from the case".to_owned(),
                    };
                }
                let detail = if verdict.pass {
                    None
                } else {
                    compare::zip_stdout_difference(unit, expected.stdout(), actual.stdout())
                };
                RunOutcome::Compared {
                    expected,
                    actual,
                    verdict,
                    detail,
                }
            }
            Err(error) => RunOutcome::NoResult { expected, error },
        }
    };
    let results = parallel_map(&session.units, session.config.jobs, run);
    session
        .units
        .iter()
        .zip(results)
        .map(|(unit, result)| {
            let outcome = match result {
                Some(RunOutcome::NoResult { .. }) | None => run(0, unit),
                Some(result) => result,
            };
            UnitResult { unit, outcome }
        })
        .collect()
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BaselineFile {
    pub(super) passing: Vec<String>,
}

/// Reads the baseline. A file that is missing or not valid is an error,
/// because an empty baseline would hide each regression.
pub(super) fn load_baseline(path: &Path) -> Result<BTreeSet<String>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: BaselineFile =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(file.passing.into_iter().collect())
}

fn failure_reason(result: &UnitResult<'_>) -> String {
    match &result.outcome {
        RunOutcome::NoResult { error, .. } => format!("no result: {error}"),
        RunOutcome::NotRecorded => "no current oracle result, run record".to_owned(),
        RunOutcome::Compared {
            verdict, detail, ..
        } => {
            let mut parts = Vec::new();
            if !verdict.exit_ok {
                parts.push("exit code");
            }
            if !verdict.stderr_ok {
                parts.push("stderr");
            }
            if !verdict.files_ok {
                parts.push("file changes");
            }
            if !verdict.bytes_ok {
                parts.push(if verdict.content_ok {
                    "output bytes"
                } else {
                    "output"
                });
            }
            let mut reason = parts.join(", ");
            if let Some(detail) = detail {
                reason.push_str(": ");
                reason.push_str(detail);
            }
            reason
        }
        RunOutcome::Skipped(cause) | RunOutcome::WithoutOracleData(cause) => {
            format!("skipped: {cause}")
        }
        RunOutcome::UnixOnly(reason) => format!("Unix only: {reason}"),
    }
}

fn run_matrix(spec_dir: &Path, results: &[UnitResult<'_>]) -> Result<serde_json::Value, String> {
    let facts: Vec<UnitFact> = results
        .iter()
        .filter(|r| {
            !matches!(
                r.outcome,
                RunOutcome::Skipped(_) | RunOutcome::WithoutOracleData(_) | RunOutcome::UnixOnly(_)
            )
        })
        .map(|r| UnitFact {
            kind: r.unit.kind.clone(),
            from: r.unit.from.clone(),
            to: r.unit.to.clone(),
            covers: r.unit.covers.clone(),
            pass: r.outcome.passes(),
        })
        .collect();
    matrix::build(spec_dir, &facts)
}

pub(super) fn run(mut session: Session) -> Result<bool, String> {
    session.require_declared_oracle()?;
    load_oracle_data(&mut session)?;
    let weavon = session.weavon()?;
    let results = run_units(&session, &weavon);
    let config = &session.config;

    let (mut passing, mut failing, mut skipped, mut not_recorded, mut no_result) = (0, 0, 0, 0, 0);
    let mut unix_only = 0;
    let (mut byte_identical, mut content_identical) = (0, 0);
    let mut problems = Vec::new();
    let mut skipped_units = Vec::new();
    for result in &results {
        match &result.outcome {
            RunOutcome::Compared { verdict, .. } => {
                if verdict.exit_ok && verdict.stderr_ok && verdict.files_ok {
                    byte_identical += usize::from(verdict.bytes_ok);
                    content_identical += usize::from(verdict.content_ok);
                }
                if verdict.pass {
                    passing += 1;
                    continue;
                }
                failing += 1;
            }
            RunOutcome::Skipped(_) | RunOutcome::WithoutOracleData(_) => {
                skipped += 1;
                skipped_units.push(result);
                continue;
            }
            RunOutcome::UnixOnly(_) => {
                unix_only += 1;
                continue;
            }
            RunOutcome::NotRecorded => not_recorded += 1,
            RunOutcome::NoResult { .. } => no_result += 1,
        }
        problems.push(result);
    }
    println!(
        "harness: {} units: {passing} pass, {} fail, {skipped} skipped, {unix_only} Unix only",
        results.len(),
        failing + no_result + not_recorded
    );
    if no_result + not_recorded > 0 {
        println!(
            "harness: of the failed units, {failing} differ, {no_result} give no result and {not_recorded} have no current oracle result"
        );
    }
    let skips = WriterSkips::of(&session);
    skips.print();
    println!(
        "harness: output byte-identical {byte_identical}, content-identical {content_identical}"
    );
    for result in problems.iter().take(25) {
        println!("  FAIL {} ({})", result.unit.id, failure_reason(result));
    }
    if problems.len() > 25 {
        println!(
            "  ... and {} more. See the report file.",
            problems.len() - 25
        );
    }
    for result in &skipped_units {
        println!("  SKIPPED {} ({})", result.unit.id, failure_reason(result));
    }

    let report_path = config
        .report
        .clone()
        .unwrap_or_else(|| config.root.join("target/harness/report.json"));
    let report_units: Vec<serde_json::Value> = results
        .iter()
        .map(|result| {
            let (verdict, detail) = match &result.outcome {
                RunOutcome::Compared {
                    verdict, detail, ..
                } => (Some(verdict), detail.as_deref()),
                _ => (None, None),
            };
            let mut entry = serde_json::json!({
                "id": result.unit.id,
                "status": result.outcome.name(),
                "verdict": verdict,
            });
            if let Some(detail) = detail {
                entry["detail"] = serde_json::json!(detail);
            }
            if result.unit.capture_files.is_some() {
                entry["oracle_writes_file"] =
                    serde_json::json!(result.outcome.expected().and_then(Outcome::writes_file));
            }
            entry
        })
        .collect();
    write_json(
        &report_path,
        &serde_json::json!({
            "summary": {
                "units": results.len(), "pass": passing, "fail": failing, "no_result": no_result,
                "not_recorded": not_recorded, "skipped": skipped, "unix_only": unix_only,
                "byte_identical": byte_identical, "content_identical": content_identical,
            },
            "writer_skipped": skips.report(),
            "units": report_units,
        }),
    )?;

    // The matrix is built before the baseline check, so that an error in it
    // stops the run before a file changes. It is written after the check.
    let mut matrix = match &config.matrix {
        Some(_) if !config.whole_suite() => {
            return Err("--matrix needs the whole suite. Remove the filter.".to_owned());
        }
        Some(_) if config.baseline.is_none() => {
            return Err(
                "--matrix needs --baseline, so that no regression goes into the matrix.".to_owned(),
            );
        }
        Some(matrix_path) => {
            let mut matrix = run_matrix(&config.root.join("spec"), &results)?;
            matrix["summary"]["units"]["byte_identical"] = serde_json::json!(byte_identical);
            matrix["summary"]["units"]["skipped"] = serde_json::json!(skipped);
            Some((matrix_path, matrix))
        }
        None => None,
    };

    let mut ok = skips.check_limit();
    if let Some(baseline_path) = &config.baseline {
        let passing_ids: BTreeSet<&str> = results
            .iter()
            .filter(|r| r.outcome.passes())
            .map(|r| r.unit.id.as_str())
            .collect();
        // The first baseline does not exist before the first update.
        let baseline = if config.update_baseline && !baseline_path.exists() {
            BTreeSet::new()
        } else {
            load_baseline(baseline_path)?
        };
        let check = baseline_check(config, &baseline, &results);
        if let Some((_, matrix)) = &mut matrix {
            matrix["summary"]["units"]["regressions"] = serde_json::json!(check.regressions.len());
        }
        let new_passes = passing_ids
            .iter()
            .filter(|id| !baseline.contains(**id))
            .count();
        println!(
            "harness: baseline {} units: {} regressions, {new_passes} new passes",
            baseline.len(),
            check.regressions.len()
        );
        for regression in &check.regressions {
            println!("  REGRESSION {regression}");
        }
        if !ok || !check.without_oracle_data.is_empty() {
            println!("harness: {skipped} units were skipped. Each unit must run.");
        }
        if not_recorded > 0 {
            println!("harness: {not_recorded} units have no current oracle result. Record them.");
        }
        if no_result > 0 {
            println!("harness: {no_result} units give no result. Each unit must give a result.");
        }
        ok &= check.each_run_unit_is_good() && check.without_oracle_data.is_empty();
        if config.update_baseline {
            if !config.whole_suite() {
                return Err(
                    "--update-baseline needs the whole suite. Remove the filter.".to_owned(),
                );
            }
            if !ok {
                return Err(
                    "the baseline was not updated because there are regressions, skipped units, units without a record or units without a result"
                        .to_owned(),
                );
            }
            let file = BaselineFile {
                passing: passing_ids.iter().map(|id| (*id).to_owned()).collect(),
            };
            write_json(baseline_path, &file)?;
            println!(
                "harness: wrote {} passing units to {}",
                file.passing.len(),
                baseline_path.display()
            );
        }
    }
    // A failed run leaves the matrix file unchanged, as it leaves the baseline.
    if let Some((matrix_path, matrix)) = matrix
        && ok
    {
        write_json(matrix_path, &matrix)?;
    }
    Ok(ok)
}

fn print_block(title: &str, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    println!("--- {title} ---");
    print!("{text}");
    if !text.ends_with('\n') && !text.is_empty() {
        println!("\n(no newline at the end)");
    }
}

/// Prints the stdout of the oracle for a unit whose stored result keeps only
/// a digest.
fn print_oracle_stdout(session: &Session, unit: &Unit, expected: &Outcome) {
    let digest = expected.stdout().digest();
    println!(
        "expected stdout: {} bytes with SHA-256 {}",
        digest.bytes, digest.sha256
    );
    let fresh = session
        .stdin(unit)
        .ok_or_else(|| session.skip_cause(unit))
        .and_then(|stdin| {
            session.oracle()?.run_unit(
                unit,
                &stdin,
                &session.work_dir(0),
                &session.config.root,
                expected.random_fixed,
            )
        });
    match fresh.map(|outcome| outcome.stdout_bytes().unwrap_or_default()) {
        Ok(bytes) if OutputDigest::of(&bytes) == digest => {
            print_block("expected stdout (from the oracle)", &bytes);
        }
        Ok(_) => println!("harness: the oracle stdout has a different digest now. Run record."),
        Err(error) => println!("harness: the oracle did not run: {error}"),
    }
}

pub(super) fn show(mut session: Session) -> Result<bool, String> {
    session.require_declared_oracle()?;
    load_oracle_data(&mut session)?;
    let weavon = session.weavon()?;
    let results = run_units(&session, &weavon);
    let Some(result) = results.first() else {
        return Err("no unit".to_owned());
    };
    let unit = result.unit;
    println!("unit: {}", unit.id);
    println!("status: {}", result.outcome.name());
    if let RunOutcome::NoResult { error, .. } = &result.outcome {
        println!("harness: {error}");
    }
    println!("command: pandoc {}", unit.args.join(" "));
    for (name, value) in &unit.env {
        println!("environment: {name}={value}");
    }
    for name in &unit.unset_env {
        println!("environment: {name} is not set");
    }
    if let Some(stdin) = session.stdin(unit) {
        print_block("stdin", &stdin);
    }
    if let Some(expected) = result.outcome.expected() {
        println!("expected exit code: {}", expected.exit);
        match expected.stdout_bytes() {
            Some(bytes) => print_block("expected stdout", &bytes),
            None => print_oracle_stdout(&session, unit, expected),
        }
        print_block("expected stderr", &expected.stderr_bytes());
        if let Some(changes) = &expected.file_changes {
            println!("expected file changes: {changes:#?}");
        }
    }
    if let RunOutcome::Compared {
        actual,
        verdict,
        detail,
        ..
    } = &result.outcome
    {
        println!("weavon exit code: {}", actual.exit);
        print_block("weavon stdout", &actual.stdout_bytes().unwrap_or_default());
        print_block("weavon stderr", &actual.stderr_bytes());
        if let Some(changes) = &actual.file_changes {
            println!("weavon file changes: {changes:#?}");
        }
        println!("verdict: {verdict:?}");
        if let Some(detail) = detail {
            println!("difference: {detail}");
        }
    }
    Ok(result.outcome.passes())
}

/// The result of [`check_baseline`].
#[derive(Debug)]
pub struct BaselineCheck {
    /// The number of units that ran.
    pub units: usize,
    /// The number of units that pass.
    pub passing: usize,
    /// Each unit of the baseline that does not pass, with the reason.
    pub regressions: Vec<String>,
    /// Each unit of the suite that cannot run, with the cause.
    pub skipped: Vec<String>,
    /// Each unit that has no stored oracle result for its current case.
    pub not_recorded: Vec<String>,
    /// Each unit with no comparison result. For example, Weavon stops on a
    /// signal or at the time limit, or the case has `reader_error` but the
    /// oracle reads the input. The list also holds units that are not on the
    /// baseline.
    pub no_result: Vec<String>,
    /// The identifier of each unit that needs data files of the oracle and
    /// did not run, because no oracle is set. These units are not
    /// regressions, so `cargo test` can pass without Pandoc.
    pub without_oracle_data: Vec<String>,
    /// The identifier of each unit whose case names `oracle_data` and that
    /// this platform runs. Without the oracle, `without_oracle_data` must be
    /// this list. With the oracle, it must be empty.
    pub needs_oracle_data: Vec<String>,
    /// The number of units that Windows does not run, because they need
    /// Unix. The number is the same on each platform.
    pub unix_only: usize,
}

/// Runs the conformance suite under `root` with the program `weavon` and
/// lists each unit of the baseline that does not pass.
///
/// The baseline is `spec/baseline.json`. When the file
/// `target/harness/local-baseline.json` exists, its units count too. A
/// workstream writes that file for the units of its branch that are not on
/// `main` yet.
///
/// A test calls this function, so that `cargo test`, coverage and mutation
/// tests see the conformance suite.
pub fn check_baseline(
    root: &Path,
    weavon: &Path,
    timeout: Duration,
) -> Result<BaselineCheck, String> {
    let mut config = parse_config(&["run".to_owned()])?;
    config.root = root.to_path_buf();
    config.weavon = Some(weavon.to_path_buf());
    config.timeout = timeout;
    check_config(config)
}

impl BaselineCheck {
    /// Returns true when each unit of the baseline passes and no unit is
    /// skipped, has no current oracle result or has no result. A unit that
    /// needs the data files of an unset oracle does not fail this check, so
    /// `cargo test` passes without Pandoc. `weavon-harness run --baseline`
    /// also fails on such a unit, because it writes the baseline and the matrix.
    pub fn passes(&self) -> bool {
        self.skipped.is_empty() && self.each_run_unit_is_good()
    }

    fn each_run_unit_is_good(&self) -> bool {
        self.regressions.is_empty() && self.not_recorded.is_empty() && self.no_result.is_empty()
    }
}

pub(super) fn check_config(config: Config) -> Result<BaselineCheck, String> {
    let root = config.root.clone();
    let mut session = Session::open(config)?;
    session.require_declared_oracle()?;
    load_oracle_data(&mut session)?;
    let program = session.weavon()?;
    let results = run_units(&session, &program);

    let mut baseline = load_baseline(&root.join("spec/baseline.json"))?;
    let local = root.join("target/harness/local-baseline.json");
    if local.exists() {
        baseline.extend(load_baseline(&local)?);
    }
    Ok(baseline_check(&session.config, &baseline, &results))
}

pub(super) fn baseline_check(
    config: &Config,
    baseline: &BTreeSet<String>,
    results: &[UnitResult<'_>],
) -> BaselineCheck {
    let selected = |id: &str, present: bool| config.selects(id) && (!config.files_only || present);
    let regressions = baseline_regressions(baseline, results, selected)
        .into_iter()
        .map(|(id, result)| match result {
            Some(result) => format!("{id} ({})", failure_reason(result)),
            None => format!("{id} (the suite has no such unit)"),
        })
        .collect();
    let passing = results
        .iter()
        .filter(|result| result.outcome.passes())
        .count();
    let listed = |wanted: fn(&RunOutcome<'_>) -> bool| {
        results
            .iter()
            .filter(|result| wanted(&result.outcome))
            .map(|result| format!("{} ({})", result.unit.id, failure_reason(result)))
            .collect()
    };
    let skipped = listed(|outcome| matches!(outcome, RunOutcome::Skipped(_)));
    let not_recorded = listed(|outcome| matches!(outcome, RunOutcome::NotRecorded));
    let no_result = listed(|outcome| matches!(outcome, RunOutcome::NoResult { .. }));
    let ids = |wanted: &dyn Fn(&UnitResult<'_>) -> bool| {
        results
            .iter()
            .filter(|&result| wanted(result))
            .map(|result| result.unit.id.clone())
            .collect()
    };
    let without_oracle_data =
        ids(&|result| matches!(result.outcome, RunOutcome::WithoutOracleData(_)));
    let needs_oracle_data = ids(&|result| {
        !result.unit.oracle_data.is_empty() && !matches!(result.outcome, RunOutcome::UnixOnly(_))
    });
    let unix_only = results
        .iter()
        .filter(|result| unix_only_reason(result.unit).is_some())
        .count();
    BaselineCheck {
        units: results.len(),
        passing,
        regressions,
        skipped,
        not_recorded,
        no_result,
        without_oracle_data,
        needs_oracle_data,
        unix_only,
    }
}

fn baseline_regressions<'a, 'b>(
    baseline: &'a BTreeSet<String>,
    results: &'a [UnitResult<'b>],
    selected: impl Fn(&str, bool) -> bool,
) -> Vec<(&'a str, Option<&'a UnitResult<'b>>)> {
    let by_id: BTreeMap<_, _> = results
        .iter()
        .map(|result| (result.unit.id.as_str(), result))
        .collect();
    baseline
        .iter()
        .filter_map(|id| {
            let result = by_id.get(id.as_str()).copied();
            let applies = !result.is_some_and(|r| {
                matches!(
                    r.outcome,
                    RunOutcome::UnixOnly(_) | RunOutcome::WithoutOracleData(_)
                )
            });
            (selected(id, result.is_some())
                && applies
                && !result.is_some_and(|r| r.outcome.passes()))
            .then_some((id.as_str(), result))
        })
        .collect()
}
