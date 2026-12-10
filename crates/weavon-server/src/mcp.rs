//! The Model Context Protocol server (`weavon mcp`), protocol version
//! `2025-03-26`, over stdio and Streamable HTTP.
//!
//! Each tool call gets a new [`Context`] with a deadline. With a root, a
//! [`PolicyHost`] limits reads (and writes, with `allow_write`) to the root.
//! Without a root (sandbox mode), the host has no files and no network.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use weavon::ast::diff::{DiffOptions, diff_documents_with_check, render_criticmarkup_diff};
use weavon::ast::json::JsonValue;
use weavon::ast::walk::query_inlines;
use weavon::ast::{Block, Inline, Pandoc};
use weavon::citations_lock::{
    CitationLockOptions, DEFAULT_LOCKFILE, ResolveCitationsMode, resolve_document_citations,
};
use weavon::fmt::{FmtOptions, format_markdown};
use weavon::lint::{LintOptions, lint_document};
use weavon::pipeline::{PipelineOptions, convert_bytes, read_bytes};
use weavon::rag::{ChunkOptions, chunk_document, chunks_to_jsonl};
use weavon::{
    CapabilityPolicy, CompatMode, ConfiguredNativeHost, Context, HtmlMathMethod,
    LOCAL_SERVER_INPUT, Limits, NetworkPolicy, Output, PolicyHost, Reader, Result as WResult,
    WrapOption, WriterOptions, formats, render_json,
};
use weavon_archive::media::{base64_decode, base64_encode};

use crate::rpc::{self, Call, INVALID_PARAMS, METHOD_NOT_FOUND, quote as q};
mod transport;

pub use transport::{bind_mcp_http, run_mcp_stdio, serve_stream};

/// The MCP protocol version of the server.
pub const PROTOCOL_VERSION: &str = "2025-03-26";
const MAX_SESSIONS: usize = 256;
/// A session that gets no request for this time ends.
const SESSION_IDLE: Duration = Duration::from_secs(30 * 60);
const CITATION_HOSTS: &[&str] = &[
    "api.crossref.org",
    "export.arxiv.org",
    "api.ncbi.nlm.nih.gov",
    "openlibrary.org",
];

/// The settings of the MCP server.
#[derive(Debug, Clone)]
pub struct McpConfig {
    /// The folder that file paths of tool calls must be in. `None` is
    /// sandbox mode: tools take only inline input.
    pub root: Option<PathBuf>,
    /// Permits writes in the root (the citation lockfile).
    pub allow_write: bool,
    /// Permits fetches from the citation services.
    pub allow_network: bool,
    /// The bearer token that Streamable HTTP requests must send.
    pub token: Option<String>,
    /// The time limit of one tool call.
    pub timeout: Duration,
    /// The largest input file in bytes. [`Limits::local_server`] sets the
    /// other limits of a call from this value.
    pub max_input: u64,
}

const MIB: u64 = 1 << 20;
/// The frame bytes of one input byte in the worst case. `\u001f` is the
/// longest JSON escape.
const FRAME_BYTES_PER_INPUT_BYTE: u64 = 6;
/// The frame bytes for the other members of a tool call.
const FRAME_ROOM: u64 = MIB;

/// The largest value of `weavon mcp --max-input`, in mebibytes. With a
/// larger value, the frame limit does not fit in a `usize`.
#[allow(
    clippy::cast_possible_truncation,
    reason = "a usize has 64 bits or less, so it fits in a u64"
)]
pub const MAX_INPUT_MIB: u64 = (usize::MAX as u64 - FRAME_ROOM) / FRAME_BYTES_PER_INPUT_BYTE / MIB;

impl McpConfig {
    /// Returns the largest message, in bytes. It holds one inline document
    /// of [`McpConfig::max_input`] bytes in which each byte has the longest
    /// JSON escape, and 1 MiB for the other members.
    pub fn max_frame(&self) -> usize {
        let bytes = self
            .max_input
            .saturating_mul(FRAME_BYTES_PER_INPUT_BYTE)
            .saturating_add(FRAME_ROOM);
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }

    /// Returns the largest response, in bytes. It holds one output of the
    /// output limit of [`Limits::local_server`] in which each byte has the longest
    /// JSON escape, and 1 MiB for the other members.
    pub fn max_response(&self) -> usize {
        let bytes = Limits::local_server(self.max_input)
            .max_output_size
            .saturating_mul(FRAME_BYTES_PER_INPUT_BYTE)
            .saturating_add(FRAME_ROOM);
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }
}

/// Returns the refusal of a `what` that is larger than `limit` bytes, for a
/// server with the input limit `max_input`.
fn too_large(what: &str, limit: u64, max_input: u64) -> String {
    if max_input.is_multiple_of(MIB) {
        format!(
            "the {what} is larger than {limit} bytes, the limit that --max-input {} sets",
            max_input / MIB
        )
    } else {
        format!("the {what} is larger than {limit} bytes")
    }
}

/// The string arguments of the tools that hold a document as text, each
/// with the noun of its refusal. Each one gets the input limit before the
/// tool runs.
const DOCUMENT_ARGUMENTS: &[(&str, &str)] = &[
    ("input", "document"),
    ("old", "document"),
    ("new", "document"),
    ("bibliography", "bibliography"),
];

/// The other string arguments of the tools: paths, format names and modes.
#[cfg(test)]
const SHORT_ARGUMENTS: &[&str] = &["path", "from", "to", "math", "format", "mode"];

/// Returns `true` when `input` is Base64 because `from` names a binary
/// format.
fn binary_input(a: Args<'_>) -> bool {
    a.str("from")
        .and_then(|from| formats::reader_with_mode(from, CompatMode::Native))
        .is_some_and(|reader| matches!(reader, Reader::Binary(_)))
}

/// Refuses each document argument over the input limit. The size of a
/// Base64 `input` is the size of its decoded bytes.
fn check_documents(a: Args<'_>, cx: &Context) -> Result<(), String> {
    let max_input = cx.limits.max_input_size;
    for &(key, what) in DOCUMENT_ARGUMENTS {
        let Some(value) = a.str(key) else {
            continue;
        };
        let size = if key == "input" && binary_input(a) {
            let padding = value.bytes().rev().take_while(|&byte| byte == b'=').count();
            (value.len() / 4 * 3 + value.len() % 4 * 3 / 4).saturating_sub(padding)
        } else {
            value.len()
        };
        if u64::try_from(size).unwrap_or(u64::MAX) > max_input {
            return Err(too_large(what, max_input, max_input));
        }
    }
    Ok(())
}

impl Default for McpConfig {
    fn default() -> Self {
        McpConfig {
            root: None,
            allow_write: false,
            allow_network: false,
            token: None,
            timeout: Duration::from_secs(30),
            max_input: LOCAL_SERVER_INPUT,
        }
    }
}

/// The protocol state of an MCP server, shared by the transports.
#[derive(Debug)]
pub struct McpServer {
    config: McpConfig,
    root: Option<String>,
}

type Fail = (i64, String);

enum Out {
    Text(String),
    Blob(Vec<u8>, &'static str),
}

#[derive(Clone, Copy)]
struct Args<'t>(Option<JsonValue<'t>>);

impl<'t> Args<'t> {
    fn str(self, key: &str) -> Option<&'t str> {
        self.0?.lookup(key)?.as_str()
    }
    fn num(self, key: &str) -> Option<usize> {
        usize::try_from(self.0?.lookup(key)?.as_u64()?).ok()
    }
    fn flag(self, key: &str) -> bool {
        self.0
            .and_then(|args| args.lookup(key))
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
    }
    fn need(self, key: &str) -> Result<&'t str, String> {
        self.str(key)
            .ok_or_else(|| weavon_data::concat3("missing argument `", &*key, "`"))
    }
}

/// Parsed tool row from `cold_text::MCP_TOOLS`:
/// `name\tdescription\tprop:type,...\treq,...`.
fn mcp_tool_rows() -> impl Iterator<Item = (&'static str, &'static str, &'static str, &'static str)>
{
    crate::cold_text::get(crate::cold_text::MCP_TOOLS)
        .lines()
        .filter_map(|line| {
            let mut it = line.split('\t');
            let name = it.next()?;
            let desc = it.next()?;
            let props = it.next()?;
            let req = it.next()?;
            if name == "resolve_citations" {
                Some((
                    name,
                    "Check the citation keys of `input` or `path` (inside the root; default from markdown) against BibTeX `bibliography` text or path (mode verify), or resolve DOI, arXiv, PMID and ISBN keys into the lockfile (mode update).",
                    "input:string,path:string,from:string,bibliography:string,mode:string",
                    "",
                ))
            } else {
                Some((name, desc, props, req))
            }
        })
}

impl McpServer {
    /// Makes a server. The root becomes its canonical path.
    ///
    /// # Errors
    ///
    /// A root that does not exist.
    pub fn new(config: McpConfig) -> io::Result<Self> {
        let root = match &config.root {
            Some(root) => Some(std::fs::canonicalize(root)?.to_string_lossy().into_owned()),
            None => None,
        };
        Ok(McpServer { config, root })
    }

    /// Returns the settings.
    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    /// Handles one JSON-RPC message or batch and returns the response, or
    /// `None` when no message needs one. All messages of a batch share one
    /// time limit, [`McpConfig::timeout`].
    pub fn handle(&self, bytes: &[u8]) -> Option<String> {
        self.respond(bytes).0
    }

    /// Handles a message like [`McpServer::handle`]. The flag is `true`
    /// when an `initialize` request succeeded.
    fn respond(&self, bytes: &[u8]) -> (Option<String>, bool) {
        let deadline = Instant::now().checked_add(self.config.timeout);
        let mut initialized = false;
        let reply = rpc::dispatch(bytes, deadline, self.config.max_response(), &mut |call| {
            let result = match call.method {
                "initialize" => Ok(initialize(call)),
                "ping" => Ok("{}".to_owned()),
                "tools/list" => Ok(tools_list()),
                "tools/call" => self.tools_call(call, deadline),
                method => Err((
                    METHOD_NOT_FOUND,
                    weavon_data::concat2("unknown method ", method),
                )),
            };
            call.id?;
            initialized |= call.method == "initialize" && result.is_ok();
            let id = call.id_json();
            Some(match result {
                Ok(result) => rpc::response(&id, &result),
                Err((code, message)) => rpc::error(&id, code, &message),
            })
        });
        (reply, initialized)
    }

    fn context(&self, deadline: Option<Instant>) -> Context {
        let mut context = match &self.root {
            None => Context::pure(),
            Some(root) => {
                let mut policy = CapabilityPolicy::deny_all().allow_read_root(root.as_str());
                if self.config.allow_write {
                    policy = policy.allow_write_root(root.as_str());
                }
                let mut network = NetworkPolicy::Disabled;
                if self.config.allow_network {
                    network = NetworkPolicy::Enabled;
                    for host in CITATION_HOSTS {
                        policy = policy.allow_network_host(*host);
                    }
                }
                let host = PolicyHost::new(ConfiguredNativeHost::new(network), policy);
                Context::new(Box::new(host))
            }
        };
        context.set_compat_mode(CompatMode::Native);
        context.limits = Limits::local_server(self.config.max_input);
        context.set_deadline(deadline);
        context
    }

    fn tools_call(&self, call: Call<'_>, deadline: Option<Instant>) -> Result<String, Fail> {
        let name = call
            .param("name")
            .and_then(|name| name.as_str())
            .ok_or((INVALID_PARAMS, "missing tool name".to_owned()))?;
        let (_, _, props_spec, req_spec) = mcp_tool_rows()
            .find(|(tool_name, ..)| *tool_name == name)
            .ok_or_else(|| {
                (
                    INVALID_PARAMS,
                    weavon_data::concat2("unknown tool: ", &*name),
                )
            })?;
        let raw_args = call.param("arguments");
        validate_tool_args(props_spec, req_spec, raw_args)?;
        let a = Args(raw_args);
        let mut cx = self.context(deadline);
        let cx = &mut cx;
        let out = check_documents(a, cx).and_then(|()| match name {
            "convert" => self.convert(a, cx),
            "extract" => self.extract(a, cx),
            "chunk" => self.chunk(a, cx),
            "diff" => diff(a, cx),
            "lint" => self.lint(a, cx),
            "inspect" => self.inspect(a, cx),
            "fmt" => fmt(a, cx),
            "resolve_citations" => self.citations(a, cx),
            _ => Err(weavon_data::concat2("unknown tool: ", name)),
        });
        Ok(tool_result(out))
    }

    fn source(&self, a: Args<'_>, cx: &mut Context) -> Result<(Vec<u8>, Option<String>), String> {
        if let Some(path) = a.str("path") {
            return self
                .read_file(path, cx)
                .map(|(bytes, full)| (bytes, Some(full)));
        }
        let Some(input) = a.str("input") else {
            return Err("missing required argument: provide `input` or `path`".to_owned());
        };
        let bytes = if binary_input(a) {
            base64_decode(input).ok_or("`input` of a binary format must be Base64")?
        } else {
            input.as_bytes().to_vec()
        };
        Ok((bytes, None))
    }

    /// Reads a file in the root through the policy host.
    fn read_file(&self, path: &str, cx: &mut Context) -> Result<(Vec<u8>, String), String> {
        let root = self
            .root
            .as_deref()
            .ok_or("file paths are off in sandbox mode; give `input`")?;
        let full = Path::new(root).join(path).to_string_lossy().into_owned();
        let limit = cx.limits.max_input_size;
        let max_input = usize::try_from(limit).unwrap_or(usize::MAX);
        let bytes = cx
            .host()
            .read_file_limited(&full, max_input)
            .map_err(|error| match error.kind() {
                io::ErrorKind::FileTooLarge => {
                    format!("{path}: {}", too_large("document", limit, limit))
                }
                _ => format!("{path}: {error}"),
            })?;
        Ok((bytes, full))
    }

    fn options(&self, a: Args<'_>, to: &str) -> PipelineOptions {
        let mut options = PipelineOptions::new(CompatMode::Native, to);
        options.clean = a.flag("clean");
        options.base_dir.clone_from(&self.root);
        options.include_root.clone_from(&self.root);
        options
    }

    /// Reads the source of a call. Returns the document, the source text
    /// and the input format.
    fn read(
        &self,
        a: Args<'_>,
        cx: &mut Context,
    ) -> Result<(Pandoc, Option<String>, String), String> {
        let (bytes, name) = self.source(a, cx)?;
        let from = input_format(a, &bytes, name.as_deref())?;
        let name = name.as_deref().unwrap_or_default();
        let read =
            read_bytes(&bytes, name, Some(&from), false, a.flag("clean"), cx).map_err(text)?;
        Ok((read.document, read.text, from))
    }

    fn convert(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let to = a.str("to").unwrap_or("html");
        let is_standalone = a.flag("standalone");
        let mut options = self.options(a, to);
        if is_standalone {
            standalone(&mut options.writer_options, to, cx)?;
        }
        if let Some(math) = a.str("math") {
            options.writer_options.html_math_method = math_method(math)?;
        }
        let (bytes, name) = self.source(a, cx)?;
        options.from = Some(input_format(a, &bytes, name.as_deref())?);
        if to == "pdf" {
            return pdf(&bytes, name.as_deref().unwrap_or_default(), &options, cx)
                .map(|(pdf, _)| Out::Blob(pdf, "application/pdf"))
                .map_err(text);
        }
        let result = convert_bytes(&bytes, name.as_deref(), &options, cx).map_err(text)?;
        Ok(output_with_standalone(result.output, to, is_standalone))
    }

    fn extract(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        for candidate in [a.str("path"), a.str("input")].into_iter().flatten() {
            if is_http_url(candidate) {
                return Err(
                    "MCP `extract` does not fetch remote URLs; provide document text in `input` or a local file path in `path`"
                        .to_owned(),
                );
            }
        }
        let to = match a.str("format").unwrap_or("markdown") {
            "chunks" => return self.chunk(a, cx),
            "markdown" => "llm-markdown",
            "json" => "json",
            other => return Err(weavon_data::concat3("unknown extract format `", other, "`")),
        };
        let (bytes, name) = self.source(a, cx)?;
        let mut options = self.options(a, to);
        options.from = Some(input_format(a, &bytes, name.as_deref())?);
        let result = convert_bytes(&bytes, name.as_deref(), &options, cx).map_err(text)?;
        Ok(output(result.output, to))
    }

    fn chunk(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let (doc, ..) = self.read(a, cx)?;
        let mut options = ChunkOptions::default();
        options.max_tokens = a.num("max_tokens").unwrap_or(options.max_tokens).max(1);
        options.overlap_tokens = a.num("overlap").unwrap_or(options.overlap_tokens);
        let chunks = chunk_document(&doc, &options, cx).map_err(text)?;
        Ok(Out::Text(chunks_to_jsonl(&chunks)))
    }

    fn lint(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let (doc, source, _) = self.read(a, cx)?;
        let options = LintOptions {
            base_dir: self.root.clone(),
            check_local_files: self.root.is_some(),
            ..LintOptions::default()
        };
        let diagnostics = lint_document(&doc, source.as_deref(), &options, cx);
        Ok(Out::Text(render_json(&diagnostics, cx.source_map())))
    }

    fn inspect(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        let (doc, _, format) = self.read(a, cx)?;
        let mut keys = Vec::with_capacity(doc.meta.0.len());
        for key in doc.meta.0.keys() {
            keys.push(q(key));
        }
        let mut outline = Vec::new();
        for block in &doc.blocks {
            if let Block::Header(b) = block {
                outline.push(format!(
                    r#"{{"level":{},"id":{},"text":{}}}"#,
                    b.0,
                    q(&b.1.id),
                    q(&plain(&b.2))
                ));
            }
        }
        Ok(Out::Text(format!(
            r#"{{"format":{},"blocks":{},"metadata":[{}],"outline":[{}]}}"#,
            q(&format),
            doc.blocks.len(),
            keys.join(","),
            outline.join(",")
        )))
    }

    fn citations(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
        if a.str("input").is_some() && a.str("path").is_some() {
            return Err("provide either `input` or `path`, not both".to_owned());
        }
        if let Some(path) = a.str("path") {
            if is_http_url(path) {
                return Err(
                    "MCP `resolve_citations` does not fetch remote URLs; provide document text in `input` or a local file path in `path`"
                        .to_owned(),
                );
            }
            if path.is_empty() {
                return Err("argument `path` must not be empty".to_owned());
            }
        }
        let (bytes, name) = self.source(a, cx)?;
        let from = a.str("from").unwrap_or("markdown");
        let mut doc = read_bytes(
            &bytes,
            name.as_deref().unwrap_or_default(),
            Some(from),
            false,
            false,
            cx,
        )
        .map_err(text)?
        .document;
        let cited = cite_keys(&doc);
        let mut bib = a.str("bibliography").unwrap_or_default().to_owned();
        if bib.ends_with(".bib") && !bib.contains('\n') {
            let (bytes, _) = self.read_file(&bib, cx)?;
            bib = String::from_utf8_lossy(&bytes).into_owned();
        }
        let known: Vec<String> = crate::lsp::bib_entries(&bib)
            .into_iter()
            .map(|e| e.key)
            .collect();
        let persistent = |key: &&String| weavon::citations_lock::parse_persistent_id(key).is_some();
        let missing: Vec<&String> = cited
            .iter()
            .filter(|key| !known.contains(key) && !persistent(key))
            .collect();
        let list = |items: &mut dyn Iterator<Item = &String>| {
            items.map(|item| q(item)).collect::<Vec<_>>().join(",")
        };
        let mut stats = None;
        let mode = a.str("mode").unwrap_or("verify");
        if !matches!(mode, "verify" | "update") {
            return Err(format!(
                "invalid `mode` `{mode}`: expected `verify` or `update`"
            ));
        }
        if mode == "update" {
            let root = match (
                &self.root,
                self.config.allow_write,
                self.config.allow_network,
            ) {
                (Some(root), true, true) => root,
                _ => {
                    return Err(
                        "mode update needs --root, --allow-write and --allow-network".into(),
                    );
                }
            };
            let options = CitationLockOptions {
                mode: ResolveCitationsMode::Update,
                lockfile_path: Path::new(root)
                    .join(DEFAULT_LOCKFILE)
                    .to_string_lossy()
                    .into_owned(),
            };
            stats = Some(resolve_document_citations(&mut doc, &options, cx).map_err(text)?);
        }
        let counts = stats.map_or_else(String::new, |stats| {
            format!(
                r#","fetched":{},"locked":{},"injected":{}"#,
                stats.fetched, stats.locked, stats.injected
            )
        });
        Ok(Out::Text(format!(
            r#"{{"cited":[{}],"missing":[{}],"persistent":[{}]{counts}}}"#,
            list(&mut cited.iter()),
            list(&mut missing.iter().copied()),
            list(&mut cited.iter().filter(persistent))
        )))
    }
}

/// Returns the input format as the command line picks it: `from` first, then
/// the extension of `path`, then the content.
fn input_format(a: Args<'_>, bytes: &[u8], path: Option<&str>) -> Result<String, String> {
    if let Some(from) = a.str("from") {
        return Ok(from.to_owned());
    }
    formats::native_input_format(path.unwrap_or_default(), bytes)
        .map(str::to_owned)
        .map_err(text)
}

fn text(error: weavon::Error) -> String {
    error.to_string()
}

fn is_http_url(text: &str) -> bool {
    let trimmed = text.trim();
    (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && !trimmed.chars().any(char::is_whitespace)
}

fn is_html_format(name: &str) -> bool {
    matches!(
        name,
        "html"
            | "html4"
            | "html5"
            | "xhtml"
            | "revealjs"
            | "slidy"
            | "slideous"
            | "s5"
            | "dzslides"
    )
}

fn output(output: Output, to: &str) -> Out {
    output_with_standalone(output, to, false)
}

fn output_with_standalone(output: Output, to: &str, is_standalone: bool) -> Out {
    match output {
        Output::Text(text) => {
            let mut text = text.into_string();
            let name = formats::format_spec_with_mode(to, CompatMode::Native).name;
            if is_standalone && matches!(name.as_str(), "html" | "html4" | "html5" | "xhtml") {
                text = crate::convert::fill_empty_html_title(text);
            }
            if !text.is_empty() && !text.ends_with('\n') && is_html_format(&name) {
                text.push('\n');
            }
            Out::Text(text)
        }
        Output::Binary(bytes) => Out::Blob(
            bytes,
            match to {
                "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                "pptx" => {
                    "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                }
                "odt" => "application/vnd.oasis.opendocument.text",
                "epub" | "epub3" | "epub2" => "application/epub+zip",
                _ => "application/octet-stream",
            },
        ),
    }
}

fn math_method(name: &str) -> Result<HtmlMathMethod, String> {
    let url = |default: &str| HtmlMathMethod::default_url(name).unwrap_or(default).into();
    Ok(match name {
        "mathml" => HtmlMathMethod::MathMl,
        "plain" => HtmlMathMethod::PlainMath,
        "svg" => HtmlMathMethod::MathSvg,
        "mathjax" => HtmlMathMethod::MathJax(url("")),
        "katex" => HtmlMathMethod::KaTex(url("")),
        _ => return Err(weavon_data::concat3("unknown math method `", name, "`")),
    })
}

fn diff(a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
    let from = a.str("from").unwrap_or("markdown");
    let read = |key: &str, cx: &mut Context| -> Result<Pandoc, String> {
        let source = a.need(key)?;
        Ok(
            read_bytes(source.as_bytes(), "", Some(from), false, false, cx)
                .map_err(text)?
                .document,
        )
    };
    let (old, new) = (read("old", cx)?, read("new", cx)?);
    let result = diff_documents_with_check(&old, &new, &DiffOptions::default(), &mut || {
        cx.check_deadline().is_ok()
    })
    .map_err(|error| error.to_string())?;
    match a.str("to").unwrap_or("criticmarkup") {
        "criticmarkup" => Ok(Out::Text(render_criticmarkup_diff(&result.document))),
        to => write_doc(&result.document, to, cx)
            .map(|o| output(o, to))
            .map_err(text),
    }
}

fn fmt(a: Args<'_>, cx: &mut Context) -> Result<Out, String> {
    let width = a.num("width");
    let options = FmtOptions {
        columns: width.unwrap_or(80),
        wrap: if width.is_some() {
            WrapOption::WrapAuto
        } else {
            WrapOption::WrapPreserve
        },
        verify_ast: true,
    };
    let input = a.need("input")?;
    let result = format_markdown(input, &options, cx).map_err(text)?;
    Ok(Out::Text(result.formatted))
}

/// Converts a document to PDF with the embedded engine. The document gets
/// the steps of [`convert_bytes`] first, `x_include` too. Returns the PDF
/// and the files that `x_include` read.
pub(crate) fn pdf(
    bytes: &[u8],
    name: &str,
    options: &PipelineOptions,
    cx: &mut Context,
) -> WResult<(Vec<u8>, Vec<String>)> {
    let mut steps = options.clone();
    steps.to = "plain".to_owned();
    steps.writer_options = WriterOptions::default();
    let source = (!name.is_empty()).then_some(name);
    let result = convert_bytes(bytes, source, &steps, cx)?;
    let pdf = weavon_pdf::write_embedded_pdf_from_writer_options(
        &result.document,
        &options.writer_options,
        cx,
    )?;
    Ok((pdf, result.included_files))
}

/// Sets the default template of a format, for standalone output.
pub(crate) fn standalone(
    options: &mut WriterOptions,
    to: &str,
    cx: &mut Context,
) -> Result<(), String> {
    let name = formats::format_spec_with_mode(to, CompatMode::Native).name;
    let mut budget = crate::convert::file_budget();
    options.template =
        crate::convert::compile_native_default_template(&name, &mut budget, cx).map_err(text)?;
    if options.variables.get("pandoc-version").is_none() {
        options.variables.insert(
            "pandoc-version",
            weavon::templates::Val::text(weavon::PANDOC_VERSION),
        );
    }
    Ok(())
}

/// Writes a document with a writer in native mode.
fn write_doc(doc: &Pandoc, to: &str, cx: &mut Context) -> WResult<Output> {
    let spec = formats::format_spec_with_mode(to, CompatMode::Native);
    let writer = formats::writer_with_mode(&spec.name, CompatMode::Native)
        .ok_or_else(|| weavon::Error::UnknownWriter(to.into()))?;
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions_with_mode(CompatMode::Native)?;
    options.native_features = true;
    writer.write(doc, &options, cx)
}

/// Returns the plain text of inlines.
fn plain(inlines: &Vec<Inline>) -> String {
    let mut out = String::new();
    query_inlines(inlines, |inline| match inline {
        Inline::Str(text) => out.push_str(text),
        Inline::Code(b) => out.push_str(&b.1),
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => out.push(' '),
        _ => {}
    });
    out
}

/// Returns the distinct citation keys of a document in document order.
fn cite_keys(doc: &Pandoc) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    query_inlines(doc, |inline| {
        if let Inline::Cite(b) = inline {
            for citation in &b.0 {
                if !keys.iter().any(|key| *key == *citation.id) {
                    keys.push(citation.id.to_string());
                }
            }
        }
    });
    keys
}

fn tool_result(out: Result<Out, String>) -> String {
    let content = match &out {
        Ok(Out::Blob(bytes, mime)) => format!(
            r#"{{"type":"resource","resource":{{"uri":"weavon:output","mimeType":"{mime}","blob":"{}"}}}}"#,
            base64_encode(bytes)
        ),
        Ok(Out::Text(text)) | Err(text) => format!(r#"{{"type":"text","text":{}}}"#, q(text)),
    };
    format!(r#"{{"content":[{content}],"isError":{}}}"#, out.is_err())
}

fn validate_tool_args(
    props_spec: &str,
    req_spec: &str,
    raw_args: Option<JsonValue<'_>>,
) -> Result<(), Fail> {
    let required: Vec<&str> = req_spec.split(',').filter(|s| !s.is_empty()).collect();
    let Some(args) = raw_args else {
        if let Some(&key) = required.first() {
            return Err((
                INVALID_PARAMS,
                weavon_data::concat3("missing required argument `", key, "`"),
            ));
        }
        return Ok(());
    };
    if !args.is_object() {
        return Err((
            INVALID_PARAMS,
            "tool `arguments` must be a JSON object".to_owned(),
        ));
    }
    let properties: Vec<(&str, &str)> = props_spec
        .split(',')
        .filter_map(|p| p.split_once(':'))
        .collect();
    for (key, value) in args.entries() {
        let Some(&(_, expected)) = properties.iter().find(|&&(k, _)| k == key) else {
            let suggestion = weavon::did_you_mean(key, properties.iter().map(|&(k, _)| k))
                .map(|near| weavon_data::concat3("; did you mean `", near, "`?"))
                .unwrap_or_default();
            return Err((
                INVALID_PARAMS,
                weavon_data::concat4("unknown argument `", key, "`", &suggestion),
            ));
        };
        let valid = match expected {
            "string" => value.as_str().is_some(),
            "boolean" => value.as_bool().is_some(),
            "integer" => value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .is_some(),
            _ => true,
        };
        if !valid {
            let article = if expected == "integer" { "an" } else { "a" };
            return Err((
                INVALID_PARAMS,
                format!("argument `{key}` must be {article} {expected}"),
            ));
        }
    }
    for key in required {
        if args.lookup(key).is_none() {
            return Err((
                INVALID_PARAMS,
                weavon_data::concat3("missing required argument `", key, "`"),
            ));
        }
    }
    Ok(())
}

fn initialize(call: Call<'_>) -> String {
    let version = match call.param("protocolVersion").and_then(|v| v.as_str()) {
        Some(v @ ("2025-03-26" | "2024-11-05")) => v,
        _ => PROTOCOL_VERSION,
    };
    format!(
        r#"{{"protocolVersion":"{version}","capabilities":{{"tools":{{"listChanged":false}}}},"serverInfo":{{"name":"weavon","version":"{}"}},"instructions":{}}}"#,
        weavon::WEAVON_VERSION,
        q(crate::cold_text::get(crate::cold_text::MCP_INSTRUCTIONS)),
    )
}

fn tools_list() -> String {
    let mut tools = Vec::new();
    for (name, description, props_spec, req_spec) in mcp_tool_rows() {
        let mut props = Vec::new();
        for pair in props_spec.split(',') {
            if let Some((key, kind)) = pair.split_once(':') {
                props.push(format!(r#""{key}":{{"type":"{kind}"}}"#));
            }
        }
        let mut required = Vec::new();
        for key in req_spec.split(',').filter(|s| !s.is_empty()) {
            required.push(format!(r#""{key}""#));
        }
        tools.push(format!(
            r#"{{"name":"{name}","description":{},"inputSchema":{{"type":"object","properties":{{{}}},"required":[{}],"additionalProperties":false}}}}"#,
            q(description),
            props.join(","),
            required.join(",")
        ));
    }
    format!(r#"{{"tools":[{}]}}"#, tools.join(","))
}

#[cfg(test)]
mod tests {

    use super::*;

    fn call(server: &McpServer, tool: &str, args: &str) -> String {
        let message = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
        );
        server.handle(message.as_bytes()).unwrap()
    }

    #[test]
    fn each_document_argument_of_each_tool_gets_the_input_limit() {
        let documents: Vec<&str> = DOCUMENT_ARGUMENTS.iter().map(|&(key, _)| key).collect();
        let server = McpServer::new(McpConfig {
            max_input: MIB,
            ..McpConfig::default()
        })
        .unwrap();
        let big = "a".repeat(usize::try_from(MIB).unwrap() + 1);
        for (tool, _, props, _) in mcp_tool_rows() {
            let strings: Vec<&str> = props
                .split(',')
                .filter_map(|prop| prop.strip_suffix(":string"))
                .collect();
            for key in &strings {
                assert!(
                    documents.contains(key) != SHORT_ARGUMENTS.contains(key),
                    "{tool}: put `{key}` in DOCUMENT_ARGUMENTS or SHORT_ARGUMENTS"
                );
            }
            for key in strings.iter().filter(|key| documents.contains(key)) {
                let args: Vec<String> = strings
                    .iter()
                    .filter(|other| documents.contains(other))
                    .map(|other| {
                        let value = if other == key { big.as_str() } else { "a" };
                        format!("{}:{}", q(other), q(value))
                    })
                    .collect();
                let reply = call(&server, tool, &format!("{{{}}}", args.join(",")));
                assert!(
                    reply.contains(
                        "is larger than 1048576 bytes, the limit that --max-input 1 sets"
                    ),
                    "{tool} {key}: {reply:.300}"
                );
            }
        }
        let at_limit = base64_encode(&vec![0; usize::try_from(MIB).unwrap()]);
        let args = format!(r#"{{"input":{},"from":"docx"}}"#, q(&at_limit));
        let reply = call(&server, "convert", &args);
        assert!(!reply.contains("is larger than"), "{reply:.300}");
    }

    #[test]
    fn initializes_and_lists_eight_tools() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let init = server
            .handle(br#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#)
            .unwrap();
        assert!(init.contains(r#""protocolVersion":"2025-03-26""#), "{init}");
        assert!(
            server
                .handle(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .is_none()
        );
        let list = server
            .handle(br#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
            .unwrap();
        assert_eq!(list.matches(r#""inputSchema""#).count(), 8);
        assert!(
            server
                .handle(br#"{"jsonrpc":"2.0","id":3,"method":"nope"}"#)
                .unwrap()
                .contains("-32601")
        );
    }

    #[test]
    fn runs_tools_in_sandbox_mode() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let html = call(
            &server,
            "convert",
            r##"{"input":"# Hi\n\nText.","from":"markdown","to":"html"}"##,
        );
        assert!(html.contains(r#"<h1"#) || html.contains("<h1"), "{html}");
        assert!(html.contains(r#""isError":false"#));
        let docx = call(&server, "convert", r##"{"input":"Hi","to":"docx"}"##);
        assert!(docx.contains(r#""type":"resource""#), "{docx}");
        let jail = call(&server, "lint", r#"{"path":"x.md"}"#);
        assert!(
            jail.contains(r#""isError":true"#) && jail.contains("sandbox"),
            "{jail}"
        );
        let fmt = call(&server, "fmt", r##"{"input":"Title\n=====\n"}"##);
        assert!(fmt.contains("# Title"), "{fmt}");
        let cites = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a; @b].","bibliography":"@book{a, title={A}}"}"#,
        );
        assert!(cites.contains(r#"\"missing\":[\"b\"]"#), "{cites}");
    }

    #[test]
    fn standalone_html_names_the_generator_version() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let html = call(
            &server,
            "convert",
            r##"{"input":"# Hi","to":"html","standalone":true}"##,
        );
        let generator = format!(
            r#"<meta name=\"generator\" content=\"weavon {}\" />"#,
            weavon::WEAVON_VERSION
        );
        assert!(html.contains(&generator), "{html}");
        assert!(html.contains("<title>Hi</title>"), "{html}");
    }

    #[test]
    fn html_fragments_end_with_newline_and_extract_rejects_urls_without_network() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let html = call(
            &server,
            "convert",
            r##"{"input":"Hello *world*","to":"html"}"##,
        );
        assert!(html.contains(r#"<p>Hello <em>world</em></p>\n"#), "{html}");

        for args in [
            r#"{"input":"https://example.com"}"#,
            r#"{"path":"http://example.com/doc.html"}"#,
        ] {
            let reply = call(&server, "extract", args);
            assert!(
                reply.contains(r#""isError":true"#)
                    && !reply.contains("--allow-network")
                    && reply.contains("does not fetch remote URLs")
                    && reply.contains("`input`")
                    && reply.contains("`path`"),
                "{args}: {reply}"
            );
        }
    }

    #[test]
    fn a_batch_shares_one_deadline_and_has_a_length_limit() {
        let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let batch = |n: usize| format!("[{}]", vec![ping; n].join(","));
        let expired = McpServer::new(McpConfig {
            timeout: Duration::ZERO,
            ..McpConfig::default()
        })
        .unwrap();
        let reply = expired.handle(batch(2).as_bytes()).unwrap();
        assert_eq!(reply.matches("the deadline passed").count(), 2, "{reply}");
        let server = McpServer::new(McpConfig::default()).unwrap();
        let reply = server
            .handle(batch(rpc::MAX_BATCH_LEN + 1).as_bytes())
            .unwrap();
        assert!(
            reply.starts_with('{') && reply.contains("-32600"),
            "{reply}"
        );
        assert!(server.handle(b"[]").unwrap().contains("-32600"));
        let null_id = server
            .handle(br#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)
            .unwrap();
        assert_eq!(null_id, r#"{"jsonrpc":"2.0","id":null,"result":{}}"#);
    }

    #[test]
    fn pdf_output_expands_includes() {
        let dir = std::env::temp_dir().join(format!("weavon-mcp-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.md"), "# Main\n\n!include part.md\n").unwrap();
        std::fs::write(dir.join("part.md"), "Included text.\n").unwrap();
        let server = McpServer::new(McpConfig {
            root: Some(dir.clone()),
            ..McpConfig::default()
        })
        .unwrap();
        let mut cx = server.context(None);
        let (bytes, full) = server.read_file("main.md", &mut cx).unwrap();
        let mut options = server.options(Args(None), "pdf");
        options.from = Some("markdown+x_include".into());
        let (out, deps) = pdf(&bytes, &full, &options, &mut cx).unwrap();
        assert!(out.starts_with(b"%PDF"));
        assert!(deps.iter().any(|d| d.ends_with("part.md")), "{deps:?}");
        let reply = call(
            &server,
            "convert",
            r#"{"path":"main.md","from":"markdown+x_include","to":"pdf"}"#,
        );
        assert!(reply.contains(r#""mimeType":"application/pdf""#), "{reply}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn serves_a_line_stream() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let mut out = Vec::new();
        serve_stream(
            &server,
            &mut &b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n"[..],
            &mut out,
        )
        .unwrap();
        assert_eq!(out, b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n");
    }

    #[test]
    fn validates_argument_types_and_advertises_instructions() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let init = server
            .handle(br#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#)
            .unwrap();
        assert!(init.contains(r#""instructions":"#), "{init}");
        let bad_bool = call(
            &server,
            "convert",
            r##"{"input":"# Hi","to":"html","standalone":"true"}"##,
        );
        assert!(
            bad_bool.contains("-32602")
                && bad_bool.contains("standalone")
                && bad_bool.contains("boolean"),
            "{bad_bool}"
        );
        let bad_int = call(&server, "chunk", r##"{"input":"# Hi","max_tokens":"100"}"##);
        assert!(
            bad_int.contains("-32602")
                && bad_int.contains("max_tokens")
                && bad_int.contains("an integer"),
            "{bad_int}"
        );
        let bad_str = call(&server, "convert", r#"{"input":123}"#);
        assert!(
            bad_str.contains("-32602") && bad_str.contains("input") && bad_str.contains("string"),
            "{bad_str}"
        );
        let unknown_key = call(
            &server,
            "convert",
            r##"{"input":"# Hi","form":"markdown"}"##,
        );
        assert!(
            unknown_key.contains("-32602")
                && unknown_key.contains("unknown argument")
                && unknown_key.contains("`from`"),
            "{unknown_key}"
        );
        let missing_src = call(&server, "convert", r#"{"to":"html"}"#);
        assert!(
            missing_src.contains(r#""isError":true"#)
                && missing_src.contains("`input`")
                && missing_src.contains("`path`"),
            "{missing_src}"
        );
        let list = server
            .handle(br#"{"jsonrpc":"2.0","id":9,"method":"tools/list"}"#)
            .unwrap();
        assert!(list.contains(r#""additionalProperties":false"#), "{list}");
        let with_from = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a].","from":"markdown","bibliography":"@a{\n@b,x"}"#,
        );
        assert!(!with_from.contains("-32602"), "{with_from}");
        let bad_mode = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a].","mode":"updte"}"#,
        );
        assert!(
            bad_mode.contains(r#""isError":true"#) && bad_mode.contains("invalid `mode`"),
            "{bad_mode}"
        );
        // `citations()` error matches its schema (accepts either `input` or `path`).
        let mut cx = server.context(None);
        let err = server.citations(Args(None), &mut cx).err().unwrap();
        assert!(err.contains("`input`") && err.contains("`path`"), "{err}");
    }

    #[test]
    fn resolve_citations_accepts_validated_local_path_and_rejects_invalid_sources() {
        let dir = std::env::temp_dir().join(format!(
            "weavon-mcp-cite-path-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("paper.md"), "See [@known; @missing].\n").unwrap();
        std::fs::write(root.join("refs.bib"), "@book{known, title={Known}}\n").unwrap();
        std::fs::write(dir.join("outside.md"), "See [@secret].\n").unwrap();

        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            ..McpConfig::default()
        })
        .unwrap();

        // Schema advertises `path` alongside `input` and does not require `input` unconditionally.
        let list = server
            .handle(br#"{"jsonrpc":"2.0","id":10,"method":"tools/list"}"#)
            .unwrap();
        let rc_pos = list.find(r#""name":"resolve_citations""#).unwrap();
        let rc_schema = &list[rc_pos..];
        assert!(
            rc_schema.contains(r#""path":{"type":"string"}"#),
            "{rc_schema}"
        );
        assert!(rc_schema.contains(r#""required":[]"#), "{rc_schema}");

        // Valid local path inside root succeeds with local bibliography path.
        let ok = call(
            &server,
            "resolve_citations",
            r#"{"path":"paper.md","bibliography":"refs.bib"}"#,
        );
        assert!(ok.contains(r#""isError":false"#), "{ok}");
        assert!(ok.contains(r#"\"cited\":[\"known\",\"missing\"]"#), "{ok}");
        assert!(ok.contains(r#"\"missing\":[\"missing\"]"#), "{ok}");

        // Rejects neither `input` nor `path`.
        let neither = call(&server, "resolve_citations", r#"{}"#);
        assert!(
            neither.contains(r#""isError":true"#)
                && neither.contains("`input`")
                && neither.contains("`path`"),
            "{neither}"
        );

        // Rejects both `input` and `path` together.
        let both = call(
            &server,
            "resolve_citations",
            r#"{"input":"See [@a].","path":"paper.md"}"#,
        );
        assert!(
            both.contains(r#""isError":true"#) && both.contains("not both"),
            "{both}"
        );

        // Rejects URLs and traversal paths outside root.
        let url_err = call(
            &server,
            "resolve_citations",
            r#"{"path":"https://example.com/paper.md"}"#,
        );
        assert!(
            url_err.contains(r#""isError":true"#) && url_err.contains("does not fetch remote URLs"),
            "{url_err}"
        );
        let traversal = call(&server, "resolve_citations", r#"{"path":"../outside.md"}"#);
        assert!(traversal.contains(r#""isError":true"#), "{traversal}");

        // Sandbox mode rejects `path` cleanly.
        let sandbox = McpServer::new(McpConfig::default()).unwrap();
        let sandbox_err = call(&sandbox, "resolve_citations", r#"{"path":"paper.md"}"#);
        assert!(
            sandbox_err.contains(r#""isError":true"#) && sandbox_err.contains("sandbox"),
            "{sandbox_err}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
