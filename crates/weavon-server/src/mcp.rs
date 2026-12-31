//! The Model Context Protocol server (`weavon mcp`), protocol versions
//! `2025-06-18`, `2025-03-26` and `2024-11-05`, over stdio and Streamable
//! HTTP.
//!
//! Each tool call gets a new [`Context`] with a deadline. With a root, a
//! [`PolicyHost`] limits reads (and writes, with `allow_write`) to the root,
//! which is a [`PinnedRoot`] from the start of the server.
//! Without a root (sandbox mode), the host has no files and no network.

use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use weavon::ast::json::{JsonTape, JsonValue};
use weavon::memory::MemoryLimit;
use weavon::parts::is_ods_format;
use weavon::{
    CapabilityPolicy, CompatMode, ConfiguredNativeHost, Context, ConversionLimits,
    LOCAL_SERVER_INPUT, NetworkPolicy, PinnedRoot, PolicyHost, PureHost, Reader, formats,
};

use crate::rpc::{
    self, INTERNAL_ERROR, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, quote as q,
};
use crate::worker::Isolation;
use tools::{Tool, ToolError};
mod child;
mod document;
mod edit;
mod find;
mod handlers;
mod lock;
mod resources;
mod tools;
mod transport;

pub(crate) use child::ChildJob;
pub use child::MAX_CHILDREN;
pub(crate) use handlers::{pdf, standalone};
pub use transport::{bind_mcp_http, run_mcp_stdio, serve_stream};

/// The newest MCP protocol version of the server.
pub const PROTOCOL_VERSION: &str = ProtocolVersion::LATEST.as_str();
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
    /// Permits the `edit` tool to write files in the root, and
    /// `resolve_citations` to write the citation lockfile.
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
/// The response bytes of one output byte in the worst case. From
/// `2025-06-18`, a result holds its output in `structuredContent` and again
/// in the JSON text of `content`. The longest escape of one byte is
/// `\u001f` in the first copy and `\\u001f` in the second copy.
const RESPONSE_BYTES_PER_OUTPUT_BYTE: u64 = 13;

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

    /// Returns the largest response, in bytes. It holds a result of
    /// protocol version `2025-06-18` with one output of the output limit of
    /// [`ConversionLimits::local_server`] in which each byte has the longest
    /// JSON escape, and 1 MiB for the other members.
    pub fn max_response(&self) -> usize {
        let bytes = ConversionLimits::local_server(self.max_input)
            .limits
            .max_output_size
            .saturating_mul(RESPONSE_BYTES_PER_OUTPUT_BYTE)
            .saturating_add(FRAME_ROOM);
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }
}

/// Returns the refusal of a `what` that is larger than `limit` bytes, for a
/// server with the input limit `max_input`.
fn too_large(what: &str, limit: u64, max_input: u64) -> String {
    if max_input.is_multiple_of(MIB) {
        say!(
            "the {} is larger than {} bytes, the limit that --max-input {} sets",
            what,
            &limit.to_string(),
            &(max_input / MIB).to_string()
        )
    } else {
        weavon_ast::join_text!("the ", what, " is larger than ", limit, " bytes")
    }
}

/// Returns `true` when `input` is Base64 because `from` names a binary
/// format.
fn binary_input(a: Args<'_>) -> bool {
    a.str("from").is_some_and(is_binary_format)
}

fn is_binary_format(format: &str) -> bool {
    let name = formats::format_spec_with_mode(format, CompatMode::Native).name;
    is_ods_format(&name)
        || matches!(
            formats::reader_with_mode(&name, CompatMode::Native),
            Some(Reader::Binary(_))
        )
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
    pinned_root: Option<PinnedRoot>,
    children: AtomicUsize,
    scan: InjectionScan,
    companion: Option<std::sync::Arc<dyn weavon_companion_ipc::CompanionHost>>,
}

/// Adds source text and injection diagnostics for one input.
pub type InjectionScan = fn(
    Vec<u8>,
    Option<&str>,
    Option<weavon::FormatId>,
    &mut weavon::SourceMap,
    &mut Vec<weavon::Diagnostic>,
);

pub(crate) use document::scan_injection;

type Fail = (i64, String);

struct Response {
    json: Option<String>,
    negotiated: Option<ProtocolVersion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ProtocolVersion {
    V2024_11_05,
    V2025_03_26,
    V2025_06_18,
}

impl ProtocolVersion {
    const LATEST: Self = Self::V2025_06_18;
    /// The version of a request when no `initialize` request and no
    /// `MCP-Protocol-Version` header names one, as the specification asks.
    const ASSUMED: Self = Self::V2025_03_26;

    const fn as_str(self) -> &'static str {
        match self {
            Self::V2024_11_05 => "2024-11-05",
            Self::V2025_03_26 => "2025-03-26",
            Self::V2025_06_18 => "2025-06-18",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::V2024_11_05, Self::V2025_03_26, Self::V2025_06_18]
            .into_iter()
            .find(|version| version.as_str() == text)
    }

    fn negotiate(requested: Option<&str>) -> Self {
        requested.and_then(Self::parse).unwrap_or(Self::LATEST)
    }

    fn refusal(self, root: JsonValue<'_>) -> Option<&'static str> {
        if !root.is_array() {
            return None;
        }
        if self >= Self::V2025_06_18 {
            return Some(cold!("protocol version 2025-06-18 has no batches"));
        }
        root.items()
            .any(|message| message.lookup("method").and_then(|m| m.as_str()) == Some("initialize"))
            .then_some(cold!("an initialize request cannot be in a batch"))
    }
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
    fn need(self, key: &str) -> Result<&'t str, ToolError> {
        self.str(key)
            .ok_or_else(|| ToolError::option(weavon_data::concat3("missing argument `", key, "`")))
    }
}

impl McpServer {
    /// Makes a server. The root becomes its canonical path.
    ///
    /// # Errors
    ///
    /// The configured root path does not resolve, does not name a folder, or
    /// does not open.
    pub fn new(config: McpConfig) -> io::Result<Self> {
        Self::with_scan(config, scan_injection)
    }

    /// Makes a server that calls `scan` to check for prompt injection.
    ///
    /// # Errors
    ///
    /// The configured root path does not resolve, does not name a folder, or
    /// does not open.
    pub fn with_scan(config: McpConfig, scan: InjectionScan) -> io::Result<Self> {
        let Some(root) = &config.root else {
            return Ok(Self::with_root(config, None, scan));
        };
        let root = PinnedRoot::new(root)?;
        Ok(Self::with_root(config, Some(root), scan))
    }

    fn with_root(config: McpConfig, pinned_root: Option<PinnedRoot>, scan: InjectionScan) -> Self {
        let root = pinned_root.as_ref();
        let root = root.map(|root| root.path().to_string_lossy().into_owned());
        McpServer {
            config,
            root,
            pinned_root,
            children: AtomicUsize::new(0),
            scan,
            companion: None,
        }
    }

    /// Install the application's companion service. The server never discovers
    /// or starts programs on behalf of a remote client.
    #[must_use]
    pub fn with_companion_host(
        mut self,
        host: std::sync::Arc<dyn weavon_companion_ipc::CompanionHost>,
    ) -> Self {
        self.companion = Some(host);
        self
    }

    /// The service available to local tool handlers, if explicitly configured.
    pub fn companion_host(&self) -> Option<&dyn weavon_companion_ipc::CompanionHost> {
        self.companion.as_deref()
    }

    /// Returns the settings.
    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    /// Handles one JSON-RPC message or batch and returns the response, or
    /// `None` when no message needs one. All messages of a batch share one
    /// time limit, [`McpConfig::timeout`]. This call keeps no session, so a
    /// tool call gets the results of protocol version `2025-03-26`.
    pub fn handle(&self, bytes: &[u8]) -> Option<String> {
        match self.respond(
            rpc::parse(bytes),
            bytes.len(),
            Some(ProtocolVersion::ASSUMED),
        ) {
            Ok(response) => response.json,
            Err(refusal) => Some(refusal),
        }
    }

    /// Handles one message of a session. `session` is the negotiated
    /// protocol version, or `None` before an `initialize` request.
    fn respond(
        &self,
        parsed: Result<JsonTape<'_>, String>,
        message_len: usize,
        session: Option<ProtocolVersion>,
    ) -> Result<Response, String> {
        let version = session.unwrap_or(ProtocolVersion::ASSUMED);
        if let Ok(tape) = &parsed {
            let root = tape.root();
            let refusal = if repeats_a_key(root) {
                Some("a JSON object repeats a key")
            } else {
                version.refusal(root)
            };
            if let Some(message) = refusal {
                return Err(rpc::error("null", INVALID_REQUEST, message));
            }
        }
        let deadline = Instant::now().checked_add(self.config.timeout);
        let mut negotiated = None;
        let max_response = self.config.max_response();
        let json = rpc::dispatch_parsed(parsed, deadline, max_response, &mut |call| {
            if call.id.is_some_and(|id| !request_id(id)) {
                let message = "an MCP request id is a string or an integer";
                return Some(rpc::error("null", INVALID_REQUEST, message));
            }
            let result = match call.method {
                "initialize" => {
                    let requested = call.param("protocolVersion").and_then(|v| v.as_str());
                    let offered = ProtocolVersion::negotiate(requested);
                    if call.id.is_some() {
                        negotiated = Some(offered);
                    }
                    Ok(self.initialize(offered))
                }
                "ping" => Ok("{}".to_owned()),
                "tools/list" => Ok(tools::list(version)),
                "tools/call" | "resources/list" | "resources/templates/list" | "resources/read" => {
                    match session {
                        None => Err((
                            INVALID_REQUEST,
                            weavon_data::concat2("send initialize before ", call.method),
                        )),
                        Some(version) if call.method == "tools/call" => {
                            self.tools_call(call.params, deadline, message_len, version)
                        }
                        Some(_) => self.resources(call, deadline),
                    }
                }
                method => Err((
                    METHOD_NOT_FOUND,
                    weavon_data::concat2("unknown method ", method),
                )),
            };
            call.id?;
            let id = call.id_json();
            Some(match result {
                Ok(result) => rpc::response(&id, &result),
                Err((code, message)) => rpc::error(&id, code, &message),
            })
        });
        Ok(Response { json, negotiated })
    }

    fn initialize(&self, version: ProtocolVersion) -> String {
        let resources = match self.root {
            Some(_) => cold!(r#","resources":{"subscribe":false,"listChanged":false}"#),
            None => "",
        };
        say!(
            r#"{"protocolVersion":"{}","capabilities":{"tools":{"listChanged":false}{}},"serverInfo":{"name":"weavon","version":"{}"},"instructions":{}}"#,
            version.as_str(),
            resources,
            weavon::WEAVON_VERSION,
            &q(crate::cold_text::get(crate::cold_text::MCP_INSTRUCTIONS)),
        )
    }

    fn context(&self, deadline: Option<Instant>, tool: &Tool) -> Context {
        let mut context = match &self.pinned_root {
            None => Context::new(PureHost::sandboxed().boxed()),
            Some(root) => {
                let mut policy = CapabilityPolicy::deny_all();
                let mut network = NetworkPolicy::Disabled;
                if self.config.allow_network && tool.open_world() {
                    network = NetworkPolicy::Enabled;
                    for host in CITATION_HOSTS {
                        policy = policy.allow_network_host(*host);
                    }
                }
                let mut host = PolicyHost::new(ConfiguredNativeHost::new(network), policy)
                    .allow_pinned_read_root(root);
                if self.config.allow_write && tool.writes() {
                    host = host.allow_pinned_write_root(root);
                }
                Context::new(Box::new(host))
            }
        };
        context.set_compat_mode(CompatMode::Native);
        let epoch = std::env::var("SOURCE_DATE_EPOCH").ok();
        context.set_source_date_epoch(epoch.and_then(|value| value.trim().parse().ok()));
        context.set_conversion_limits(ConversionLimits::local_server(self.config.max_input));
        context.set_deadline(deadline);
        context
    }

    fn tools_call(
        &self,
        params: Option<JsonValue<'_>>,
        deadline: Option<Instant>,
        message_len: usize,
        version: ProtocolVersion,
    ) -> Result<String, Fail> {
        if is_local_only_tool(params) {
            return Ok(tools::failure(local_only_error(), version));
        }
        match &self.config.isolation {
            Isolation::InProcess => self.call_tool(params, deadline, version),
            Isolation::Children(program) => {
                self.call_in_child(program, params, deadline, message_len, version)
            }
        }
    }

    fn call_tool(
        &self,
        params: Option<JsonValue<'_>>,
        deadline: Option<Instant>,
        version: ProtocolVersion,
    ) -> Result<String, Fail> {
        let param = |key: &str| params.and_then(|params| params.lookup(key));
        let name = param("name")
            .and_then(|name| name.as_str())
            .ok_or((INVALID_PARAMS, "missing tool name".to_owned()))?;
        if name == "report" {
            return Ok(tools::failure(local_only_error(), version));
        }
        let tool = tools::find(name)
            .ok_or_else(|| (INVALID_PARAMS, weavon_data::concat2("unknown tool: ", name)))?;
        let raw_args = param("arguments");
        tool.validate(raw_args)?;
        let mut cx = self.context(deadline, tool);
        let result = tool.call(self, Args(raw_args), &mut cx, version);
        if result.len() > self.config.max_response() {
            return Err((INTERNAL_ERROR, "the response is too large".to_owned()));
        }
        Ok(result)
    }
}

fn is_local_only_tool(params: Option<JsonValue<'_>>) -> bool {
    params
        .and_then(|params| params.lookup("name"))
        .and_then(|name| name.as_str())
        == Some("report")
}

fn local_only_error() -> ToolError {
    ToolError::new(
        "E_LOCAL_ONLY",
        cold!("report is local CLI only and cannot run over MCP."),
    )
}

/// MCP permits a string or an integer as a request id.
fn request_id(id: JsonValue<'_>) -> bool {
    id.is_string()
        || id
            .as_number_str()
            .is_some_and(|number| number.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
}

fn repeats_a_key(value: JsonValue<'_>) -> bool {
    let mut keys = std::collections::HashSet::new();
    value.items().any(repeats_a_key)
        || value
            .entries()
            .any(|(key, item)| !keys.insert(key) || repeats_a_key(item))
}

#[cfg(test)]
fn call(server: &McpServer, tool: &str, args: &str) -> String {
    let message = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{tool}","arguments":{args}}}}}"#
    );
    server.handle(message.as_bytes()).unwrap()
}

#[cfg(test)]
fn session(
    server: &McpServer,
    version: &str,
    requests: &[serde_json::Value],
) -> Vec<serde_json::Value> {
    let init = serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": version}});
    let input: String = std::iter::once(&init)
        .chain(requests)
        .map(|message| weavon_ast::join_text!(message, "\n"))
        .collect();
    let mut out = Vec::new();
    serve_stream(server, &mut input.as_bytes(), &mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    let mut replies: Vec<serde_json::Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    replies.remove(0);
    replies
}

#[cfg(test)]
fn tool_call(tool: &str, arguments: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}})
}

#[cfg(test)]
fn temp_root(name: &str) -> std::path::PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "weavon-mcp-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[cfg(test)]
fn structured(
    server: &McpServer,
    tool: &str,
    arguments: serde_json::Value,
) -> (bool, serde_json::Value) {
    let mut reply = session(server, PROTOCOL_VERSION, &[tool_call(tool, arguments)]).remove(0);
    let result = reply["result"].take();
    (
        result["isError"] == true,
        result["structuredContent"].clone(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn initialize_offers_the_requested_version_or_the_latest() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let offered = |params: &str| {
            let message =
                format!(r#"{{"jsonrpc":"2.0","id":0,"method":"initialize","params":{params}}}"#);
            let reply: Value =
                serde_json::from_str(&server.handle(message.as_bytes()).unwrap()).unwrap();
            reply["result"]["protocolVersion"].clone()
        };
        for version in ["2025-06-18", "2025-03-26", "2024-11-05"] {
            let params = format!(r#"{{"protocolVersion":"{version}"}}"#);
            assert_eq!(offered(&params), version);
        }
        for params in [
            r#"{"protocolVersion":"2099-01-01"}"#,
            r#"{"protocolVersion":20250618}"#,
            "{}",
        ] {
            assert_eq!(offered(params), "2025-06-18", "{params}");
        }
        assert_eq!(PROTOCOL_VERSION, "2025-06-18");
    }

    #[test]
    fn deterministic_mcp_conversion_inherits_the_process_epoch() {
        const CHILD: &str = "WEAVON_MCP_EPOCH_TEST";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("deterministic_mcp_conversion_inherits_the_process_epoch")
                .env(CHILD, "1")
                .env("SOURCE_DATE_EPOCH", " 1700000000 ")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let server = McpServer::new(McpConfig::default()).unwrap();
        let mut context = server.context(None, tools::find("convert").unwrap());
        assert_eq!(context.source_date_epoch(), Some(1_700_000_000));
        assert_eq!(
            context.host().environment_variable("SOURCE_DATE_EPOCH"),
            None
        );
    }

    #[test]
    fn a_server_with_no_root_gives_each_tool_a_sandbox() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        assert!(server.root.is_none());
        for name in ["convert", "edit", "extract", "lint"] {
            let tool = tools::find(name).unwrap();
            assert!(server.context(None, tool).is_sandboxed(), "{name}");
        }
    }

    #[test]
    fn a_session_gets_the_results_of_its_version() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let fmt = tool_call("fmt", json!({"input": "Title\n=====\n"}));
        let result = |version: &str| {
            let mut reply = session(&server, version, std::slice::from_ref(&fmt)).remove(0);
            reply["result"].take()
        };
        let latest = result("2025-06-18");
        let root = json!({"schema": "weavon.mcp.fmt", "schema_version": "1.0", "untrusted": true, "text": "# Title\n"});
        assert_eq!(latest["structuredContent"], root);
        assert_eq!(latest["content"][0]["type"], "text");
        let text = latest["content"][0]["text"].as_str().unwrap();
        assert_eq!(serde_json::from_str::<Value>(text).unwrap(), root);
        assert_eq!(latest["isError"], false);
        for version in ["2025-03-26", "2024-11-05"] {
            assert_eq!(
                result(version),
                json!({"content": [{"type": "text", "text": "# Title\n"}], "isError": false, "_meta": {"untrusted": true}}),
                "{version}"
            );
        }
        let alone = server.handle(fmt.to_string().as_bytes()).unwrap();
        assert!(!alone.contains("structuredContent"), "{alone}");
    }

    #[test]
    fn only_versions_before_2025_06_18_take_batches_and_no_batch_holds_initialize() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        let refusal = |message: &str| json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": message}});
        let pong = json!({"jsonrpc": "2.0", "id": 1, "result": {}});
        let batch = json!([ping, ping]);
        assert_eq!(
            session(&server, "2025-06-18", &[batch.clone(), ping.clone()]),
            [
                refusal("protocol version 2025-06-18 has no batches"),
                pong.clone()
            ]
        );
        for version in ["2025-03-26", "2024-11-05"] {
            let with_init = json!([init, ping]);
            assert_eq!(
                session(&server, version, &[batch.clone(), with_init]),
                [
                    json!([pong, pong]),
                    refusal("an initialize request cannot be in a batch")
                ],
                "{version}"
            );
        }
        let alone: Value = serde_json::from_str(
            &server
                .handle(json!([init, ping]).to_string().as_bytes())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(alone, refusal("an initialize request cannot be in a batch"));
    }

    #[test]
    fn initializes_and_lists_six_tools() {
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
        assert_eq!(list.matches(r#""inputSchema""#).count(), 6);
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
    }

    fn invalid_request(message: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": message}})
    }

    fn reply(server: &McpServer, message: &[u8]) -> Value {
        serde_json::from_str(&server.handle(message).unwrap()).unwrap()
    }

    #[test]
    fn a_request_id_is_a_string_or_an_integer() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let ping = |id: &str| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"ping"}}"#);
        for id in [r#""a""#, "7", "-3", "123456789012345678901234567890"] {
            let pong = format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{}}}}"#);
            assert_eq!(server.handle(ping(id).as_bytes()).unwrap(), pong);
        }
        for id in ["null", "1.5", "1e2"] {
            assert_eq!(
                reply(&server, ping(id).as_bytes()),
                invalid_request("an MCP request id is a string or an integer"),
                "{id}"
            );
        }
        assert!(
            server
                .handle(br#"{"jsonrpc":"2.0","method":"ping"}"#)
                .is_none()
        );
    }

    #[test]
    fn a_stream_refuses_tools_call_before_initialize() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        let fmt = tool_call("fmt", json!({"input": "# A"}));
        let ping = json!({"jsonrpc": "2.0", "id": 2, "method": "ping"});
        let init = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}});
        let input: String = [&fmt, &ping, &init, &fmt]
            .iter()
            .map(|message| weavon_ast::join_text!(message, "\n"))
            .collect();
        let mut out = Vec::new();
        serve_stream(&server, &mut input.as_bytes(), &mut out).unwrap();
        let replies: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            replies[0],
            json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32600, "message": "send initialize before tools/call"}})
        );
        assert_eq!(replies[1]["result"], json!({}));
        assert_eq!(replies[3]["result"]["content"][0]["text"], "# A\n");
    }

    #[test]
    fn a_message_that_repeats_a_key_is_refused() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        for message in [
            r##"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fmt","arguments":{"input":"# A","input":"# B"}}}"##,
            r#"{"jsonrpc":"2.0","id":1,"id":2,"method":"ping"}"#,
            r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","id":2,"method":"ping","params":{"a":[{"b":1,"b":2}]}}]"#,
        ] {
            assert_eq!(
                reply(&server, message.as_bytes()),
                invalid_request("a JSON object repeats a key"),
                "{message}"
            );
        }
        let once = r##"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fmt","arguments":{"input":"# A"}}}"##;
        assert_eq!(reply(&server, once.as_bytes())["result"]["isError"], false);
    }

    #[test]
    fn a_bad_string_gets_a_parse_error_without_haskell_text() {
        let server = McpServer::new(McpConfig::default()).unwrap();
        for message in [
            &br#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{"x":"\ud83d"}}"#[..],
            br#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{"x":"\q"}}"#,
        ] {
            assert_eq!(
                reply(&server, message),
                json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "a JSON string has a bad escape"}})
            );
        }
        let bytes = reply(
            &server,
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"\xff\"}",
        );
        assert_eq!(bytes["error"]["code"], -32700);
        let message = bytes["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("utf-8") && !message.contains("Data.Text"),
            "{message}"
        );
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
    }

    #[test]
    fn report_tool_is_refused_with_e_local_only_before_file_open_or_child_spawn() {
        let dir = temp_root("report-local-only");
        let missing_program = dir.join("never-spawned-weavon");
        let missing_input = dir.join("never-opened.docx");
        let out_zip = dir.join("never-written.zip");
        for isolation in [Isolation::InProcess, Isolation::Children(missing_program)] {
            let server = McpServer::new(McpConfig {
                root: Some(dir.clone()),
                allow_write: true,
                isolation,
                ..McpConfig::default()
            })
            .unwrap();
            let list = server
                .handle(br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
                .unwrap();
            assert_eq!(list.matches(r#""inputSchema""#).count(), 6);
            assert!(!list.contains(r#""name":"report""#), "{list}");

            let req = tool_call(
                "report",
                json!({
                    "path": missing_input.to_string_lossy(),
                    "output": out_zip.to_string_lossy()
                }),
            );
            let reply_v2025 = session(&server, "2025-06-18", std::slice::from_ref(&req)).remove(0);
            assert_eq!(reply_v2025["result"]["isError"], true, "{reply_v2025}");
            assert_eq!(
                reply_v2025["result"]["structuredContent"]["diagnostics"][0]["code"],
                "E_LOCAL_ONLY",
                "{reply_v2025}"
            );

            let reply_v2025_03 = session(&server, "2025-03-26", &[req]).remove(0);
            assert_eq!(
                reply_v2025_03["result"]["isError"], true,
                "{reply_v2025_03}"
            );
            assert!(
                reply_v2025_03["result"]["content"][0]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("local CLI only")),
                "{reply_v2025_03}"
            );
            assert!(!out_zip.exists(), "MCP refusal must write zero bytes");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
