//! The documents of the root as MCP resources.
//!
//! The URI `weavon://doc/PATH#PART` names a document, or one part of it. A
//! read of a resource is a call of the tool `read`, so the root, the input
//! limit, the deadline and the memory limit of a tool call apply.

use std::path::Path;
use std::time::Instant;

use weavon_core::shared::{percent_decode, percent_encode};

use super::handlers::leaves_root;
use super::tools::Out;
use super::{Fail, McpServer, ProtocolVersion};
use crate::rpc::{self, Call, INTERNAL_ERROR, INVALID_PARAMS, quote as q};

const DOCUMENT: &str = "weavon://doc/";
/// The MCP error code for a resource that does not exist.
const RESOURCE_NOT_FOUND: i64 = -32002;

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
    /// Decodes each percent escape one time. The path must stay in the root
    /// as text, before the host resolves its links.
    fn parse(uri: &str) -> Result<Self, Fail> {
        let Some(document) = uri.strip_prefix(DOCUMENT) else {
            return Err((
                INVALID_PARAMS,
                weavon_data::concat2("the resource URI must start with ", DOCUMENT),
            ));
        };
        let (path, part) = document.split_once('#').unwrap_or((document, ""));
        let path = percent_decode(path);
        if leaves_root(&path) {
            return Err((
                RESOURCE_NOT_FOUND,
                weavon_data::concat2(&path, ": outside the workspace root, permission denied"),
            ));
        }
        // A sheet name in an address has the escape `%23` for `#`.
        let part = percent_decode(part).replace('#', "%23");
        Ok(DocumentUri {
            path,
            part: (!part.is_empty()).then_some(part),
        })
    }
}

impl McpServer {
    pub(super) fn resource_templates(&self) -> &'static str {
        if self.root.is_some() {
            TEMPLATES
        } else {
            r#"{"resourceTemplates":[]}"#
        }
    }

    pub(super) fn read_resource(
        &self,
        call: Call<'_>,
        deadline: Option<Instant>,
    ) -> Result<String, Fail> {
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
        let code = match text("code") {
            Some("E_IO" | "E_ADDRESS") => RESOURCE_NOT_FOUND,
            Some("E_OPTION") => INVALID_PARAMS,
            _ => INTERNAL_ERROR,
        };
        // A JSON-RPC error has no mark for untrusted text.
        let message = text("message").filter(|_| member("untrusted").is_none());
        let message =
            message.unwrap_or("cannot read the document; the tool `read` gives the cause");
        Err((code, message.to_owned()))
    }

    /// Returns a `resource_link` item, with a comma before it, for each
    /// document that a result of `find` or `edit` names.
    pub(super) fn resource_links(&self, out: &Out) -> String {
        let mut links = String::new();
        let Out::Members(members) = out else {
            return links;
        };
        let json = weavon_data::concat3("{", members, "}");
        let Ok(tape) = rpc::parse(json.as_bytes()) else {
            return links;
        };
        let root = tape.root();
        let is_written =
            root.lookup("dry_run").and_then(|dry_run| dry_run.as_bool()) == Some(false);
        let output = root.lookup("output_path").filter(|_| is_written);
        let matches = root.lookup("matches").into_iter().flat_map(|m| m.items());
        let mut paths: Vec<&str> = matches
            .filter_map(|found| found.lookup("path"))
            .chain(output)
            .filter_map(|path| path.as_str())
            .collect();
        paths.dedup();
        for path in paths {
            let root = self.root.as_deref().unwrap_or_default();
            let relative = Path::new(path).strip_prefix(root);
            let path = relative.ok().and_then(Path::to_str).unwrap_or(path);
            if leaves_root(path) {
                continue;
            }
            let mut uri = DOCUMENT.to_owned();
            percent_encode(path, b"/-._~", &mut uri);
            links.push_str(r#",{"type":"resource_link","uri":""#);
            links.push_str(&uri);
            links.push_str(r#"","name":"#);
            links.push_str(&q(path));
            links.push('}');
        }
        links
    }
}
