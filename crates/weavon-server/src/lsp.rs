//! The Language Server Protocol 3.17 server (`weavon lsp`) over stdio.
//!
//! A reader thread reads the frames. It handles `$/cancelRequest` at once,
//! so a cancel reaches the [`CancelToken`] of a request that runs. The main
//! thread handles the other messages in order. The queue between the two
//! threads has a limit; when it is full, the reader thread waits. The
//! server keeps open documents in memory and publishes lint and parse
//! diagnostics after each change. For a request about the workspace, the
//! server also reads the files that no client opened.
//!
//! The server reads files only in the workspace roots of `initialize`. When
//! `initialize` names no root, it reads files only in the folder that a
//! document had when the client opened it. On Unix, a different folder that
//! later takes the path of such a folder gives no file. On Windows, the server
//! keeps such a folder open, and the system refuses to rename or to delete the
//! folder and the folders above it.

use std::collections::VecDeque;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use weavon_ast::slicing::SliceExt as _;

use weavon::ast::json::JsonValue;
use weavon::lint::{LintOptions, lint_document};
use weavon::{
    CancelToken, CapabilityPolicy, CompatMode, ConfiguredNativeHost, Context, Diagnostic,
    NetworkPolicy, PolicyHost, Severity, formats,
};

use crate::preview::PreviewHandle;
use crate::rpc::{
    self, Call, FrameReader, Framing, INVALID_REQUEST, REQUEST_CANCELLED, SERVER_NOT_INITIALIZED,
    quote as json_str,
};

mod attributes;
mod document;
mod features;
mod folder;
mod format;
pub(crate) mod references;
mod requests;
mod scan;
mod workspace;

use document::{Doc, Lines, canonical, uri_path};
#[cfg(test)]
use document::{path_uri, token};
use references::{BibEntry, BibReader};
#[cfg(test)]
use references::{bib_entries, headings};
use workspace::{Found, Named, Root};

/// The largest number of bytes of all bibliography files of a document, and of
/// one file of the index.
const MAX_BIB_BYTES: usize = 4 << 20;
/// The largest number of queued messages and of their bytes.
const MAX_QUEUED: usize = 64;
const MAX_QUEUED_BYTES: usize = 16 << 20;
const CROSSREF_PREFIXES: &[&str] = &["fig:", "sec:", "tbl:", "eq:", "lst:"];
fn x_options() -> impl Iterator<Item = (&'static str, &'static str)> {
    crate::cold_text::get(crate::cold_text::LSP_X_OPTIONS)
        .lines()
        .filter_map(|line| line.split_once('\t'))
}

/// A message that waits for the main thread, with the ids of its requests.
struct Queued {
    bytes: Vec<u8>,
    ids: Vec<String>,
}

/// The state that the reader thread shares with the main thread.
#[derive(Default)]
struct Shared {
    frames: VecDeque<Queued>,
    /// The number of bytes in `frames`.
    bytes: usize,
    done: bool,
    /// The ids of queued requests with a cancel.
    cancelled: Vec<String>,
    /// The request that runs.
    current: Option<(String, CancelToken)>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Returns the id of a `$/cancelRequest`, or else the ids of the requests
/// of a message, as compact JSON.
fn scan(frame: &[u8]) -> (Option<String>, Vec<String>) {
    let Ok(tape) = rpc::parse(frame) else {
        return (None, Vec::new());
    };
    let root = tape.root();
    let id = |value: JsonValue<'_>| {
        value.lookup("method")?;
        value.lookup("id").map(|id| id.to_compact_json())
    };
    if root.lookup("method").and_then(|m| m.as_str()) == Some("$/cancelRequest") {
        let cancel = root.lookup("params").and_then(|p| p.lookup("id"));
        return (cancel.map(|id| id.to_compact_json()), Vec::new());
    }
    let ids = if root.is_array() {
        root.items().filter_map(id).collect()
    } else {
        id(root).into_iter().collect()
    };
    (None, ids)
}

type Fail = (i64, String);

enum Roots {
    PerDocument,
    Workspace(Vec<Named>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lifecycle {
    Uninitialized,
    Initialized,
    Shutdown,
}

struct Lsp<'p> {
    /// The documents that the client opened.
    docs: Vec<Doc>,
    /// The other files of the workspace, by path.
    files: Vec<Doc>,
    /// Why the last refresh of `files` left out a file.
    partial: Option<String>,
    utf8: bool,
    lifecycle: Lifecycle,
    preview: Option<&'p PreviewHandle>,
    roots: Roots,
}

/// Serves LSP on a byte stream with `Content-Length` framing until `exit`
/// or the end of the input. Returns the exit code: 0 after `shutdown`,
/// else 1.
///
/// # Errors
///
/// A write error of the output.
pub fn serve_lsp(
    input: Box<dyn Read + Send>,
    out: &mut dyn Write,
    preview: Option<&PreviewHandle>,
) -> io::Result<i32> {
    let shared = Arc::new((Mutex::new(Shared::default()), Condvar::new()));
    let reader_shared = Arc::clone(&shared);
    let _ = crate::spawn_boxed(
        None,
        None,
        Box::new(move || {
            let (state, ready) = &*reader_shared;
            let mut input = BufReader::new(input);
            let mut reader = FrameReader::new(&mut input, Some(Framing::Headers));
            while let Ok(Some(frame)) = reader.read_frame() {
                let (cancel, ids) = scan(&frame);
                let mut state = lock(state);
                match cancel {
                    Some(id) => match &state.current {
                        Some((current, token)) if *current == id => token.cancel(),
                        _ if !state.cancelled.contains(&id)
                            && state.frames.iter().any(|q| q.ids.contains(&id)) =>
                        {
                            state.cancelled.push(id);
                        }
                        _ => {}
                    },
                    None => {
                        while !state.frames.is_empty()
                            && (state.frames.len() >= MAX_QUEUED
                                || state.bytes + frame.len() > MAX_QUEUED_BYTES)
                        {
                            state = ready.wait(state).unwrap_or_else(|e| e.into_inner());
                        }
                        state.bytes += frame.len();
                        state.frames.push_back(Queued { bytes: frame, ids });
                    }
                }
                ready.notify_all();
            }
            lock(state).done = true;
            ready.notify_all();
        }),
    )?;
    let mut lsp = Lsp {
        docs: Vec::new(),
        files: Vec::new(),
        partial: None,
        utf8: false,
        lifecycle: Lifecycle::Uninitialized,
        preview,
        roots: Roots::PerDocument,
    };
    let (state, ready) = &*shared;
    loop {
        let (frame, frame_ids) = {
            let mut guard = lock(state);
            while guard.frames.is_empty() && !guard.done {
                guard = ready.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
            let Some(queued) = guard.frames.pop_front() else {
                break;
            };
            guard.bytes -= queued.bytes.len();
            ready.notify_all();
            (queued.bytes, queued.ids)
        };
        let mut notices = Vec::new();
        let mut exit = false;
        let reply = rpc::dispatch(&frame, None, rpc::MAX_BATCH_RESPONSE_BYTES, &mut |call| {
            if call.method == "exit" {
                exit = true;
                return None;
            }
            let Some(_) = call.id else {
                if lsp.lifecycle == Lifecycle::Initialized {
                    lsp.notify(call, &mut notices);
                }
                return None;
            };
            let id = call.id_json();
            let token = CancelToken::new();
            {
                let mut state = lock(state);
                if let Some(at) = state.cancelled.iter().position(|p| *p == id) {
                    state.cancelled.swap_remove(at);
                    return Some(rpc::error(&id, REQUEST_CANCELLED, "cancelled"));
                }
                state.current = Some((id.clone(), token.clone()));
            }
            let result = match lsp.lifecycle {
                Lifecycle::Uninitialized if call.method != "initialize" => Err((
                    SERVER_NOT_INITIALIZED,
                    "the server is not initialized".to_owned(),
                )),
                Lifecycle::Shutdown => Err((INVALID_REQUEST, "the server is shut down".to_owned())),
                _ => lsp.request(call, &token),
            };
            lock(state).current = None;
            Some(match result {
                _ if token.is_cancelled() => rpc::error(&id, REQUEST_CANCELLED, "cancelled"),
                Ok(result) => rpc::response(&id, &result),
                Err((code, message)) => rpc::error(&id, code, &message),
            })
        });
        if !frame_ids.is_empty() {
            let mut guard = lock(state);
            for id in &frame_ids {
                if !guard.frames.iter().any(|q| q.ids.contains(id)) {
                    guard.cancelled.retain(|c| c != id);
                }
            }
        }
        for message in notices.iter().chain(reply.as_ref()) {
            rpc::write_frame(out, Framing::Headers, message)?;
        }
        if exit {
            break;
        }
    }
    Ok(if lsp.lifecycle == Lifecycle::Shutdown {
        0
    } else {
        1
    })
}

/// Serves LSP on standard input and standard output.
///
/// # Errors
///
/// See [`serve_lsp`].
pub fn run_lsp_stdio(preview: Option<&PreviewHandle>) -> io::Result<i32> {
    serve_lsp(Box::new(io::stdin()), &mut io::stdout().lock(), preview)
}

fn value_at<'t>(value: Option<JsonValue<'t>>, path: &[&str]) -> Option<JsonValue<'t>> {
    path.iter().try_fold(value?, |value, key| value.lookup(key))
}

fn str_at<'t>(value: Option<JsonValue<'t>>, path: &[&str]) -> Option<&'t str> {
    value_at(value, path)?.as_str()
}

impl Lsp<'_> {
    fn doc(&self, uri: &str) -> Option<&Doc> {
        self.docs.iter().find(|doc| doc.uri == uri)
    }

    fn doc_mut(&mut self, uri: &str) -> Option<&mut Doc> {
        self.docs.iter_mut().find(|doc| doc.uri == uri)
    }

    /// Returns the folders in which the server reads files for a document:
    /// the workspace roots, or else the folder of the document.
    fn roots(&self, uri: &str) -> Vec<Rc<Root>> {
        match &self.roots {
            Roots::PerDocument => {
                let folder = self.doc(uri).and_then(|doc| doc.folder_at_open.as_ref());
                folder
                    .and_then(|folder| folder.root.clone())
                    .into_iter()
                    .collect()
            }
            Roots::Workspace(folders) => folders
                .iter()
                .filter_map(|folder| folder.root.clone())
                .collect(),
        }
    }

    /// Finds the regular file `name`, relative to the folder of the document
    /// `uri`, in one of the [`Lsp::roots`]. A symbolic link that points out of
    /// the roots, `..` and an absolute path out of the roots give `None`. A
    /// folder, a FIFO, a socket and a device also give `None`.
    fn jail(&self, uri: &str, name: &str) -> Option<Found> {
        let dir = uri_path(uri)?.parent()?.to_path_buf();
        let path = std::fs::canonicalize(dir.join(name)).ok()?;
        self.roots(uri)
            .into_iter()
            .find_map(|root| Found::new(root, path.clone()))
    }

    /// Returns a context whose host reads files only in [`Lsp::roots`].
    fn context(&self, token: Option<&CancelToken>, uri: &str) -> Context {
        let mut policy = CapabilityPolicy::deny_all();
        policy.sandboxed = false;
        let mut host = PolicyHost::new(ConfiguredNativeHost::new(NetworkPolicy::Disabled), policy);
        for root in self.roots(uri) {
            host = host.allow_pinned_read_root(&root.pinned);
        }
        let mut context = Context::new(Box::new(host));
        context.set_compat_mode(CompatMode::Native);
        context.set_cancel_token(token.cloned());
        context.set_deadline(Instant::now().checked_add(Duration::from_secs(10)));
        context
    }

    #[inline(never)]
    fn notify(&mut self, call: Call<'_>, notices: &mut Vec<String>) {
        if call.method == "workspace/didChangeWatchedFiles" {
            // The next refresh reads a file without a stamp again.
            for change in call.param("changes").iter().flat_map(|list| list.items()) {
                let path = str_at(Some(change), &["uri"]).and_then(uri_path);
                let path = path.and_then(|path| canonical(&path));
                let path = path.as_deref().map(Path::as_os_str);
                if let Ok(at) = self.files.binary_search_by(|doc| doc.path().cmp(&path))
                    && let Some(doc) = self.files.get_mut(at)
                {
                    doc.stamp = None;
                }
            }
            return;
        }
        let Some(uri) = str_at(call.params, &["textDocument", "uri"]) else {
            return;
        };
        let version = match value_at(call.params, &["textDocument", "version"]) {
            None => None,
            Some(number) => {
                let Some(v) = number.as_i64().and_then(|v| i32::try_from(v).ok()) else {
                    return;
                };
                Some(v)
            }
        };
        weavon_ast::match_name! { call.method,
            "textDocument/didOpen" => {
                let Some(text) = str_at(call.params, &["textDocument", "text"]) else {
                    return;
                };
                let language =
                    str_at(call.params, &["textDocument", "languageId"]).unwrap_or_default();
                let from = match language {
                    "markdown" | "pandoc" | "quarto" | "rmarkdown" => Some("markdown"),
                    _ if formats::reader_with_mode(language, CompatMode::Native).is_some() => {
                        Some(language)
                    }
                    _ if uri.ends_with(".md") => Some("markdown"),
                    _ => None,
                };
                let mut doc = match self.roots {
                    Roots::PerDocument => Doc::open(uri, text.to_owned(), from),
                    Roots::Workspace(_) => Doc::new(uri, text.to_owned(), from),
                };
                self.docs.retain(|doc| doc.uri != uri);
                doc.version = version;
                self.docs.push(doc);
            },
            "textDocument/didChange" => {
                let utf8 = self.utf8;
                let (Some(doc), Some(changes)) =
                    (self.doc_mut(uri), call.param("contentChanges")) else {
                        return;
                    };
                if doc.version.is_some_and(|old| version.is_none_or(|v| v <= old)) {
                    return;
                }
                match doc.change(changes, utf8) {
                    Ok(()) => doc.version = version,
                    Err(document::ChangeError::Invalid) => return,
                    Err(document::ChangeError::Desynced) => {
                        doc.desynced = true;
                        doc.version = version;
                        doc.diagnostics.clear();
                        notices.push(rpc::notification(
                            "textDocument/publishDiagnostics",
                            &weavon_data::concat3("{\"uri\":", &json_str(uri), ",\"diagnostics\":[]}"),
                        ));
                        return;
                    }
                }
            },
            "textDocument/didSave" => {},
            "textDocument/didClose" => {
                self.docs.retain(|doc| doc.uri != uri);
                notices.push(rpc::notification(
                    "textDocument/publishDiagnostics",
                    &weavon_data::concat3("{\"uri\":", &json_str(uri), ",\"diagnostics\":[]}"),
                ));
                return;
            },
            _ => return,
        }
        if self.doc(uri).is_some_and(|doc| doc.desynced) {
            return;
        }
        notices.extend(self.diagnose(uri));
        if let (Some(preview), Some(doc)) = (self.preview, self.doc(uri)) {
            preview.update(
                &uri_path(uri).unwrap_or_default().to_string_lossy(),
                &doc.text,
            );
        }
    }

    /// Reads the entries of the bibliography files of the metadata, in the
    /// roots, with at most [`MAX_BIB_BYTES`] bytes in all. The result is
    /// `None` when the server can read no file.
    fn bibliography(&self, uri: &str, cancel: Option<&CancelToken>) -> Option<Vec<BibEntry>> {
        let mut budget = MAX_BIB_BYTES;
        let mut out = None;
        for name in &self.doc(uri)?.parsed.bibliography {
            if budget == 0 || cancel.is_some_and(CancelToken::is_cancelled) {
                break;
            }
            let Some(file) = self.jail(uri, name) else {
                continue;
            };
            let Some((folder, name)) = file.root.open_parent(&file.path) else {
                continue;
            };
            let mut bytes = Vec::new();
            let read = folder
                .open_file(name)
                .and_then(|file| file.take(budget as u64).read_to_end(&mut bytes));
            if read.is_ok() {
                budget -= bytes.len();
                let text = String::from_utf8_lossy(&bytes);
                let entries = BibReader { text: &text, at: 0 };
                let active = |_: &BibEntry| !cancel.is_some_and(CancelToken::is_cancelled);
                out.get_or_insert_with(Vec::new)
                    .extend(entries.take_while(active));
            }
        }
        out
    }

    /// Returns the diagnostics notification of an open document.
    fn diagnose(&mut self, uri: &str) -> Option<String> {
        let mut cx = self.context(None, uri);
        let doc = self.doc_mut(uri)?;
        let read = doc.parse(&mut cx);
        let known = self.bibliography(uri, None).map(|entries| {
            let mut keys = std::collections::BTreeSet::new();
            for entry in entries {
                keys.insert(entry.key);
            }
            keys
        });
        let path = uri_path(uri);
        let utf8 = self.utf8;
        let doc = self.doc_mut(uri)?;
        doc.diagnostics = match read {
            Ok((read, offsets)) => {
                let folder = path.as_ref().and_then(|path| path.parent());
                let options = LintOptions {
                    base_dir: folder.map(|folder| folder.to_string_lossy().into_owned()),
                    check_local_files: path.is_some(),
                    known_citations: known,
                    ..LintOptions::default()
                };
                let mut all = cx.diagnostics().to_vec();
                all.extend(lint_document(
                    &read.document,
                    read.text.as_deref(),
                    &options,
                    &mut cx,
                ));
                for span in all.iter_mut().filter_map(|found| found.primary.as_mut()) {
                    for end in [&mut span.start, &mut span.end] {
                        *end = offsets.in_text(*end as usize) as u32;
                    }
                }
                all
            }
            Err(error) => {
                let message = error.to_string();
                let file = cx
                    .source_map()
                    .file_id(0)
                    .unwrap_or_else(|| cx.source_map_mut().add_file(uri, doc.text.as_str()));
                let span = parse_error_span(&message, &doc.lines(utf8), file);
                let mut diagnostic = Diagnostic::error("E_PARSE", message);
                diagnostic.primary = span;
                vec![diagnostic]
            }
        };
        let lines = doc.lines(utf8);
        let items: Vec<String> = doc
            .diagnostics
            .iter()
            .map(|d| diagnostic(d, &lines))
            .collect();
        let version = doc
            .version
            .map_or_else(String::new, |v| weavon_ast::join_text!(",\"version\":", v));
        let params = weavon_data::concat_slices(&[
            "{\"uri\":",
            &json_str(uri),
            &version,
            ",\"diagnostics\":[",
            &items.join(","),
            "]}",
        ]);
        Some(rpc::notification(
            "textDocument/publishDiagnostics",
            &params,
        ))
    }
}

fn parse_error_span(
    message: &str,
    lines: &Lines<'_>,
    file: weavon::FileId,
) -> Option<weavon::ByteSpan> {
    let (line, column) = weavon::lint::parse_error_line_col(message)?;
    let mark = if lines.text.starts_with('\u{feff}') {
        3
    } else {
        0
    };
    let start = lines.offset(line.saturating_sub(1) as usize, 0).max(mark);
    let rest = lines.text.at(start..).lines().next().unwrap_or_default();
    let mut chars = rest.char_indices().skip(column.saturating_sub(1) as usize);
    let (at, len) = chars
        .next()
        .map_or((rest.len(), 0), |(at, c)| (at, c.len_utf8()));
    let start = u32::try_from(start + at).ok()?;
    let end = start + len as u32;
    Some(weavon::ByteSpan::new(file, start, end))
}

fn diagnostic(d: &Diagnostic, lines: &Lines<'_>) -> String {
    let (start, end) = d
        .primary
        .map_or((0, 0), |s| (s.start as usize, s.end as usize));
    let severity = match d.severity {
        Severity::Error => 1,
        Severity::Warning => 2,
        Severity::Info => 3,
        Severity::Hint => 4,
    };
    say!(
        r#"{"range":{},"severity":{},"code":{},"source":"weavon","message":{}}"#,
        &lines.range(start, end),
        &severity.to_string(),
        &json_str(&d.code),
        &json_str(&d.message)
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn finds_headings_outside_code_and_front_matter() {
        let text = "---\ntitle: x\n# no\n---\n# One {#sec:one}\n\n```\n# code\n```\nTwo\n---\n### Three ###\n";
        let found: Vec<(usize, String)> = headings(text)
            .into_iter()
            .map(|h| (h.level, h.title))
            .collect();
        assert_eq!(
            found,
            [(1, "One".into()), (2, "Two".into()), (3, "Three".into())]
        );
    }

    #[test]
    fn converts_positions_in_both_encodings() {
        let text = "a\n😀b\n";
        let doc = Doc::new("untitled:a", text.to_owned(), None);
        let (utf16, utf8) = (doc.lines(false), doc.lines(true));
        assert_eq!(utf16.position(7), (1, 3));
        assert_eq!(utf8.position(7), (1, 5));
        assert_eq!(utf16.offset(1, 2), 6);
        assert_eq!(utf8.offset(1, 4), 6);
        assert_eq!(utf16.offset(9, 0), text.len());
    }

    fn lsp_with(uri: &str, text: &str) -> Lsp<'static> {
        let mut lsp = Lsp {
            docs: vec![Doc::open(uri, text.to_owned(), Some("markdown"))],
            files: Vec::new(),
            partial: None,
            utf8: false,
            lifecycle: Lifecycle::Initialized,
            preview: None,
            roots: Roots::PerDocument,
        };
        let mut cx = lsp.context(None, uri);
        lsp.docs[0].parse(&mut cx).unwrap();
        lsp
    }

    #[test]
    fn file_reads_stay_in_the_workspace() {
        let base = std::env::temp_dir().join(format!("weavon-lsp-jail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let docs = base.join("work/docs");
        std::fs::create_dir_all(&docs).unwrap();
        let base = std::fs::canonicalize(&base).unwrap();
        let docs = base.join("work/docs");
        std::fs::write(base.join("secret.bib"), "@book{secret, title={S}}\n").unwrap();
        std::fs::write(base.join("work/shared.bib"), "@book{shared, title={W}}\n").unwrap();
        std::fs::write(docs.join("refs.bib"), "@book{mine, title={M}}\n").unwrap();
        let uri = path_uri(&docs.join("doc.md"));
        let mut lsp = lsp_with(
            &uri,
            "---\nbibliography:\n- refs.bib\n- ../shared.bib\n- ../../secret.bib\n---\n",
        );
        assert!(lsp.jail(&uri, "refs.bib").is_some());
        assert!(lsp.jail(&uri, "../../secret.bib").is_none());
        assert!(
            lsp.jail(&uri, &base.join("secret.bib").to_string_lossy())
                .is_none()
        );
        assert!(
            lsp.jail(&uri, ".").is_none(),
            "a folder is not a regular file"
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("secret.bib"), docs.join("link.bib")).unwrap();
            assert!(lsp.jail(&uri, "link.bib").is_none());
        }
        let keys = |lsp: &Lsp<'_>| -> Vec<String> {
            let entries = lsp.bibliography(&uri, None).unwrap_or_default();
            entries.into_iter().map(|entry| entry.key).collect()
        };
        assert_eq!(keys(&lsp), ["mine"]);
        // A workspace root above the document permits its files.
        lsp.roots = Roots::Workspace(vec![Named::new(base.join("work"))]);
        assert_eq!(keys(&lsp), ["mine", "shared"]);
        // A cancelled request reads no file.
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert!(lsp.bibliography(&uri, Some(&cancelled)).is_none());
        drop(lsp);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn bibliographies_share_one_byte_budget() {
        let dir = std::env::temp_dir().join(format!("weavon-lsp-bib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let filler = "%".repeat(3 << 20);
        std::fs::write(
            dir.join("a.bib"),
            format!("@book{{a, title={{A}}}}\n{filler}"),
        )
        .unwrap();
        std::fs::write(
            dir.join("b.bib"),
            format!("{filler}\n@book{{b, title={{B}}}}\n"),
        )
        .unwrap();
        let uri = path_uri(&dir.join("doc.md"));
        let lsp = lsp_with(&uri, "---\nbibliography:\n- a.bib\n- b.bib\n---\n");
        let bib = lsp.bibliography(&uri, None).unwrap();
        let keys: Vec<&str> = bib.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["a"], "the entry after the budget is not read");
        drop(lsp);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn scans_cancel_ids_and_request_ids() {
        assert_eq!(
            scan(br#"{"jsonrpc":"2.0","method":"$/cancelRequest","params":{"id":"x"}}"#),
            (Some(r#""x""#.to_owned()), Vec::new())
        );
        assert_eq!(
            scan(br#"[{"jsonrpc":"2.0","id":1,"method":"a"},{"jsonrpc":"2.0","method":"n"},{"jsonrpc":"2.0","id":2,"result":0}]"#),
            (None, vec!["1".to_owned()])
        );
    }

    #[test]
    fn a_cancel_for_a_request_that_is_not_queued_is_dropped() {
        let frame = |message: &str| format!("Content-Length: {}\r\n\r\n{message}", message.len());
        let mut input = frame(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#);
        for id in 1..2001 {
            input.push_str(&frame(&format!(
                r#"{{"jsonrpc":"2.0","method":"$/cancelRequest","params":{{"id":{id}}}}}"#
            )));
        }
        input.push_str(&frame(r#"{"jsonrpc":"2.0","id":5,"method":"shutdown"}"#));
        input.push_str(&frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));
        let mut out = Vec::new();
        let code = serve_lsp(
            Box::new(io::Cursor::new(input.into_bytes())),
            &mut out,
            None,
        )
        .unwrap();
        assert_eq!(code, 0);
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.ends_with(r#"{"jsonrpc":"2.0","id":5,"result":null}"#),
            "{out}"
        );
    }

    #[test]
    fn reads_bib_entries_tokens_and_uris() {
        let bib = "@string{x = \"y\"}\n@article{smith2020,\n  author = {Smith, Ann},\n  title = {A {Big} Study},\n  year = 2020\n}\n";
        let entries = bib_entries(bib);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            (entries[0].key.as_str(), entries[0].start),
            ("smith2020", bib.find("smith2020").unwrap())
        );
        assert_eq!(entries[0].title, "A Big Study");
        assert_eq!(entries[0].year, "2020");
        let text = "See [-@smith2020, p. 4] and @fig:cat.";
        let (s, e) = token(text, 12);
        assert_eq!(&text[s..e], "-@smith2020");
        let (s, e) = token(text, 32);
        assert_eq!(&text[s..e], "@fig:cat");
        let path = uri_path("file:///tmp/a%20b/c.md").unwrap();
        assert_eq!(path, PathBuf::from("/tmp/a b/c.md"));
        assert_eq!(path_uri(&path), "file:///tmp/a%20b/c.md");
    }

    /// Runs the server on messages and returns its output.
    fn session(messages: &[String]) -> String {
        let frame = |message: &str| format!("Content-Length: {}\r\n\r\n{message}", message.len());
        let mut input = if messages
            .iter()
            .any(|m| m.contains(r#""method":"initialize""#))
        {
            String::new()
        } else {
            frame(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#)
        };
        for message in messages {
            input.push_str(&frame(message));
        }
        input.push_str(&frame(r#"{"jsonrpc":"2.0","id":99,"method":"shutdown"}"#));
        input.push_str(&frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));
        let mut out = Vec::new();
        serve_lsp(
            Box::new(io::Cursor::new(input.into_bytes())),
            &mut out,
            None,
        )
        .unwrap();
        String::from_utf8(out).unwrap()
    }

    fn open(uri: &str, language: &str, text: &str) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"{language}","version":1,"text":{}}}}}}}"#,
            json_str(text)
        )
    }

    fn request(id: u32, method: &str, uri: &str, line: u32, character: u32) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{character}}}}}}}"#
        )
    }

    /// Returns the result of the response with an id.
    fn result(out: &str, id: u32) -> String {
        let marker = format!(r#""id":{id},"result":"#);
        let start = out.find(&marker).map_or(0, |at| at + marker.len());
        let end = out[start..]
            .find("Content-Length")
            .map_or(out.len(), |at| start + at);
        out[start..end].trim_end_matches('}').to_owned()
    }

    #[test]
    fn a_notification_for_a_document_that_is_not_open_writes_nothing() {
        let silent = session(&[]);
        assert_eq!(silent.matches("Content-Length").count(), 2);
        let uri = "file:///tmp/a.md";
        let notify = |method: &str| {
            format!(
                r#"{{"jsonrpc":"2.0","method":"{method}","params":{{"textDocument":{{"uri":"{uri}"}},"contentChanges":[{{"text":"a"}}]}}}}"#
            )
        };
        let change = notify("textDocument/didChange");
        let save = notify("textDocument/didSave");
        assert_eq!(session(&[change.clone(), save.clone()]), silent);
        let closed = session(&[open(uri, "markdown", "a"), notify("textDocument/didClose")]);
        let after = session(&[
            open(uri, "markdown", "a"),
            notify("textDocument/didClose"),
            change,
            save,
        ]);
        assert_eq!(after, closed);
    }

    #[test]
    fn the_outline_and_definitions_of_latex_come_from_source_spans() {
        let uri = "untitled:doc.tex";
        let text = "\\section{Intro}\\label{sec:a}\n\nText.\n\n\\subsection{Çà}\\label{sec:b}\n\nSee \\ref{sec:b}.\n";
        let out = session(&[
            open(uri, "latex", text),
            request(1, "textDocument/documentSymbol", uri, 0, 0),
            request(2, "textDocument/definition", uri, 6, 12),
        ]);
        let symbols = result(&out, 1);
        assert!(symbols.contains(r#""name":"Intro""#), "{symbols}");
        assert!(symbols.contains(r#""name":"Çà""#), "{symbols}");
        // The heading `\subsection{Çà}\label{sec:b}` is line 4; its
        // selection range ends after the label (28 UTF-16 units).
        assert!(
            symbols.contains(r#""selectionRange":{"start":{"line":4,"character":0},"end":{"line":4,"character":28}}"#),
            "{symbols}"
        );
        let definition = result(&out, 2);
        assert!(
            definition.contains(
                r#""range":{"start":{"line":4,"character":0},"end":{"line":4,"character":28}}"#
            ),
            "{definition}"
        );
    }

    #[test]
    fn the_outline_of_a_latex_document_environment_has_each_section() {
        let uri = "untitled:doc.tex";
        let text =
            "\\documentclass{article}\\begin{document}\\section{One}\\section{Two}\\end{document}";
        let out = session(&[
            open(uri, "latex", text),
            request(1, "textDocument/documentSymbol", uri, 0, 0),
        ]);
        let symbols = result(&out, 1);
        // `\section{One}` is at columns 39 to 52 and `\section{Two}` at 52 to 65.
        for (name, start, end) in [("One", 39, 52), ("Two", 52, 65)] {
            let range = format!(
                r##""name":"{name}","kind":15,"detail":"#","range":{{"start":{{"line":0,"character":{start}}},"end":{{"line":0,"character":"##
            );
            assert!(symbols.contains(&range), "{symbols}");
            let selection = format!(
                r#""selectionRange":{{"start":{{"line":0,"character":{start}}},"end":{{"line":0,"character":{end}}}}}"#
            );
            assert!(symbols.contains(&selection), "{symbols}");
        }
    }

    #[test]
    fn lint_diagnostics_have_the_exact_range_of_their_node() {
        let uri = "untitled:doc.md";
        // The heading text `Three` is also on line 2, so a text search
        // gives the wrong place.
        let text = "# One\n\nThree 😀 words.\n\n### Three\n";
        let out = session(&[open(uri, "markdown", text)]);
        let at = out
            .find(r#""code":"W001""#)
            .unwrap_or_else(|| panic!("{out}"));
        let before = &out[..at];
        let range = &before[before.rfind(r#""range":"#).unwrap_or(0)..];
        assert!(
            range.starts_with(
                r#""range":{"start":{"line":4,"character":0},"end":{"line":4,"character":9}}"#
            ),
            "{out}"
        );
    }

    #[test]
    fn the_quick_fix_of_a_fragment_link_replaces_only_the_destination() {
        let uri = "untitled:doc.md";
        let text = "# Intro\n\nSee [Read](#intrp).\n";
        let action = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"textDocument/codeAction","params":{{"textDocument":{{"uri":"{uri}"}},"range":{{"start":{{"line":2,"character":0}},"end":{{"line":2,"character":19}}}},"context":{{"diagnostics":[]}}}}}}"#
        );
        let out = session(&[open(uri, "markdown", text), action]);
        let fix = result(&out, 1);
        assert!(
            fix.contains(&format!(
                r##""changes":{{"{uri}":[{{"range":{{"start":{{"line":2,"character":11}},"end":{{"line":2,"character":17}}}},"newText":"#intro"}}]}}"##
            )),
            "{fix}"
        );
    }

    #[test]
    fn hover_shows_the_element_of_an_identifier() {
        let uri = "untitled:doc.html";
        let text = "<h1 id=\"top\">Top</h1>\n<p><a href=\"#top\">up</a></p>\n";
        let out = session(&[
            open(uri, "html", text),
            request(1, "textDocument/hover", uri, 1, 14),
        ]);
        let hover = result(&out, 1);
        assert!(
            hover.contains(r#"**top**\n\n<h1 id=\"top\">Top</h1>"#),
            "{hover}"
        );
    }

    #[test]
    fn inline_yaml_bibliography_list_matches_block_list() {
        let dir =
            std::env::temp_dir().join(format!("weavon-lsp-inline-bib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.bib"),
            "@book{alpha, author={Ada}, year={2020}, title={Alpha}}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("b.bib"),
            "\n\n@article{beta, author={Bob}, year={2021}, title={Beta}}\n",
        )
        .unwrap();
        let doc_path = dir.join("doc.md");
        let uri = path_uri(&doc_path);
        let root_uri = path_uri(&dir);
        let init = format!(
            r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{{"rootUri":"{root_uri}"}}}}"#
        );
        let inline_doc = "---\nbibliography: [a.bib, \"b.bib\"]\n---\n\nSee [@alpha; @beta].\n";
        let block_doc = "---\nbibliography:\n  - a.bib\n  - b.bib\n---\n\nSee [@alpha; @beta].\n";
        let run_case = |text: &str| {
            let line = u32::try_from(text.lines().count() - 1).unwrap();
            let beta_col =
                u32::try_from(text.lines().last().unwrap().find("@beta").unwrap() + 1).unwrap();
            session(&[
                init.clone(),
                open(&uri, "markdown", text),
                request(1, "textDocument/definition", &uri, line, beta_col),
                request(2, "textDocument/hover", &uri, line, beta_col),
            ])
        };
        let inline_out = run_case(inline_doc);
        let block_out = run_case(block_doc);
        assert_eq!(result(&inline_out, 1), result(&block_out, 1));
        let expected_hover =
            r#""contents":{"kind":"markdown","value":"**@beta**: Bob (2021). *Beta*"}"#;
        assert!(
            result(&inline_out, 2).contains(expected_hover),
            "{inline_out}"
        );
        assert!(
            result(&block_out, 2).contains(expected_hover),
            "{block_out}"
        );
        assert!(result(&inline_out, 1).contains("b.bib"), "{inline_out}");
        assert!(
            result(&inline_out, 1).contains(r#""line":2"#),
            "{inline_out}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bib_entries_unfinished_entry_does_not_panic() {
        let entries = bib_entries("@a{\n@b,x");
        assert!(entries.is_empty());
        let valid = bib_entries("@a{\n@article{k,\n  title={Hi}\n}");
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].key, "k");
    }

    #[test]
    fn bib_parse_error_publishes_real_line_and_column() {
        let uri = "file:///tmp/broken.bib";
        let broken = "@article{ok,\n  author = {Ada}\n}\n\n@book{bad,\n  title = {\n";
        let out = session(&[open(uri, "bibtex", broken)]);
        assert!(out.contains(r#""code":"E_PARSE""#), "{out}");
        assert!(
            !out.contains(r#""start":{"line":0,"character":0},"end":{"line":0,"character":0}"#),
            "expected non-zero line/column on .bib parse error: {out}"
        );
    }
}
