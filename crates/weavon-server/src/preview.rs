//! The live preview server (`weavon preview`): HTTP, SSE (`/events`), and an
//! RFC 6455 WebSocket (`/ws`) on a loopback address with bidirectional
//! editor <-> preview scroll synchronization powered by [`weavon::SpanTable`].
//!
//! A watcher thread checks at a short interval the modification time and the
//! size of the input and of its `x_include` files. After a change, the server
//! waits until one more check reads the same files and the same input (half a
//! second for an empty input). Then it renders the document again with
//! source-span tracking enabled, annotates rendered HTML blocks with
//! `data-source-line` and `data-source-line-end` attributes, updates
//! `/sourcemap`, and sends a `reload` or `patch` event to WebSocket and SSE
//! clients.
//!
//! In an HTML preview, an edit of some blocks of a Markdown, Typst or LaTeX
//! document renders only the blocks near the edit. The page must be equal to the
//! page of a full render. A client that opens `/ws?patch` or `/events?patch`
//! can then get a `patch` event with the new elements in place of the `reload`
//! event. The values `patch=1` and `patch=true` select the same events. The last
//! value applies when a query has more than one.
//!
//! An edit renders the full document when the edit can change other parts of
//! the page, or when other parts can change the new text. The clients then get
//! a `reload` event. Examples are:
//! - An edit of metadata, a definition, a heading, a note or a table caption.
//! - An edit of square brackets, or of the text in them, in Markdown text that
//!   the reader of the page sees.
//! - An edit of a Typst rule, or of code that changes a variable.
//! - An edit after a LaTeX definition that has a condition, that is in a
//!   different command, or that copies a command. An edit of plain text there
//!   can still render only the blocks near it.
//! - An edit after a LaTeX definition that is or can be in a group. An
//!   environment is also a group. An earlier group can hold the definition when
//!   that group has an empty line, or when the server cannot find its end. The
//!   exception for plain text also applies here.
//! - An edit after a Typst function that has a rule for later text.
//! - An edit of a Markdown document that has the start of a tag or a comment with
//!   no end. Exceptions are a tag in code or in an equation, and a comment in a
//!   code block.
//! - An edit that changes a Typst word with a `*` or `_`, when such a mark has no
//!   closing mark. The open mark is before the edit or in its new text.
//! - Each edit of a Typst document in which only code makes a paragraph, a table
//!   or a figure. Examples are `#table` and a paragraph that has only `#name`.
//! - Each edit of a document whose text sets `data-source-line`,
//!   `data-source-line-end` or `data-wv-line`.
//!
//! An edit beside raw HTML in Markdown can render only the blocks near the
//! edit, but it always gives a `reload` event.
//!
//! The first event of each event stream and of `/ws?patch` is `connected`. It
//! has the version of the page and a text that is different for each server. So
//! a client that connects again knows if its page is old. In an HTML preview,
//! the page at `/content?v=N` starts with the element
//! `<meta name="weavon-version">` when `N` has only digits. The element holds
//! the version of the page.
//!
//! Bidirectional scroll sync endpoints:
//! - `GET /sourcemap`: JSON mapping of rendered blocks to 1-based source line ranges.
//! - `POST /sync` (alias `POST /scroll`): editor -> preview sync (`{"line": N, "file": "..."}`);
//!   broadcasts `scroll` events on SSE `/events` and WebSocket `/ws`.
//! - `POST /cursor` / `GET /cursor`: preview -> editor sync (`{"line": N, "endLine": M, "source": "preview"}`);
//!   stores the latest cursor range and broadcasts `cursor` events on SSE `/events`
//!   and `/cursor/events` (and WebSocket `/ws`).
//!
//! The page at `/` is a frame for the document at `/content`, or at
//! `/document.pdf` in a PDF preview.
//! The HTML frame uses `sandbox="allow-same-origin"` (strictly without
//! `allow-scripts`, `allow-forms`, `allow-popups`, or `allow-top-navigation`)
//! and `/content` sends a strict content security policy (`script-src 'none';
//! object-src 'none'; base-uri 'none'; sandbox allow-same-origin`), so zero
//! JavaScript can execute inside the document while the trusted same-origin
//! preview shell can inspect `[data-source-line]` elements and drive scroll
//! synchronization. Only slides get scripts (for reveal.js), in an opaque origin.

use std::io;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use weavon::ast::json::{JsonTape, JsonWriter};
use weavon::pipeline::{PipelineOptions, convert_bytes};
use weavon::{CompatMode, Context, Host, Output, RecordingHost};
use weavon_core::shared::{Quotes, escape_html, normalize_line_endings};
use weavon_core::{FormatId, PinnedRoot};

use crate::sse::{self, ServeHandle};
use crate::ws;

mod annotate;
mod client;
mod connection;
mod host;
mod incremental;
mod latex;
mod page;
mod typst;

use client::{Channel, Clients, event, frame};
use host::{preview_host, preview_pdf_host};
use incremental::{Change, Converted, Edit};
use page::{Page, Part, Rendered};

/// The output of a preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFormat {
    /// An HTML page that updates its content in place.
    Html,
    /// A reveal.js slide show that reloads.
    Slides,
    /// A PDF from the embedded engine in a viewer frame.
    Pdf,
}

impl PreviewFormat {
    /// Reads `html`, `slides` or `pdf`.
    pub fn parse(name: &str) -> Option<Self> {
        match (FormatId::from_name(name), name) {
            (Some(FormatId::Html), _) => Some(Self::Html),
            (Some(FormatId::Revealjs), _) | (_, "slides") => Some(Self::Slides),
            (Some(FormatId::Pdf), _) => Some(Self::Pdf),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Slides => "slides",
            Self::Pdf => "pdf",
        }
    }
}

/// The settings of a preview.
#[derive(Debug, Clone)]
pub struct PreviewConfig {
    /// The file to watch. `None` waits for [`PreviewHandle::update`].
    pub input: Option<PathBuf>,
    /// The input format. `None` infers from extension or sniffs the content.
    pub from: Option<String>,
    /// The output.
    pub format: PreviewFormat,
    /// The listen address, for example `127.0.0.1:0`.
    pub addr: String,
}

/// One source-mapped rendered block exposed by `GET /sourcemap`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMapEntry {
    /// Stable block identifier (`id` attribute when present, else `wv-block-N`).
    pub id: String,
    /// Semantic block kind (`heading`, `paragraph`, `list-item`, `blockquote`,
    /// `code-block`, `table`, `figure`, `div`).
    pub kind: &'static str,
    /// HTML element tag name (`h1`..`h6`, `p`, `li`, `blockquote`, `pre`,
    /// `table`, `figure`, `div`).
    pub tag: &'static str,
    /// 1-based starting source line.
    pub start_line: u32,
    /// 1-based ending source line.
    pub end_line: u32,
}

/// Latest cursor position reported by the preview (`POST /cursor`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CursorState {
    line: Option<u32>,
    end_line: Option<u32>,
    source: Option<String>,
    file: String,
    jump: bool,
    seq: u64,
}

/// The server sends a ping after this time without a client frame.
const WS_PING: Duration = Duration::from_secs(30);
/// The server closes a WebSocket after this time without a client frame.
const WS_IDLE: Duration = Duration::from_secs(90);
/// Keepalive comment interval for SSE subscribers.
const SSE_KEEPALIVE: Duration = Duration::from_secs(15);
/// Maximum concurrent SSE subscriber streams so long-lived event streams never
/// starve `/content`, `/sync`, `/cursor`, or `/sourcemap`.
const MAX_SSE_CLIENTS: usize = 16;
/// Maximum concurrent WebSocket subscribers so long-lived sockets cannot exhaust
/// server threads or fan-out work.
const MAX_WS_CLIENTS: usize = 16;
/// Maximum JSON body accepted by `/sync`, `/scroll`, and `/cursor`.
const MAX_SYNC_BODY_BYTES: usize = 64 << 10;
/// Maximum size of the input file.
const MAX_PREVIEW_INPUT_BYTES: usize = 64 << 20;
/// Maximum number of JSON values parsed in sync/cursor payloads.
const MAX_SYNC_JSON_VALUES: usize = 1024;
const POLL: Duration = Duration::from_millis(10);
const SETTLE_POLLS: u32 = 1;
/// A writer that truncates a file and then writes it leaves the file empty
/// between the two calls.
const SETTLE_EMPTY_POLLS: u32 = 50;

fn document_csp() -> &'static str {
    cold!(
        "default-src 'none'; script-src 'none'; object-src 'none'; base-uri 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; sandbox allow-same-origin"
    )
}

fn slides_csp() -> &'static str {
    cold!(
        "default-src 'none'; script-src 'unsafe-inline' https://unpkg.com; style-src 'unsafe-inline' https://unpkg.com; img-src data:; font-src data: https://unpkg.com; connect-src 'none'; sandbox allow-scripts"
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The right to replace the page and to send its event.
#[derive(Default)]
struct ShowOrder;

struct State {
    config: PreviewConfig,
    pinned_root: Option<PinnedRoot>,
    page: Mutex<Arc<Page>>,
    show_order: Mutex<ShowOrder>,
    server_id: String,
    clients: Clients,
    sse_clients: Clients,
    cursor: Mutex<CursorState>,
    version: AtomicU64,
    stop: Arc<AtomicBool>,
}

/// A running preview server. Drop or [`PreviewHandle::shutdown`] stops it.
pub struct PreviewHandle {
    serve: Option<ServeHandle>,
    state: Arc<State>,
    watcher: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for PreviewHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PreviewHandle({})", self.local_addr())
    }
}

/// Starts a preview server and renders the input one time.
///
/// # Errors
///
/// The bind error of the address.
pub fn start_preview(config: PreviewConfig) -> io::Result<PreviewHandle> {
    let listener = TcpListener::bind(&config.addr)?;
    let pinned_root = config.input.as_deref().and_then(pin_parent);
    let stop = Arc::new(AtomicBool::new(false));
    let state = Arc::new(State {
        config,
        pinned_root,
        page: Mutex::default(),
        show_order: Mutex::default(),
        server_id: connection::new_server_id(),
        clients: Clients::default(),
        sse_clients: Clients::default(),
        cursor: Mutex::new(CursorState::default()),
        version: AtomicU64::new(0),
        stop: Arc::clone(&stop),
    });
    let watch = state
        .config
        .input
        .clone()
        .map(|input| Watch::start(&state, input));
    let handler_state = Arc::clone(&state);
    let serve = sse::serve(
        listener,
        stop,
        Arc::new(move |stream| handler_state.connection(stream)),
    )?;
    let watcher = watch
        .map(|mut watch| {
            let state = Arc::clone(&state);
            crate::spawn_boxed(
                None,
                None,
                Box::new(move || {
                    while !state.stop.load(Ordering::Acquire) {
                        thread::sleep(POLL);
                        watch.poll(&state);
                    }
                }),
            )
        })
        .transpose()?;
    Ok(PreviewHandle {
        serve: Some(serve),
        state,
        watcher,
    })
}

impl PreviewHandle {
    /// Returns the address on which the server listens.
    pub fn local_addr(&self) -> SocketAddr {
        self.serve.as_ref().map_or_else(
            || SocketAddr::from(([127, 0, 0, 1], 0)),
            ServeHandle::local_addr,
        )
    }

    /// Returns the page URL.
    pub fn url(&self) -> String {
        say!("http://{}/", display: self.local_addr())
    }

    /// Returns the number of renders after the first one.
    pub fn version(&self) -> u64 {
        self.state.version.load(Ordering::Acquire)
    }

    /// Renders `text` and tells the clients, for an editor that pushes its
    /// buffer. `name` is the file path for relative includes.
    pub fn update(&self, name: &str, text: &str) {
        self.state.show(name, text.as_bytes());
    }

    /// Stops the server and waits for its threads.
    pub fn shutdown(self) {}

    /// Waits until the server stops.
    pub fn wait(mut self) {
        if let Some(serve) = self.serve.take() {
            serve.wait();
        }
    }
}

impl Drop for PreviewHandle {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        self.state.clients.close();
        self.state.sse_clients.close();
        drop(self.serve.take());
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}

type Stamp = Option<(SystemTime, u64)>;

#[derive(Default, PartialEq)]
struct Stamps {
    input: Stamp,
    deps: Vec<Stamp>,
}

fn stamp(path: &PathBuf) -> Stamp {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn stamps(input: Stamp, state: &State) -> Stamps {
    let deps = state
        .shown()
        .0
        .known_deps
        .iter()
        .flatten()
        .map(stamp)
        .collect();
    Stamps { input, deps }
}

#[inline(never)]
fn pin_parent(path: &Path) -> Option<PinnedRoot> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    PinnedRoot::new(parent).ok()
}

#[inline(never)]
fn filter_deps(paths: Vec<String>, root: Option<&PinnedRoot>) -> Vec<PathBuf> {
    let Some(root) = root else {
        return Vec::new();
    };
    paths
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| {
            std::fs::canonicalize(path).is_ok_and(|canon| canon.starts_with(root.path()))
        })
        .collect()
}

#[inline(never)]
fn contents_in(path: &Path, root: Option<&PinnedRoot>) -> Result<Vec<u8>, String> {
    if let Some(pinned) = root {
        let Some(name) = path.file_name() else {
            return Err(cold!("preview input has no file name").to_owned());
        };
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let canon = std::fs::canonicalize(parent).map_err(|error| error.to_string())?;
        let folder = pinned
            .open_folder(&canon)
            .map_err(|error| error.to_string())?;
        return folder
            .read_file(name, MAX_PREVIEW_INPUT_BYTES)
            .map_err(|error| error.to_string());
    }
    contents(path)
}

/// Refuses a symbolic link, because its target can be a file that the user did
/// not choose. Also refuses a pipe, because a read of a pipe can wait for ever,
/// and a file above [`MAX_PREVIEW_INPUT_BYTES`]. Links in the folders of `path`
/// are permitted.
fn contents(path: &Path) -> Result<Vec<u8>, String> {
    weavon_core::read_regular_nofollow_file(path, Some(MAX_PREVIEW_INPUT_BYTES))
        .map_err(|error| error.to_string())
}

struct Watch {
    input: PathBuf,
    shown: Stamps,
    seen: Stamps,
    seen_contents: Result<Vec<u8>, String>,
    quiet_polls: u32,
}

impl Watch {
    fn start(state: &State, input: PathBuf) -> Self {
        let mut watch = Watch {
            shown: Stamps::default(),
            seen: stamps(stamp(&input), state),
            seen_contents: contents_in(&input, state.pinned_root.as_ref()),
            input,
            quiet_polls: 0,
        };
        watch.show(state);
        state.version.store(0, Ordering::Release);
        watch
    }

    fn poll(&mut self, state: &State) {
        let now = stamps(stamp(&self.input), state);
        if now == self.seen && now == self.shown {
            return;
        }
        let read = contents_in(&self.input, state.pinned_root.as_ref());
        if now != self.seen || read != self.seen_contents {
            (self.seen, self.seen_contents, self.quiet_polls) = (now, read, 0);
            return;
        }
        self.quiet_polls += 1;
        let settle = match &self.seen_contents {
            Ok(bytes) if bytes.is_empty() => SETTLE_EMPTY_POLLS,
            _ => SETTLE_POLLS,
        };
        if self.quiet_polls >= settle {
            self.show(state);
        }
    }

    fn show(&mut self, state: &State) {
        match &self.seen_contents {
            Ok(bytes) => state.show(&self.input.to_string_lossy(), bytes),
            Err(error) => state.show_error(&say!("{}: {}", display: self.input.display(), error)),
        }
        self.shown = stamps(self.seen.input, state);
    }
}

fn infer_from_extension(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    weavon_ast::match_name! { ext.as_str(),
        "md" | "markdown" | "mdown" | "mdwn" | "mkd" | "mkdn" => Some("markdown"),
        "tex" | "latex" | "ltx" => Some("latex"),
        "html" | "htm" | "xhtml" => Some("html"),
        "typ" => Some("typst"),
        "rst" => Some("rst"),
        "org" => Some("org"),
        "adoc" | "asciidoc" => Some("asciidoc"),
        "dj" => Some("djot"),
        _ => None,
    }
}

struct Conversion {
    converted: Converted,
    deps: Vec<PathBuf>,
    reads_only_text: bool,
}

impl State {
    fn effective_root(&self, name: &str) -> Option<PinnedRoot> {
        if self.config.input.is_some() {
            self.pinned_root.clone()
        } else if !name.is_empty() {
            pin_parent(Path::new(name))
        } else {
            None
        }
    }

    #[inline(never)]
    fn show(&self, name: &str, bytes: &[u8]) {
        let mut order = lock(&self.show_order);
        let root = self.effective_root(name);
        let options = self.options(name, root.as_ref());
        let is_edit = self.edit(&mut order, name, bytes, |text| {
            let conversion = convert(name, text.as_bytes(), &options, root.as_ref()).ok()?;
            conversion.reads_only_text.then_some(conversion.converted)
        });
        if !is_edit {
            self.replace(&mut order, self.render(name, bytes));
        }
    }

    #[inline(never)]
    fn show_error(&self, message: &str) {
        self.replace(&mut lock(&self.show_order), error_page(message));
    }

    #[inline(never)]
    fn edit(
        &self,
        order: &mut ShowOrder,
        name: &str,
        bytes: &[u8],
        convert: impl Fn(&str) -> Option<Converted>,
    ) -> bool {
        let Some(text) = std::str::from_utf8(bytes).ok().map(source_text) else {
            return false;
        };
        let before = self.shown().0;
        if before.source_name != name {
            return false;
        }
        let Some(edit) = Edit::find(&before, &text, convert) else {
            return false;
        };
        let mut page = Page::clone(&before);
        let change = edit.apply(&mut page);
        self.publish(order, page, &change);
        true
    }

    fn replace(&self, order: &mut ShowOrder, mut page: Page) {
        if page.known_deps.is_none() {
            page.known_deps.clone_from(&self.shown().0.known_deps);
        }
        self.publish(order, page, &Change::Reload);
    }

    fn publish(&self, _order: &mut ShowOrder, page: Page, change: &Change) {
        let mut page = Arc::new(page);
        let version = {
            let mut shown = lock(&self.page);
            std::mem::swap(&mut *shown, &mut page);
            self.version.fetch_add(1, Ordering::AcqRel) + 1
        };
        self.announce(version, change);
    }

    fn shown(&self) -> (Arc<Page>, u64) {
        let page = lock(&self.page);
        (Arc::clone(&page), self.version.load(Ordering::Acquire))
    }

    fn options(&self, name: &str, root: Option<&PinnedRoot>) -> PipelineOptions {
        let to = match self.config.format {
            PreviewFormat::Slides => "revealjs",
            PreviewFormat::Html | PreviewFormat::Pdf => "html",
        };
        let mut options = PipelineOptions::new(CompatMode::Native, to);
        options.from = self
            .config
            .from
            .clone()
            .or_else(|| infer_from_extension(name).map(str::to_owned));
        options.include_root = root.map(|pinned| pinned.path().to_string_lossy().into_owned());
        options
    }

    #[inline(never)]
    fn render(&self, name: &str, bytes: &[u8]) -> Page {
        let root = self.effective_root(name);
        let mut options = self.options(name, root.as_ref());
        let result = match self.config.format {
            PreviewFormat::Pdf => {
                let host = Box::new(preview_pdf_host(root.as_ref()));
                crate::mcp::pdf(bytes, name, &options, &mut context(host, root.as_ref())).map(
                    |(pdf, files)| Page {
                        pdf,
                        known_deps: Some(filter_deps(files, root.as_ref())),
                        ..Page::default()
                    },
                )
            }
            PreviewFormat::Slides => {
                let host = preview_host(root.as_ref()).boxed();
                crate::mcp::standalone(
                    &mut options.writer_options,
                    "revealjs",
                    &mut context(host, root.as_ref()),
                )
                .and_then(|()| convert(name, bytes, &options, root.as_ref()))
                .map(|conversion| {
                    let rendered = conversion.converted.annotate(&lossy_source_text(bytes));
                    Page {
                        parts: vec![Part::whole(rendered)],
                        known_deps: Some(conversion.deps),
                        ..Page::default()
                    }
                })
            }
            PreviewFormat::Html => {
                convert(name, bytes, &options, root.as_ref()).map(|conversion| {
                    let text = lossy_source_text(bytes);
                    let rendered = conversion.converted.annotate(&text);
                    let from = options
                        .from
                        .as_deref()
                        .filter(|_| conversion.reads_only_text);
                    let (parts, source) =
                        incremental::open(rendered, text, from.unwrap_or_default());
                    Page {
                        parts,
                        source,
                        known_deps: Some(conversion.deps),
                        ..Page::default()
                    }
                })
            }
        };
        match result {
            Ok(page) => Page {
                source_name: name.to_owned(),
                ..page
            },
            Err(error) => error_page(&error.to_string()),
        }
    }

    #[inline(never)]
    fn announce(&self, version: u64, change: &Change) {
        let reload = weavon_ast::join_text!(
            "{\"type\":\"reload\",\"format\":\"",
            self.config.format.name(),
            "\",\"version\":",
            version,
            "}"
        );
        let patch = match change {
            Change::Reload => None,
            Change::Patch(patch) => Some(patch.message(version)),
        };
        let reload_frame = frame(ws::TEXT, reload.as_bytes());
        let patch_frame = patch
            .as_ref()
            .and_then(|patch| frame(ws::TEXT, patch.as_bytes()));
        self.clients.send(|client| {
            let patch = patch_frame.as_ref().filter(|_| client.applies_patches);
            patch.or(reload_frame.as_ref()).cloned()
        });
        let reload = event("reload", &reload);
        let patch = patch.map(|patch| event("patch", &patch));
        self.sse_clients.send(|client| {
            (client.channel == Channel::All).then(|| {
                let patch = patch.as_ref().filter(|_| client.applies_patches);
                Arc::clone(patch.unwrap_or(&reload))
            })
        });
    }

    /// Sends a position to each client but `sender`. Each event stream gets the
    /// positions of `Channel::CursorOnly`.
    fn relay(&self, sender: Option<u64>, name: &str, channel: Channel, json: &[u8]) {
        let message = frame(ws::TEXT, json);
        self.clients
            .send(|client| message.clone().filter(|_| Some(client.id) != sender));
        if let Ok(json) = std::str::from_utf8(json) {
            let event = event(name, &json.replace(['\r', '\n'], " "));
            self.sse_clients.send(|client| {
                (channel == Channel::CursorOnly || client.channel == Channel::All)
                    .then(|| Arc::clone(&event))
            });
        }
    }

    #[inline(never)]
    fn sourcemap_json(&self) -> String {
        let (page, version) = self.shown();
        let mut writer = JsonWriter::new();
        writer.object(|w| {
            w.field_str("file", &page.source_name)
                .field_u64("version", version)
                .field("blocks", |w| {
                    w.array(|w| {
                        for entry in page.source_map() {
                            w.item(|w| {
                                w.object(|w| {
                                    w.field_str("id", &entry.id)
                                        .field_str("kind", entry.kind)
                                        .field_str("tag", entry.tag)
                                        .field_u64("startLine", u64::from(entry.start_line))
                                        .field_u64("endLine", u64::from(entry.end_line));
                                });
                            });
                        }
                    });
                });
        });
        writer.into_string()
    }

    #[inline(never)]
    fn cursor_json(&self) -> String {
        let cursor = lock(&self.cursor);
        let default_file = if cursor.file.is_empty() {
            lock(&self.page).source_name.clone()
        } else {
            cursor.file.clone()
        };
        let mut writer = JsonWriter::new();
        writer.object(|w| {
            match cursor.line {
                Some(line) => {
                    w.field_u64("line", u64::from(line));
                }
                None => {
                    w.field_null("line");
                }
            }
            match cursor.end_line {
                Some(end_line) => {
                    w.field_u64("endLine", u64::from(end_line));
                }
                None => {
                    w.field_null("endLine");
                }
            }
            match &cursor.source {
                Some(source) => {
                    w.field_str("source", source);
                }
                None => {
                    w.field_null("source");
                }
            }
            w.field_str("file", &default_file)
                .field_bool("jump", cursor.jump)
                .field_u64("seq", cursor.seq);
        });
        writer.into_string()
    }

    fn parse_line_range(root: weavon::ast::json::JsonValue<'_>) -> Result<(u32, u32), String> {
        if !root.is_object() {
            return Err(cold!("expected a JSON object").to_owned());
        }
        let line = parse_positive_line(root.lookup("line"))
            .ok_or_else(|| cold!("field 'line' must be a positive integer").to_owned())?;
        let end_line = match root.lookup("endLine") {
            Some(val) if !val.is_null() => {
                let parsed = parse_positive_line(Some(val)).ok_or_else(|| {
                    cold!("field 'endLine' must be a positive integer").to_owned()
                })?;
                if parsed < line {
                    return Err(cold!("field 'endLine' must be >= 'line'").to_owned());
                }
                parsed
            }
            _ => line,
        };
        Ok((line, end_line))
    }

    fn parse_opt_str<'a>(
        root: weavon::ast::json::JsonValue<'a>,
        key: &str,
        err: &'static str,
    ) -> Result<Option<&'a str>, String> {
        match root.lookup(key) {
            Some(val) if !val.is_null() => val.as_str().map(Some).ok_or_else(|| err.to_owned()),
            _ => Ok(None),
        }
    }

    #[inline(never)]
    fn handle_sync_post(&self, body: &[u8]) -> Result<String, String> {
        let tape = JsonTape::parse_with_max_values(body, MAX_SYNC_JSON_VALUES)
            .map_err(|err| say!("malformed JSON: {}", display: err))?;
        let root = tape.root();
        let (line, end_line) = Self::parse_line_range(root)?;
        let file = match Self::parse_opt_str(root, "file", cold!("field 'file' must be a string"))?
        {
            Some(val) => val.to_owned(),
            None => lock(&self.page).source_name.clone(),
        };

        let mut payload = JsonWriter::new();
        payload.object(|w| {
            w.field_str("type", "scroll")
                .field_u64("line", u64::from(line))
                .field_u64("endLine", u64::from(end_line))
                .field_str("file", &file);
        });
        let event_json = payload.into_string();
        self.relay(None, "scroll", Channel::All, event_json.as_bytes());

        let mut reply = JsonWriter::new();
        reply.object(|w| {
            w.field_bool("ok", true)
                .field_u64("line", u64::from(line))
                .field_u64("endLine", u64::from(end_line))
                .field_str("file", &file);
        });
        Ok(reply.into_string())
    }

    #[inline(never)]
    fn handle_cursor_post(&self, body: &[u8]) -> Result<String, String> {
        let tape = JsonTape::parse_with_max_values(body, MAX_SYNC_JSON_VALUES)
            .map_err(|err| say!("malformed JSON: {}", display: err))?;
        let root = tape.root();
        let (line, end_line) = Self::parse_line_range(root)?;
        let source = Self::parse_opt_str(root, "source", cold!("field 'source' must be a string"))?
            .unwrap_or("preview")
            .to_owned();
        let file = match Self::parse_opt_str(root, "file", cold!("field 'file' must be a string"))?
        {
            Some(val) => val.to_owned(),
            None => lock(&self.page).source_name.clone(),
        };
        let jump = match root.lookup("jump") {
            Some(val) if !val.is_null() => val
                .as_bool()
                .ok_or_else(|| cold!("field 'jump' must be a boolean").to_owned())?,
            _ => false,
        };

        let seq = {
            let mut cursor = lock(&self.cursor);
            cursor.seq = cursor.seq.saturating_add(1);
            cursor.line = Some(line);
            cursor.end_line = Some(end_line);
            cursor.source = Some(source.clone());
            cursor.file = file.clone();
            cursor.jump = jump;
            cursor.seq
        };

        let mut payload = JsonWriter::new();
        payload.object(|w| {
            w.field_str("type", "cursor")
                .field_u64("line", u64::from(line))
                .field_u64("endLine", u64::from(end_line))
                .field_str("source", &source)
                .field_str("file", &file)
                .field_bool("jump", jump)
                .field_u64("seq", seq);
        });
        let event_json = payload.into_string();
        self.relay(None, "cursor", Channel::CursorOnly, event_json.as_bytes());

        let mut reply = JsonWriter::new();
        reply.object(|w| {
            w.field_bool("ok", true)
                .field_u64("line", u64::from(line))
                .field_u64("endLine", u64::from(end_line))
                .field_str("source", &source)
                .field_str("file", &file)
                .field_bool("jump", jump)
                .field_u64("seq", seq);
        });
        Ok(reply.into_string())
    }
}

fn parse_positive_line(value: Option<weavon::ast::json::JsonValue<'_>>) -> Option<u32> {
    let raw = value?.as_number_str()?;
    // Reject floats, negative numbers, and zero.
    if raw.contains(['.', 'e', 'E', '-', '+']) {
        return None;
    }
    let n: u32 = raw.parse().ok()?;
    (n >= 1).then_some(n)
}

fn json_error(message: &str) -> String {
    let mut writer = JsonWriter::new();
    writer.object(|w| {
        w.field_str("error", message);
    });
    writer.into_string()
}

fn error_page(message: &str) -> Page {
    let html =
        say!("<pre class=\"wv-error\">{}</pre>", display: escape_html(message, Quotes::None));
    let found = page::Annotated::default();
    Page {
        parts: vec![Part::whole(Rendered { html, found })],
        ..Page::default()
    }
}

fn context(host: Box<dyn Host>, root: Option<&PinnedRoot>) -> Context {
    let mut cx = Context::new(host);
    cx.set_compat_mode(CompatMode::Native);
    cx.set_track_source_spans(true);
    cx.set_deadline(Instant::now().checked_add(Duration::from_secs(20)));
    if let Some(pinned) = root {
        cx.state.resource_path = vec![pinned.path().to_string_lossy().into_owned().into()];
    }
    cx
}

fn convert(
    name: &str,
    bytes: &[u8],
    options: &PipelineOptions,
    root: Option<&PinnedRoot>,
) -> weavon::Result<Conversion> {
    let mut cx = context(preview_host(root).boxed(), root);
    let mut log = None;
    let result = cx.with_host_layer(
        |lent| {
            let (recording, dep_log) = RecordingHost::new(lent.boxed());
            log = Some(dep_log);
            recording.boxed()
        },
        |cx| convert_bytes(bytes, Some(name), options, cx),
    )?;
    let log = log.unwrap_or_default();
    let mut spans = cx.span_table().clone();
    spans.retain_valid(&result.document.blocks);
    Ok(Conversion {
        converted: Converted {
            html: match result.output {
                Output::Text(text) => text.into_string(),
                Output::Binary(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            },
            document: result.document,
            spans,
        },
        reads_only_text: log.paths().is_empty() && !log.untrackable(),
        deps: filter_deps(result.included_files, root),
    })
}

fn source_text(text: &str) -> String {
    normalize_line_endings(text.strip_prefix('\u{FEFF}').unwrap_or(text))
}

fn lossy_source_text(bytes: &[u8]) -> String {
    source_text(&String::from_utf8_lossy(bytes))
}

#[cfg(test)]
mod tests {

    use super::connection::shell;
    use super::*;
    use std::io::{BufRead as _, BufReader, Read, Write};
    use std::net::TcpStream;

    #[test]
    fn annotates_headings_with_source_lines() {
        let converted = Converted {
            html: "<h1 id=\"a\">A</h1>\n<p>x</p>\n<h2>B</h2><hr>".to_owned(),
            document: weavon::ast::Pandoc::default(),
            spans: weavon::SpanTable::default(),
        };
        let page = Page {
            parts: vec![Part::whole(converted.annotate("# A\n\nx\n\nB\n-\n"))],
            ..Page::default()
        };
        let entries = page.source_map();
        assert_eq!(
            page.body(),
            "<h1 data-source-line=\"1\" data-source-line-end=\"1\" data-wv-line=\"1\" id=\"a\">A</h1>\n<p>x</p>\n<h2 data-source-line=\"5\" data-source-line-end=\"5\" data-wv-line=\"5\">B</h2><hr>"
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].start_line, 1);
        assert_eq!(entries[1].start_line, 5);
    }

    fn request_raw(addr: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn post_json(addr: SocketAddr, path: &str, body: &str) -> String {
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        request_raw(addr, &req)
    }

    fn response_body(raw: &str) -> &str {
        raw.split_once("\r\n\r\n").map_or("", |(_, b)| b)
    }

    fn masked(opcode: u8, fin: bool, payload: &[u8]) -> Vec<u8> {
        let mask = [9, 8, 7, 6];
        let mut frame = vec![(u8::from(fin) << 7) | opcode, 0x80 | payload.len() as u8];
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        frame
    }

    fn preview_with_from(from: Option<&str>, format: PreviewFormat) -> PreviewHandle {
        start_preview(PreviewConfig {
            input: None,
            from: from.map(str::to_owned),
            format,
            addr: "127.0.0.1:0".into(),
        })
        .unwrap()
    }

    fn preview(format: PreviewFormat) -> PreviewHandle {
        preview_with_from(Some("markdown"), format)
    }

    #[test]
    fn serves_pages_and_refuses_foreign_hosts() {
        let handle = preview(PreviewFormat::Html);
        handle.update(
            "",
            "# Hello\n\n<script>alert(1)</script><img src=x onerror=alert(2)>\n",
        );
        assert_eq!(handle.version(), 1);
        let addr = handle.local_addr();
        let page = request_raw(addr, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        // The page holds a same-origin no-script sandbox frame, never the document itself.
        assert!(
            page.contains(
                r#"<iframe id="preview-frame" sandbox="allow-same-origin" src="/content">"#
            ),
            "{page}"
        );
        for forbidden in [
            "allow-scripts",
            "allow-forms",
            "allow-popups",
            "allow-top-navigation",
        ] {
            assert!(
                !page.contains(forbidden),
                "HTML shell must not contain {forbidden}: {page}"
            );
        }
        assert!(!page.contains("Hello") && !page.contains("innerHTML"));
        // Client JS has echo-suppression guard, IntersectionObserver, proportional
        // interpolation, Alt/Cmd+Click jump, and toolbar sync toggle.
        assert!(page.contains("suppressUntil"), "{page}");
        assert!(page.contains("IntersectionObserver"), "{page}");
        assert!(page.contains("wv-sync-toggle"), "{page}");
        assert!(
            page.contains("altKey") && page.contains("metaKey"),
            "{page}"
        );
        assert!(page.contains("EventSource('/events?patch')"), "{page}");

        let content = request_raw(addr, "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(
            content.contains("data-wv-line=\"1\"")
                && content.contains("data-source-line=\"1\"")
                && content.contains("data-source-line-end=\"1\"")
                && content.contains("Hello"),
            "{content}"
        );
        let doc_csp = document_csp();
        assert!(
            content.contains(&format!("Content-Security-Policy: {doc_csp}\r\n")),
            "{content}"
        );
        assert!(
            doc_csp.starts_with("default-src 'none';")
                && doc_csp.contains("script-src 'none'")
                && doc_csp.contains("object-src 'none'")
                && doc_csp.contains("base-uri 'none'")
                && doc_csp.contains("sandbox allow-same-origin")
                && !doc_csp.contains("allow-scripts"),
            "{doc_csp}"
        );
        assert!(
            request_raw(addr, "GET / HTTP/1.1\r\nHost: evil.example\r\n\r\n")
                .starts_with("HTTP/1.1 403")
        );
        let twice = "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1\r\nOrigin: http://127.0.0.1\r\n\r\n";
        assert!(request_raw(addr, twice).starts_with("HTTP/1.1 403"));
        handle.shutdown();
    }

    #[test]
    fn annotates_blocks_across_markdown_latex_html_and_typst_without_affecting_normal_html() {
        let md = "# Title\n\nFirst para\nsecond line.\n\n- item one\n- item two\n\n> quoted line\n\n```rust\nfn main() {}\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n![cap](img.png)\n\n::: note\nInside div.\n:::\n";
        let handle = preview_with_from(Some("markdown"), PreviewFormat::Html);
        handle.update("doc.md", md);
        let addr = handle.local_addr();
        let content = request_raw(addr, "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        let body = response_body(&content);
        assert!(
            body.contains(r#"<h1 data-source-line="1" data-source-line-end="1""#),
            "{body}"
        );
        assert!(
            body.contains(r#"<p data-source-line="3" data-source-line-end="4">"#),
            "{body}"
        );
        assert!(
            body.contains(r#"<li data-source-line="6" data-source-line-end="6">"#),
            "{body}"
        );
        assert!(
            body.contains(r#"<li data-source-line="7" data-source-line-end="7">"#),
            "{body}"
        );
        assert!(
            body.contains(r#"<blockquote data-source-line="9" data-source-line-end="9">"#),
            "{body}"
        );
        assert!(
            body.contains(r#"<pre data-source-line="11" data-source-line-end="13""#),
            "{body}"
        );
        assert!(
            body.contains(r#"<table data-source-line="15" data-source-line-end="17""#),
            "{body}"
        );
        assert!(
            body.contains(r#"<figure data-source-line="19" data-source-line-end="19""#),
            "{body}"
        );
        assert!(
            body.contains(r#"<div data-source-line="21" data-source-line-end="23""#),
            "{body}"
        );

        let sm_raw = request_raw(addr, "GET /sourcemap HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(sm_raw.starts_with("HTTP/1.1 200"), "{sm_raw}");
        let sm: serde_json::Value = serde_json::from_str(response_body(&sm_raw)).unwrap();
        assert_eq!(sm["file"], "doc.md");
        assert!(sm["blocks"].as_array().unwrap().len() >= 9);
        handle.shutdown();

        // Normal `weavon -t html` conversion has ZERO `data-source-line` attributes!
        let mut normal_cx = Context::pure();
        normal_cx.set_compat_mode(CompatMode::Native);
        let mut opts = PipelineOptions::new(CompatMode::Native, "html");
        opts.from = Some("markdown".into());
        let normal = convert_bytes(md.as_bytes(), Some("doc.md"), &opts, &mut normal_cx).unwrap();
        let normal_html = String::from_utf8(normal.output.into_bytes()).unwrap();
        assert!(!normal_html.contains("data-source-line"), "{normal_html}");

        // LaTeX input
        let tex = "\\section{Intro}\n\nParagraph text.\n\n\\begin{quote}\nQuoted.\n\\end{quote}\n\n\\begin{verbatim}\nfn x() {}\n\\end{verbatim}\n";
        let tex_h = preview_with_from(Some("latex"), PreviewFormat::Html);
        tex_h.update("doc.tex", tex);
        let tex_body = request_raw(
            tex_h.local_addr(),
            "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            tex_body.contains(r#"<h1 data-source-line="1" data-source-line-end="1""#),
            "{tex_body}"
        );
        assert!(
            tex_body.contains(r#"<p data-source-line="3" data-source-line-end="3">"#),
            "{tex_body}"
        );
        assert!(
            tex_body.contains(r#"<blockquote data-source-line="5" data-source-line-end="7">"#),
            "{tex_body}"
        );
        assert!(
            tex_body.contains(r#"<pre data-source-line="9" data-source-line-end="11""#),
            "{tex_body}"
        );
        tex_h.shutdown();

        // HTML input
        let html_src = "<h1>Head</h1>\n<p>Body para.</p>\n<ul>\n<li>Item A</li>\n</ul>\n<blockquote><p>Q</p></blockquote>\n";
        let html_h = preview_with_from(Some("html"), PreviewFormat::Html);
        html_h.update("doc.html", html_src);
        let html_body = request_raw(
            html_h.local_addr(),
            "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            html_body.contains(r#"<h1 data-source-line="1" data-source-line-end="1""#),
            "{html_body}"
        );
        assert!(
            html_body.contains(r#"<p data-source-line="2" data-source-line-end="2">"#),
            "{html_body}"
        );
        assert!(
            html_body.contains(r#"<li data-source-line="4" data-source-line-end="4">"#),
            "{html_body}"
        );
        assert!(
            html_body.contains(r#"<blockquote data-source-line="6" data-source-line-end="6">"#),
            "{html_body}"
        );
        html_h.shutdown();

        // Typst input
        let typ_src = "= Heading\n\nTypst para.\n\n- first\n- second\n\n```rust\nlet a = 1;\n```\n";
        let typ_h = preview_with_from(Some("typst"), PreviewFormat::Html);
        typ_h.update("doc.typ", typ_src);
        let typ_body = request_raw(
            typ_h.local_addr(),
            "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            typ_body.contains(r#"<h1 data-source-line="1" data-source-line-end="1""#),
            "{typ_body}"
        );
        assert!(
            typ_body.contains(r#"<p data-source-line="3" data-source-line-end="3">"#),
            "{typ_body}"
        );
        assert!(
            typ_body.contains(r#"<li data-source-line="5" data-source-line-end="5">"#),
            "{typ_body}"
        );
        assert!(
            typ_body.contains(r#"<pre data-source-line="8" data-source-line-end="10""#),
            "{typ_body}"
        );
        typ_h.shutdown();
    }

    #[test]
    fn bidirectional_sync_and_cursor_endpoints_deliver_sse_and_reject_bad_json() {
        let handle = preview(PreviewFormat::Html);
        handle.update("notes.md", "# One\n\nLine three\nline four.\n");
        let addr = handle.local_addr();

        // Open an SSE subscriber on `/events`.
        let mut sse_stream = TcpStream::connect(addr).unwrap();
        sse_stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            sse_stream,
            "GET /events HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/event-stream\r\n\r\n"
        )
        .unwrap();

        let read_until_contains = |stream: &mut TcpStream, needle: &str| -> String {
            let mut buf = Vec::new();
            let mut tmp = [0u8; 256];
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(n) = stream.read(&mut tmp) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    let s = String::from_utf8_lossy(&buf);
                    if s.contains(needle) {
                        return s.into_owned();
                    }
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        };

        let connected = read_until_contains(&mut sse_stream, "event: connected");
        assert!(
            connected.starts_with("HTTP/1.1 200 OK") && connected.contains("text/event-stream"),
            "{connected}"
        );

        // Editor -> Preview: POST /sync delivers SSE `event: scroll`
        let sync_res = post_json(addr, "/sync", r#"{"line":4,"file":"notes.md"}"#);
        assert!(sync_res.starts_with("HTTP/1.1 200"), "{sync_res}");
        let sync_json: serde_json::Value = serde_json::from_str(response_body(&sync_res)).unwrap();
        assert_eq!(sync_json["ok"], true);
        assert_eq!(sync_json["line"], 4);

        let sse_scroll = read_until_contains(&mut sse_stream, "event: scroll");
        assert!(
            sse_scroll.contains("event: scroll") && sse_scroll.contains(r#""line":4"#),
            "{sse_scroll}"
        );

        // Alias POST /scroll also works
        let scroll_res = post_json(addr, "/scroll", r#"{"line":2}"#);
        assert!(scroll_res.starts_with("HTTP/1.1 200"), "{scroll_res}");

        // Preview -> Editor: POST /cursor updates GET /cursor and delivers SSE `event: cursor`
        let cursor_res = post_json(
            addr,
            "/cursor",
            r#"{"line":3,"endLine":4,"source":"preview","jump":true}"#,
        );
        assert!(cursor_res.starts_with("HTTP/1.1 200"), "{cursor_res}");
        let cursor_get = request_raw(addr, "GET /cursor HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(cursor_get.starts_with("HTTP/1.1 200"), "{cursor_get}");
        let cursor_json: serde_json::Value =
            serde_json::from_str(response_body(&cursor_get)).unwrap();
        assert_eq!(cursor_json["line"], 3);
        assert_eq!(cursor_json["endLine"], 4);
        assert_eq!(cursor_json["source"], "preview");
        assert_eq!(cursor_json["jump"], true);
        assert_eq!(cursor_json["seq"], 1);

        let sse_cursor = read_until_contains(&mut sse_stream, "event: cursor");
        assert!(
            sse_cursor.contains("event: cursor")
                && sse_cursor.contains(r#""line":3"#)
                && sse_cursor.contains(r#""endLine":4"#),
            "{sse_cursor}"
        );

        // Malformed JSON and invalid line values are rejected with 400 Bad Request
        for (path, bad) in [
            ("/sync", "{"),
            ("/sync", r#"[]"#),
            ("/sync", r#"{"line":0}"#),
            ("/sync", r#"{"line":-5}"#),
            ("/sync", r#"{"line":"3"}"#),
            ("/sync", r#"{}"#),
            ("/cursor", "not-json"),
            ("/cursor", r#"{"line":0}"#),
            ("/cursor", r#"{"line":5,"endLine":3}"#),
        ] {
            let res = post_json(addr, path, bad);
            assert!(
                res.starts_with("HTTP/1.1 400"),
                "{path} with {bad} returned: {res}"
            );
        }

        let both_bad = post_json(addr, "/cursor", r#"{"file":1,"line":2,"source":1}"#);
        assert!(
            both_bad.starts_with("HTTP/1.1 400")
                && both_bad.contains("field 'source' must be a string"),
            "expected invalid source before invalid file, got: {both_bad}"
        );

        handle.shutdown();
    }

    #[test]
    fn slides_run_only_in_an_opaque_origin() {
        let page = shell(PreviewFormat::Slides, 0);
        assert!(page.contains(r#"sandbox="allow-scripts""#));
        assert!(!page.contains("allow-same-origin"));
        let s_csp = slides_csp();
        assert!(s_csp.contains("connect-src 'none'") && s_csp.ends_with("sandbox allow-scripts"));
    }

    #[test]
    fn a_pdf_error_shows_in_the_frame() {
        let handle = preview(PreviewFormat::Pdf);
        handle.update("", "# Title\n\nText.\n");
        let addr = handle.local_addr();
        let pdf = request_raw(
            addr,
            "GET /document.pdf HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            pdf.starts_with("HTTP/1.1 200") && pdf.contains("%PDF"),
            "{}",
            &pdf[..pdf.len().min(200)]
        );
        handle.state.show_error("render <failed>");
        let error = request_raw(
            addr,
            "GET /document.pdf HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            error.starts_with("HTTP/1.1 500") && error.contains("render &lt;failed&gt;"),
            "{error}"
        );
    }

    #[test]
    fn a_websocket_needs_a_valid_handshake_and_keeps_fragments_across_a_ping() {
        let handle = preview(PreviewFormat::Html);
        let addr = handle.local_addr();
        let bad = "GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: c2hvcnQ=\r\n\r\n";
        assert!(request_raw(addr, bad).starts_with("HTTP/1.1 400"));
        let no_version = "GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n";
        assert!(request_raw(addr, no_version).starts_with("HTTP/1.1 400"));

        let open = || {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            write!(stream, "GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                assert_eq!(stream.read(&mut byte).unwrap(), 1);
                head.push(byte[0]);
            }
            assert!(head.starts_with(b"HTTP/1.1 101"));
            stream
        };
        let read_frame = |stream: &mut TcpStream| {
            let mut head = [0; 2];
            stream.read_exact(&mut head).unwrap();
            let mut payload = vec![0; usize::from(head[1] & 0x7F)];
            stream.read_exact(&mut payload).unwrap();
            (head[0] & 0x0F, payload)
        };
        let mut sender = open();
        let mut receiver = open();
        let deadline = Instant::now() + Duration::from_secs(5);
        while handle.state.clients.len() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let mut frames = masked(ws::TEXT, false, br#"{"type":"scroll","#);
        frames.extend(masked(ws::PING, true, b"p"));
        frames.extend(masked(0, true, br#""line":3}"#));
        sender.write_all(&frames).unwrap();
        assert_eq!(read_frame(&mut sender), (ws::PONG, b"p".to_vec()));
        assert_eq!(
            read_frame(&mut receiver),
            (ws::TEXT, br#"{"type":"scroll","line":3}"#.to_vec())
        );
        // Shutdown closes each client socket.
        handle.shutdown();
        for stream in [&mut sender, &mut receiver] {
            let mut byte = [0];
            assert_eq!(stream.read(&mut byte).unwrap_or(0), 0);
        }
    }

    #[test]
    fn websocket_relay_sanitizes_carriage_returns_in_sse_stream() {
        let handle = preview(PreviewFormat::Html);
        handle.update("doc.md", "# Title\n\nBody.\n");
        let addr = handle.local_addr();

        // Open an SSE subscriber on `/events`.
        let mut sse_stream = TcpStream::connect(addr).unwrap();
        sse_stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            sse_stream,
            "GET /events HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/event-stream\r\n\r\n"
        )
        .unwrap();
        let mut head_buf = Vec::new();
        let mut chunk = [0u8; 256];
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(n) = sse_stream.read(&mut chunk)
                && n > 0
            {
                head_buf.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&head_buf).contains("event: connected") {
                    break;
                }
            }
        }
        assert!(
            String::from_utf8_lossy(&head_buf).contains("event: connected"),
            "{}",
            String::from_utf8_lossy(&head_buf)
        );

        // Open a WebSocket client and send a scroll payload containing `\r\r` SSE injection.
        let mut ws_client = TcpStream::connect(addr).unwrap();
        ws_client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            ws_client,
            "GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: keep-alive, Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let mut ws_head = Vec::new();
        while !ws_head.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            assert_eq!(ws_client.read(&mut b).unwrap(), 1);
            ws_head.push(b[0]);
        }
        assert!(ws_head.starts_with(b"HTTP/1.1 101"));

        let evil = br#"{"type":"scroll","line":2,"x":"a"}"#;
        let mut injected = Vec::from(&evil[..evil.len() - 2]);
        injected.extend_from_slice(b"\r\revent: forged\rdata: pwned\"}");
        let frame = masked(ws::TEXT, true, &injected);
        ws_client.write_all(&frame).unwrap();

        let mut sse_buf = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(n) = sse_stream.read(&mut chunk)
                && n > 0
            {
                sse_buf.extend_from_slice(&chunk[..n]);
                if String::from_utf8_lossy(&sse_buf).contains("pwned") {
                    break;
                }
            }
        }
        let received = String::from_utf8_lossy(&sse_buf);
        assert!(received.contains("event: scroll\ndata: "), "{received:?}");
        assert!(
            !received.contains('\r'),
            "SSE relay leaked CR: {received:?}"
        );
        assert!(
            !received.contains("\nevent: forged"),
            "SSE relay allowed forged event boundary: {received:?}"
        );
        handle.shutdown();
    }

    #[test]
    fn sse_subscriber_cap_returns_503_without_starving_http_endpoints() {
        let handle = preview(PreviewFormat::Html);
        handle.update("doc.md", "# Cap Test\n");
        let addr = handle.local_addr();

        let mut streams = Vec::with_capacity(MAX_SSE_CLIENTS);
        for _ in 0..MAX_SSE_CLIENTS {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write!(
                s,
                "GET /events HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/event-stream\r\n\r\n"
            )
            .unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 256];
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Ok(n) = s.read(&mut chunk)
                    && n > 0
                {
                    buf.extend_from_slice(&chunk[..n]);
                    if String::from_utf8_lossy(&buf).contains("event: connected") {
                        break;
                    }
                }
            }
            assert!(
                String::from_utf8_lossy(&buf).contains("event: connected"),
                "subscriber did not connect"
            );
            streams.push(s);
        }

        // The next SSE connection is rejected with 503.
        let overflow = request_raw(
            addr,
            "GET /events HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept: text/event-stream\r\n\r\n",
        );
        assert!(overflow.starts_with("HTTP/1.1 503"), "{overflow}");

        // Regular endpoints remain responsive and are never starved.
        let content = request_raw(addr, "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(content.starts_with("HTTP/1.1 200"), "{content}");
        let sync = post_json(addr, "/sync", r#"{"line":1}"#);
        assert!(sync.starts_with("HTTP/1.1 200"), "{sync}");

        drop(streams);
        handle.shutdown();
    }

    #[test]
    fn root_page_sets_clickjacking_headers_and_ws_cap_enforces_503() {
        let handle = preview(PreviewFormat::Html);
        handle.update("doc.md", "# Frame & WS Cap\n");
        let addr = handle.local_addr();

        let root = request_raw(addr, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(root.starts_with("HTTP/1.1 200"), "{root}");
        assert!(root.contains("X-Frame-Options: DENY\r\n"), "{root}");
        assert!(
            root.contains("Content-Security-Policy: frame-ancestors 'none'\r\n"),
            "{root}"
        );

        let ws_req = "GET /ws HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n";
        let mut sockets = Vec::with_capacity(MAX_WS_CLIENTS);
        for _ in 0..MAX_WS_CLIENTS {
            let mut s = TcpStream::connect(addr).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s.write_all(ws_req.as_bytes()).unwrap();
            let mut head = [0u8; 256];
            let n = s.read(&mut head).unwrap();
            let text = String::from_utf8_lossy(&head[..n]);
            assert!(text.starts_with("HTTP/1.1 101"), "{text}");
            sockets.push(s);
        }

        let overflow = request_raw(addr, ws_req);
        assert!(overflow.starts_with("HTTP/1.1 503"), "{overflow}");

        let content = request_raw(addr, "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(content.starts_with("HTTP/1.1 200"), "{content}");

        drop(sockets);
        handle.shutdown();
    }

    #[test]
    fn preview_jails_x_include_to_watched_file_directory() {
        let base = std::env::temp_dir().join(format!(
            "weavon-preview-jail-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let sub = base.join("docs");
        std::fs::create_dir_all(&sub).unwrap();
        let secret = base.join("secret.md");
        std::fs::write(&secret, "TOP_SECRET_VALUE\n").unwrap();
        let doc = sub.join("main.md");
        std::fs::write(&doc, "# Main\n\n!include ../secret.md\n").unwrap();

        let handle = start_preview(PreviewConfig {
            input: Some(doc),
            from: Some("markdown+x_include".into()),
            format: PreviewFormat::Html,
            addr: "127.0.0.1:0".into(),
        })
        .unwrap();
        let content = request_raw(
            handle.local_addr(),
            "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            !content.contains("TOP_SECRET_VALUE"),
            "preview leaked file outside include_root: {content}"
        );
        handle.shutdown();
        let _ = std::fs::remove_dir_all(&base);
    }

    fn watched(name: &str, text: &str) -> (PathBuf, PreviewHandle, Watch) {
        let dir =
            std::env::temp_dir().join(format!("weavon-preview-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.md");
        std::fs::write(&path, text).unwrap();
        let handle = preview_with_from(Some("markdown+x_include"), PreviewFormat::Html);
        let watch = Watch::start(&handle.state, path.clone());
        (path, handle, watch)
    }

    fn reloads(watch: &mut Watch, handle: &PreviewHandle, polls: u32) -> Vec<String> {
        (0..polls)
            .filter_map(|_| {
                let version = handle.version();
                watch.poll(&handle.state);
                (handle.version() > version).then(|| {
                    let raw = request_raw(
                        handle.local_addr(),
                        "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                    );
                    response_body(&raw).to_owned()
                })
            })
            .collect()
    }

    #[test]
    fn a_truncate_then_a_write_reloads_once_with_the_written_text() {
        let (path, handle, mut watch) = watched("truncate", "# Start here\n");
        let titles = [
            "Two",
            "Three is longer",
            "Four",
            "Five is the longest",
            "Six",
        ];
        for (stall, title) in [0, 1, 2, 5, SETTLE_EMPTY_POLLS].into_iter().zip(titles) {
            let file = std::fs::File::create(&path).unwrap();
            let mut shown = reloads(&mut watch, &handle, stall);
            (&file)
                .write_all(format!("# {title}\n").as_bytes())
                .unwrap();
            shown.extend(reloads(&mut watch, &handle, SETTLE_EMPTY_POLLS + 2));
            assert!(
                matches!(shown.as_slice(), [page] if page.contains(title)),
                "a writer that stalls for {stall} polls: {shown:?}"
            );
        }
        handle.shutdown();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_cleared_to_empty_reloads_as_an_empty_document() {
        let (path, handle, mut watch) = watched("clear", "# Start here\n");
        std::fs::write(&path, "").unwrap();
        assert_eq!(reloads(&mut watch, &handle, SETTLE_EMPTY_POLLS + 2), [""]);
        handle.shutdown();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_second_edit_with_the_same_size_and_time_reloads() {
        let (path, handle, mut watch) = watched("same-stamp", "# Start here\n");
        std::fs::write(&path, "# Alpha\n").unwrap();
        let mut shown = reloads(&mut watch, &handle, 1);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        (&file).write_all(b"# Bravo\n").unwrap();
        file.set_modified(modified).unwrap();
        shown.extend(reloads(&mut watch, &handle, SETTLE_EMPTY_POLLS + 2));
        assert!(
            matches!(shown.as_slice(), [page] if page.contains("Bravo")),
            "{shown:?}"
        );
        handle.shutdown();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_request_does_not_wait_for_the_render_of_an_edit() {
        let handle = preview(PreviewFormat::Html);
        handle.update("doc.md", "First text.\n\nLast text.\n");
        let content = || {
            let request = "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
            response_body(&request_raw(handle.local_addr(), request)).to_owned()
        };
        let before = content();
        let root = handle.state.effective_root("doc.md");
        let options = handle.state.options("doc.md", root.as_ref());
        let pages = std::cell::RefCell::new(Vec::new());
        let mut order = lock(&handle.state.show_order);
        let new = b"First new text.\n\nLast text.\n";
        let is_edit = handle.state.edit(&mut order, "doc.md", new, |text| {
            pages.borrow_mut().push(content());
            let conversion = convert("doc.md", text.as_bytes(), &options, root.as_ref()).ok()?;
            Some(conversion.converted)
        });
        assert!(is_edit);
        assert_eq!(pages.into_inner(), [before.clone(), before]);
        assert!(content().contains("First new text."));
    }

    #[test]
    fn an_error_that_comes_during_a_render_stays() {
        let (path, handle, mut watch) = watched("late-error", "# Start here\n");
        let text = "# Title\n\nSome *text* of a long document.\n\n".repeat(20_000);
        thread::scope(|scope| {
            scope.spawn(|| handle.update("doc.md", &text));
            while handle.state.show_order.try_lock().is_ok() {
                thread::yield_now();
            }
            std::fs::remove_file(&path).unwrap();
            watch.seen_contents = contents(&path);
            watch.show(&handle.state);
        });
        let (page, version) = handle.state.shown();
        assert!(page.body().contains("wv-error"), "{:.200}", page.body());
        assert_eq!(version, 2);
        handle.shutdown();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_events_of_texts_and_errors_that_race_are_in_the_order_of_their_versions() {
        const TEXTS: usize = 2_000;
        let (path, handle, mut watch) = watched("event-order", "# Start here\n");
        let mut events = TcpStream::connect(handle.local_addr()).unwrap();
        write!(events, "GET /events HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut events = BufReader::new(events).lines().map_while(Result::ok);
        assert!(events.any(|line| line == "event: connected"));
        watch.seen_contents = Err("The file is not there.".to_owned());
        let reader = thread::spawn(move || -> Vec<u64> {
            events
                .filter_map(|line| line.strip_prefix("data: ").map(str::to_owned))
                .filter_map(|data| serde_json::from_str::<serde_json::Value>(&data).ok())
                .filter_map(|message| message["version"].as_u64())
                .collect()
        });
        thread::scope(|scope| {
            let texts = scope.spawn(|| {
                for text in 0..TEXTS {
                    handle.update("doc.md", &format!("Text {text}.\n"));
                }
            });
            while !texts.is_finished() {
                watch.show(&handle.state);
            }
        });
        let last = handle.version();
        handle.shutdown();
        let versions = reader.join().unwrap();
        let first = versions[0];
        assert!(versions.iter().copied().eq(first..=last), "{versions:?}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn only_a_change_of_a_file_that_the_document_includes_reloads() {
        let (path, handle, mut watch) = watched("include", "Text.\n\n!include part.md\n");
        let part = path.with_file_name("part.md");
        let mut write = |path: &Path, text: &str| {
            std::fs::write(path, text).unwrap();
            reloads(&mut watch, &handle, SETTLE_POLLS + 2)
        };
        let shows = |pages: Vec<String>, text: &str| {
            assert!(
                matches!(pages.as_slice(), [page] if page.contains(text)),
                "{text}: {pages:?}"
            );
        };
        write(&part, "The first part.\n");
        shows(
            write(&path, "New.\n\n!include part.md\n"),
            "The first part.",
        );
        shows(write(&part, "!include part.md\n"), "wv-error");
        shows(write(&part, "The second part.\n"), "The second part.");
        shows(write(&path, "No part.\n"), "No part.");
        assert_eq!(write(&part, "The third and last part.\n"), [""; 0]);
        handle.shutdown();
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn preview_confines_native_includes_and_symlinks_to_watched_root() {
        let base = std::env::temp_dir().join(format!(
            "weavon-preview-confine-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let docs = base.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let secret = base.join("secret.tex");
        std::fs::write(&secret, "TOP_SECRET_PREVIEW_DATA\n").unwrap();
        std::fs::write(docs.join("ok.tex"), "SAFE_SIBLING_PREVIEW_DATA\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, docs.join("escape.tex")).unwrap();

        let abs_secret = std::fs::canonicalize(&secret).unwrap();
        #[cfg(unix)]
        let sym_path = std::fs::canonicalize(&docs).unwrap().join("escape.tex");
        let cases: Vec<(&str, &str, String)> = vec![
            (
                "abs.tex",
                "latex",
                format!(
                    "\\documentclass{{article}}\n\\begin{{document}}\n\\input{{{}}}\n\\end{{document}}\n",
                    abs_secret.display()
                ),
            ),
            (
                "abs.rst",
                "rst",
                format!(".. include:: {}\n", abs_secret.display()),
            ),
            (
                "abs.org",
                "org",
                format!("#+INCLUDE: \"{}\"\n", abs_secret.display()),
            ),
            (
                "abs.adoc",
                "asciidoc",
                format!("include::{}[]\n", abs_secret.display()),
            ),
            #[cfg(unix)]
            (
                "sym.tex",
                "latex",
                format!(
                    "\\documentclass{{article}}\n\\begin{{document}}\n\\input{{{}}}\n\\end{{document}}\n",
                    sym_path.display()
                ),
            ),
            #[cfg(unix)]
            (
                "sym.md",
                "markdown+x_include",
                "!include escape.tex\n".to_owned(),
            ),
        ];

        for (name, from, body) in &cases {
            let doc = docs.join(name);
            std::fs::write(&doc, body).unwrap();
            for format in [
                PreviewFormat::Html,
                PreviewFormat::Slides,
                PreviewFormat::Pdf,
            ] {
                let handle = start_preview(PreviewConfig {
                    input: Some(doc.clone()),
                    from: Some((*from).to_owned()),
                    format,
                    addr: "127.0.0.1:0".into(),
                })
                .unwrap();
                let req = match format {
                    PreviewFormat::Pdf => "GET /document.pdf HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                    _ => "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                };
                let resp = request_raw(handle.local_addr(), req);
                assert!(
                    !resp.contains("TOP_SECRET_PREVIEW_DATA"),
                    "{name} ({format:?}) leaked secret: {resp:.300}"
                );
                handle.shutdown();
            }
        }

        let valid = docs.join("valid.tex");
        let abs_ok = std::fs::canonicalize(docs.join("ok.tex")).unwrap();
        std::fs::write(
            &valid,
            format!(
                "\\documentclass{{article}}\n\\begin{{document}}\n\\input{{{}}}\n\\end{{document}}\n",
                abs_ok.display()
            ),
        )
        .unwrap();
        let handle = start_preview(PreviewConfig {
            input: Some(valid),
            from: Some("latex".into()),
            format: PreviewFormat::Html,
            addr: "127.0.0.1:0".into(),
        })
        .unwrap();
        let resp = request_raw(
            handle.local_addr(),
            "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            resp.contains("SAFE_SIBLING_PREVIEW_DATA"),
            "sibling include should remain readable: {resp:.300}"
        );
        handle.shutdown();

        std::fs::write(docs.join("ok.md"), "SAFE_MD_INCLUDE\n").unwrap();
        let valid_md = docs.join("valid.md");
        std::fs::write(&valid_md, "!include ok.md\n").unwrap();
        let handle = start_preview(PreviewConfig {
            input: Some(valid_md),
            from: Some("markdown+x_include".into()),
            format: PreviewFormat::Html,
            addr: "127.0.0.1:0".into(),
        })
        .unwrap();
        let resp = request_raw(
            handle.local_addr(),
            "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        );
        assert!(
            resp.contains("SAFE_MD_INCLUDE"),
            "sibling markdown include should remain readable: {resp:.300}"
        );
        handle.shutdown();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn preview_allows_in_folder_includes_and_blocks_escapes_across_all_formats() {
        let base = std::env::temp_dir().join(format!(
            "weavon-preview-includes-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let docs = base.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        let secret = base.join("secret.txt");
        std::fs::write(&secret, "OUTSIDESECRETTOKEN\n").unwrap();
        let secret_csv = base.join("secret.csv");
        std::fs::write(&secret_csv, "col1,col2\nOUTSIDESECRETTOKEN,val\n").unwrap();
        std::fs::write(docs.join("in.txt"), "INSIDEOKTOKEN\n").unwrap();
        std::fs::write(docs.join("in.typ"), "INSIDEOKTOKEN\n").unwrap();
        std::fs::write(docs.join("in.csv"), "col1,col2\nINSIDEOKTOKEN,val\n").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, docs.join("link.txt")).unwrap();
            std::os::unix::fs::symlink(&secret_csv, docs.join("link.csv")).unwrap();
            std::os::unix::fs::symlink(&secret, docs.join("link.typ")).unwrap();
        }

        let abs_in = std::fs::canonicalize(docs.join("in.txt")).unwrap();
        let ok_tex_body = format!(
            "\\documentclass{{article}}\n\\begin{{document}}\n\\input{{{}}}\n\\end{{document}}\n",
            abs_in.display()
        );
        let positive_cases: &[(&str, &str, &str, &[PreviewFormat])] = &[
            (
                "ok.rst",
                "rst",
                "Title\n=====\n\n.. include:: in.txt\n",
                &[
                    PreviewFormat::Html,
                    PreviewFormat::Slides,
                    PreviewFormat::Pdf,
                ],
            ),
            (
                "ok_csv.rst",
                "rst",
                "Title\n=====\n\n.. csv-table::\n   :file: in.csv\n",
                &[PreviewFormat::Html, PreviewFormat::Pdf],
            ),
            (
                "ok.org",
                "org",
                "* Title\n\n#+INCLUDE: \"in.txt\"\n",
                &[PreviewFormat::Html, PreviewFormat::Pdf],
            ),
            (
                "ok.typ",
                "typst",
                "= Title\n\n#include \"in.typ\"\n",
                &[PreviewFormat::Html, PreviewFormat::Pdf],
            ),
            (
                "ok.adoc",
                "asciidoc",
                "= Title\n\ninclude::in.txt[]\n",
                &[PreviewFormat::Html, PreviewFormat::Pdf],
            ),
            (
                "ok.tex",
                "latex",
                &ok_tex_body,
                &[PreviewFormat::Html, PreviewFormat::Pdf],
            ),
            (
                "ok.md",
                "markdown+x_include",
                "# Title\n\n!include in.txt\n",
                &[PreviewFormat::Html, PreviewFormat::Pdf],
            ),
        ];

        for (name, from, body, formats) in positive_cases {
            let doc = docs.join(name);
            std::fs::write(&doc, body).unwrap();
            for &format in *formats {
                let handle = start_preview(PreviewConfig {
                    input: Some(doc.clone()),
                    from: Some((*from).to_owned()),
                    format,
                    addr: "127.0.0.1:0".into(),
                })
                .unwrap();
                let req = match format {
                    PreviewFormat::Pdf => "GET /document.pdf HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                    _ => "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                };
                let resp = request_raw(handle.local_addr(), req);
                assert!(
                    resp.starts_with("HTTP/1.1 200"),
                    "{name} ({format:?}) failed: {resp:.300}"
                );
                if format == PreviewFormat::Pdf {
                    assert!(
                        resp.contains("%PDF"),
                        "{name} (Pdf) did not produce PDF: {resp:.300}"
                    );
                } else {
                    assert!(
                        resp.contains("INSIDEOKTOKEN"),
                        "{name} ({format:?}) dropped in-folder include: {resp:.400}"
                    );
                }
                handle.shutdown();
            }
        }

        let abs_secret = std::fs::canonicalize(&secret).unwrap();
        let abs_csv = std::fs::canonicalize(&secret_csv).unwrap();
        let negative_cases: Vec<(&str, &str, String)> = vec![
            (
                "rel.rst",
                "rst",
                "Title\n=====\n\n.. include:: ../secret.txt\n".to_owned(),
            ),
            (
                "abs.rst",
                "rst",
                format!("Title\n=====\n\n.. include:: {}\n", abs_secret.display()),
            ),
            (
                "rel_csv.rst",
                "rst",
                "Title\n=====\n\n.. csv-table::\n   :file: ../secret.csv\n".to_owned(),
            ),
            (
                "abs_csv.rst",
                "rst",
                format!(
                    "Title\n=====\n\n.. csv-table::\n   :file: {}\n",
                    abs_csv.display()
                ),
            ),
            (
                "rel.org",
                "org",
                "* Title\n\n#+INCLUDE: \"../secret.txt\"\n".to_owned(),
            ),
            (
                "abs.org",
                "org",
                format!("* Title\n\n#+INCLUDE: \"{}\"\n", abs_secret.display()),
            ),
            (
                "rel.typ",
                "typst",
                "= Title\n\n#include \"../secret.txt\"\n".to_owned(),
            ),
            (
                "abs.typ",
                "typst",
                format!("= Title\n\n#include \"{}\"\n", abs_secret.display()),
            ),
            (
                "rel.adoc",
                "asciidoc",
                "= Title\n\ninclude::../secret.txt[]\n".to_owned(),
            ),
            (
                "abs.adoc",
                "asciidoc",
                format!("= Title\n\ninclude::{}[]\n", abs_secret.display()),
            ),
            (
                "rel.tex",
                "latex",
                "\\documentclass{article}\n\\begin{document}\n\\input{../secret.txt}\n\\end{document}\n"
                    .to_owned(),
            ),
            (
                "abs.tex",
                "latex",
                format!(
                    "\\documentclass{{article}}\n\\begin{{document}}\n\\input{{{}}}\n\\end{{document}}\n",
                    abs_secret.display()
                ),
            ),
            (
                "rel.md",
                "markdown+x_include",
                "# Title\n\n!include ../secret.txt\n".to_owned(),
            ),
            (
                "abs.md",
                "markdown+x_include",
                format!("# Title\n\n!include {}\n", abs_secret.display()),
            ),
            #[cfg(unix)]
            (
                "sym.rst",
                "rst",
                "Title\n=====\n\n.. include:: link.txt\n".to_owned(),
            ),
            #[cfg(unix)]
            (
                "sym_csv.rst",
                "rst",
                "Title\n=====\n\n.. csv-table::\n   :file: link.csv\n".to_owned(),
            ),
            #[cfg(unix)]
            (
                "sym.org",
                "org",
                "* Title\n\n#+INCLUDE: \"link.txt\"\n".to_owned(),
            ),
            #[cfg(unix)]
            (
                "sym.typ",
                "typst",
                "= Title\n\n#include \"link.typ\"\n".to_owned(),
            ),
            #[cfg(unix)]
            (
                "sym.adoc",
                "asciidoc",
                "= Title\n\ninclude::link.txt[]\n".to_owned(),
            ),
            #[cfg(unix)]
            (
                "sym.tex",
                "latex",
                "\\documentclass{article}\n\\begin{document}\n\\input{link.txt}\n\\end{document}\n"
                    .to_owned(),
            ),
            #[cfg(unix)]
            (
                "sym.md",
                "markdown+x_include",
                "# Title\n\n!include link.txt\n".to_owned(),
            ),
        ];

        for (name, from, body) in &negative_cases {
            let doc = docs.join(name);
            std::fs::write(&doc, body).unwrap();
            for format in [PreviewFormat::Html, PreviewFormat::Pdf] {
                let handle = start_preview(PreviewConfig {
                    input: Some(doc.clone()),
                    from: Some((*from).to_owned()),
                    format,
                    addr: "127.0.0.1:0".into(),
                })
                .unwrap();
                let req = match format {
                    PreviewFormat::Pdf => "GET /document.pdf HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                    _ => "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                };
                let resp = request_raw(handle.local_addr(), req);
                assert!(
                    !resp.contains("OUTSIDESECRETTOKEN"),
                    "{name} ({format:?}) leaked secret: {resp:.300}"
                );
                handle.shutdown();
            }
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn preview_pdf_renders_system_font_scripts_without_opening_read_file_to_fonts() {
        let samples = [
            ("ja", "# Title\n\n日本語の文書\n"),
            ("zh", "# Title\n\n中文文档\n"),
            ("ko", "# Title\n\n한국어 문서\n"),
            ("ar", "# Title\n\nوثيقة عربية\n"),
            ("hi", "# Title\n\nहिन्दी दस्तावेज़\n"),
            ("th", "# Title\n\nเอกสารภาษาไทย\n"),
            ("emoji", "# Title\n\n🚀 🎉\n"),
            ("symbols", "# Title\n\n✓ → ∑\n"),
        ];

        for (label, text) in samples {
            let native_ok = {
                let mut cx = context(
                    Box::new(weavon::ConfiguredNativeHost::new(
                        weavon::NetworkPolicy::Disabled,
                    )),
                    None,
                );
                let options = PipelineOptions::new(CompatMode::Native, "html");
                crate::mcp::pdf(text.as_bytes(), "", &options, &mut cx).is_ok()
            };
            if cfg!(target_os = "macos")
                && !std::env::var_os("WEAVON_NO_SYSTEM_FONTS")
                    .is_some_and(|v| !v.is_empty() && v != "0")
            {
                assert!(native_ok, "expected macOS system font coverage for {label}");
            }
            if !native_ok {
                continue;
            }
            let handle = preview(PreviewFormat::Pdf);
            handle.update("", text);
            let resp = request_raw(
                handle.local_addr(),
                "GET /document.pdf HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            );
            assert!(
                resp.starts_with("HTTP/1.1 200") && resp.contains("%PDF"),
                "{label} preview PDF failed: {}",
                &resp[..resp.len().min(300)]
            );
            handle.shutdown();
        }

        #[cfg(target_os = "macos")]
        {
            let base = std::env::temp_dir().join(format!(
                "weavon-preview-font-boundary-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(&base).unwrap();
            let doc = base.join("font_include.rst");
            std::fs::write(
                &doc,
                "Title\n=====\n\n.. include:: /System/Library/Fonts/Symbol.ttf\n",
            )
            .unwrap();
            let handle = start_preview(PreviewConfig {
                input: Some(doc),
                from: Some("rst".into()),
                format: PreviewFormat::Pdf,
                addr: "127.0.0.1:0".into(),
            })
            .unwrap();
            let pinned = PinnedRoot::new(&base).unwrap();
            let mut host = preview_pdf_host(Some(&pinned));
            assert!(host.read_file("/System/Library/Fonts/Symbol.ttf").is_err());
            assert!(host.read_file("/etc/passwd").is_err());
            assert!(host.read_font("/etc/passwd", 1024).is_err());
            handle.shutdown();
            let _ = std::fs::remove_dir_all(&base);
        }
    }
}
