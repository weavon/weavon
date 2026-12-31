//! The record of the files that `weavon build` wrote into an output folder.
//!
//! `.weavon-generated` holds one line for each file that a build wrote:
//! `<sha256>\t<path in the output folder>\t<source path from the output folder>`.
//! The source field is empty when the output has no single source file.
//! A build overwrites or removes an existing file only when the record lists
//! the file with its current hash, or when the user passes `--force`.
//!
//! Before a build writes its first output, it lists its planned outputs in
//! `.weavon-generated.pending`. Around the write of an output, it adds two lines
//! with the hash of the output to that file: an intent line before the rename,
//! which it syncs, and a hash line after the rename. It removes the pending file
//! after it writes the record.
//!
//! When a build stops before its end, the next build records each hash line,
//! and each intent line whose output has that hash. So the point at which a
//! build stops never makes its own output look like a change of the user, and a
//! file that the user changes after the stop is refused. A planned output that
//! has only an intent line, or no line, and that has a content that no line
//! names is refused with its own reason until the user removes or replaces it.
//!
//! One build at a time uses these files, because each build holds the lock of
//! its output folder.

use crate::BoxError;
use crate::Result;
use crate::lists::{CollectVec as _, PushAll as _};
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use weavon::ast::slicing::SliceExt as _;
use weavon::os_path::{decode, encode};

use weavon::ast::SortCold as _;

use super::batch::{
    LockState, publish, remove_temporary_files, resolve_real_path, stage_output, stop_for_test,
    write_state,
};
use super::document::note;

pub(super) const RECORD_FILE: &str = ".weavon-generated";
const PENDING_FILE: &str = ".weavon-generated.pending";
/// Starts an intent line, and stands between its fields in place of the tab of a
/// hash line. [`escape`] never gives this text. Earlier versions skip the line.
const INTENT: &str = "%=";
pub(super) const MARKER_FILE: &str = ".weavon-output";
pub(super) const MARKER_TEXT: &str = "weavon-output .weavon-generated\n";
const OLD_MARKER_TEXT: &str = "weavon-output\n";
const MAX_RECORD_BYTES: u64 = 16 << 20;
const LISTED_NAMES: usize = 5;

/// The state of a path that a build wants to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Existing {
    Missing,
    Folder,
    SymbolicLink,
    /// The record does not list the file.
    Untracked,
    /// The record lists the file with a different hash.
    Changed,
    /// The record lists the file with its current hash.
    Unchanged,
    /// A build stopped after it planned this file and before it recorded the
    /// hash of its write, so Weavon cannot tell who wrote the content.
    Interrupted,
}

/// Which recorded files a build removes when it does not write them again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Prune {
    /// Files whose source file no longer exists.
    SourceGone,
    /// Each file that the build does not plan to write (`--clean-output`).
    NotPlanned,
}

#[derive(Debug, Clone)]
struct Entry {
    path: String,
    hash: String,
    source: Option<String>,
}

impl Entry {
    fn line(&self) -> String {
        weavon_data::concat_slices(&[
            &self.hash,
            "\t",
            &escape(&self.path),
            "\t",
            &escape(self.source.as_deref().unwrap_or_default()),
            "\n",
        ])
    }
}

#[derive(Debug)]
pub(super) struct OutputRecord {
    root: PathBuf,
    entries: HashMap<String, Entry>,
    found: bool,
    damaged_lines: usize,
    dirty: bool,
    /// Keys of the planned outputs of an interrupted build with no hash line.
    interrupted: HashSet<String>,
}

impl OutputRecord {
    /// Reads the record of `root`. A missing record gives an empty record.
    #[inline(never)]
    pub(super) fn load(root: &Path) -> Self {
        let mut record = Self {
            root: root.to_path_buf(),
            entries: HashMap::new(),
            found: false,
            damaged_lines: 0,
            dirty: false,
            interrupted: read_pending(root)
                .lines()
                .filter(|line| !line.contains('\t'))
                .filter_map(|line| unescape(line).filter(|rel| is_plain_relative(rel)))
                .map(|rel| lookup_key(&rel))
                .collect(),
        };
        let path = root.join(RECORD_FILE);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return record;
        };
        record.found = true;
        let text = if meta.is_file() && meta.len() <= MAX_RECORD_BYTES {
            std::fs::read_to_string(&path).ok()
        } else {
            None
        };
        let Some(text) = text else {
            record.damaged_lines = 1;
            return record;
        };
        for line in text.lines().filter(|line| !line.is_empty()) {
            match parse_line(line) {
                Some(entry) => {
                    record.entries.insert(lookup_key(&entry.path), entry);
                }
                None => record.damaged_lines += 1,
            }
        }
        record
    }

    /// True when the folder has a record file, readable or not.
    pub(super) fn found(&self) -> bool {
        self.found
    }

    /// The last versions with the old marker also wrote a record. So this is
    /// true for a folder of these versions that lost its record.
    fn has_old_marker_and_no_record(&self) -> bool {
        let marker = self.root.join(MARKER_FILE);
        !self.found
            && std::fs::symlink_metadata(&marker)
                .is_ok_and(|meta| meta.is_file() && meta.len() == OLD_MARKER_TEXT.len() as u64)
            && std::fs::read_to_string(&marker).is_ok_and(|text| text == OLD_MARKER_TEXT)
    }

    /// Returns the state of `path`, which must be in the output folder.
    #[inline(never)]
    pub(super) fn state_of(&self, path: &Path) -> Result<Existing> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Existing::Missing);
            }
            Err(error) => {
                return Err(crate::io_error(&path.to_string_lossy(), "metadata", &error));
            }
        };
        if meta.file_type().is_symlink() {
            return Ok(Existing::SymbolicLink);
        }
        if meta.is_dir() {
            return Ok(Existing::Folder);
        }
        let key = self.relative(path).map(|rel| lookup_key(&rel));
        let entry = key.as_ref().and_then(|key| self.entries.get(key));
        let unchanged =
            entry.is_some_and(|entry| hash_output(path).as_deref() == Some(entry.hash.as_str()));
        Ok(if unchanged {
            Existing::Unchanged
        } else if key.is_some_and(|key| self.interrupted.contains(&key)) {
            Existing::Interrupted
        } else if entry.is_some() {
            Existing::Changed
        } else {
            Existing::Untracked
        })
    }

    /// Refuses the build when a planned output would replace a file that
    /// Weavon did not write or that changed after Weavon wrote it. With
    /// `force`, only a folder or a symbolic link stops the build, because a
    /// write through a link would change the file that the link points to.
    #[inline(never)]
    pub(super) fn check_planned(
        &self,
        planned: &[PathBuf],
        protected_inputs: &[PathBuf],
        force: bool,
    ) -> Result<()> {
        let holds_source = protected_inputs.iter().any(|input| {
            resolve_real_path(input)
                .unwrap_or_else(|_| input.clone())
                .starts_with(&self.root)
        });
        let can_adopt_legacy = !holds_source && self.has_old_marker_and_no_record();
        let mut adopted = false;
        let mut refused: Vec<(&Path, Existing)> = Vec::new();
        for path in planned {
            match self.state_of(path)? {
                Existing::Missing | Existing::Unchanged => {}
                Existing::Folder => {
                    return Err(opt_err!(
                        "weavon build: cannot overwrite directory '{}'",
                        display: path.display()
                    ));
                }
                Existing::Untracked | Existing::Changed | Existing::Interrupted if force => {}
                Existing::Untracked if can_adopt_legacy => adopted = true,
                state => refused.push((path, state)),
            }
        }
        if !refused.is_empty() {
            return Err(self.refusal(&refused));
        }
        if self.damaged_lines > 0 {
            note(&say!(
                "[WARNING] weavon build: ignoring {} line(s) of '{}' that Weavon cannot read",
                display: self.damaged_lines,
                self.root.join(RECORD_FILE).display()
            ));
        }
        if adopted {
            note(&say!(
                "adopting existing weavon output folder '{}' and recording generated files in {}",
                display: self.root.display(),
                RECORD_FILE
            ));
        }
        Ok(())
    }

    #[inline(never)]
    fn refusal(&self, refused: &[(&Path, Existing)]) -> BoxError {
        let mut text = String::from(cold!("weavon build: refusing to overwrite "));
        if let [(path, state)] = refused {
            weavon_data::push_slices(
                &mut text,
                &["'", &path.to_string_lossy(), "': ", reason(*state), "."],
            );
        } else {
            weavon_data::push_usize(&mut text, refused.len());
            text.push_str(" files:");
            for (path, state) in refused {
                weavon_data::push_slices(
                    &mut text,
                    &["\n  '", &path.to_string_lossy(), "': ", reason(*state)],
                );
            }
        }
        let untracked = refused.iter().any(|(_, s)| *s == Existing::Untracked);
        if untracked && self.damaged_lines > 0 {
            text.push_str(&say!(
                "\nnote: Weavon cannot read {} line(s) of '{}'.",
                display: self.damaged_lines,
                self.root.join(RECORD_FILE).display()
            ));
        }
        if refused.iter().any(|(_, s)| *s == Existing::Changed) {
            text.push_str(
                cold!("\nhint: copy your changes into the source file, then delete the output file or pass '--force' to replace it."),
            );
        }
        if refused.iter().any(|(_, s)| *s == Existing::Interrupted) {
            text.push_str(cold!(
                "\nhint: check the file, then delete it or pass '--force' to replace it."
            ));
        }
        if refused.iter().any(|(_, s)| *s == Existing::SymbolicLink) {
            text.push_str(
                cold!("\nhint: remove the link or choose another '--output-dir'. Weavon does not write through a link, also with '--force'."),
            );
        }
        if refused.iter().any(|(_, s)| *s == Existing::Untracked) {
            text.push_str(
                cold!("\nhint: move the file away, choose another '--output-dir', or pass '--force' to replace it."),
            );
        }
        crate::opt_err(&text)
    }

    /// Removes the recorded files that this build does not write again and
    /// that `rule` selects. A file that changed after Weavon wrote it stays,
    /// and the record stops listing it. A folder that the removal empties is
    /// removed.
    #[inline(never)]
    pub(super) fn prune(&mut self, planned: &[PathBuf], rule: Prune) -> Result<()> {
        let planned: HashSet<String> = planned
            .iter()
            .filter_map(|path| self.relative(path))
            .map(|rel| lookup_key(&rel))
            .collect();
        let mut keys: Vec<String> = self
            .entries
            .keys()
            .filter(|key| !planned.contains(*key))
            .cloned()
            .collect_vec();
        keys.sort_cold();
        let mut removed = Vec::new();
        let mut kept = Vec::new();
        for key in keys {
            let Some(entry) = self.entries.get(&key) else {
                continue;
            };
            if self.interrupted.contains(&key)
                || (rule == Prune::SourceGone && !self.source_is_gone(entry))
            {
                continue;
            }
            let path = self.root.join(decode(&entry.path));
            let inside = resolve_real_path(&path).is_ok_and(|real| real.starts_with(&self.root));
            let is_file = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file());
            if inside && is_file {
                if hash_output(&path).as_deref() == Some(entry.hash.as_str()) {
                    std::fs::remove_file(&path).map_err(|error| {
                        crate::io_error(&path.to_string_lossy(), "removeFile", &error)
                    })?;
                    self.remove_empty_parents(&path);
                    removed.push(entry.path.clone());
                } else {
                    kept.push(entry.path.clone());
                }
            }
            self.entries.remove(&key);
            self.dirty = true;
        }
        if !removed.is_empty() {
            let one = removed.len() == 1;
            let why = match (rule, one) {
                (Prune::SourceGone, true) => cold!("its source file is gone"),
                (Prune::SourceGone, false) => cold!("their source files are gone"),
                (Prune::NotPlanned, true) => cold!("this build does not make it"),
                (Prune::NotPlanned, false) => cold!("this build does not make them"),
            };
            note(&say!(
                "removed {} from '{}' because {}: {}",
                display: count_files(removed.len()),
                self.root.display(),
                why,
                list_names(&removed)
            ));
        }
        for path in kept {
            note(&say!(
                "kept '{}' because it changed after Weavon wrote it; Weavon no longer tracks this file",
                display: self.root.join(decode(&path)).display()
            ));
        }
        Ok(())
    }

    /// Lists the planned outputs in the pending file before the first write,
    /// and opens the file for the hash lines of the writes.
    #[inline(never)]
    pub(super) fn begin(&self, planned: &[PathBuf]) -> Result<Journal> {
        let mut body = String::new();
        for path in planned {
            if let Some(rel) = self.relative(path) {
                body.push_str(&escape(&rel));
                body.push('\n');
            }
        }
        let pending = self.root.join(PENDING_FILE);
        write_state(&pending, body.as_bytes())?;
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(&pending)
            .map_err(|error| crate::io_error(&pending.to_string_lossy(), "withFile", &error))?;
        Ok(Journal {
            root: self.root.clone(),
            writes: Mutex::new((file, Vec::new())),
        })
    }

    /// Writes the record and then removes the pending file. When the record
    /// cannot be written, the pending file stays so the next build can
    /// recover. The planned outputs of an interrupted build that this build
    /// did not write stay in the pending file.
    #[inline(never)]
    pub(super) fn finish(&mut self) {
        let pending = self.root.join(PENDING_FILE);
        if self.dirty {
            if let Err(error) = self.save() {
                note(&say!(
                    "[WARNING] weavon build: cannot write '{}': {}",
                    display: self.root.join(RECORD_FILE).display(),
                    error
                ));
                return;
            }
            self.dirty = false;
        }
        if self.interrupted.is_empty() {
            let _ = std::fs::remove_file(pending);
            return;
        }
        let mut paths: Vec<&String> = self.interrupted.iter().collect_vec();
        paths.sort_cold();
        let body: String = paths
            .iter()
            .map(|rel| weavon::ast::join_text!(escape(rel), "\n"))
            .collect();
        let _ = write_state(&pending, body.as_bytes());
    }

    #[inline(never)]
    fn save(&self) -> Result<()> {
        let record = self.root.join(RECORD_FILE);
        if std::fs::symlink_metadata(&record).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(opt_err!("the record is a symbolic link"));
        }
        let mut entries: Vec<&Entry> = self.entries.values().collect_vec();
        entries.sort_cold_by(|a, b| a.path.cmp(&b.path));
        let body: String = entries.into_iter().map(Entry::line).collect();
        write_state(&record, body.as_bytes())
    }

    fn source_is_gone(&self, entry: &Entry) -> bool {
        entry.source.as_ref().is_some_and(|source| {
            matches!(
                std::fs::symlink_metadata(self.root.join(decode(source))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            )
        })
    }

    fn remove_empty_parents(&self, path: &Path) {
        let mut dir = path.parent();
        while let Some(current) = dir {
            if current == self.root || !current.starts_with(&self.root) {
                return;
            }
            if std::fs::remove_dir(current).is_err() {
                return;
            }
            dir = current.parent();
        }
    }

    fn relative(&self, path: &Path) -> Option<String> {
        relative_in(&self.root, path)
    }
}

/// Writes the outputs of a build, with their lines in the pending file.
pub(super) struct Journal {
    root: PathBuf,
    writes: Mutex<(std::fs::File, Vec<Entry>)>,
}

impl Journal {
    #[inline(never)]
    pub(super) fn write(&self, path: &Path, source: Option<&Path>, bytes: &[u8]) -> Result<()> {
        let staged = stage_output(path, bytes)?;
        let entry = relative_in(&self.root, path).map(|rel| Entry {
            path: rel,
            hash: weavon::shared::sha256_hex(bytes),
            source: source_field(&self.root, source),
        });
        if let Some(entry) = &entry {
            let intent = weavon::ast::join_text!(INTENT, entry.line().replace('\t', INTENT));
            self.add(&intent, None, sync)?;
        }
        stop_for_test("WEAVON_TEST_STOP_BEFORE_RENAME");
        publish(staged)?;
        stop_for_test("WEAVON_TEST_STOP_BEFORE_HASH_LINE");
        entry.map_or(Ok(()), |entry| self.written(entry))
    }

    fn written(&self, entry: Entry) -> Result<()> {
        self.add(&entry.line(), Some(entry), |_| Ok(()))
    }

    #[inline(never)]
    fn add(
        &self,
        line: &str,
        entry: Option<Entry>,
        sync: fn(&std::fs::File) -> std::io::Result<()>,
    ) -> Result<()> {
        let mut writes = self
            .writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (file, entries) = &mut *writes;
        entries.extend(entry);
        file.write_all(line.as_bytes())
            .and_then(|()| sync(file))
            .map_err(|error| {
                let pending = self.root.join(PENDING_FILE);
                crate::io_error(&pending.to_string_lossy(), "withFile", &error)
            })
    }

    #[inline(never)]
    pub(super) fn finish(self, record: &mut OutputRecord) {
        let (_, entries) = self
            .writes
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in entries {
            let key = lookup_key(&entry.path);
            record.interrupted.remove(&key);
            record.entries.insert(key, entry);
            record.dirty = true;
        }
        record.finish();
    }
}

fn sync(file: &std::fs::File) -> std::io::Result<()> {
    match file.sync_data() {
        Err(error) if has_no_sync(&error) => Ok(()),
        result => result,
    }
}

/// Some network folders have no sync operation. macOS then gives `ENOTSUP`,
/// which has no [`std::io::ErrorKind`].
fn has_no_sync(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    #[cfg(unix)]
    if error.raw_os_error() == Some(nix::errno::Errno::ENOTSUP as i32) {
        return true;
    }
    matches!(
        error.kind(),
        ErrorKind::Unsupported | ErrorKind::InvalidInput
    )
}

/// Returns the path of `path` below `root`, with `/` between the parts, or
/// `None` when the real path is outside `root`.
fn relative_in(root: &Path, path: &Path) -> Option<String> {
    let real = resolve_real_path(path).ok()?;
    let rel = real.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|part| match part {
            Component::Normal(name) => Some(encode(name).into_owned()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn source_field(root: &Path, source: Option<&Path>) -> Option<String> {
    source
        .and_then(|source| resolve_real_path(source).ok())
        .map(|source| relative_from(root, &source))
}

fn read_pending(root: &Path) -> String {
    let pending = root.join(PENDING_FILE);
    match std::fs::symlink_metadata(&pending) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_RECORD_BYTES => {
            std::fs::read_to_string(&pending).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Takes over the files of a build that stopped before it wrote its record, and
/// removes its temporary files. Each hash line of the pending file goes into the
/// record, so a file that the user changed after the stop is refused as a
/// changed file. An intent line goes into the record when the output has its
/// hash. Each other planned output stays in the pending file as interrupted.
#[inline(never)]
pub(super) fn recover_interrupted_build(root: &Path, lock: LockState) {
    let is_stopped = std::fs::symlink_metadata(root.join(PENDING_FILE)).is_ok();
    remove_temporary_files(root, is_stopped, lock);
    if !is_stopped {
        return;
    }
    let text = read_pending(root);
    let mut record = OutputRecord::load(root);
    let mut written: HashMap<String, Entry> = HashMap::new();
    let mut confirmed: HashSet<String> = HashSet::new();
    for line in text.lines() {
        let (entry, is_written) = match line.strip_prefix(INTENT) {
            Some(intent) => (parse_line(&intent.replace(INTENT, "\t")), false),
            None if line.contains('\t') => (parse_line(line), true),
            None => continue,
        };
        if let Some(entry) = entry {
            let key = lookup_key(&entry.path);
            if is_written {
                confirmed.insert(key.clone());
            } else {
                confirmed.remove(&key);
            }
            written.insert(key, entry);
        }
    }
    let mut recovered = 0usize;
    written.retain(|key, entry| {
        let is_current =
            hash_output(&root.join(decode(&entry.path))).as_deref() == Some(entry.hash.as_str());
        recovered += usize::from(is_current);
        is_current || confirmed.contains(key)
    });
    record.dirty |= !written.is_empty();
    let planned: HashMap<String, String> = text
        .lines()
        .filter(|line| !line.contains('\t'))
        .filter_map(|line| unescape(line).filter(|rel| is_plain_relative(rel)))
        .map(|rel| (lookup_key(&rel), rel))
        .collect();
    record.interrupted.clear();
    let mut interrupted = HashSet::new();
    for (key, rel) in planned {
        if !written.contains_key(&key)
            && matches!(
                record.state_of(&root.join(decode(&rel))),
                Ok(Existing::Untracked | Existing::Changed)
            )
        {
            interrupted.insert(key);
        }
    }
    record.interrupted = interrupted;
    record.entries.extend(written);
    record.finish();
    if recovered > 0 {
        note(&say!(
            "recorded {} in '{}' that an interrupted build wrote",
            display: count_files(recovered),
            root.display()
        ));
    }
}

fn reason(state: Existing) -> &'static str {
    match state {
        Existing::Changed => cold!("the file changed after Weavon wrote it"),
        Existing::SymbolicLink => cold!("the path is a symbolic link"),
        Existing::Interrupted => {
            cold!(
                "a build stopped while it wrote this file, so Weavon cannot tell if you changed it"
            )
        }
        _ => cold!("Weavon has no record that it wrote this file"),
    }
}

fn count_files(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        weavon::ast::join_text!(count, " files")
    }
}

fn list_names(names: &[String]) -> String {
    let mut text = names
        .iter()
        .take(LISTED_NAMES)
        .map(String::as_str)
        .collect_vec()
        .join(", ");
    if names.len() > LISTED_NAMES {
        text.push_str(" and ");
        weavon_data::push_usize(&mut text, names.len() - LISTED_NAMES);
        text.push_str(" more");
    }
    text
}

/// Hashes a regular file. Unlike the cache hash, it has no size limit, so a
/// large PDF is recorded too.
fn hash_output(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    std::fs::read(path)
        .ok()
        .map(|bytes| weavon::shared::sha256_hex(&bytes))
}

#[inline(never)]
fn parse_line(line: &str) -> Option<Entry> {
    let mut fields = line.split('\t');
    let hash = fields.next()?;
    let path = unescape(fields.next()?)?;
    let source = match fields.next() {
        None | Some("") => None,
        Some(raw) => Some(unescape(raw)?),
    };
    let valid_hash =
        hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (valid_hash && fields.next().is_none() && is_plain_relative(&path)).then(|| Entry {
        path,
        hash: hash.to_owned(),
        source,
    })
}

/// True for a relative path with only plain names: no root, no drive, no
/// `.` and no `..`. Only such a path can name a file in the output folder.
fn is_plain_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn lookup_key(path: &str) -> String {
    if cfg!(any(target_os = "macos", windows)) {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

/// Gives the path of `target` from `root`, for example `../docs/a.md`.
#[inline(never)]
pub(crate) fn relative_from(root: &Path, target: &Path) -> String {
    let root_parts: Vec<Component<'_>> = root.components().collect_vec();
    let target_parts: Vec<Component<'_>> = target.components().collect_vec();
    let common = root_parts
        .iter()
        .zip(&target_parts)
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return target.to_string_lossy().replace('\\', "/");
    }
    let mut parts: Vec<String> = vec!["..".to_owned(); root_parts.len() - common];
    parts.push_all(
        target_parts
            .at(common..)
            .iter()
            .map(|part| encode(part.as_os_str()).into_owned()),
    );
    parts.join("/")
}

#[inline(never)]
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%25"),
            '\0' => out.push_str("%00"),
            '\t' => out.push_str("%09"),
            '\n' => out.push_str("%0A"),
            '\r' => out.push_str("%0D"),
            other => out.push(other),
        }
    }
    out
}

#[inline(never)]
fn unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        out.push_str(rest.at(..at));
        let code = rest.get(at + 1..at + 3)?;
        out.push(weavon::ast::match_name! { code,
            "25" => '%',
            "00" => '\0',
            "09" => '\t',
            "0A" => '\n',
            "0D" => '\r',
            _ => return None,
        });
        rest = rest.at(at + 3..);
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{escape, is_plain_relative, parse_line, relative_from, unescape};
    use std::path::Path;

    #[test]
    fn changes_after_the_write_never_become_the_recorded_bytes() {
        use super::{Existing, OutputRecord, PENDING_FILE, RECORD_FILE};
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("weavon-write-hash-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("page.html");
        let mut record = OutputRecord::load(&root);
        let journal = record.begin(std::slice::from_ref(&path)).unwrap();
        let bytes = b"output";
        let hash = weavon::shared::sha256_hex(bytes);
        let line = format!("{hash}\tpage.html\t\n");
        let entry = parse_line(line.trim_end_matches('\n')).unwrap();
        std::fs::write(&path, bytes).unwrap();
        std::fs::write(&path, b"edit before journal").unwrap();
        journal.written(entry).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join(PENDING_FILE)).unwrap(),
            format!("page.html\n{line}")
        );
        std::fs::write(&path, b"edit before record").unwrap();
        journal.finish(&mut record);
        assert_eq!(
            std::fs::read_to_string(root.join(RECORD_FILE)).unwrap(),
            line
        );
        assert_eq!(
            OutputRecord::load(&root).state_of(&path).unwrap(),
            Existing::Changed
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_with_no_sync_operation_is_no_error() {
        use nix::errno::Errno;
        let is_ignored = |code: Errno| super::has_no_sync(&std::io::Error::from(code));
        assert!([Errno::ENOTSUP, Errno::EINVAL].into_iter().all(is_ignored));
        assert!(![Errno::EIO, Errno::ENOSPC].into_iter().any(is_ignored));
    }

    #[test]
    fn a_hash_line_that_cannot_be_written_is_an_error_and_the_record_keeps_the_hash() {
        use super::{Existing, OutputRecord, PENDING_FILE};
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("weavon-hash-line-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("page.html");
        let mut record = OutputRecord::load(&root);
        let journal = record.begin(std::slice::from_ref(&path)).unwrap();
        journal.writes.lock().unwrap().0 = std::fs::File::open(root.join(PENDING_FILE)).unwrap();
        std::fs::write(&path, b"output").unwrap();
        let hash = weavon::shared::sha256_hex(b"output");
        let entry = parse_line(&format!("{hash}\tpage.html\t")).unwrap();
        let error = journal.written(entry).unwrap_err();
        assert!(error.to_string().contains(PENDING_FILE), "{error}");
        journal.finish(&mut record);
        assert_eq!(
            OutputRecord::load(&root).state_of(&path).unwrap(),
            Existing::Unchanged
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn record_paths_stay_inside_the_output_folder() {
        for bad in [
            "",
            "/etc/passwd",
            "../a.html",
            "a/../../b",
            "./a",
            "a//b",
            "C:\\x",
            "a\\..\\b",
        ] {
            assert!(!is_plain_relative(bad), "{bad}");
        }
        assert!(is_plain_relative("sub/b.html"));
        let hash = "a".repeat(64);
        assert!(parse_line(&format!("{hash}\t../x.txt\t")).is_none());
        assert!(parse_line(&format!("{hash}\t/x.txt")).is_none());
        assert!(parse_line(&format!("{}\tx.txt", "A".repeat(64))).is_none());
        let entry = parse_line(&format!("{hash}\tsub/b.html\t../docs/sub/b.md")).unwrap();
        assert_eq!(entry.source.as_deref(), Some("../docs/sub/b.md"));
    }

    #[test]
    fn escaped_names_round_trip() {
        let name = "a\tb\nc%d.html";
        assert_eq!(unescape(&escape(name)).as_deref(), Some(name));
        assert!(unescape("bad%zz").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn record_lines_distinguish_raw_bytes_from_literal_escapes() {
        use super::{Entry, decode, encode};
        use std::os::unix::ffi::OsStrExt as _;

        let name = std::ffi::OsStr::from_bytes(b"x-\xff%00fe.html");
        let entry = Entry {
            path: encode(name).into_owned(),
            hash: "b".repeat(64),
            source: None,
        };
        let line = entry.line();
        assert!(!line.contains('\0'));
        let read = parse_line(line.trim_end_matches('\n')).unwrap();
        assert_eq!(decode(&read.path).as_os_str(), name);
    }

    #[test]
    fn relative_source_paths_climb_out_of_the_output_folder() {
        assert_eq!(
            relative_from(Path::new("/p/dist"), Path::new("/p/docs/sub/b.md")),
            "../docs/sub/b.md"
        );
        assert_eq!(
            relative_from(Path::new("/p/dist"), Path::new("/p/dist/a.md")),
            "a.md"
        );
    }
}
