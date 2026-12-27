use std::collections::{BTreeMap, BTreeSet};

use weavon_plugin_kit::doc::{concat, copy};
use weavon_plugin_kit::work::{
    Kept, add, can_find_name, check_fuel, collect, push, release, sort_by_name,
};
use weavon_plugin_sdk::{Failure, Input};

use super::manifest::{self, Entry, Fetch};
use super::source::{Source, path_problem};
use crate::digest::{Algorithm, Budget};
use crate::finding::{Findings, Level};
use crate::page::{UNITS_PER_BYTE, count, text_units};

/// The result of the check of one digest of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// The digest matches the bytes of the file.
    Match,
    /// The digest does not match the bytes of the file.
    Mismatch,
    /// The bag does not have the file.
    Missing,
    /// The archive entry of the file is damaged, or the plugin cannot read its
    /// compression.
    Unreadable,
    /// The digest did not fit in the [`Budget`], or the file passes a cap.
    NotChecked,
}

/// A file of the bag and the result of each of its digests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReport {
    /// The path from the folder of the bag.
    pub path: String,
    /// The length in bytes, or `None` when the bag does not have the file.
    pub len: Option<u64>,
    /// The result for each algorithm of the manifests that name the file.
    pub checks: Vec<(Algorithm, Check)>,
}

/// The result of the check of a bag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The BagIt version of the bag, for example `1.0`.
    pub version: String,
    /// The labels and the values of `bag-info.txt`.
    pub info: Vec<(String, String)>,
    /// The algorithms of the payload manifests, the strongest first.
    pub algorithms: Vec<Algorithm>,
    /// The payload files, in the order of their paths.
    pub payload: Vec<FileReport>,
    /// The tag files, in the order of their paths. These are the files outside
    /// `data/`.
    pub tags: Vec<FileReport>,
    /// The files that the receiver must get.
    pub fetch: Vec<Fetch>,
    /// The results of the checks.
    pub findings: Findings,
}

/// The state of a bag (RFC 8493, section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Summary {
    /// The bag is complete, and each digest matches.
    Valid,
    /// The bag has each file, and at least one digest has no check.
    NotFullyChecked,
    /// The bag breaks a rule, or a digest does not match.
    NotValid,
}

impl Report {
    /// The state of the bag.
    pub fn summary(&self) -> Summary {
        if self.findings.count(Level::Error) > 0 {
            Summary::NotValid
        } else if self.findings.count(Level::NotChecked) > 0 {
            Summary::NotFullyChecked
        } else {
            Summary::Valid
        }
    }

    /// The number of payload files that the bag has, and the sum of their
    /// lengths.
    pub fn payload_size(&self) -> (usize, u64) {
        let lens = self.payload.iter().filter_map(|file| file.len);
        lens.fold((0, 0), |(count, sum), len| {
            (count + 1, len.saturating_add(sum))
        })
    }
}

const PAYLOAD: &str = "data/";

/// The fuel that the digests leave for one file or one line of a manifest, and for
/// each byte of its path.
const RESERVED_PER_ITEM: u64 = 5_000;
const RESERVED_PER_PATH_BYTE: u64 = 15;
/// The measured fuel to write one file, without its path.
const UNITS_PER_FILE: u64 = 10_000;
/// The measured fuel to read one line of a manifest and to write its result,
/// without the digest.
const UNITS_PER_ENTRY: u64 = 7_000;
/// The measured fuel to compare the names of one manifest with one file, and
/// to refuse a file that the manifest does not name.
const UNITS_PER_NAME: u64 = 100;
const UNITS_PER_UNNAMED_FILE: u64 = 1_500;
/// The measured fuel to read and write one line of `fetch.txt` and one tag.
const UNITS_PER_FETCH: u64 = 9_000;
const UNITS_PER_TAG: u64 = 5_000;
/// More than the fuel to release a file of the archive or a line of a manifest.
const UNITS_PER_RELEASED_PART: u64 = 500;

/// Asks the host for the fuel to find `path` in the names of the files, and to copy it.
fn check_path(path: &str) -> Result<(), Failure> {
    const UNITS_PER_BYTE: u64 = 900;
    check_fuel(path.len() as u64 * UNITS_PER_BYTE)
}

struct Manifest {
    algorithm: Algorithm,
    is_payload: bool,
    /// The digests, and the index of each file in [`Files`].
    entries: Vec<(Entry, usize)>,
}

/// The files of the bag in the order of [`Source::files`], and then the files
/// that only a manifest names.
struct Files {
    list: Vec<FileReport>,
    missing: BTreeMap<String, usize>,
    /// The algorithms of the manifests that name the file, one bit for each.
    named: Vec<u8>,
}

impl Files {
    fn index(&mut self, path: &str, source: &Source<'_>) -> usize {
        if let Some(index) = source
            .find(path)
            .or_else(|| self.missing.get(path).copied())
        {
            return index;
        }
        let index = self.list.len();
        self.missing.insert(copy(path), index);
        let report = FileReport {
            path: copy(path),
            len: None,
            checks: Vec::new(),
        };
        add(&mut self.list, report);
        self.named.push(0);
        index
    }

    fn add_name(&mut self, index: usize, algorithm: Algorithm) -> bool {
        let bit = 1 << algorithm as u8;
        let Some(named) = self.named.get_mut(index) else {
            return false;
        };
        let is_first = *named & bit == 0;
        *named |= bit;
        is_first
    }
}

/// Reads the bag of the archive `input` and checks it. The checks are the
/// declaration, the files that the manifests name, the digests, and the size
/// in `Payload-Oxum`. A digest that does not fit in `budget`
/// is [`Check::NotChecked`].
///
/// # Errors
///
/// [`Failure::UnknownFormat`] for an archive with no `bagit.txt`,
/// [`Failure::Malformed`] for a damaged archive, manifest, or tag file,
/// [`Failure::Encrypted`] for an encrypted entry, and
/// [`Failure::Limit`] for an archive that passes a cap.
pub fn verify(input: &Input, budget: &mut Budget) -> Result<Report, Failure> {
    let head = weavon_plugin_kit::read(input, 0, input.len().min(512), 512)?;
    // After a failure the run ends, so it uses no fuel to release these parts.
    let mut report = Kept::new(Report::default());
    let mut source = Kept::new(Source::open(input, &head, budget, &mut report.findings)?);
    declaration(&mut source, &mut report, budget)?;
    if let Some(tags) = tags(&mut source, "bag-info.txt", budget)? {
        report.info = tags;
    }
    if let Some(text) = source.text("fetch.txt", budget)? {
        for file in manifest::fetches(&text.text) {
            let file = file?;
            let url = file.url.len() as u64 * UNITS_PER_BYTE;
            text.spend(budget, UNITS_PER_FETCH + url + text_units(&file.path))?;
            push(&mut report.fetch, file)?;
        }
    }
    let list = source.files().iter().map(|item| FileReport {
        path: item.path.clone(),
        len: Some(item.len),
        checks: Vec::new(),
    });
    let list = collect(list.map(Ok))?;
    budget.spend_output(list.len() as u64 * UNITS_PER_FILE)?;
    let mut files = Kept::new(Files {
        named: vec![0; list.len()],
        list,
        missing: BTreeMap::new(),
    });
    let manifests = Kept::new(manifests(&mut source, &mut files, &mut report, budget)?);
    check_names(&manifests, &files.list, &mut report, budget)?;
    let entries = manifests.iter().flat_map(|manifest| &manifest.entries);
    let paths = files.list.iter().map(|file| &file.path);
    let paths = paths.chain(entries.map(|(entry, _)| &entry.path));
    let reserved = paths.map(|path| RESERVED_PER_ITEM + path.len() as u64 * RESERVED_PER_PATH_BYTE);
    budget.reserve(reserved.sum());
    let findings = report.findings.units();
    budget.spend_output(findings)?;
    budget.keep_after_digests(findings);
    digests(
        &mut source,
        &manifests,
        &mut files.list,
        &mut report,
        budget,
    )?;
    let entries = manifests.iter().map(|manifest| manifest.entries.len());
    let released = files.list.len() + entries.sum::<usize>();
    check_fuel(released as u64 * UNITS_PER_RELEASED_PART)?;
    drop(Kept::into_inner(source));
    drop(Kept::into_inner(manifests));
    let mut files = Kept::into_inner(files);
    if !files.missing.is_empty() {
        sort_by_name(&mut files.list, |file| &file.path);
    }
    let is_payload = |file: &FileReport| file.path.starts_with(PAYLOAD);
    (report.payload, report.tags) = files.list.into_iter().partition(is_payload);
    oxum(&mut report)?;
    Ok(Kept::into_inner(report))
}

fn tags(
    source: &mut Source<'_>,
    path: &str,
    budget: &mut Budget,
) -> Result<Option<Vec<(String, String)>>, Failure> {
    let Some(text) = source.text(path, budget)? else {
        return Ok(None);
    };
    for line in manifest::lines(&text.text) {
        text.spend(budget, UNITS_PER_TAG + text_units(line))?;
    }
    manifest::parse_tags(&text.text).map(Some)
}

fn declaration(
    source: &mut Source<'_>,
    report: &mut Report,
    budget: &mut Budget,
) -> Result<(), Failure> {
    const FILE: &str = "bagit.txt";
    const UNITS_PER_RELEASED_TAG: u64 = 800;
    let tags = Kept::new(tags(source, FILE, budget)?.unwrap_or_default());
    let value = |label: &str| {
        let tag = tags.iter().find(|(known, _)| known == label);
        tag.map(|(_, value)| value.as_str())
    };
    match value("BagIt-Version") {
        Some(version) => report.version = copy(version),
        None => report
            .findings
            .error(FILE, "The file has no BagIt-Version."),
    }
    match value("Tag-File-Character-Encoding") {
        Some(encoding) if encoding.eq_ignore_ascii_case("UTF-8") => {}
        Some(encoding) => report.findings.warning(
            FILE,
            concat(&[
                "The plugin reads the tag files as UTF-8, and their encoding is ",
                encoding,
                ".",
            ]),
        ),
        None => report
            .findings
            .error(FILE, "The file has no Tag-File-Character-Encoding."),
    }
    let released = tags.len() as u64 * UNITS_PER_RELEASED_TAG;
    release(tags, released);
    Ok(())
}

/// Reads the manifests, the strongest algorithm first.
fn manifests(
    source: &mut Source<'_>,
    files: &mut Files,
    report: &mut Report,
    budget: &mut Budget,
) -> Result<Vec<Manifest>, Failure> {
    let findings = &mut report.findings;
    let mut manifests: Kept<Vec<Manifest>> = Kept::new(Vec::new());
    for index in 0..source.files().len() {
        let path = files.list[index].path.clone();
        let Some(name) = path.strip_suffix(".txt").filter(|name| !name.contains('/')) else {
            continue;
        };
        let (is_payload, token) = match name.strip_prefix("tagmanifest-") {
            Some(token) => (false, token),
            None => match name.strip_prefix("manifest-") {
                Some(token) => (true, token),
                None => continue,
            },
        };
        let Some(algorithm) = Algorithm::from_name(token) else {
            let text = concat(&["The plugin does not know the algorithm ", token, "."]);
            findings.add(Level::NotChecked, path, text);
            continue;
        };
        let mut known = manifests.iter();
        if known.any(|known| (known.algorithm, known.is_payload) == (algorithm, is_payload)) {
            let text = format!("The bag has another manifest for {}.", algorithm.name());
            findings.error(path, text);
            continue;
        }
        let text = source.text(&path, budget)?.unwrap_or_default();
        let mut entries = Kept::new(Vec::new());
        for entry in manifest::entries(&text.text) {
            let entry = entry?;
            check_path(&entry.path)?;
            if entry.digest.0.len() != algorithm.digest_len() {
                let name = algorithm.name();
                let text = concat(&[
                    "The digest of ",
                    &entry.path,
                    " is not a ",
                    name,
                    " digest.",
                ]);
                findings.error(&path, text);
            }
            let index = files.index(&entry.path, source);
            let is_first = files.add_name(index, algorithm);
            let is_file = files.list.get(index).is_some_and(|file| file.len.is_some());
            let units = if is_first && is_file {
                UNITS_PER_ENTRY
            } else {
                UNITS_PER_ENTRY + UNITS_PER_FILE + text_units(&entry.path)
            };
            if !is_first {
                budget.work().spend(1, units)?;
            } else if is_file && !source.is_repeated() {
                budget.spend_output(units)?;
            } else {
                text.spend(budget, units)?;
            }
            push(&mut entries, (entry, index))?;
        }
        manifests.push(Manifest {
            algorithm,
            is_payload,
            entries: Kept::into_inner(entries),
        });
    }
    let rank = |algorithm| Algorithm::ALL.iter().position(|known| *known == algorithm);
    manifests.sort_by_key(|manifest| (rank(manifest.algorithm), manifest.is_payload));
    let payload = manifests.iter().filter(|manifest| manifest.is_payload);
    report.algorithms = payload.map(|manifest| manifest.algorithm).collect();
    if report.algorithms.is_empty() {
        findings.error("manifest", "The bag has no payload manifest.");
    }
    Ok(Kept::into_inner(manifests))
}

fn check_names(
    manifests: &[Manifest],
    files: &[FileReport],
    report: &mut Report,
    budget: &Budget,
) -> Result<(), Failure> {
    let findings = &mut report.findings;
    let missing = files.iter().filter(|file| file.len.is_none());
    let fetched = report.fetch.iter().map(|fetch| fetch.path.as_str());
    let mut paths = BTreeSet::new();
    for path in missing.map(|file| file.path.as_str()).chain(fetched) {
        if !can_find_name(path.len()) {
            return Err(Failure::Limit);
        }
        paths.insert(path);
    }
    for path in paths {
        check_path(path)?;
        if let Some(problem) = path_problem(path) {
            findings.error(path, problem);
        }
    }
    let mut named = Vec::new();
    for manifest in manifests {
        budget.work().spend(files.len(), UNITS_PER_NAME)?;
        let mut seen = vec![false; files.len()];
        for (entry, index) in &manifest.entries {
            if std::mem::replace(&mut seen[*index], true) {
                findings.error(&entry.path, "A manifest names the file more than one time.");
            }
            if manifest.is_payload && !entry.path.starts_with(PAYLOAD) {
                let text = "A payload manifest names a file that is not in data/.";
                findings.error(&entry.path, text);
            }
        }
        if manifest.is_payload {
            named.push((manifest.algorithm, seen));
        }
    }
    // Before BagIt 1.0, one manifest with the name of the file was sufficient.
    let is_old = report.version.starts_with("0.");
    for (index, file) in files.iter().enumerate() {
        let is_named = |(_, seen): &&(Algorithm, Vec<bool>)| seen[index];
        let is_payload = file.len.is_some() && file.path.starts_with(PAYLOAD);
        if !is_payload || is_old && named.iter().any(|known| is_named(&known)) {
            continue;
        }
        for (algorithm, _) in named.iter().filter(|known| !is_named(known)) {
            budget.work().spend(1, UNITS_PER_UNNAMED_FILE)?;
            let text = format!("The {} manifest does not name the file.", algorithm.name());
            findings.error(&file.path, text);
        }
    }
    Ok(())
}

fn fetched(fetch: &[Fetch]) -> Result<BTreeSet<&str>, Failure> {
    let mut paths = BTreeSet::new();
    for file in fetch {
        check_path(&file.path)?;
        paths.insert(file.path.as_str());
    }
    Ok(paths)
}

fn digests(
    source: &mut Source<'_>,
    manifests: &[Manifest],
    files: &mut [FileReport],
    report: &mut Report,
    budget: &mut Budget,
) -> Result<(), Failure> {
    let fetched = fetched(&report.fetch)?;
    let mut unchecked = 0;
    for manifest in manifests {
        let algorithm = manifest.algorithm;
        let name = algorithm.name();
        for (entry, index) in &manifest.entries {
            check_path(&entry.path)?;
            let file = &mut files[*index];
            let check = match file.len {
                None => Check::Missing,
                Some(len) if !budget.take_after(source.read_units(*index), algorithm, len) => {
                    Check::NotChecked
                }
                Some(_) => match source.read(*index) {
                    Ok(bytes) if algorithm.digest(&bytes) == entry.digest => Check::Match,
                    Ok(_) => Check::Mismatch,
                    Err(Failure::Malformed) => Check::Unreadable,
                    Err(Failure::Limit) => Check::NotChecked,
                    Err(failure) => return Err(failure),
                },
            };
            file.checks.push((algorithm, check));
            let (level, text) = match check {
                Check::Match => (Level::Passed, format!("The {name} digest matches.")),
                Check::Mismatch => (
                    Level::Error,
                    format!("The {name} digest does not match the file."),
                ),
                Check::Unreadable => (
                    Level::Error,
                    "The plugin cannot read the file from the archive.".to_owned(),
                ),
                Check::Missing if fetched.contains(entry.path.as_str()) => (
                    Level::NotChecked,
                    "The file is in fetch.txt and not in the bag.".to_owned(),
                ),
                Check::Missing => (Level::Error, "The bag does not have the file.".to_owned()),
                Check::NotChecked => {
                    unchecked += 1;
                    continue;
                }
            };
            report.findings.add(level, &entry.path, text);
        }
    }
    if unchecked > 0 {
        let text = format!(
            "The bag is above the limit of one run. The plugin did not check {}.",
            count(unchecked, "digest", "digests")
        );
        report.findings.add(Level::NotChecked, "Digests", text);
    }
    Ok(())
}

/// `Payload-Oxum` is the sum of the lengths, a dot, and the number of files.
fn oxum(report: &mut Report) -> Result<(), Failure> {
    const LABEL: &str = "Payload-Oxum";
    let tag = report.info.iter().find(|(label, _)| label == LABEL);
    let Some((_, value)) = tag else {
        return Ok(());
    };
    let (count, bytes) = report.payload_size();
    let actual = format!("{bytes}.{count}");
    let fetched = fetched(&report.fetch)?;
    let mut missing = report.payload.iter().filter(|file| file.len.is_none());
    let is_waiting =
        missing.any(|file| check_path(&file.path).is_ok() && fetched.contains(file.path.as_str()));
    if *value == actual {
        report
            .findings
            .add(Level::Passed, LABEL, "The size matches.");
    } else if is_waiting {
        let text = "The bag does not have each payload file.";
        report.findings.add(Level::NotChecked, LABEL, text);
    } else {
        let text = concat(&[
            "The value is ",
            value,
            ", and the payload has ",
            &actual,
            ".",
        ]);
        report.findings.error(LABEL, text);
    }
    Ok(())
}
