//! The index of the workspace: definitions, references, rename and symbols
//! across the open documents and the files that no client opened.
//!
//! Each request for the index compares the change time and the length of
//! each file with the index, and reads only the files that changed. So a
//! client that sends no file events still gets current results.

use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;

use weavon::{CancelToken, Context, FormatId, PinnedRoot, formats};
use weavon_core::OpenFolder;

use super::document::{Doc, key_char, line_start, path_uri};
#[cfg(windows)]
use super::folder::Hold;
use super::folder::{Entry, Listed, Stamp, entries, open_child, regular_file};
use super::references::bib_entries;
use super::requests::include;
use super::scan::{Kind, Mark, with_id};
use super::{Fail, Lsp, MAX_BIB_BYTES, Roots, json_str};

/// The largest number of files in the index, and of their bytes.
const MAX_FILES: usize = 10_000;
const MAX_BYTES: u64 = 64 << 20;
/// The largest number of folder entries that one request looks at.
const MAX_ENTRIES: usize = 200_000;
/// The largest number of results of `workspace/symbol`.
const MAX_SYMBOLS: usize = 500;
/// The LSP range of the start of a file.
const TOP: &str = r#"{"start":{"line":0,"character":0},"end":{"line":0,"character":0}}"#;
const MOVED: &str = "a folder of the workspace was moved or replaced";
const LATE: &str = "a folder did not exist when the client opened it";
/// The LSP error code for a request with valid parameters that failed.
pub(super) const REQUEST_FAILED: i64 = -32803;

/// A folder in which the server reads files.
#[derive(Debug)]
pub(super) struct Root {
    pub(super) pinned: PinnedRoot,
    /// The path that the client uses for the folder.
    shown: PathBuf,
    #[cfg(windows)]
    _hold: Hold,
}

impl Root {
    pub(super) fn new(shown: PathBuf) -> Option<Rc<Self>> {
        #[cfg(windows)]
        let hold = Hold::new(&shown).ok()?;
        let pinned = PinnedRoot::new(&shown).ok()?;
        // A link of the path can change after the server opens the folder.
        #[cfg(windows)]
        if hold.path != pinned.path() {
            return None;
        }
        Some(Rc::new(Root {
            #[cfg(windows)]
            _hold: hold,
            pinned,
            shown,
        }))
    }

    pub(super) fn open_parent<'p>(&self, path: &'p Path) -> Option<(OpenFolder, &'p OsStr)> {
        let folder = self.pinned.open_folder(path.parent()?).ok()?;
        Some((folder, path.file_name()?))
    }

    fn open_to_list(&self, path: &Path, parent: &mut Option<OpenFolder>) -> io::Result<Listed> {
        let below = path.parent().zip(path.file_name());
        let below = below.filter(|_| path != self.pinned.path());
        if below.is_none() && !self.is_in_place() {
            return Err(io::Error::other(MOVED));
        }
        let (folder, name) = below.unwrap_or((path, OsStr::new(".")));
        let open = match parent.take() {
            Some(open) if open.path() == folder => open,
            _ => self.pinned.open_folder(folder)?,
        };
        open_child(&self.pinned, parent.insert(open), name)
    }

    fn is_in_place(&self) -> bool {
        let is_pinned = |now: PinnedRoot| {
            now.path() == self.pinned.path() && now.identity() == self.pinned.identity()
        };
        self.pinned.open_folder(self.pinned.path()).is_ok()
            && PinnedRoot::new(&self.shown).is_ok_and(is_pinned)
    }

    fn uri(&self, path: &Path) -> String {
        let below = path.strip_prefix(self.pinned.path()).unwrap_or(path);
        path_uri(&self.shown.join(below))
    }
}

/// A folder that the client named, and its root when the folder existed then.
#[derive(Debug)]
pub(super) struct Named {
    path: PathBuf,
    pub(super) root: Option<Rc<Root>>,
}

impl Named {
    pub(super) fn new(path: PathBuf) -> Self {
        let root = Root::new(path.clone());
        Named { path, root }
    }

    /// Returns why the index does not have the files that the folder has now.
    fn left_out(&self) -> Option<&'static str> {
        match &self.root {
            Some(root) => (!root.is_in_place()).then_some(MOVED),
            None => Root::new(self.path.clone()).map(|_| LATE),
        }
    }
}

/// What a [`Target`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Space {
    /// A document.
    File,
    /// An identifier of one document.
    Anchor,
    /// A footnote of one document.
    Note,
    /// A bibliography key. It has no document.
    Key,
}

/// The thing that a [`Mark`] names.
#[derive(Debug, Clone, Copy)]
struct Target<'d> {
    space: Space,
    doc: Option<usize>,
    name: &'d str,
}

type Place<'d> = (&'d Doc, &'d Mark);

pub(super) struct Found {
    pub(super) root: Rc<Root>,
    pub(super) path: PathBuf,
    stamp: Stamp,
}

impl Found {
    pub(super) fn new(root: Rc<Root>, path: PathBuf) -> Option<Self> {
        let (folder, name) = root.open_parent(&path)?;
        let stamp = regular_file(&folder, name)?;
        root.is_in_place().then_some(Found { root, path, stamp })
    }
}

/// Returns the format of a file name when the index reads such files.
fn indexed(name: &str) -> Option<&'static str> {
    if name.ends_with(".qmd") || name.ends_with(".Rmd") || name.ends_with(".rmd") {
        return Some(FormatId::Markdown.as_str());
    }
    let format = formats::format_from_extension(name).filter(|_| !name.ends_with(".txt"))?;
    matches!(
        FormatId::from_name(format)?,
        FormatId::Markdown
            | FormatId::Latex
            | FormatId::Org
            | FormatId::Rst
            | FormatId::Asciidoc
            | FormatId::Typst
            | FormatId::Djot
            | FormatId::Bibtex
            | FormatId::Biblatex
    )
    .then_some(format)
}

/// Returns why the index has no file of a folder that gave an error. A folder
/// that the user cannot read gives no reason.
fn left_out(error: &io::Error) -> Option<&'static str> {
    // The system refuses a folder of a different user with an error code.
    let is_unreadable =
        error.kind() == io::ErrorKind::PermissionDenied && error.raw_os_error().is_some();
    (!is_unreadable).then_some(MOVED)
}

/// Finds the files of the index in some folders, with no symbolic link. It
/// reads a folder once, also when a root is equal to or in a different root.
fn walk(
    roots: Vec<Rc<Root>>,
    deep: bool,
    cancel: &CancelToken,
    out: &mut Vec<Found>,
) -> Option<&'static str> {
    let mut partial = None;
    let mut parent = None;
    let mut count = 0;
    let mut seen = BTreeSet::new();
    let start = |root: Rc<Root>| (root.pinned.path().to_path_buf(), root);
    let mut folders: VecDeque<_> = roots.into_iter().map(start).collect();
    // The nearest folders come first, so a limit cuts the deepest files.
    while let Some((folder, root)) = folders.pop_front() {
        if seen.contains(&folder) {
            continue;
        }
        let open = match root.open_to_list(&folder, &mut parent) {
            Ok(open) => open,
            Err(error) => {
                partial = partial.or(left_out(&error));
                continue;
            }
        };
        seen.insert(folder.clone());
        let list = match entries(&open) {
            Ok(list) => list,
            Err(error) => {
                partial = partial.or(left_out(&error));
                continue;
            }
        };
        let mut ordered = Vec::new();
        for entry in list {
            if count == MAX_ENTRIES || cancel.is_cancelled() {
                return Some("the workspace has too many files");
            }
            count += 1;
            ordered.push(entry);
        }
        ordered.sort_cold_by(|a, b| a.name.cmp(&b.name));
        for Entry { name, is_folder } in ordered {
            if out.len() >= MAX_FILES || cancel.is_cancelled() {
                return Some("the workspace has too many files");
            }
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            let path = folder.join(name);
            if is_folder {
                if deep {
                    folders.push_back((path, Rc::clone(&root)));
                }
            } else if indexed(name).is_some()
                && let Some(stamp) = regular_file(&open, OsStr::new(name))
            {
                let root = Rc::clone(&root);
                out.push(Found { root, path, stamp });
            }
        }
    }
    partial
}

/// Returns the path that a link target `file` of a document names. It does
/// not read the file system.
fn link_path(doc: &Doc, file: &str) -> Option<PathBuf> {
    let mut path = doc.path.clone()?;
    path.pop();
    for part in Path::new(file).components() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            Component::CurDir => {}
            part => path.push(part),
        }
    }
    Some(path)
}

/// Returns the kind of the mark that defines an identifier in a document. A
/// label in the source has priority over the heading that has the label.
fn defines(doc: &Doc, name: &str) -> Option<Kind> {
    let marks = doc.marks.iter().map(|mark| (mark.kind, &mark.name));
    let marks = marks.filter(|(kind, other)| *kind <= Kind::Label && *other == name);
    marks.map(|(kind, _)| kind).max()
}

/// Returns what a key names in a document that does not define the key: a
/// bibliography entry, or else a label of a different document.
fn global<'d>(docs: &[&Doc], name: &'d str) -> Target<'d> {
    let mut found = Target {
        space: Space::Key,
        doc: None,
        name,
    };
    for (index, doc) in docs.iter().enumerate() {
        for mark in doc.marks.iter().filter(|mark| mark.name == name) {
            if mark.kind == Kind::Entry {
                found.space = Space::Key;
                found.doc = None;
                return found;
            }
            // The order of the URIs does not change when a client opens a file.
            if mark.kind == Kind::Label && found.doc.is_none_or(|at| docs.at(at).uri > doc.uri) {
                found.space = Space::Anchor;
                found.doc = Some(index);
            }
        }
    }
    found
}

/// Returns the shortest mark at a byte offset.
fn mark_at(doc: &Doc, at: usize) -> Option<&Mark> {
    let marks = doc.marks.iter();
    marks
        .filter(|mark| mark.full.start <= at && at <= mark.full.end)
        .min_by_key(|mark| mark.full.len())
}

impl Lsp<'_> {
    fn all(&self) -> Vec<&Doc> {
        self.docs.iter().chain(&self.files).collect()
    }

    /// Returns the index in [`Lsp::all`] of the document that a link names.
    fn linked(&self, doc: &Doc, file: &str) -> Option<usize> {
        let path = link_path(doc, file);
        let path = path.as_deref().map(Path::as_os_str);
        let open = self.docs.iter().position(|doc| doc.path() == path);
        open.or_else(|| {
            let files = self.files.binary_search_by(|doc| doc.path().cmp(&path));
            Some(self.docs.len() + files.ok()?)
        })
    }

    fn left_out_folder(&self) -> Option<&'static str> {
        match &self.roots {
            Roots::Workspace(folders) => folders.iter().find_map(Named::left_out),
            Roots::PerDocument => self
                .docs
                .iter()
                .find_map(|doc| doc.folder_at_open.as_ref()?.left_out()),
        }
    }

    /// Reads the files of the workspace that changed after the last call.
    /// Without workspace roots, the index has the folder of the document
    /// `uri`, and no folder below it.
    pub(super) fn refresh(&mut self, uri: &str, cancel: &CancelToken) {
        let mut found = Vec::new();
        let deep = matches!(self.roots, Roots::Workspace(_));
        let partial = walk(self.roots(uri), deep, cancel, &mut found);
        if cancel.is_cancelled() {
            return;
        }
        for doc in &self.docs {
            let names = doc.parsed.bibliography.iter();
            found.extend(names.filter_map(|name| self.jail(&doc.uri, name)));
        }
        self.partial = self.left_out_folder().or(partial).map(str::to_owned);
        found.sort_cold_by(|a, b| b.path.as_os_str().cmp(a.path.as_os_str()));
        let mut cx = self.context(Some(cancel), uri);
        cx.set_show_messages(false);
        // `old` is in path order, so `pop` gives its files in the order of
        // `found`.
        let mut old = std::mem::take(&mut self.files);
        let mut last = None;
        let mut bytes = 0_u64;
        for file in found {
            let path = Some(file.path.as_os_str());
            if last.as_deref() == path || self.docs.iter().any(|doc| doc.path() == path) {
                continue;
            }
            while old.last().is_some_and(|doc| doc.path() > path) {
                old.pop();
            }
            let same = |doc: &Doc| doc.path() == path && doc.stamp == Some(file.stamp);
            bytes = bytes.saturating_add(file.stamp.len);
            let doc = if old.last().is_some_and(same) {
                old.pop()
            } else if bytes > MAX_BYTES || cx.check_deadline().is_err() {
                None
            } else {
                load(&file, &mut cx)
            };
            match doc {
                Some(doc) => self.files.push(doc),
                None => {
                    self.partial = Some(weavon_data::concat2(
                        "the index does not have ",
                        &file.root.uri(&file.path),
                    ));
                }
            }
            last = Some(file.path.into_os_string());
        }
        self.files.reverse();
    }

    /// Returns what a mark names. `own` is the result of [`defines`] for the
    /// document of the mark, and `global` is the result of [`global`].
    fn target<'d>(
        &self,
        docs: &[&'d Doc],
        index: usize,
        mark: &'d Mark,
        own: Option<Kind>,
        global: Target<'d>,
    ) -> Option<Target<'d>> {
        let mut doc = Some(index);
        let space = match mark.kind {
            Kind::Entry => {
                return Some(Target {
                    space: Space::Key,
                    doc: None,
                    name: &mark.name,
                });
            }
            Kind::Use if own.is_none() => return Some(global),
            Kind::Note | Kind::NoteUse => Space::Note,
            Kind::Link if !mark.file.is_empty() => {
                doc = Some(self.linked(docs.at(index), &mark.file)?);
                if mark.name.is_empty() {
                    Space::File
                } else {
                    Space::Anchor
                }
            }
            _ => Space::Anchor,
        };
        Some(Target {
            space,
            doc,
            name: &mark.name,
        })
    }

    /// Returns each mark that names a target. For a file, a link to an
    /// identifier of the file counts too.
    fn occurrences<'d>(&self, docs: &[&'d Doc], wanted: Target<'d>) -> Vec<Place<'d>> {
        let mut out = Vec::new();
        let global = global(docs, wanted.name);
        let file = wanted.space == Space::File;
        for (index, &doc) in docs.iter().enumerate() {
            let own = defines(doc, wanted.name);
            for mark in &doc.marks {
                let candidate = if file {
                    !mark.file.is_empty()
                } else {
                    mark.name == wanted.name
                };
                if candidate
                    && let Some(found) = self.target(docs, index, mark, own, global)
                    && found.doc == wanted.doc
                    && (file || found.space == wanted.space)
                    && (mark.kind, own) != (Kind::Heading, Some(Kind::Label))
                {
                    out.push((doc, mark));
                }
            }
        }
        out
    }

    /// Returns the mark at an offset, what it names, and each mark that names
    /// the same thing.
    fn lookup<'d>(
        &self,
        docs: &[&'d Doc],
        uri: &str,
        at: usize,
    ) -> Option<(&'d Mark, Target<'d>, Vec<Place<'d>>)> {
        let index = docs.iter().position(|doc| doc.uri == uri)?;
        let doc: &'d Doc = docs.at(index);
        let mark = mark_at(doc, at)?;
        let own = defines(doc, &mark.name);
        let target = self.target(docs, index, mark, own, global(docs, &mark.name))?;
        Some((mark, target, self.occurrences(docs, target)))
    }

    /// Returns the marks that define the mark at an offset. The bibliography
    /// files of the document have priority over other files with the same key.
    fn definitions<'d>(&self, docs: &[&'d Doc], uri: &str, at: usize) -> Vec<Place<'d>> {
        let Some((_, target, mut found)) = self.lookup(docs, uri, at) else {
            return Vec::new();
        };
        found.retain(|(_, mark)| mark.kind.defines());
        if target.space == Space::Key {
            for name in self
                .doc(uri)
                .map_or(&[][..], |doc| &doc.parsed.bibliography)
            {
                let path = self.jail(uri, name).map(|file| file.path);
                let own = |place: &Place<'_>| {
                    path.is_some() && place.0.path() == path.as_deref().map(Path::as_os_str)
                };
                if found.iter().any(own) {
                    found.retain(own);
                }
            }
        }
        found
    }

    /// Returns the locations of the definition of the mark at an offset.
    pub(super) fn definition(&self, uri: &str, at: usize) -> Vec<String> {
        let Some(doc) = self.doc(uri) else {
            return Vec::new();
        };
        // An include or a link can name a file that is not in the index, for
        // example an image.
        let link = mark_at(doc, at).filter(|mark| mark.name.is_empty());
        let file = include(&doc.text, at).or(link.map(|mark| mark.file.as_str()));
        if let Some(file) = file {
            let file = self.jail(uri, file);
            return file
                .iter()
                .map(|file| location(&file.root.uri(&file.path), TOP))
                .collect();
        }
        let mut out = Vec::new();
        for (doc, mark) in self.definitions(&self.all(), uri, at) {
            let (start, end) = element(doc, mark);
            out.push(self.location(doc, start, end));
        }
        out
    }

    /// Returns the Markdown text of the definition of the mark at an offset.
    pub(super) fn hover(&self, uri: &str, at: usize) -> Option<String> {
        let (doc, mark) = *self.definitions(&self.all(), uri, at).first()?;
        if mark.kind == Kind::Entry {
            let mut entries = bib_entries(&doc.text).into_iter();
            let e = entries.find(|entry| entry.start == mark.id.start)?;
            return Some(weavon_data::concat_slices(&[
                "**@", &e.key, "**: ", &e.author, " (", &e.year, "). *", &e.title, "*",
            ]));
        }
        let (start, _) = element(doc, mark);
        let line = doc.text.at(line_start(&doc.text, start)..).lines().next()?;
        Some(weavon_data::concat4(
            "**",
            &mark.name,
            "**\n\n",
            line.trim(),
        ))
    }

    /// Returns `true` for a link to an identifier that its file, which is in
    /// the index, does not have.
    pub(super) fn is_broken(&self, doc: &Doc, mark: &Mark) -> bool {
        self.linked(doc, &mark.file).is_some_and(|at| {
            let docs = self.all();
            let doc = docs.at(at);
            defines(doc, &mark.name).is_none() && doc.parsed.anchor(&mark.name).is_none()
        })
    }

    fn location(&self, doc: &Doc, start: usize, end: usize) -> String {
        location(&doc.uri, &doc.lines(self.utf8).range(start, end))
    }

    /// Returns the locations of the uses of the mark at an offset. On the
    /// first heading of a document, the links to the document count too.
    pub(super) fn references(&self, uri: &str, at: usize, declaration: bool) -> Vec<String> {
        let docs = self.all();
        let Some((mark, target, mut found)) = self.lookup(&docs, uri, at) else {
            return Vec::new();
        };
        if mark.kind.defines()
            && let Some(index) = target.doc
            && let Some(title) = docs.at(index).parsed.outline.first()
            && (title.start..=title.end).contains(&at)
        {
            let file = Target {
                space: Space::File,
                ..target
            };
            let mut links = self.occurrences(&docs, file);
            links.retain(|(_, mark)| mark.name.is_empty());
            found.append(&mut links);
        }
        let mut out = Vec::new();
        for (doc, mark) in found {
            if declaration || !mark.kind.defines() {
                out.push(self.location(doc, mark.full.start, mark.full.end));
            }
        }
        out
    }

    /// Returns the edit that changes the identifier at an offset to `new_name`.
    /// Without `new_name`, the result is the range and the text to change.
    pub(super) fn rename(
        &self,
        uri: &str,
        at: usize,
        new_name: Option<&str>,
    ) -> Result<String, Fail> {
        let fail = |message: &str| Err((REQUEST_FAILED, message.to_owned()));
        let docs = self.all();
        let Some((mark, target, found)) = self.lookup(&docs, uri, at) else {
            return fail("no identifier is here");
        };
        // Rename adds `{#new}` to a heading only in Markdown.
        let is_source = |(doc, mark): &Place<'_>| {
            mark.kind.defines()
                && (mark.kind != Kind::Heading || doc.format() == Some(FormatId::Markdown))
        };
        let note = target.space == Space::Note;
        let desynced = self
            .docs
            .iter()
            .any(|doc| doc.desynced)
            .then_some("a document in the workspace is out of sync");
        let partial = self.partial.as_deref().or(desynced).filter(|_| !note);
        if mark.name.is_empty() || !found.iter().any(is_source) {
            return fail(partial.unwrap_or("no source defines this identifier"));
        }
        let Some(new_name) = new_name else {
            let doc = docs.iter().find(|doc| doc.uri == uri);
            let start = match mark.kind {
                Kind::Heading => mark.full.start,
                _ => mark.id.start,
            };
            let range = doc.map(|doc| doc.lines(self.utf8).range(start, mark.full.end));
            return Ok(weavon_data::concat5(
                "{\"range\":",
                &range.unwrap_or_default(),
                ",\"placeholder\":",
                &json_str(&mark.name),
                "}",
            ));
        };
        let new_name = new_name.trim_start_matches(['@', '#']);
        // An attribute list permits fewer characters than a citation key.
        let attribute = found.iter().any(|(doc, mark)| {
            matches!(mark.kind, Kind::Heading | Kind::Label)
                && doc.format() == Some(FormatId::Markdown)
        });
        if new_name.is_empty()
            || new_name.contains(|c| !key_char(c) || c == '@' || c == '#')
            || attribute && new_name.contains(['/', '+'])
            || new_name.ends_with(['.', ':', '-', '/'])
        {
            return fail("the new name is not a valid identifier");
        }
        for doc in &docs {
            let user =
                target.space == Space::Key || found.iter().any(|(user, _)| user.uri == doc.uri);
            for mark in &doc.marks {
                if mark.name == new_name
                    && mark.kind.defines()
                    && (mark.kind == Kind::Note) == note
                    && (user || mark.kind == Kind::Entry)
                {
                    return fail("the new name is in use");
                }
            }
        }
        if let Some(cause) = partial {
            return fail(cause);
        }
        let mut changes = String::new();
        let mut last = "";
        for (doc, mark) in found {
            if doc.uri == last {
                changes.push(',');
            } else {
                changes.push_str(if last.is_empty() { "" } else { "]," });
                changes.push_str(&json_str(&doc.uri));
                changes.push_str(":[");
                last = &doc.uri;
            }
            let lines = doc.lines(self.utf8);
            changes.push_str(&if mark.kind == Kind::Heading {
                let (range, text) = with_id(&doc.text, mark, new_name);
                lines.edit(range.start, range.end, &text)
            } else {
                lines.edit(mark.id.start, mark.id.end, new_name)
            });
        }
        Ok(weavon_data::concat3("{\"changes\":{", &changes, "]}}"))
    }

    /// Returns the headings, labels and bibliography keys that hold the
    /// letters of `query` in order. The names that hold `query` come first.
    pub(super) fn workspace_symbols(&self, query: &str) -> Vec<String> {
        let query = query.to_lowercase();
        let mut out = Vec::new();
        for full in [true, false] {
            for doc in self.all() {
                let file = doc.uri.rsplit('/').next().unwrap_or_default();
                let file = json_str(&weavon_core::shared::percent_decode(file));
                let mut add = |name: &str, kind: &str, start: usize, end: usize| {
                    let lower = name.to_lowercase();
                    let mut letters = lower.chars();
                    if out.len() < MAX_SYMBOLS
                        && lower.contains(&query) == full
                        && query.chars().all(|c| letters.any(|letter| letter == c))
                    {
                        out.push(weavon_data::concat_slices(&[
                            "{\"name\":",
                            &json_str(name),
                            ",\"kind\":",
                            kind,
                            ",\"containerName\":",
                            &file,
                            ",\"location\":",
                            &self.location(doc, start, end),
                            "}",
                        ]));
                    }
                };
                for heading in &doc.parsed.outline {
                    add(&heading.title, "15", heading.start, heading.end);
                }
                for mark in &doc.marks {
                    if matches!(mark.kind, Kind::Label | Kind::Entry) {
                        add(&mark.name, "20", mark.full.start, mark.full.end);
                    }
                }
            }
        }
        out
    }
}

/// Returns the byte range of the element that a mark defines.
fn element(doc: &Doc, mark: &Mark) -> (usize, usize) {
    let anchor = doc.parsed.anchor(&mark.name);
    let anchor = anchor.filter(|_| mark.kind != Kind::Note);
    anchor.unwrap_or((mark.full.start, mark.full.end))
}

fn location(uri: &str, range: &str) -> String {
    weavon_data::concat5("{\"uri\":", &json_str(uri), ",\"range\":", range, "}")
}

fn load(file: &Found, cx: &mut Context) -> Option<Doc> {
    let (folder, name) = file.root.open_parent(&file.path)?;
    let bytes = folder.read_file(name, MAX_BIB_BYTES).ok()?;
    let from = indexed(name.to_str()?).unwrap_or(FormatId::Biblatex.as_str());
    let mut doc = Doc::new(
        &file.root.uri(&file.path),
        String::from_utf8(bytes).ok()?,
        Some(from),
    );
    // After a read error, the document has the marks of the text scan.
    let _ = doc.parse(cx);
    doc.parsed.nodes = Vec::new();
    doc.path = Some(file.path.clone());
    // A change can keep the length and the change time when the clock of the
    // file system is coarse. So a file that changed just now gets no stamp.
    let settled = SystemTime::now().checked_sub(Duration::from_secs(2));
    doc.stamp = Some(file.stamp).filter(|stamp| Some(stamp.modified) < settled);
    Some(doc)
}

#[test]
fn deterministic_walk_sorts_before_the_file_limit() {
    let base = std::env::temp_dir().join(format!("weavon-lsp-order-{}", std::process::id()));
    std::fs::create_dir(&base).unwrap();
    for name in ["b.md", "a.md", "C.md"] {
        std::fs::write(base.join(name), []).unwrap();
    }
    let root = Root::new(base.clone()).unwrap();
    let mut found = Vec::new();
    found.resize_with(MAX_FILES - 1, || Found {
        root: Rc::clone(&root),
        path: base.clone(),
        stamp: Stamp {
            modified: SystemTime::UNIX_EPOCH,
            len: 0,
        },
    });
    let partial = walk(vec![root], true, &CancelToken::new(), &mut found);
    let last = found.pop().unwrap().path;
    drop(found);
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(partial, Some("the workspace has too many files"));
    assert!(last.ends_with("C.md"), "{last:?}");
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_walk_does_not_list_the_folder_that_replaced_a_root() {
        let base = std::env::temp_dir().join(format!("weavon-lsp-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for name in ["work/inside.md", "other/outside.md"] {
            let path = base.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "# A\n").unwrap();
        }
        let root = Root::new(base.join("work")).unwrap();
        let names = || {
            let mut found = Vec::new();
            walk(
                vec![Rc::clone(&root)],
                true,
                &CancelToken::new(),
                &mut found,
            );
            let names = found.iter().map(|file| file.path.file_name().unwrap());
            names.map(OsStr::to_os_string).collect::<Vec<_>>()
        };
        assert_eq!(names(), ["inside.md"]);
        std::fs::rename(base.join("work"), base.join("moved")).unwrap();
        std::fs::rename(base.join("other"), base.join("work")).unwrap();
        assert!(names().is_empty(), "{:?}", names());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
