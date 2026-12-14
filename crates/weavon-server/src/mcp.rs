//! The Model Context Protocol server (`weavon mcp`), protocol version
//! `2025-03-26`, over stdio and Streamable HTTP.
//!
//! Each tool call gets a new [`Context`] with a deadline. With a root, a
//! [`PolicyHost`] limits reads (and writes, with `allow_write`) to the root.
//! Without a root (sandbox mode), the host has no files and no network.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use weavon::ast::json::{JsonTape, JsonValue};
use weavon::memory::MemoryLimit;
use weavon::{
    CapabilityPolicy, CompatMode, ConfiguredNativeHost, Context, ConversionLimits,
    LOCAL_SERVER_INPUT, NetworkPolicy, PolicyHost, Reader, formats,
};
use weavon_archive::media::base64_encode;

use crate::rpc::{self, Call, INVALID_PARAMS, METHOD_NOT_FOUND, quote as q};
use crate::worker::Isolation;
mod child;
mod handlers;
mod transport;

pub(crate) use child::ChildJob;
pub use child::MAX_CHILDREN;
pub(crate) use handlers::{pdf, standalone};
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
    /// The largest input file in bytes. [`ConversionLimits::local_server`] sets the
    /// other limits of a call from this value.
    pub max_input: u64,
    /// The memory limit of one tool call in a child process. `None` is
    /// [`MemoryLimit::FACTOR`] times [`McpConfig::max_input`].
    pub max_memory: Option<MemoryLimit>,
    /// Where a tool call runs.
    pub isolation: Isolation,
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
    /// Returns the memory limit of one tool call in a child process.
    pub fn memory_limit(&self) -> MemoryLimit {
        self.max_memory
            .unwrap_or_else(|| MemoryLimit::for_input(self.max_input))
    }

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
    /// output limit of [`ConversionLimits::local_server`] in which each byte has the longest
    /// JSON escape, and 1 MiB for the other members.
    pub fn max_response(&self) -> usize {
        let bytes = ConversionLimits::local_server(self.max_input)
            .limits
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
            max_memory: None,
            isolation: Isolation::InProcess,
        }
    }
}

/// The protocol state of an MCP server, shared by the transports.
#[derive(Debug)]
pub struct McpServer {
    config: McpConfig,
    root: Option<String>,
    children: AtomicUsize,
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
        Ok(McpServer {
            config,
            root,
            children: AtomicUsize::new(0),
        })
    }

    /// Returns the settings.
    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    /// Handles one JSON-RPC message or batch and returns the response, or
    /// `None` when no message needs one. All messages of a batch share one
    /// time limit, [`McpConfig::timeout`].
    pub fn handle(&self, bytes: &[u8]) -> Option<String> {
        self.respond(rpc::parse(bytes), bytes.len()).0
    }

    fn respond(
        &self,
        parsed: Result<JsonTape<'_>, String>,
        message_len: usize,
    ) -> (Option<String>, bool) {
        let deadline = Instant::now().checked_add(self.config.timeout);
        let mut initialized = false;
        let max_response = self.config.max_response();
        let reply = rpc::dispatch_parsed(parsed, deadline, max_response, &mut |call| {
            let result = match call.method {
                "initialize" => Ok(initialize(call)),
                "ping" => Ok("{}".to_owned()),
                "tools/list" => Ok(tools_list()),
                "tools/call" => self.tools_call(call, deadline, message_len),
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
        context.set_conversion_limits(ConversionLimits::local_server(self.config.max_input));
        context.set_deadline(deadline);
        context
    }

    fn tools_call(
        &self,
        call: Call<'_>,
        deadline: Option<Instant>,
        message_len: usize,
    ) -> Result<String, Fail> {
        match &self.config.isolation {
            Isolation::InProcess => self.call_tool(call.params, deadline),
            Isolation::Children(program) => {
                self.call_in_child(program, call.params, deadline, message_len)
            }
        }
    }

    fn call_tool(
        &self,
        params: Option<JsonValue<'_>>,
        deadline: Option<Instant>,
    ) -> Result<String, Fail> {
        let param = |key: &str| params.and_then(|params| params.lookup(key));
        let name = param("name")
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
        let raw_args = param("arguments");
        validate_tool_args(props_spec, req_spec, raw_args)?;
        let a = Args(raw_args);
        let mut cx = self.context(deadline);
        let cx = &mut cx;
        let out = check_documents(a, cx).and_then(|()| match name {
            "convert" => self.convert(a, cx),
            "extract" => self.extract(a, cx),
            "chunk" => self.chunk(a, cx),
            "diff" => handlers::diff(a, cx),
            "lint" => self.lint(a, cx),
            "inspect" => self.inspect(a, cx),
            "fmt" => handlers::fmt(a, cx),
            "resolve_citations" => self.citations(a, cx),
            _ => Err(weavon_data::concat2("unknown tool: ", name)),
        });
        Ok(tool_result(out))
    }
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

/// Sends one `tools/call` request and returns the response.
#[cfg(test)]
fn call(server: &McpServer, tool: &str, args: &str) -> String {
    let message = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
    );
    server.handle(message.as_bytes()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
