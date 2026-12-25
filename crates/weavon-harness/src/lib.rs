//! The differential conformance harness of Weavon.
//!
//! The harness runs the same input and options through Pandoc (the oracle)
//! and through Weavon, and compares exit codes, standard error, the document
//! tree and the writer output. See `conformance/README.md`.

mod cases;
mod compare;
mod exec;
mod files;
mod matrix;
mod oracle;
mod ordered_json;
mod random;
#[cfg(test)]
mod records;
mod run;
mod scratch;
mod skips;
mod xml;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use cases::{ExpectedFile, Outcome, Stdin, Unit};
use exec::Program;
use oracle::{DECLARED_ORACLE, DeclaredOracle, record, verify_oracle};
use run::{run, show};
use scratch::Scratch;

pub use run::{BaselineCheck, check_baseline};

const USAGE: &str = "\
Usage: weavon-harness COMMAND [OPTIONS]

Commands:
  record          Run the oracle for each unit that has no current expected result, and
                  store the result when a second run agrees.
  run             Run Weavon for each unit and compare with the expected results.
  verify-oracle   Run the oracle again and check that the expected results are current.
  show UNIT_ID    Run one unit and print the expected result and the Weavon result.

Options:
  --filter TEXT       Use only the units whose identifier contains TEXT. Repeat for more.
  --files             Use only units that capture work-folder changes.
  --all               record and verify-oracle: run the oracle again for each unit.
  --register-oracle   record: declare the oracle program as the official oracle in
                      spec/inventory/oracle.json (its version and SHA-256), then record.
  --weavon PATH       The Weavon program. Default: target/debug/weavon (weavon.exe on Windows).
  --oracle PATH       The oracle program. Default: the WEAVON_ORACLE_PANDOC environment variable.
                      run and show read the data files that a case names in
                      oracle_data from it. Without it, those units are skipped.
  --allow-writer-skips N
                      run and verify-oracle: fail when more than N write units have no
                      document tree of the oracle. Default: 0. With N skipped units or
                      fewer, --update-baseline and --matrix write their files without the
                      skipped units. A skipped unit that is in the --baseline file still
                      fails the run.
  --baseline FILE     run: fail when a unit in FILE does not pass.
  --update-baseline   run: write the passing units to the baseline file.
  --matrix FILE       run: write the capability matrix to FILE. Needs --baseline.
  --report FILE       run: write the result of each unit to FILE. Default: target/harness/report.json.
  --jobs N            The number of programs to run at the same time. The oracle runs at most 2 times.
  --timeout SECONDS   The wall-time limit for the run of one unit. Default: 600.
  --root DIR          The repository root. Default: the current directory.

record and verify-oracle need the oracle: the Pandoc binary that
spec/inventory/oracle.json declares. run and show fail when a stored result
was recorded by a different oracle version.
";

#[derive(Debug, PartialEq, Eq)]
enum Selection {
    Exact(String),
    Filters(Vec<String>),
}

#[derive(Debug)]
struct Config {
    command: String,
    selection: Selection,
    files_only: bool,
    all: bool,
    register_oracle: bool,
    allow_writer_skips: usize,
    weavon: Option<PathBuf>,
    oracle: Option<PathBuf>,
    baseline: Option<PathBuf>,
    update_baseline: bool,
    matrix: Option<PathBuf>,
    report: Option<PathBuf>,
    jobs: usize,
    timeout: Duration,
    root: PathBuf,
}

impl Config {
    fn whole_suite(&self) -> bool {
        matches!(&self.selection, Selection::Filters(filters) if filters.is_empty())
            && !self.files_only
    }

    fn selects(&self, id: &str) -> bool {
        match &self.selection {
            Selection::Exact(unit_id) => unit_id == id,
            Selection::Filters(filters) => {
                filters.is_empty() || filters.iter().any(|f| id.contains(f))
            }
        }
    }
}

fn parse_config(args: &[String]) -> Result<Config, String> {
    let mut config = Config {
        command: args.first().cloned().ok_or("no command")?,
        selection: Selection::Filters(Vec::new()),
        files_only: false,
        all: false,
        register_oracle: false,
        allow_writer_skips: 0,
        weavon: None,
        oracle: None,
        baseline: None,
        update_baseline: false,
        matrix: None,
        report: None,
        jobs: std::thread::available_parallelism().map_or(4, usize::from),
        timeout: Duration::from_secs(exec::DEFAULT_WALL_SECONDS),
        root: PathBuf::from("."),
    };
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        let mut value = || rest.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--filter" => {
                let filter = value()?;
                if let Selection::Filters(filters) = &mut config.selection {
                    filters.push(filter);
                }
            }
            "--files" => config.files_only = true,
            "--all" => config.all = true,
            "--register-oracle" => config.register_oracle = true,
            "--allow-writer-skips" => {
                config.allow_writer_skips = value()?
                    .parse()
                    .map_err(|_| "--allow-writer-skips needs a number")?;
            }
            "--weavon" => config.weavon = Some(PathBuf::from(value()?)),
            "--oracle" => config.oracle = Some(PathBuf::from(value()?)),
            "--baseline" => config.baseline = Some(PathBuf::from(value()?)),
            "--update-baseline" => config.update_baseline = true,
            "--matrix" => config.matrix = Some(PathBuf::from(value()?)),
            "--report" => config.report = Some(PathBuf::from(value()?)),
            "--jobs" => {
                config.jobs = value()?.parse().map_err(|_| "--jobs needs a number")?;
            }
            "--timeout" => {
                let seconds: u64 = value()?.parse().map_err(|_| "--timeout needs a number")?;
                config.timeout = Duration::from_secs(seconds);
            }
            "--root" => config.root = PathBuf::from(value()?),
            other
                if !other.starts_with('-') && matches!(config.selection, Selection::Filters(_)) =>
            {
                config.selection = Selection::Exact(other.to_owned());
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if config.oracle.is_none() {
        config.oracle = std::env::var_os("WEAVON_ORACLE_PANDOC")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
    }
    if config.register_oracle && config.command != "record" {
        return Err("--register-oracle works only with record".to_owned());
    }
    config.jobs = config.jobs.max(1);
    Ok(config)
}

/// The largest number of oracle processes that run at the same time, because of the memory of the machine.
const MAX_ORACLE_JOBS: usize = 2;

struct Session {
    config: Config,
    units: Vec<Unit>,
    expected: BTreeMap<String, ExpectedFile>,
    expected_dir: PathBuf,
    scratch: Scratch,
    oracle_data_dirs: BTreeMap<Vec<String>, PathBuf>,
}

impl Session {
    fn open(config: Config) -> Result<Session, String> {
        let conformance = config.root.join("conformance");
        let mut units =
            cases::load_units(&conformance.join("cases"), &conformance.join("fixtures"))?;
        if let Selection::Exact(id) = &config.selection
            && !units.iter().any(|unit| unit.id == *id)
        {
            return Err(format!("there is no unit with the identifier {id}"));
        }
        units.retain(|unit| {
            config.selects(&unit.id) && (!config.files_only || unit.capture_files.is_some())
        });
        let expected_dir = conformance.join("expected");
        let mut expected = BTreeMap::new();
        for unit in &units {
            if !expected.contains_key(&unit.file_key) {
                expected.insert(
                    unit.file_key.clone(),
                    cases::load_expected(&expected_dir, &unit.file_key)?,
                );
            }
        }
        Ok(Session {
            config,
            units,
            expected,
            expected_dir,
            scratch: Scratch::new()?,
            oracle_data_dirs: BTreeMap::new(),
        })
    }

    fn oracle_jobs(&self) -> usize {
        self.config.jobs.min(MAX_ORACLE_JOBS)
    }

    fn work_dir(&self, worker: usize) -> PathBuf {
        self.scratch.path().join(format!("w{worker}"))
    }

    fn oracle(&self) -> Result<Program, String> {
        let binary = self
            .config
            .oracle
            .clone()
            .ok_or_else(|| {
                format!("set WEAVON_ORACLE_PANDOC or --oracle to the program that {DECLARED_ORACLE} declares")
            })?;
        Ok(Program {
            binary,
            timeout: self.config.timeout,
            ghcrts: Some(exec::ORACLE_GHCRTS),
            #[cfg(unix)]
            launcher: exec::Launcher::from_env()?,
        })
    }

    fn weavon(&self) -> Result<Program, String> {
        let binary = match &self.config.weavon {
            Some(path) => path.clone(),
            None => default_weavon(
                &self.config.root,
                std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from),
                std::env::consts::EXE_SUFFIX,
            ),
        };
        let binary = fs::canonicalize(&binary).map_err(|e| {
            format!(
                "{}: {e}. Build Weavon first: cargo build -p weavon-cli",
                binary.display()
            )
        })?;
        #[cfg(windows)]
        let binary = exec::named_pandoc(&binary, &self.scratch.path().join("bin"))?;
        Ok(Program {
            binary,
            timeout: self.config.timeout,
            ghcrts: None,
            #[cfg(unix)]
            launcher: exec::Launcher::from_env()?,
        })
    }

    /// Returns the stored oracle result of a unit, also when it is out of date.
    fn stored(&self, unit: &Unit) -> Option<&Outcome> {
        self.expected.get(&unit.file_key)?.units.get(&unit.local_id)
    }

    /// Returns the standard input of a unit, or `None` when the unit cannot run.
    ///
    /// A write unit cannot run when the oracle has no document tree for its case.
    fn stdin(&self, unit: &Unit) -> Option<Vec<u8>> {
        match &unit.stdin {
            Stdin::Bytes(bytes) => Some(bytes.clone()),
            Stdin::OracleTree => {
                let read = self
                    .expected
                    .get(&unit.file_key)?
                    .units
                    .get(&unit.read_unit_id())?;
                (read.exit == 0).then(|| read.stdout_bytes()).flatten()
            }
        }
    }

    /// Returns why a unit cannot run, for a unit whose `stdin` is `None`.
    fn skip_cause(&self, unit: &Unit) -> String {
        let read_id = unit.read_unit_id();
        match self
            .expected
            .get(&unit.file_key)
            .and_then(|file| file.units.get(&read_id))
        {
            Some(read) => format!(
                "the oracle exits with code {} for the read unit {}/{read_id}, so it has no document tree",
                read.exit, unit.file_key
            ),
            None => format!(
                "the read unit {}/{read_id} has no stored oracle result",
                unit.file_key
            ),
        }
    }

    /// Returns the stored oracle result of a unit when it belongs to the current input of the unit.
    fn current(&self, unit: &Unit, stdin: &[u8]) -> Option<&Outcome> {
        self.stored(unit)
            .filter(|outcome| outcome.is_record_of(unit, stdin))
    }

    /// Fails when a stored result file was recorded by an oracle version other
    /// than the declared one, so that a move to a new Pandoc version cannot
    /// pass with the results of the old version.
    fn require_declared_oracle(&self) -> Result<(), String> {
        let declared = DeclaredOracle::load(&self.config.root)?;
        let stale: Vec<String> = self
            .expected
            .iter()
            .filter(|(_, file)| !file.units.is_empty() && file.oracle != declared.version)
            .map(|(key, file)| format!("  conformance/expected/{key}.json ({})", file.oracle))
            .collect();
        if stale.is_empty() {
            return Ok(());
        }
        Err(format!(
            "{} stored result files were recorded by an oracle other than the declared {} ({}):\n{}\nRecord them again with the declared oracle: weavon-harness record",
            stale.len(),
            declared.version,
            oracle::DECLARED_ORACLE,
            stale.join("\n")
        ))
    }

    /// Returns the stored oracle result of a unit only when its input
    /// fingerprint AND its file's recorded oracle version both match.
    fn current_for_oracle(
        &self,
        unit: &Unit,
        stdin: &[u8],
        oracle_version: &str,
    ) -> Option<&Outcome> {
        let file = self.expected.get(&unit.file_key)?;
        if file.oracle != oracle_version {
            return None;
        }
        file.units
            .get(&unit.local_id)
            .filter(|outcome| outcome.is_record_of(unit, stdin))
    }
}

fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    text.push('\n');
    fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Runs the `weavon-harness` program. `args` does not include the program name.
pub fn cli_main(args: &[String]) -> ExitCode {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{USAGE}");
        return ExitCode::from(if args.is_empty() { 2 } else { 0 });
    }
    let outcome = parse_config(args).and_then(|config| {
        let command = config.command.clone();
        let session = Session::open(config)?;
        match command.as_str() {
            "record" => record(session),
            "run" => run(session),
            "verify-oracle" => verify_oracle(session),
            "show" => show(session),
            other => Err(format!("unknown command {other}")),
        }
    });
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(message) => {
            eprintln!("weavon-harness: {message}");
            ExitCode::from(2)
        }
    }
}

/// The debug build of Weavon under the Cargo target directory `target`, or
/// under `root/target` when `target` is `None` or empty. `suffix` is the
/// executable suffix of the platform: `.exe` on Windows, empty elsewhere.
fn default_weavon(root: &Path, target: Option<PathBuf>, suffix: &str) -> PathBuf {
    target
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| root.join("target"))
        .join("debug")
        .join(format!("weavon{suffix}"))
}

#[cfg(test)]
mod tests;
