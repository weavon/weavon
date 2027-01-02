//! Comparisons of a format crate with the oracle, for its `oracle_parity` tests.

use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::{Pandoc, json};

/// The result of a test that can stop with an error.
pub type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The time after which a run of a program stops.
const LIMIT: Duration = Duration::from_secs(60);

/// Reads a text in a format.
pub type ReadText = fn(&str, &str) -> weavon_core::Result<Pandoc>;

/// The path in an environment variable that a parity test needs.
pub fn env_path(key: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(key).unwrap_or_else(|| {
        panic!("Set {key} in the environment (for example WEAVON_ORACLE_PANDOC)")
    }))
}

/// The folder with the test files of Pandoc.
pub fn suite_dir() -> PathBuf {
    env_path("WEAVON_PANDOC_SRC").join("test")
}

/// The root folder of the repository.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A command of the oracle that runs in `dir`.
pub fn oracle_command(args: &[&str], dir: &Path) -> Command {
    let mut command = Command::new(env_path("WEAVON_ORACLE_PANDOC"));
    command.args(args).current_dir(dir);
    command
}

fn wait_with_limit(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return Some(status);
        }
        if started.elapsed() > limit {
            child.kill().unwrap();
            child.wait().unwrap();
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Runs a command with `input` as its standard input, and stops it after `limit`.
pub fn run_with_limit(command: &mut Command, input: impl AsRef<[u8]>, limit: Duration) -> Output {
    fn read_all(mut pipe: impl Read) -> Vec<u8> {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).unwrap();
        bytes
    }
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let input = input.as_ref();
    std::thread::scope(|scope| {
        let send = scope.spawn(move || stdin.write_all(input));
        let stdout = scope.spawn(move || read_all(stdout));
        let stderr = scope.spawn(move || read_all(stderr));
        let status = wait_with_limit(&mut child, limit)
            .unwrap_or_else(|| panic!("no result after {limit:?} from {command:?}"));
        // A program that fails can stop before it reads its input.
        match send.join().unwrap() {
            Err(error) if status.success() || error.kind() != ErrorKind::BrokenPipe => {
                panic!("{error}")
            }
            _ => {}
        }
        let (stdout, stderr) = (stdout.join().unwrap(), stderr.join().unwrap());
        Output {
            status,
            stdout,
            stderr,
        }
    })
}

/// Runs a command with `input` as its standard input, and stops it after `LIMIT`.
pub fn run(command: &mut Command, input: impl AsRef<[u8]>) -> Output {
    run_with_limit(command, input, LIMIT)
}

/// Runs the oracle in `dir`, stopping it after `limit`.
pub fn oracle_with_limit(
    args: &[&str],
    input: impl AsRef<[u8]>,
    dir: &Path,
    limit: Duration,
) -> Output {
    run_with_limit(&mut oracle_command(args, dir), input, limit)
}

/// Runs the oracle in `dir`.
pub fn oracle(args: &[&str], input: impl AsRef<[u8]>, dir: &Path) -> Output {
    oracle_with_limit(args, input, dir, LIMIT)
}

/// Checks that `--version` succeeded with empty stderr and the declared Pandoc version.
pub fn check_version_output(output: &Output) -> TestResult<()> {
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!("{}: {message}", output.status)).into());
    }
    if !output.stderr.is_empty() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!("unexpected stderr: {message}")).into());
    }
    let version = String::from_utf8(output.stdout.clone())?;
    let declared = format!("pandoc {}", weavon_core::PANDOC_VERSION);
    if version.lines().next() != Some(declared.as_str()) {
        return Err(io::Error::other(format!(
            "expected {declared:?}, got {:?}",
            version.lines().next()
        ))
        .into());
    }
    Ok(())
}

/// Fails when the oracle is not the declared version of Pandoc or writes to stderr.
pub fn assert_version() {
    let output = oracle_with_limit(&["--version"], "", &root(), Duration::from_secs(15));
    check_version_output(&output).unwrap();
}

/// The bytes of a run that must succeed.
pub fn success_bytes(output: Output) -> Vec<u8> {
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {message}", output.status);
    output.stdout
}

/// The standard output of a run that must succeed.
pub fn success(output: Output) -> TestResult<String> {
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!("{}: {message}", output.status)).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// The standard output of the oracle with a custom deadline, which must succeed.
pub fn oracle_text_with_limit(
    args: &[&str],
    input: impl AsRef<[u8]>,
    dir: &Path,
    limit: Duration,
) -> TestResult<String> {
    success(oracle_with_limit(args, input, dir, limit))
}

/// The standard output of the oracle, which must succeed.
pub fn oracle_text(args: &[&str], input: impl AsRef<[u8]>, dir: &Path) -> TestResult<String> {
    oracle_text_with_limit(args, input, dir, LIMIT)
}

/// The document that the oracle reads from `input`.
pub fn oracle_document(format: &str, input: impl AsRef<[u8]>, dir: &Path) -> TestResult<Pandoc> {
    let text = oracle_text(&["-f", format, "-t", "json"], input, dir)?;
    Ok(json::from_json(&text)?)
}

/// A command case of the Pandoc test folder.
#[derive(Deserialize)]
pub struct CommandCase {
    /// The file and the number of the case.
    pub id: String,
    /// The arguments after the program name.
    pub args: Vec<String>,
    /// The standard input.
    pub stdin: String,
    /// The recorded standard output.
    pub expected: String,
}

impl CommandCase {
    /// The arguments as text slices.
    pub fn args(&self) -> Vec<&str> {
        self.args.iter().map(String::as_str).collect()
    }

    /// The argument after `flag`.
    pub fn option(&self, flag: &str) -> Option<&str> {
        let at = self.args.iter().position(|arg| arg == flag)?;
        self.args.get(at + 1).map(String::as_str)
    }
}

/// The command cases for which a Python expression over `case` and `args` is true.
pub fn command_cases(filter: &str) -> Vec<CommandCase> {
    let script = format!(
        r#"
import json, re, shlex, sys
sys.path.insert(0, "tools/pandoc-testsuite")
import suite
found = suite.Discovery()
suite.discover_commands(sys.argv[1], found)
result = []
for case in found.cases:
    args = shlex.split(case.command)
    if ({filter}):
        result.append(dict(id=case.id, args=args[1:], stdin=case.stdin, expected=case.expected))
print(json.dumps(result))
"#
    );
    let mut python = Command::new("python3");
    python.args(["-B", "-c", &script]).arg(suite_dir());
    let found = success(run(python.current_dir(root()), "")).unwrap();
    serde_json::from_str(&found).unwrap()
}

/// The first place where two JSON values differ.
pub fn json_difference(expected: &Value, actual: &Value) -> Option<String> {
    difference_at(expected, actual, "$")
}

fn difference_at(expected: &Value, actual: &Value, path: &str) -> Option<String> {
    if expected == actual {
        return None;
    }
    let inner = match (expected, actual) {
        (Value::Array(a), Value::Array(b)) => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(i, (a, b))| difference_at(a, b, &format!("{path}[{i}]"))),
        (Value::Object(a), Value::Object(b)) if a.get("t") == b.get("t") => a
            .iter()
            .find_map(|(key, a)| difference_at(a, b.get(key)?, &format!("{path}.{key}"))),
        _ => None,
    };
    let brief = |value: &Value| value.to_string().chars().take(250).collect::<String>();
    inner.or_else(|| {
        Some(format!(
            "{path} expected {}, got {}",
            brief(expected),
            brief(actual)
        ))
    })
}

/// The first line where two outputs differ.
pub fn text_difference(expected: impl AsRef<[u8]>, actual: impl AsRef<[u8]>) -> Option<String> {
    let (expected, actual) = (expected.as_ref(), actual.as_ref());
    if expected == actual {
        return None;
    }
    let [expected, actual] = [expected, actual].map(String::from_utf8_lossy);
    let (mut a, mut b) = (expected.split('\n'), actual.split('\n'));
    for line in 1.. {
        match (a.next(), b.next()) {
            (None, None) => break,
            (a, b) if a != b => {
                let brief =
                    |line: Option<&str>| line.map(|s| s.chars().take(250).collect::<String>());
                let (a, b) = (brief(a), brief(b));
                return Some(format!("line {line} expected {a:?}, got {b:?}"));
            }
            _ => {}
        }
    }
    Some("the bytes differ".into())
}

/// An error that holds the difference, if there is one.
pub fn agree(difference: Option<String>) -> TestResult {
    match difference {
        Some(difference) => Err(io::Error::other(difference).into()),
        None => Ok(()),
    }
}

/// Prints a difference. True when there is none.
pub fn passes(name: &str, difference: Option<String>) -> bool {
    if let Some(difference) = &difference {
        eprintln!("{name}: {difference}");
    }
    difference.is_none()
}

/// The entries where two archives differ, except each entry that `skip` names.
pub fn archive_differences(
    label: &str,
    actual: &[u8],
    expected: &[u8],
    skip: impl Fn(&str) -> bool,
) -> Vec<String> {
    let open = |bytes| Archive::open(bytes, ArchiveLimits::default()).unwrap();
    let (mut a, mut b) = (open(actual), open(expected));
    let names = |archive: &Archive<'_>| -> Vec<String> {
        archive
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    let (ours, names) = (names(&a), names(&b));
    let mut differences = Vec::new();
    if ours != names {
        differences.push(format!(
            "{label}: entries\n  weavon {ours:?}\n  pandoc {names:?}"
        ));
    }
    for name in names.iter().filter(|name| !skip(name)) {
        let Some(actual) = a.read(name).unwrap() else {
            continue;
        };
        let expected = b.read(name).unwrap().unwrap();
        if let Some(difference) = text_difference(expected, actual) {
            differences.push(format!("{label}: {name} {difference}"));
        }
    }
    differences
}

/// Prints the number of passed cases, and fails when a case failed.
pub fn assert_no_failures(group: &str, count: usize, failures: &[String]) {
    eprintln!("{group}: {}/{count}", count - failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The first place where a document differs from a JSON document of the oracle.
pub fn document_difference(expected: &str, actual: &Pandoc) -> Option<String> {
    let actual_json = json::to_json(actual);
    // The JSON parser refuses a deep document, so compare the text first.
    if expected.trim_end() == actual_json {
        return None;
    }
    if let Ok(expected_doc) = json::from_json_with_limit(expected, 1024)
        && expected_doc == *actual
    {
        return None;
    }
    serde_json::from_str::<Value>(expected)
        .ok()
        .zip(serde_json::from_str::<Value>(&actual_json).ok())
        .and_then(|(expected, actual)| json_difference(&expected, &actual))
        .or_else(|| {
            Some(
                text_difference(expected.trim_end(), &actual_json)
                    .unwrap_or_else(|| "documents differ".into()),
            )
        })
}

/// Compares a read document, or the error of the reader, with a run of the oracle.
pub fn check_read(
    read: ReadText,
    format: &str,
    input: &str,
    exit: i32,
    stdout: &[u8],
    stderr: &[u8],
) -> Option<String> {
    match read(input, format) {
        Ok(doc) if exit == 0 && stderr.is_empty() => {
            document_difference(std::str::from_utf8(stdout).unwrap(), &doc)
        }
        Err(error) if error.exit_code() == exit && stdout.is_empty() => {
            text_difference(stderr, format!("{error}\n"))
        }
        Ok(_) => Some(format!("Weavon returned a document. Oracle exit {exit}")),
        Err(error) => Some(format!(
            "{error} (exit {}) vs oracle exit {exit}",
            error.exit_code()
        )),
    }
}

/// Compares the document of `input` with the result of the oracle, which `check_read` takes.
pub fn check_oracle(read: ReadText, format: &str, input: &str, dir: &Path) -> Option<String> {
    let run = oracle(&["-f", format, "-t", "json"], input, dir);
    let exit = run.status.code().unwrap();
    check_read(read, format, input, exit, &run.stdout, &run.stderr)
}

/// The identifier, the input and the recorded unit of each reader case of a format.
pub fn recorded_cases(format: &str) -> Vec<(String, String, Value)> {
    let file = |folder: &str, kind: &str| {
        let path = format!("conformance/{folder}/reader-baseline/{format}.{kind}");
        std::fs::read_to_string(root().join(path)).unwrap()
    };
    let cases: toml::Table = file("cases", "toml").parse().unwrap();
    let cases = cases["case"].as_array().unwrap();
    let expected: Value = serde_json::from_str(&file("expected", "json")).unwrap();
    assert_eq!(cases.len(), 40);
    assert_eq!(expected["units"].as_object().unwrap().len(), cases.len());
    let case = |case: &toml::Value| {
        let [id, input] = ["id", "input"].map(|key| case[key].as_str().unwrap().to_owned());
        let unit = expected["units"][format!("{id}#read")].clone();
        (id, input, unit)
    };
    cases.iter().map(case).collect()
}

/// Checks the recorded reader cases of a format.
pub fn assert_replay(read: ReadText, format: &str) {
    let cases = recorded_cases(format);
    let mut failures = Vec::new();
    for (id, input, unit) in &cases {
        let exit = i32::try_from(unit["exit"].as_i64().unwrap()).unwrap();
        let [stdout, stderr] = ["stdout", "stderr"].map(|key| unit[key].as_str().unwrap());
        let (stdout, stderr) = (stdout.as_bytes(), stderr.as_bytes());
        if let Some(diff) = check_read(read, format, input, exit, stdout, stderr) {
            failures.push(format!("{id} {diff}"));
        }
    }
    assert_no_failures(format, cases.len(), &failures);
}

/// The text after the command line removes each carriage return and expands each tab.
pub fn expand_tabs(input: &str) -> String {
    let mut text = String::new();
    let mut column = 0;
    for ch in input.chars().filter(|ch| *ch != '\r') {
        let width = if ch == '\t' { 4 - column % 4 } else { 1 };
        text.extend(std::iter::repeat_n(
            if ch == '\t' { ' ' } else { ch },
            width,
        ));
        column = if ch == '\n' { 0 } else { column + width };
    }
    text
}

/// Checks documents of the corpus.
pub fn assert_corpus(read: ReadText, format: &str, names: &[&str]) {
    let folder = env_path("WEAVON_CORPUS");
    let check = |name: &&str| {
        let input = std::fs::read_to_string(folder.join(name)).unwrap();
        check_oracle(read, format, &input, &root()).map(|diff| format!("{name} {diff}"))
    };
    let failures: Vec<String> = names.iter().filter_map(check).collect();
    assert_no_failures("Corpus documents", names.len(), &failures);
}

/// Checks the `count` command cases of the Pandoc test folder that read one of `formats`.
pub fn assert_commands(read: ReadText, formats: &str, count: usize) {
    let suite = suite_dir();
    let filter = format!(r#""-f" in args and args[args.index("-f") + 1] in {formats:?}.split()"#);
    let cases = command_cases(&filter);
    assert_eq!(cases.len(), count);
    let check = |case: &CommandCase| {
        let (id, format) = (&case.id, case.option("-f").unwrap());
        if let Some(diff) = check_oracle(read, format, &case.stdin, &suite) {
            return Some(format!("{id} {diff}"));
        }
        let doc = json::to_json(&read(&case.stdin, format).unwrap());
        let target = case.option("-t").unwrap();
        // Use the oracle writer because these reader crates have no writer dependencies.
        let run = oracle(&["-f", "json", "-t", target], doc, &suite);
        let same =
            run.status.success() && run.stderr.is_empty() && run.stdout == case.expected.as_bytes();
        (!same).then(|| format!("{id} {target} output differs"))
    };
    let failures: Vec<String> = cases.iter().filter_map(check).collect();
    assert_no_failures("Command cases", count, &failures);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_difference_detects_reordered_metadata_keys() {
        let a = r#"{"pandoc-api-version":[1,24],"meta":{"z":{"t":"MetaString","c":"x"},"a":{"t":"MetaString","c":"x"}},"blocks":[]}"#;
        let b = r#"{"pandoc-api-version":[1,24],"meta":{"a":{"t":"MetaString","c":"x"},"z":{"t":"MetaString","c":"x"}},"blocks":[]}"#;
        let got = json::from_json(b).unwrap();
        assert_ne!(json::from_json(a).unwrap(), got);
        assert!(document_difference(a, &got).is_some());

        let spaced = r#"{ "pandoc-api-version": [1, 24], "meta": { "a": { "t": "MetaString", "c": "x" }, "z": { "t": "MetaString", "c": "x" } }, "blocks": [] }"#;
        assert_eq!(document_difference(spaced, &got), None);
    }

    #[cfg(unix)]
    #[test]
    fn check_version_output_rejects_nonempty_stderr() {
        use std::os::unix::process::ExitStatusExt;

        let declared = format!("pandoc {}\n", weavon_core::PANDOC_VERSION);
        let ok = Output {
            status: ExitStatus::from_raw(0),
            stdout: declared.as_bytes().to_vec(),
            stderr: Vec::new(),
        };
        assert!(check_version_output(&ok).is_ok());

        let noisy = Output {
            status: ExitStatus::from_raw(0),
            stdout: declared.as_bytes().to_vec(),
            stderr: b"warning\n".to_vec(),
        };
        assert!(check_version_output(&noisy).is_err());

        let wrong_version = Output {
            status: ExitStatus::from_raw(0),
            stdout: b"pandoc 0.0\n".to_vec(),
            stderr: Vec::new(),
        };
        assert!(check_version_output(&wrong_version).is_err());
    }

    #[cfg(unix)]
    #[test]
    #[should_panic(expected = "no result after")]
    fn run_with_limit_enforces_short_deadline() {
        let mut command = Command::new("sleep");
        command.arg("60");
        let _ = run_with_limit(&mut command, "", Duration::from_millis(50));
    }
}
