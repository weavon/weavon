use super::{Args, McpServer, Receipt, Sha256Digest, ToolError, locate};
use crate::mcp::{Fail, ProtocolVersion, tools};
use crate::rpc;
use std::time::Instant;
use weavon::ast::json::{JsonValue, JsonWriter};

#[derive(Debug)]
pub(crate) struct Replay {
    key: Sha256Digest,
    intent: Sha256Digest,
    old: Sha256Digest,
    new: Sha256Digest,
    output: String,
}

impl Replay {
    fn record(key: Sha256Digest, intent: Sha256Digest, result: &str) -> Option<Self> {
        let reply = rpc::parse(result.as_bytes()).ok()?;
        let root = reply.root();
        if root.lookup("isError")?.as_bool()? {
            return None;
        }
        let text;
        let fields = if let Some(fields) = root.lookup("structuredContent") {
            fields
        } else {
            let body = root
                .lookup("content")?
                .items()
                .next()?
                .lookup("text")?
                .as_str()?;
            text = rpc::parse(body.as_bytes()).ok()?;
            text.root()
        };
        let field = |name| fields.lookup(name)?.as_str();
        Some(Self {
            key,
            intent,
            old: field("old_sha256")?.parse().ok()?,
            new: field("new_sha256")?.parse().ok()?,
            output: field("output_path")?.to_owned(),
        })
    }
}

pub(super) fn digest(value: JsonValue<'_>) -> Sha256Digest {
    let mut w = JsonWriter::new();
    w.aeson_value(value);
    Sha256Digest::of(w.into_string().as_bytes())
}

impl McpServer {
    // Keep the reservation in the parent. A tool process handles only one request.
    pub(in crate::mcp) fn replay_edit(
        &self,
        key: &str,
        args: Args<'_>,
        version: ProtocolVersion,
        deadline: Option<Instant>,
        run: impl FnOnce() -> Result<String, Fail>,
    ) -> Result<String, Fail> {
        let fail = |code, message: &str| Ok(tools::failure(ToolError::new(code, message), version));
        let Some(raw) = args.0 else { return run() };
        if key.is_empty() || key.len() > 256 {
            return fail("E_OPTION", "Give a request_id of 1 to 256 bytes.");
        }
        let key = Sha256Digest::of(key.as_bytes());
        let intent = digest(raw);
        let mut records = self.replays.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(saved) = records.iter().find(|row| row.key == key) {
            let conflict = || {
                fail(
                    "E_CONFLICT",
                    "The request ID, input or output no longer matches this edit.",
                )
            };
            if saved.intent != intent {
                return conflict();
            }
            let Some(tool) = tools::find("read") else {
                return conflict();
            };
            let mut cx = self.context(deadline, tool);
            let mut matches = |name: &str, hash| {
                self.read_file(name, &mut cx)
                    .is_ok_and(|bytes| Sha256Digest::of(&bytes) == hash)
            };
            let source = args.str("path").unwrap_or_default();
            let locator = source.contains('#').then(|| locate(source).ok()).flatten();
            let path = locator.as_ref().map_or(source, |l| l.path());
            let in_place = args.flag("in_place");
            if !matches(&saved.output, saved.new) || (!in_place && !matches(path, saved.old)) {
                return conflict();
            }
            let out = Receipt {
                old: saved.old,
                new: saved.new,
                path: &saved.output,
                in_place,
                dry_run: false,
            }
            .result("", true);
            return Ok(tools::success("weavon.mcp.edit", out, &[], version));
        }
        if records.len() >= 1024 {
            return fail("E_LIMIT", "The server has reached its request ID limit.");
        }
        let result = run()?;
        if let Some(record) = Replay::record(key, intent, &result) {
            records.push(record);
        }
        Ok(result)
    }
}
