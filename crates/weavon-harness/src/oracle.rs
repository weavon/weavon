use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use crate::cases::{self, Outcome, Unit, UnitKind};
use crate::exec::{DEFAULT_WALL_SECONDS, Program, parallel_map};
use crate::skips::WriterSkips;
use crate::{Session, write_json};

pub(crate) const DECLARED_ORACLE: &str = "spec/inventory/oracle.json";

/// The official oracle of the repository. Each stored oracle result names
/// this version, and `record` runs only this binary.
///
/// Each platform has its own Pandoc build, so `sha256` matches only the build
/// that recorded the results. Another build of the version can give the data
/// files of `oracle_data` when each file has its declared SHA-256. Without the
/// fixed `SOURCE_DATE_EPOCH` of the harness, Pandoc writes the time of the run
/// into the zip data files, and their SHA-256 changes.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DeclaredOracle {
    /// The first line of `pandoc --version`, for example `pandoc 3.14`.
    pub(crate) version: String,
    /// The SHA-256 of the oracle binary, in lowercase hexadecimal.
    pub(crate) sha256: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) data_files: BTreeMap<String, String>,
}

impl DeclaredOracle {
    pub(crate) fn load(root: &Path) -> Result<Self, String> {
        let path = root.join(DECLARED_ORACLE);
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

fn run_without_unit_limit(
    session: &Session,
    oracle: &Program,
    args: &[&str],
) -> Result<Outcome, String> {
    let patient = Program {
        timeout: Duration::from_secs(DEFAULT_WALL_SECONDS),
        ..oracle.clone()
    };
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    patient.run(&args, b"", &BTreeMap::new(), &session.work_dir(0))
}

/// Returns the oracle program and its version line, after a check that the
/// program is not Weavon.
///
/// The harness starts each program under the name `pandoc`, which selects the
/// compatibility mode of Weavon. Without this check, a path to a Weavon
/// binary would record the output of Weavon as oracle results.
fn oracle_version(session: &Session) -> Result<(Program, String), String> {
    let oracle = session.oracle()?;
    let outcome = run_without_unit_limit(session, &oracle, &["--version"])?;
    let stdout = String::from_utf8_lossy(&outcome.stdout_bytes().unwrap_or_default()).into_owned();
    let binary = oracle.binary.display().to_string();
    // Weavon prints a line `Weavon VERSION (compatible with Pandoc ...)`. Other
    // lines of Pandoc can hold a path that contains the name.
    if stdout
        .lines()
        .any(|line| line.to_lowercase().starts_with("weavon "))
    {
        return Err(format!(
            "{binary} is Weavon, not Pandoc. Set WEAVON_ORACLE_PANDOC or --oracle to the Pandoc binary."
        ));
    }
    let version = stdout.lines().next().unwrap_or("").to_owned();
    if outcome.exit != 0 || version.is_empty() {
        return Err("the oracle did not print its version".to_owned());
    }
    Ok((oracle, version))
}

/// Returns the oracle program and the declaration after a check that its
/// version and its binary SHA-256 are the declared ones. With
/// `--register-oracle` the program becomes the declared oracle instead.
fn checked_oracle(session: &Session) -> Result<(Program, DeclaredOracle), String> {
    let (oracle, version) = oracle_version(session)?;
    let binary = oracle.binary.display().to_string();
    let bytes = fs::read(&oracle.binary).map_err(|e| format!("{binary}: {e}"))?;
    let found = DeclaredOracle {
        version,
        sha256: weavon_core::shared::sha256_hex(&bytes),
        data_files: BTreeMap::new(),
    };
    let root = &session.config.root;
    if session.config.register_oracle {
        write_json(&root.join(DECLARED_ORACLE), &found)?;
        println!(
            "harness: {DECLARED_ORACLE} now declares {} with SHA-256 {}",
            found.version, found.sha256
        );
        return Ok((oracle, found));
    }
    let declared = DeclaredOracle::load(root)?;
    if (&found.version, &found.sha256) != (&declared.version, &declared.sha256) {
        return Err(format!(
            "{binary} is {} with SHA-256 {}, but {DECLARED_ORACLE} declares {} with SHA-256 {}. \
                 Use the declared binary, or run `weavon-harness record --register-oracle` \
                 to make this binary the official oracle on purpose.",
            found.version, found.sha256, declared.version, declared.sha256
        ));
    }
    Ok((oracle, declared))
}

fn data_file(session: &Session, oracle: &Program, name: &str) -> Result<Vec<u8>, String> {
    let outcome = run_without_unit_limit(session, oracle, &["--print-default-data-file", name])?;
    if outcome.exit != 0 {
        return Err(format!(
            "the oracle does not print its data file {name} (exit code {})",
            outcome.exit
        ));
    }
    Ok(outcome.stdout_bytes().unwrap_or_default())
}

fn oracle_data_names(session: &Session) -> BTreeSet<&str> {
    session
        .units
        .iter()
        .flat_map(|unit| unit.oracle_data.iter().map(String::as_str))
        .collect()
}

pub(crate) fn load_oracle_data(session: &mut Session) -> Result<(), String> {
    if oracle_data_names(session).is_empty() || session.config.oracle.is_none() {
        return Ok(());
    }
    let (oracle, version) = oracle_version(session)?;
    let declared = DeclaredOracle::load(&session.config.root)?;
    if version != declared.version {
        return Err(format!(
            "{} is {version}, but {DECLARED_ORACLE} declares {}",
            oracle.binary.display(),
            declared.version
        ));
    }
    let mut files = BTreeMap::new();
    for name in oracle_data_names(session) {
        let bytes = data_file(session, &oracle, name)?;
        let found = weavon_core::shared::sha256_hex(&bytes);
        match declared.data_files.get(name) {
            Some(sha256) if *sha256 == found => {}
            Some(sha256) => {
                return Err(format!(
                    "the data file {name} of {} has SHA-256 {found}, but {DECLARED_ORACLE} declares {sha256}",
                    oracle.binary.display()
                ));
            }
            None => {
                return Err(format!(
                    "{DECLARED_ORACLE} declares no SHA-256 for the data file {name}. Run `weavon-harness record` with the declared oracle."
                ));
            }
        }
        files.insert(name.to_owned(), bytes);
    }
    let sets: BTreeSet<Vec<String>> = session
        .units
        .iter()
        .filter(|unit| !unit.oracle_data.is_empty())
        .map(|unit| unit.oracle_data.clone())
        .collect();
    let mut dirs = BTreeMap::new();
    for (index, names) in sets.into_iter().enumerate() {
        let dir = session.scratch.path().join(format!("oracle-data/{index}"));
        for name in &names {
            let path = dir.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            fs::write(&path, &files[name]).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        dirs.insert(names, dir);
    }
    session.oracle_data_dirs = dirs;
    Ok(())
}

fn declare_data_files(
    session: &Session,
    oracle: &Program,
    mut declared: DeclaredOracle,
) -> Result<(), String> {
    let before = declared.data_files.clone();
    for name in oracle_data_names(session) {
        let bytes = data_file(session, oracle, name)?;
        declared
            .data_files
            .insert(name.to_owned(), weavon_core::shared::sha256_hex(&bytes));
    }
    if declared.data_files != before {
        write_json(&session.config.root.join(DECLARED_ORACLE), &declared)?;
        println!(
            "harness: {DECLARED_ORACLE} now declares the SHA-256 of {} data files",
            declared.data_files.len()
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum RecordPhase {
    Independent,
    TreeDependent,
}

enum RecordUpdate {
    Recorded(Outcome),
    OracleError(String),
    MissingTree,
}

/// A ZIP entry stores its time in steps of 2 s. Two runs that are so close
/// do not show a value that changes only from day to day.
const CLOCK_STEP: Duration = Duration::from_secs(2);

fn stable_outcome(
    session: &Session,
    oracle: &Program,
    worker: usize,
    unit: &Unit,
    stdin: &[u8],
) -> Result<Outcome, String> {
    let first_dir = session.work_dir(worker);
    let second_dir = session.scratch.path().join(format!("again{worker}"));
    let run_twice = |fix_random| -> Result<_, String> {
        let run = |dir| oracle.run_unit(unit, stdin, dir, &session.config.root, fix_random);
        let first = run(&first_dir)?;
        if unit.reads_the_clock() {
            std::thread::sleep(CLOCK_STEP);
        }
        Ok((first, run(&second_dir)?))
    };
    let (first, second) = run_twice(false)?;
    if first.same_result(&second) {
        return Ok(first);
    }
    let (mut first, second) = run_twice(true)?;
    if !first.same_result(&second) {
        return Err(format!(
            "two runs of the oracle give a different {}, so the unit has no stable result",
            first.differences(&second).join(", ")
        ));
    }
    first.random_fixed = true;
    Ok(first)
}

pub(super) fn record(mut session: Session) -> Result<bool, String> {
    let (oracle, declared) = checked_oracle(&session)?;
    let version = declared.version.clone();
    declare_data_files(&session, &oracle, declared)?;
    let all = session.config.all;
    let mut recorded = 0usize;
    let mut errors = 0usize;
    // Only the expected files that change are written again: a write on exFAT is slow.
    let mut changed: BTreeSet<String> = BTreeSet::new();
    // Track which units were actually recorded in this session and which files had errors,
    // so an oracle version label is only updated on files whose units were actually re-recorded.
    let mut recorded_units: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut file_errors: BTreeSet<String> = BTreeSet::new();

    // The write units need the document tree from the read units, so the read units run first.
    for phase in [RecordPhase::Independent, RecordPhase::TreeDependent] {
        let todo: Vec<(&Unit, Option<Vec<u8>>)> = session
            .units
            .iter()
            .filter(|unit| match phase {
                RecordPhase::Independent => unit.kind != UnitKind::Write,
                RecordPhase::TreeDependent => unit.kind == UnitKind::Write,
            })
            .map(|unit| (unit, session.stdin(unit)))
            .filter(|(unit, stdin)| match stdin {
                Some(stdin) => all || session.current_for_oracle(unit, stdin, &version).is_none(),
                None => session.stored(unit).is_some(),
            })
            .collect();
        let outcomes = parallel_map(&todo, session.oracle_jobs(), |worker, (unit, stdin)| {
            let Some(stdin) = stdin else {
                return RecordUpdate::MissingTree;
            };
            match stable_outcome(&session, &oracle, worker, unit, stdin) {
                Ok(mut outcome) => {
                    outcome.key = unit.fingerprint(stdin);
                    RecordUpdate::Recorded(outcome.stored_for(unit))
                }
                Err(error) => RecordUpdate::OracleError(error),
            }
        });
        for ((unit, _), outcome) in todo.into_iter().zip(outcomes) {
            let file = session.expected.entry(unit.file_key.clone()).or_default();
            let change = match outcome {
                Some(RecordUpdate::Recorded(outcome)) => {
                    recorded += 1;
                    recorded_units
                        .entry(unit.file_key.clone())
                        .or_default()
                        .insert(unit.local_id.clone());
                    file.units.insert(unit.local_id.clone(), outcome);
                    true
                }
                Some(RecordUpdate::OracleError(error)) => {
                    println!("  ORACLE ERROR {}: {error}", unit.id);
                    errors += 1;
                    file_errors.insert(unit.file_key.clone());
                    file.units.remove(&unit.local_id).is_some()
                }
                Some(RecordUpdate::MissingTree) | None => {
                    file.units.remove(&unit.local_id).is_some()
                }
            };
            if change {
                changed.insert(unit.file_key.clone());
            }
        }
    }

    // Without a filter the harness knows each unit, so it can remove results that have no unit.
    let prune = session.config.whole_suite();
    let mut known: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for unit in &session.units {
        known
            .entry(&unit.file_key)
            .or_default()
            .insert(&unit.local_id);
    }
    let mut removed = 0usize;
    for (file_key, file) in &mut session.expected {
        if prune {
            let before = file.units.len();
            let keep = known.get(file_key.as_str());
            file.units
                .retain(|id, _| keep.is_some_and(|ids| ids.contains(id.as_str())));
            removed += before - file.units.len();
            if before != file.units.len() {
                changed.insert(file_key.clone());
            }
        }
        // Only update a file's `oracle` label when units in that file were
        // actually re-recorded in this session without error and no stale
        // unit from a different oracle version remains un-recorded.
        let file_recorded = recorded_units.get(file_key);
        let all_stored_recorded = file_recorded
            .is_some_and(|done| !done.is_empty() && file.units.keys().all(|id| done.contains(id)));
        if file.oracle != version
            && !file_errors.contains(file_key)
            && (all_stored_recorded || (file.oracle.is_empty() && file_recorded.is_some()))
        {
            file.oracle = version.clone();
            changed.insert(file_key.clone());
        }
        if changed.contains(file_key) {
            cases::save_expected(&session.expected_dir, file_key, file)?;
        }
    }
    println!(
        "harness: recorded {recorded} units with {version}, removed {removed} results that have no unit, {errors} oracle errors, wrote {} expected files",
        changed.len()
    );
    WriterSkips::of(&session).print();
    Ok(errors == 0)
}

/// The digest of each stored result that the oracle confirmed, by unit identifier.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifiedFile {
    verified: BTreeMap<String, String>,
}

pub(super) fn verify_oracle(session: Session) -> Result<bool, String> {
    let (oracle, DeclaredOracle { version, .. }) = checked_oracle(&session)?;
    let cache_path = session
        .config
        .root
        .join("target/harness/verified-oracle.json");
    // A cache that is missing or not valid only costs time: each unit runs again.
    let mut cache: VerifiedFile = if session.config.all {
        VerifiedFile::default()
    } else {
        fs::read_to_string(&cache_path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    };
    let digest = |unit: &Unit| {
        let stdin = session.stdin(unit)?;
        session
            .current_for_oracle(unit, &stdin, &version)
            .map(|stored| stored.digest(&version))
    };
    let todo: Vec<&Unit> = session
        .units
        .iter()
        .filter(|unit| digest(unit).is_none_or(|d| cache.verified.get(&unit.id) != Some(&d)))
        .collect();
    let unchanged = session.units.len() - todo.len();
    let fresh = parallel_map(&todo, session.oracle_jobs(), |worker, unit| {
        let stdin = session.stdin(unit)?;
        Some(
            oracle.run_unit(
                unit,
                &stdin,
                &session.work_dir(worker),
                &session.config.root,
                session
                    .stored(unit)
                    .is_some_and(|stored| stored.random_fixed),
            ),
        )
    });
    let mut different = 0usize;
    let mut checked = 0usize;
    for (unit, outcome) in todo.into_iter().zip(fresh) {
        cache.verified.remove(&unit.id);
        let Some(outcome) = outcome.flatten() else {
            continue;
        };
        checked += 1;
        let stored = session
            .stdin(unit)
            .and_then(|stdin| session.current_for_oracle(unit, &stdin, &version));
        let problem = match (stored, outcome.map(|outcome| outcome.stored_for(unit))) {
            (Some(stored), Ok(outcome)) if stored.same_result(&outcome) => {
                cache
                    .verified
                    .insert(unit.id.clone(), stored.digest(&version));
                continue;
            }
            (Some(_), Ok(_)) => "the stored result is different from the oracle result".to_owned(),
            (None, Ok(_)) => "no current stored result, run record".to_owned(),
            (_, Err(error)) => format!("no oracle result: {error}"),
        };
        different += 1;
        println!("  STALE {} ({problem})", unit.id);
    }
    write_json(&cache_path, &cache)?;
    println!(
        "harness: checked {checked} units against the oracle, {unchanged} confirmed results did not change: {different} stored results are not current"
    );
    let skips = WriterSkips::of(&session);
    skips.print();
    Ok(different == 0 && skips.check_limit())
}
