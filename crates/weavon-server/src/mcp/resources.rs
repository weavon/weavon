use std::path::{Component, Path};
use std::time::Instant;

use weavon::Context;
use weavon_core::shared::percent_encode;

use super::handlers::leaves_root;
use super::tools::Out;
use super::{Fail, McpServer, ProtocolVersion};
use crate::rpc::{self, Call, INTERNAL_ERROR, INVALID_PARAMS, METHOD_NOT_FOUND, quote as q};

const DOCUMENT: &str = "weavon://doc/";
/// The MCP error code for a resource that does not exist.
const RESOURCE_NOT_FOUND: i64 = -32002;
/// The largest resource URI in bytes.
const MAX_URI_BYTES: usize = 4096;

const TEMPLATES: &str = concat!(
    r#"{"resourceTemplates":[{"uriTemplate":"weavon://doc/{path}","name":"document","#,
    r#""description":"The text of a document in the root. A binary format gives Markdown."},"#,
    r#"{"uriTemplate":"weavon://doc/{path}#{locator}","name":"document part","#,
    r#""description":"One part of a document, for example b2, h4.2, p3/b1 or Sheet/A1:C4."}]}"#,
);

struct DocumentUri {
    path: String,
    part: Option<String>,
}

impl DocumentUri {
    fn parse(uri: &str) -> Result<Self, Fail> {
        let invalid = |message: &str| (INVALID_PARAMS, message.to_owned());
        if uri.len() > MAX_URI_BYTES {
            return Err(invalid("the resource URI is longer than 4096 bytes"));
        }
        let document = uri
            .strip_prefix(DOCUMENT)
            .ok_or_else(|| invalid("the resource URI must start with weavon://doc/"))?;
        let (path, part) = document.split_once('#').unwrap_or((document, ""));
        if part.contains('#') {
            return Err(invalid(
                "the resource URI has more than one `#`; write `#` in a name as `%23`",
            ));
        }
        let decode = |text| {
            percent_decode(text)
                .ok_or_else(|| invalid("a percent escape of the resource URI is not valid UTF-8"))
        };
        let path = decode(path)?;
        if leaves_root(&path) {
            return Err((
                RESOURCE_NOT_FOUND,
                weavon_data::concat2(&path, ": outside the workspace root, permission denied"),
            ));
        }
        // An address writes only these two characters as escapes.
        let part = decode(part)?.replace('%', "%25").replace('#', "%23");
        Ok(DocumentUri {
            path,
            part: (!part.is_empty()).then_some(part),
        })
    }
}

/// Decodes each percent escape one time. Returns `None` when an escape is not
/// complete or when the bytes are not UTF-8.
fn percent_decode(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (hex, rest) = part.split_at_checked(2)?;
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(u8::from_str_radix(hex, 16).ok()?);
        bytes.extend_from_slice(rest.as_bytes());
    }
    String::from_utf8(bytes).ok()
}

impl McpServer {
    pub(super) fn resources(
        &self,
        call: Call<'_>,
        deadline: Option<Instant>,
    ) -> Result<String, Fail> {
        if self.root.is_none() {
            return Err((
                METHOD_NOT_FOUND,
                weavon_data::concat2(call.method, " is off in sandbox mode"),
            ));
        }
        match call.method {
            "resources/list" => Ok(r#"{"resources":[]}"#.to_owned()),
            "resources/templates/list" => Ok(TEMPLATES.to_owned()),
            _ => self.read_resource(call, deadline),
        }
    }

    fn read_resource(&self, call: Call<'_>, deadline: Option<Instant>) -> Result<String, Fail> {
        let uri = call
            .param("uri")
            .and_then(|uri| uri.as_str())
            .ok_or((INVALID_PARAMS, "missing resource `uri`".to_owned()))?;
        let DocumentUri { path, part } = DocumentUri::parse(uri)?;
        let address = part.map_or_else(String::new, |part| {
            weavon_data::concat2(r#","address":"#, &q(&part))
        });
        let params = format!(
            r#"{{"name":"read","arguments":{{"path":{},"tokens":{}{address}}}}}"#,
            q(&path),
            u32::MAX
        );
        let internal = |message| (INTERNAL_ERROR, message);
        let read = rpc::parse(params.as_bytes()).map_err(internal)?;
        let result = self.tools_call(
            Some(read.root()),
            deadline,
            params.len(),
            ProtocolVersion::V2025_06_18,
        )?;
        let result = rpc::parse(result.as_bytes()).map_err(internal)?;
        let root = result.root().lookup("structuredContent");
        let member = |key: &str| root.and_then(|root| root.lookup(key));
        if let Some(text) = member("text").and_then(|text| text.as_str()) {
            return Ok(format!(
                r#"{{"contents":[{{"uri":{},"text":{}}}],"_meta":{{"untrusted":true}}}}"#,
                q(uri),
                q(text)
            ));
        }
        let diagnostic = member("diagnostics").and_then(|list| list.items().next());
        let text = |key: &str| diagnostic.and_then(|d| d.lookup(key)?.as_str());
        let name = text("code").unwrap_or("E_INTERNAL");
        let code = match name {
            "E_IO" | "E_ADDRESS" => RESOURCE_NOT_FOUND,
            "E_BUSY"
            | "E_CANCELLED"
            | "E_FATAL"
            | "E_INTERNAL"
            | "E_SHOULD_NEVER_HAPPEN"
            | "E_TIMEOUT" => INTERNAL_ERROR,
            _ => INVALID_PARAMS,
        };
        // `rpc::error` has no field that marks untrusted text.
        let message = text("message").filter(|_| member("untrusted").is_none());
        let message = message.map_or_else(
            || {
                weavon_data::concat3(
                    "cannot read the document (",
                    name,
                    "); the tool `read` gives the cause",
                )
            },
            str::to_owned,
        );
        Err((code, message))
    }

    pub(super) fn resource_links(&self, out: &Out, cx: &mut Context) -> Vec<String> {
        let Out::Members(members) = out else {
            return Vec::new();
        };
        let json = weavon_data::concat3("{", members, "}");
        let Ok(tape) = rpc::parse(json.as_bytes()) else {
            return Vec::new();
        };
        let root = tape.root();
        let is_written =
            root.lookup("dry_run").and_then(|dry_run| dry_run.as_bool()) == Some(false);
        let output = root.lookup("output_path").filter(|_| is_written);
        let matches = root.lookup("matches").into_iter().flat_map(|m| m.items());
        let mut paths: Vec<String> = matches
            .filter_map(|found| found.lookup("path"))
            .chain(output)
            .filter_map(|path| self.path_in_root(path.as_str()?, cx))
            .collect();
        paths.dedup();
        paths
            .into_iter()
            .filter_map(|path| {
                let mut uri = DOCUMENT.to_owned();
                percent_encode(&path, b"/-._~", &mut uri);
                (uri.len() <= MAX_URI_BYTES).then(|| {
                    format!(
                        r#"{{"type":"resource_link","uri":"{uri}","name":{}}}"#,
                        q(&path)
                    )
                })
            })
            .collect()
    }

    /// Returns `path` relative to the root, with `/` between its parts and
    /// with no `.` or `..` part. A `..` part after a link names the parent of
    /// the link target, so the host resolves it.
    fn path_in_root(&self, path: &str, cx: &mut Context) -> Option<String> {
        let root = self.root.as_deref()?;
        let resolved;
        let mut relative = Path::new(path);
        relative = relative.strip_prefix(root).unwrap_or(relative);
        if relative
            .components()
            .any(|part| part == Component::ParentDir)
        {
            let host = cx.host();
            let root = host.canonical_path(root).ok()?;
            resolved = host.canonical_path(&self.full_path(path).ok()?).ok()?;
            relative = Path::new(&resolved).strip_prefix(&*root).ok()?;
        }
        let mut names = Vec::new();
        for part in relative.components() {
            match part {
                Component::Normal(name) => names.push(name.to_str()?),
                Component::CurDir => {}
                _ => return None,
            }
        }
        Some(names.join("/"))
    }
}
