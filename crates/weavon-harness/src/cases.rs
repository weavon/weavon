//! Loading of case files and expected results.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::compare::{Archive, ZIP_MAGIC, read_archive};
use crate::files::{CaptureFiles, FileChanges, FileState};

/// One case file: defaults and a list of cases.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaseFile {
    from: Option<String>,
    to: Option<Vec<String>>,
    #[serde(default)]
    args: Vec<String>,
    capture_files: Option<CaptureFiles>,
    reader_error: Option<bool>,
    #[serde(default, rename = "case")]
    cases: Vec<CaseDef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaseDef {
    id: String,
    input: Option<String>,
    input_file: Option<String>,
    from: Option<String>,
    to: Option<Vec<String>>,
    args: Option<Vec<String>>,
    cmd: Option<Vec<String>>,
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    unset_env: Vec<String>,
    capture_files: Option<CaptureFiles>,
    /// The reader rejects the input, so the case has no write units.
    reader_error: Option<bool>,
    #[serde(default)]
    covers: Vec<String>,
    #[serde(default)]
    oracle_data: Vec<String>,
}

/// What a unit checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UnitKind {
    /// The reader: `-f FROM -t json`. The comparison is on the document tree.
    Read,
    /// The writer: `-f json -t TO`, with the tree from the oracle as input.
    Write,
    /// The full conversion: `-f FROM -t TO`.
    EndToEnd,
    /// A command line that the case gives in full.
    Command,
}

/// Where the standard input of a unit comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stdin {
    /// These bytes.
    Bytes(Vec<u8>),
    /// The standard output of the oracle for the read unit of the same case.
    OracleTree,
}

/// One comparison between Weavon and the oracle.
#[derive(Debug, Clone)]
pub(crate) struct Unit {
    /// The full identifier: `SUITE/FILE/CASE#UNIT`.
    pub id: String,
    /// The case file key: `SUITE/FILE`.
    pub file_key: String,
    /// The identifier in the case file: `CASE#UNIT`.
    pub local_id: String,
    /// What the unit checks.
    pub kind: UnitKind,
    /// The command-line arguments.
    pub args: Vec<String>,
    /// The standard input.
    pub stdin: Stdin,
    /// Additional files for the working directory.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Additional environment variables.
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) unset_env: Vec<String>,
    pub(crate) capture_files: Option<CaptureFiles>,
    /// The contents of the files in `conformance/fixtures/` that the
    /// arguments name, by argument value. The run copies these files into
    /// the work directory.
    pub(crate) fixtures: BTreeMap<String, Vec<u8>>,
    /// The input format without extension changes, when the case names one.
    pub from: Option<String>,
    /// The output format without extension changes, when the case names one.
    pub to: Option<String>,
    /// The capabilities that the unit covers, for example `ext:smart`.
    pub covers: Vec<String>,
    /// The case says that the reader rejects the input. Such a case has no
    /// write units, and its read unit fails when the oracle accepts the input.
    pub reader_error: bool,
    /// The data files of the oracle that Weavon gets with `--data-dir`.
    /// They are not part of the input, so they do not change the fingerprint.
    /// A read unit has none, because the document tree uses no data file.
    pub(crate) oracle_data: Vec<String>,
}

impl Unit {
    /// A unit with data files of the oracle writes parts of them to stdout,
    /// and their licence does not permit them in the repository. Its stored
    /// result keeps only a digest of stdout.
    pub(crate) fn keeps_stdout_digest(&self) -> bool {
        !self.oracle_data.is_empty()
    }

    /// Returns a value that changes when the command line, the standard input,
    /// the files or the environment variables of the unit change. A stored
    /// result with a different value is out of date.
    pub(crate) fn fingerprint(&self, stdin: &[u8]) -> String {
        let mut hash = Fnv::default();
        for arg in &self.args {
            hash.field(arg.as_bytes());
        }
        hash.field(b"\0stdin");
        hash.field(stdin);
        for (name, contents) in &self.files {
            hash.field(name.as_bytes());
            hash.field(contents);
        }
        if let Some(capture) = &self.capture_files {
            hash.field(b"\0capture-files");
            for path in &capture.zip {
                hash.field(path.as_bytes());
            }
        }
        // Only units with one of these parts hash it, so other fingerprints stay valid.
        if !self.fixtures.is_empty() {
            hash.field(b"\0fixtures");
            for (name, contents) in &self.fixtures {
                hash.field(name.as_bytes());
                hash.field(contents);
            }
        }
        if !self.env.is_empty() {
            hash.field(b"\0env");
            for (name, value) in &self.env {
                hash.field(name.as_bytes());
                hash.field(value.as_bytes());
            }
        }
        if !self.unset_env.is_empty() {
            hash.field(b"\0unset-env");
            for name in &self.unset_env {
                hash.field(name.as_bytes());
            }
        }
        format!("{:016x}", hash.0)
    }

    pub(crate) fn reads_the_clock(&self) -> bool {
        self.unset_env
            .iter()
            .any(|name| name == "SOURCE_DATE_EPOCH")
    }

    /// The local identifier of the read unit of the same case.
    pub(crate) fn read_unit_id(&self) -> String {
        let case = self.local_id.split('#').next().unwrap_or(&self.local_id);
        format!("{case}#read")
    }
}

const UNSETTABLE: [&str; 4] = ["SOURCE_DATE_EPOCH", "TZ", "LANG", "LC_ALL"];

fn is_same_variable(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// The prefix of an argument that names a fixture file.
pub(crate) const FIXTURE_PREFIX: &str = "conformance/fixtures/";

/// Returns the value of an argument: the part after `=` of a long option, or
/// the whole argument.
pub(crate) fn arg_value(arg: &str) -> &str {
    if arg.starts_with("--") {
        arg.split_once('=').map_or(arg, |(_, value)| value)
    } else {
        arg
    }
}

/// Reads the fixture files that the arguments name. A file that cannot be
/// read is left out: the run reports it.
fn read_fixtures(args: &[String], fixtures_dir: &Path) -> BTreeMap<String, Vec<u8>> {
    args.iter()
        .filter_map(|arg| {
            let value = arg_value(arg);
            let name = value.strip_prefix(FIXTURE_PREFIX)?;
            let contents = fs::read(fixtures_dir.join(name)).ok()?;
            Some((value.to_owned(), contents))
        })
        .collect()
}

fn base_format(spec: &str) -> String {
    let end = spec.find(['+', '-']).unwrap_or(spec.len());
    spec[..end].to_owned()
}

/// Adds the extension changes of a format specification to the capability tags.
fn extension_tags(spec: &str, covers: &mut Vec<String>) {
    let base = base_format(spec);
    let mut rest = &spec[base.len()..];
    while !rest.is_empty() {
        let body = &rest[1..];
        let end = body.find(['+', '-']).unwrap_or(body.len());
        covers.push(format!("ext:{}", &body[..end]));
        rest = &body[end..];
    }
}

/// Adds the long options of an argument list to the capability tags.
fn option_tags(args: &[String], covers: &mut Vec<String>) {
    for arg in args {
        if let Some(long) = arg.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);
            if !name.is_empty() {
                covers.push(format!("opt:{name}"));
            }
        }
    }
}

fn is_sidecar(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("._"))
}

fn collect_case_files(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        if is_sidecar(&path) {
            continue;
        }
        if path.is_dir() {
            collect_case_files(&path, found)?;
        } else if path.extension().is_some_and(|ext| ext == "toml") {
            found.push(path);
        }
    }
    Ok(())
}

/// Loads each unit from the case files under `cases_dir`.
///
/// `fixtures_dir` holds the files that `input_file` names.
pub(crate) fn load_units(cases_dir: &Path, fixtures_dir: &Path) -> Result<Vec<Unit>, String> {
    let mut files = Vec::new();
    collect_case_files(cases_dir, &mut files)?;
    files.sort();

    let mut units = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(cases_dir)
            .unwrap_or(&path)
            .with_extension("");
        let file_key = relative.to_string_lossy().replace('\\', "/");
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let case_file: CaseFile =
            toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut seen = std::collections::BTreeSet::new();
        for case in &case_file.cases {
            if case.id.contains('#') || case.id.is_empty() {
                return Err(format!(
                    "{}: case id '{}' is not valid",
                    path.display(),
                    case.id
                ));
            }
            if !seen.insert(case.id.clone()) {
                return Err(format!(
                    "{}: case id '{}' occurs twice",
                    path.display(),
                    case.id
                ));
            }
            expand_case(&case_file, case, &file_key, fixtures_dir, &mut units)
                .map_err(|e| format!("{}: case '{}': {e}", path.display(), case.id))?;
        }
    }
    Ok(units)
}

fn expand_case(
    file: &CaseFile,
    case: &CaseDef,
    file_key: &str,
    fixtures_dir: &Path,
    units: &mut Vec<Unit>,
) -> Result<(), String> {
    let input = match (&case.input, &case.input_file) {
        (Some(_), Some(_)) => return Err("give 'input' or 'input_file', not both".to_owned()),
        (Some(text), None) => text.clone().into_bytes(),
        (None, Some(name)) => {
            let relative = Path::new(name);
            let inside = relative
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)));
            if name.is_empty() || !inside {
                return Err(format!(
                    "input_file '{name}' is not a path in the fixtures directory"
                ));
            }
            let path = fixtures_dir.join(name);
            fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?
        }
        (None, None) => Vec::new(),
    };
    let files: BTreeMap<String, Vec<u8>> = case
        .files
        .iter()
        .map(|(name, text)| (name.clone(), text.clone().into_bytes()))
        .collect();
    let extra_args: Vec<String> = case.args.clone().unwrap_or_else(|| file.args.clone());
    let capture_files = case.capture_files.as_ref().or(file.capture_files.as_ref());
    let reader_error = case.reader_error.or(file.reader_error).unwrap_or(false);
    if let Some(capture) = capture_files {
        for path in &capture.zip {
            if path.contains('\\')
                || path.split('/').any(|part| matches!(part, "" | "." | ".."))
                || !Path::new(path)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
            {
                return Err(format!("ZIP output '{path}' is not a work-folder path"));
            }
        }
    }
    if let Some(name) = case.unset_env.iter().find(|name| {
        !UNSETTABLE.contains(&name.as_str())
            || case.env.keys().any(|key| is_same_variable(key, name))
    }) {
        return Err(format!(
            "unset_env '{name}' is not one of {}, or 'env' sets it",
            UNSETTABLE.join(", ")
        ));
    }
    if let Some(name) = case
        .oracle_data
        .iter()
        .find(|name| !is_plain_file_name(name))
    {
        return Err(format!("oracle_data '{name}' is not a file name"));
    }

    let make = |unit: &str,
                kind: UnitKind,
                args: Vec<String>,
                stdin: Stdin,
                from: Option<&str>,
                to: Option<&str>| {
        let mut covers = case.covers.clone();
        option_tags(&args, &mut covers);
        if let Some(spec) = from {
            extension_tags(spec, &mut covers);
        }
        if let Some(spec) = to {
            extension_tags(spec, &mut covers);
        }
        covers.sort();
        covers.dedup();
        let local_id = format!("{}#{unit}", case.id);
        let fixtures = read_fixtures(&args, fixtures_dir);
        let oracle_data = match kind {
            UnitKind::Read => Vec::new(),
            _ => case.oracle_data.clone(),
        };
        Unit {
            id: format!("{file_key}/{local_id}"),
            file_key: file_key.to_owned(),
            local_id,
            kind,
            args,
            stdin,
            files: files.clone(),
            env: case.env.clone(),
            unset_env: case.unset_env.clone(),
            capture_files: capture_files.cloned(),
            fixtures,
            from: from.map(base_format),
            to: to.map(base_format),
            covers,
            reader_error,
            oracle_data,
        }
    };

    if let Some(cmd) = &case.cmd {
        let args: Vec<String> = cmd.iter().chain(extra_args.iter()).cloned().collect();
        units.push(make(
            "cmd",
            UnitKind::Command,
            args,
            Stdin::Bytes(input),
            None,
            None,
        ));
        return Ok(());
    }

    let from = case
        .from
        .as_ref()
        .or(file.from.as_ref())
        .ok_or("the case has no 'from' and no 'cmd'")?;
    let empty = Vec::new();
    let targets = case.to.as_ref().or(file.to.as_ref()).unwrap_or(&empty);
    let with_extra = |head: &[&str]| -> Vec<String> {
        head.iter()
            .map(|s| (*s).to_owned())
            .chain(extra_args.iter().cloned())
            .collect()
    };

    units.push(make(
        "read",
        UnitKind::Read,
        with_extra(&["-f", from, "-t", "json"]),
        Stdin::Bytes(input.clone()),
        Some(from),
        None,
    ));
    for to in targets {
        if !reader_error {
            units.push(make(
                &format!("write:{to}"),
                UnitKind::Write,
                with_extra(&["-f", "json", "-t", to]),
                Stdin::OracleTree,
                None,
                Some(to),
            ));
        }
        units.push(make(
            &format!("e2e:{to}"),
            UnitKind::EndToEnd,
            with_extra(&["-f", from, "-t", to]),
            Stdin::Bytes(input.clone()),
            Some(from),
            Some(to),
        ));
    }
    Ok(())
}

fn is_plain_file_name(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(std::path::Component::Normal(_)))
        && parts.next().is_none()
        && !name.contains('\\')
}

/// The 64-bit FNV-1a hash. It finds changed test input. It is not for security.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// Adds one field with its length, so that two field lists with the same
    /// joined bytes give different hashes.
    fn field(&mut self, bytes: &[u8]) {
        self.bytes(&(bytes.len() as u64).to_le_bytes());
        self.bytes(bytes);
    }
}

/// Output bytes: text when the bytes are valid UTF-8, hexadecimal digits when they are not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Captured {
    Text(String),
    Hex { hex: String },
}

impl Default for Captured {
    fn default() -> Self {
        Captured::Text(String::new())
    }
}

impl Captured {
    fn new(bytes: Vec<u8>) -> Self {
        match String::from_utf8(bytes) {
            Ok(text) => Captured::Text(text),
            Err(error) => Captured::Hex {
                hex: to_hex(error.as_bytes()),
            },
        }
    }

    fn bytes(&self) -> Vec<u8> {
        match self {
            Captured::Text(text) => text.clone().into_bytes(),
            Captured::Hex { hex } => from_hex(hex),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Stdout {
    Bytes(Captured),
    Digest(OutputDigest),
}

impl Default for Stdout {
    fn default() -> Self {
        Stdout::Bytes(Captured::default())
    }
}

impl Stdout {
    pub(crate) fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            Stdout::Bytes(captured) => Some(captured.bytes()),
            Stdout::Digest(_) => None,
        }
    }

    pub(crate) fn digest(&self) -> OutputDigest {
        match self {
            Stdout::Bytes(captured) => OutputDigest::of(&captured.bytes()),
            Stdout::Digest(digest) => digest.clone(),
        }
    }
}

/// What a stored result keeps of an output in place of its bytes. The digest
/// of the same bytes is the same on each run, so a comparison of digests is
/// a comparison of bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OutputDigest {
    /// The SHA-256 of the bytes, in lowercase hexadecimal.
    pub(crate) sha256: String,
    pub(crate) bytes: usize,
    /// The entries of the archive, when the bytes are a valid ZIP archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) zip: Option<Archive>,
}

impl OutputDigest {
    pub(crate) fn of(bytes: &[u8]) -> Self {
        OutputDigest {
            sha256: weavon_core::shared::sha256_hex(bytes),
            bytes: bytes.len(),
            zip: bytes
                .starts_with(ZIP_MAGIC)
                .then(|| read_archive(bytes))
                .flatten(),
        }
    }
}

/// The result of one program run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Outcome {
    /// The fingerprint of the unit input when the oracle result was recorded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) random_fixed: bool,
    /// The exit code.
    pub exit: i32,
    #[serde(default)]
    stdout: Stdout,
    #[serde(default)]
    stderr: Captured,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) file_changes: Option<FileChanges>,
}

impl Outcome {
    /// Makes an outcome from raw process output.
    pub(crate) fn new(exit: i32, stdout: Vec<u8>, stderr: Vec<u8>) -> Self {
        Outcome {
            key: String::new(),
            random_fixed: false,
            exit,
            stdout: Stdout::Bytes(Captured::new(stdout)),
            stderr: Captured::new(stderr),
            file_changes: None,
        }
    }

    /// Returns the outcome in the form that the stored result of `unit` keeps.
    pub(crate) fn stored_for(mut self, unit: &Unit) -> Outcome {
        if unit.keeps_stdout_digest() {
            self.stdout = Stdout::Digest(self.stdout.digest());
        }
        self
    }

    /// Returns `true` when this stored result belongs to the current input
    /// of `unit` and has the form that `unit` keeps. A result in the other
    /// form is out of date, so `record` writes it again.
    pub(crate) fn is_record_of(&self, unit: &Unit, stdin: &[u8]) -> bool {
        self.key == unit.fingerprint(stdin)
            && matches!(self.stdout, Stdout::Digest(_)) == unit.keeps_stdout_digest()
    }

    pub(crate) fn stdout(&self) -> &Stdout {
        &self.stdout
    }

    /// Returns the standard output as bytes, or `None` when the stored
    /// result keeps only a digest.
    pub(crate) fn stdout_bytes(&self) -> Option<Vec<u8>> {
        self.stdout.bytes()
    }

    /// Returns the standard error output as bytes.
    pub(crate) fn stderr_bytes(&self) -> Vec<u8> {
        self.stderr.bytes()
    }

    pub(crate) fn writes_file(&self) -> Option<bool> {
        self.file_changes.as_ref().map(|changes| {
            changes.values().any(|state| {
                matches!(
                    state,
                    Some(
                        FileState::File { .. }
                            | FileState::Zip { .. }
                            | FileState::InvalidZip { .. }
                    )
                )
            })
        })
    }

    /// Returns a hash of the oracle version, the input fingerprint and the result.
    ///
    /// `verify-oracle` stores it for each result that the oracle confirmed, and
    /// runs the oracle again only when the hash changes.
    pub(crate) fn digest(&self, oracle: &str) -> String {
        let mut hash = Fnv::default();
        hash.field(oracle.as_bytes());
        hash.field(self.key.as_bytes());
        hash.field(&self.exit.to_le_bytes());
        match &self.stdout {
            Stdout::Bytes(captured) => hash.field(&captured.bytes()),
            Stdout::Digest(digest) => {
                hash.field(b"\0stdout-digest");
                hash.field(digest.sha256.as_bytes());
            }
        }
        hash.field(&self.stderr_bytes());
        if let Some(files) = &self.file_changes {
            hash.field(b"\0file-changes");
            for (path, state) in files {
                hash.field(path.as_bytes());
                match state {
                    None => hash.field(b"removed"),
                    Some(FileState::Directory) => hash.field(b"directory"),
                    Some(FileState::File { sha256 }) => {
                        hash.field(b"file");
                        hash.field(sha256.as_bytes());
                    }
                    Some(FileState::Zip {
                        sha256,
                        first_stored_mimetype,
                    }) => {
                        hash.field(b"zip");
                        hash.field(sha256.as_bytes());
                        hash.field(&[u8::from(*first_stored_mimetype)]);
                    }
                    Some(FileState::InvalidZip { sha256 }) => {
                        hash.field(b"invalid-zip");
                        hash.field(sha256.as_bytes());
                    }
                    Some(FileState::Link { sha256 }) => {
                        hash.field(b"link");
                        hash.field(sha256.as_bytes());
                    }
                }
            }
        }
        if self.random_fixed {
            hash.field(b"\0random-fixed");
        }
        format!("{:016x}", hash.0)
    }

    pub(crate) fn differences(&self, other: &Outcome) -> Vec<String> {
        let mut parts = Vec::new();
        let mut check = |same: bool, name: &str| {
            if !same {
                parts.push(name.to_owned());
            }
        };
        check(self.exit == other.exit, "exit code");
        check(self.stdout == other.stdout, "stdout");
        check(self.stderr == other.stderr, "stderr");
        check(
            self.file_changes.is_some() == other.file_changes.is_some(),
            "list of file changes",
        );
        let files = |outcome: &Outcome| outcome.file_changes.clone().unwrap_or_default();
        let (mine, theirs) = (files(self), files(other));
        for path in mine
            .keys()
            .chain(theirs.keys().filter(|p| !mine.contains_key(*p)))
        {
            check(mine.get(path) == theirs.get(path), &format!("file {path}"));
        }
        parts
    }

    /// Compares the exit code, both outputs and file changes. Ignores the other fields.
    pub(crate) fn same_result(&self, other: &Outcome) -> bool {
        self.differences(other).is_empty()
    }
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn from_hex(hex: &str) -> Vec<u8> {
    let digits: Vec<u8> = hex
        .bytes()
        .filter_map(|b| (b as char).to_digit(16).map(|d| d as u8))
        .collect();
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| pair[0] << 4 | pair[1])
        .collect()
}

/// The oracle results for one case file.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct ExpectedFile {
    /// The first line of `pandoc --version` for the oracle.
    pub oracle: String,
    /// Each outcome by the local unit identifier.
    pub units: BTreeMap<String, Outcome>,
}

/// Returns the path of the expected results for a case file key.
pub(crate) fn expected_path(expected_dir: &Path, file_key: &str) -> PathBuf {
    expected_dir.join(format!("{file_key}.json"))
}

/// Loads the expected results for a case file key. A missing file gives an empty result.
pub(crate) fn load_expected(expected_dir: &Path, file_key: &str) -> Result<ExpectedFile, String> {
    let path = expected_path(expected_dir, file_key);
    if !path.exists() {
        return Ok(ExpectedFile::default());
    }
    let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes the expected results for a case file key.
pub(crate) fn save_expected(
    expected_dir: &Path,
    file_key: &str,
    expected: &ExpectedFile,
) -> Result<(), String> {
    let path = expected_path(expected_dir, file_key);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(expected).map_err(|e| e.to_string())?;
    text.push('\n');
    fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    #[test]
    fn a_case_with_formats_expands_to_read_write_and_end_to_end_units() {
        let scratch = Scratch::new().unwrap();
        let dir = scratch.path();
        fs::create_dir_all(dir.join("cases/md")).unwrap();
        fs::write(
            dir.join("cases/md/basic.toml"),
            r#"
from = "markdown+emoji"
to = ["html", "latex"]
args = ["--wrap=none"]

[[case]]
id = "emph"
input = "*a*\n"

[[case]]
id = "ver"
cmd = ["--version"]
"#,
        )
        .unwrap();
        fs::write(dir.join("cases/md/._basic.toml"), [0u8, 5, 22, 7]).unwrap();

        let units = load_units(&dir.join("cases"), &dir.join("fixtures")).unwrap();
        let ids: Vec<&str> = units.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "md/basic/emph#read",
                "md/basic/emph#write:html",
                "md/basic/emph#e2e:html",
                "md/basic/emph#write:latex",
                "md/basic/emph#e2e:latex",
                "md/basic/ver#cmd",
            ]
        );
        assert_eq!(
            units[0].args,
            ["-f", "markdown+emoji", "-t", "json", "--wrap=none"]
        );
        assert_eq!(units[0].stdin, Stdin::Bytes(b"*a*\n".to_vec()));
        assert_eq!(units[0].from.as_deref(), Some("markdown"));
        assert_eq!(units[0].covers, ["ext:emoji", "opt:wrap"]);
        assert_eq!(units[1].args, ["-f", "json", "-t", "html", "--wrap=none"]);
        assert_eq!(units[1].stdin, Stdin::OracleTree);
        assert_eq!(units[1].to.as_deref(), Some("html"));
        assert_eq!(units[1].read_unit_id(), "emph#read");
        assert_eq!(units[2].kind, UnitKind::EndToEnd);
        assert_eq!(units[5].args, ["--version", "--wrap=none"]);
        assert_eq!(units[5].kind, UnitKind::Command);
    }

    #[test]
    fn bad_case_files_are_rejected_with_the_file_name() {
        let scratch = Scratch::new().unwrap();
        let dir = scratch.path();
        fs::create_dir_all(dir.join("cases")).unwrap();
        let check = |text: &str, expected: &str| {
            fs::write(dir.join("cases/x.toml"), text).unwrap();
            let error = load_units(&dir.join("cases"), dir).unwrap_err();
            assert!(error.contains("x.toml"), "{error}");
            assert!(error.contains(expected), "{error}");
        };
        check("[[case]]\nid = \"a\"\ninput = \"\"\n", "no 'from'");
        check(
            "from = \"json\"\n[[case]]\nid = \"a\"\n[[case]]\nid = \"a\"\n",
            "occurs twice",
        );
        check("from = \"json\"\n[[case]]\nid = \"a#b\"\n", "not valid");
        check(
            "from = \"json\"\n[[case]]\nid = \"a\"\ninput = \"\"\ninput_file = \"f\"\n",
            "not both",
        );
        check(
            "from = \"json\"\n[[case]]\nid = \"a\"\ninput_file = \"missing.bin\"\n",
            "missing.bin",
        );
        check("from = \"json\"\nunknown = 1\n", "unknown");
        check(
            "from = \"json\"\n[[case]]\nid = \"a\"\ninput_file = \"../x\"\n",
            "not a path in",
        );
        check(
            "from = \"json\"\n[[case]]\nid = \"a\"\ninput_file = \"/etc/hosts\"\n",
            "not a path in",
        );
    }

    #[test]
    fn input_files_come_from_the_fixtures_directory() {
        let scratch = Scratch::new().unwrap();
        let dir = scratch.path();
        fs::create_dir_all(dir.join("cases")).unwrap();
        fs::create_dir_all(dir.join("fixtures")).unwrap();
        fs::write(dir.join("fixtures/in.bin"), [0xffu8, 0x00]).unwrap();
        fs::write(
            dir.join("cases/x.toml"),
            "from = \"docx\"\n[[case]]\nid = \"a\"\ninput_file = \"in.bin\"\nfiles = { \"inc.txt\" = \"hi\" }\n",
        )
        .unwrap();
        let units = load_units(&dir.join("cases"), &dir.join("fixtures")).unwrap();
        assert_eq!(units[0].stdin, Stdin::Bytes(vec![0xff, 0x00]));
        assert_eq!(
            units[0].files.get("inc.txt").map(Vec::as_slice),
            Some(&b"hi"[..])
        );
    }

    #[test]
    fn the_arguments_of_a_case_replace_the_arguments_of_the_file() {
        let scratch = Scratch::new().unwrap();
        let dir = scratch.path();
        fs::create_dir_all(dir.join("cases")).unwrap();
        fs::write(
            dir.join("cases/x.toml"),
            "from = \"json\"\nargs = [\"--wrap=none\"]\n[[case]]\nid = \"a\"\nargs = []\n[[case]]\nid = \"b\"\nargs = [\"-s\"]\n[[case]]\nid = \"c\"\n",
        )
        .unwrap();
        let units = load_units(&dir.join("cases"), dir).unwrap();
        assert_eq!(units[0].args, ["-f", "json", "-t", "json"]);
        assert_eq!(units[1].args, ["-f", "json", "-t", "json", "-s"]);
        assert_eq!(units[2].args, ["-f", "json", "-t", "json", "--wrap=none"]);
    }

    #[test]
    fn the_fingerprint_hashes_fixtures_only_for_units_that_name_them() {
        let scratch = Scratch::new().unwrap();
        let dir = scratch.path();
        fs::create_dir_all(dir.join("a")).unwrap();
        let path = dir.join("a/ref.docx");
        let arg = "--reference-doc=conformance/fixtures/a/ref.docx".to_owned();
        let fingerprint = |args: &[String]| {
            let mut unit = units_for(args);
            unit.fixtures = read_fixtures(args, dir);
            unit.fingerprint(b"in")
        };
        fs::write(&path, b"one").unwrap();
        let plain = fingerprint(&["-t".to_owned(), "docx".to_owned()]);
        assert_eq!(
            plain,
            units_for(&["-t".to_owned(), "docx".to_owned()]).fingerprint(b"in")
        );
        let first = fingerprint(std::slice::from_ref(&arg));
        fs::write(&path, b"two").unwrap();
        let second = fingerprint(std::slice::from_ref(&arg));
        assert_ne!(first, second);
    }

    fn units_for(args: &[String]) -> Unit {
        Unit {
            id: "s/f/c#u".into(),
            file_key: "s/f".into(),
            local_id: "c#u".into(),
            kind: UnitKind::Command,
            args: args.to_vec(),
            stdin: Stdin::Bytes(Vec::new()),
            files: BTreeMap::new(),
            env: BTreeMap::new(),
            unset_env: Vec::new(),
            capture_files: None,
            fixtures: BTreeMap::new(),
            from: None,
            to: None,
            covers: Vec::new(),
            reader_error: false,
            oracle_data: Vec::new(),
        }
    }

    #[test]
    fn the_fingerprint_depends_on_each_part_of_the_input() {
        let unit = |args: &[&str], files: &[(&str, &str)]| Unit {
            id: String::new(),
            file_key: String::new(),
            local_id: String::new(),
            kind: UnitKind::Command,
            args: args.iter().map(|s| (*s).to_owned()).collect(),
            stdin: Stdin::Bytes(Vec::new()),
            files: files
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.as_bytes().to_vec()))
                .collect(),
            env: BTreeMap::new(),
            unset_env: Vec::new(),
            capture_files: None,
            fixtures: BTreeMap::new(),
            from: None,
            to: None,
            covers: Vec::new(),
            reader_error: false,
            oracle_data: Vec::new(),
        };
        let base = unit(&["-f", "json"], &[("a", "1")]).fingerprint(b"in");
        assert_eq!(base.len(), 16);
        assert_eq!(
            base,
            unit(&["-f", "json"], &[("a", "1")]).fingerprint(b"in")
        );
        assert_ne!(
            base,
            unit(&["-f", "json"], &[("a", "1")]).fingerprint(b"in2")
        );
        assert_ne!(
            base,
            unit(&["-f", "jso", "n"], &[("a", "1")]).fingerprint(b"in")
        );
        assert_ne!(base, unit(&["-fjson"], &[("a", "1")]).fingerprint(b"in"));
        assert_ne!(
            base,
            unit(&["-f", "json"], &[("a", "2")]).fingerprint(b"in")
        );
        assert_ne!(
            base,
            unit(&["-f", "json"], &[("b", "1")]).fingerprint(b"in")
        );
        assert_ne!(base, unit(&["-f", "json"], &[]).fingerprint(b"in"));
        let mut with_env = unit(&["-f", "json"], &[("a", "1")]);
        with_env.env = BTreeMap::from([("DIR".to_owned(), "ud".to_owned())]);
        let env = with_env.fingerprint(b"in");
        assert_ne!(base, env);
        with_env.env = BTreeMap::from([("DIR".to_owned(), "dd".to_owned())]);
        assert_ne!(env, with_env.fingerprint(b"in"));
    }

    #[test]
    fn output_bytes_round_trip_through_the_expected_file() {
        let scratch = Scratch::new().unwrap();
        let dir = scratch.path();
        let mut binary = Outcome::new(0, vec![0x50, 0x4b, 0xff, 0x00], vec![0xfe, b'w']);
        binary.key = "k1".into();
        assert_eq!(binary.stdout_bytes().unwrap(), [0x50, 0x4b, 0xff, 0x00]);
        assert_eq!(binary.stderr_bytes(), [0xfe, b'w']);
        let text = Outcome::new(3, b"ok\n".to_vec(), b"warn\n".to_vec());
        assert_eq!(text.stdout_bytes().unwrap(), b"ok\n");
        assert_eq!(text.stderr_bytes(), b"warn\n");

        let mut expected = ExpectedFile {
            oracle: "pandoc 3.13".into(),
            units: BTreeMap::new(),
        };
        expected.units.insert("a#read".into(), binary.clone());
        expected.units.insert("b#cmd".into(), text.clone());
        save_expected(dir, "suite/file", &expected).unwrap();
        let loaded = load_expected(dir, "suite/file").unwrap();
        assert_eq!(loaded.oracle, "pandoc 3.13");
        assert_eq!(loaded.units.get("a#read"), Some(&binary));
        assert_eq!(loaded.units.get("b#cmd"), Some(&text));
        assert!(load_expected(dir, "suite/none").unwrap().units.is_empty());

        let mut other_key = binary.clone();
        other_key.key = "k2".into();
        assert!(binary.same_result(&other_key));
        assert!(!binary.same_result(&text));
        assert!(!text.same_result(&Outcome::new(3, b"ok\n".to_vec(), b"other\n".to_vec())));
    }
}
