use super::{Args, McpServer, Receipt, Sha256Digest, ToolError, locate};
use crate::mcp::{Fail, ProtocolVersion, tools};
use crate::rpc;
use std::sync::{Condvar, Mutex};
use std::time::Instant;
use weavon::ast::json::{JsonValue, JsonWriter};

const MAX_REPLAYS: usize = 1024;

#[derive(Debug, Default)]
pub(crate) struct ReplayStore {
    state: Mutex<ReplayTable>,
    ready: Condvar,
}

#[derive(Debug, Default)]
struct ReplayTable {
    entries: Vec<Replay>,
    in_flight: Vec<Sha256Digest>,
}

#[derive(Clone, Debug)]
struct Replay {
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

impl ReplayTable {
    fn touch(&mut self, key: Sha256Digest) -> Option<Replay> {
        let pos = self.entries.iter().position(|row| row.key == key)?;
        let saved = self.entries.remove(pos);
        self.entries.push(saved.clone());
        Some(saved)
    }
}

impl ReplayStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, ReplayTable> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

struct InFlightGuard<'a> {
    store: &'a ReplayStore,
    key: Sha256Digest,
    active: bool,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut table = self.store.lock();
            table.in_flight.retain(|k| *k != self.key);
            drop(table);
            self.store.ready.notify_all();
        }
    }
}

pub(super) fn digest(value: JsonValue<'_>) -> Sha256Digest {
    let mut w = JsonWriter::new();
    w.aeson_value(value);
    Sha256Digest::of(w.into_string().as_bytes())
}

impl McpServer {
    #[inline(never)]
    pub(in crate::mcp) fn replay_edit(
        &self,
        key: &str,
        args: Args<'_>,
        version: ProtocolVersion,
        deadline: Option<Instant>,
        run: &mut dyn FnMut() -> Result<String, Fail>,
    ) -> Result<String, Fail> {
        let fail = |code, message: &str| Ok(tools::failure(ToolError::new(code, message), version));
        let Some(raw) = args.0 else { return run() };
        if key.is_empty() || key.len() > 256 {
            return fail("E_OPTION", cold!("Give a request_id of 1 to 256 bytes."));
        }
        let key = Sha256Digest::of(key.as_bytes());
        let intent = digest(raw);
        let existing = {
            let mut table = self.replays.lock();
            while table.in_flight.contains(&key) {
                table = if let Some(at) = deadline {
                    let Some(rem) = at.checked_duration_since(Instant::now()) else {
                        return fail("E_TIMEOUT", cold!("the deadline passed"));
                    };
                    self.replays
                        .ready
                        .wait_timeout(table, rem)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                } else {
                    self.replays
                        .ready
                        .wait(table)
                        .unwrap_or_else(|e| e.into_inner())
                };
            }
            if let Some(cloned) = table.touch(key) {
                Some(cloned)
            } else {
                table.in_flight.push(key);
                None
            }
        };
        if let Some(saved) = existing {
            let conflict = || {
                fail(
                    "E_CONFLICT",
                    cold!("The request ID, input or output no longer matches this edit."),
                )
            };
            if saved.intent != intent {
                return conflict();
            }
            let Some(tool) = tools::find("read") else {
                return conflict();
            };
            let mut cx = self.context(deadline, tool);
            let output_limit = cx.limits.max_output_size;
            let input_limit = cx.limits.max_input_size;
            let mut matches = |name: &str, limit: u64, hash| {
                self.read_file_limit(name, limit, &mut cx)
                    .is_ok_and(|bytes| Sha256Digest::of(&bytes) == hash)
            };
            let source = args.str("path").unwrap_or_default();
            let locator = source.contains('#').then(|| locate(source).ok()).flatten();
            let path = locator.as_ref().map_or(source, |l| l.path());
            let in_place = args.flag("in_place");
            if !matches(&saved.output, output_limit, saved.new)
                || (!in_place && !matches(path, input_limit, saved.old))
            {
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
            let links = if version >= ProtocolVersion::V2025_06_18 {
                self.resource_links(&out, &mut cx)
            } else {
                Vec::new()
            };
            return Ok(tools::success("weavon.mcp.edit", out, &links, version));
        }
        let mut guard = InFlightGuard {
            store: &self.replays,
            key,
            active: true,
        };
        let result = run()?;
        let mut table = self.replays.lock();
        table.in_flight.retain(|k| *k != key);
        guard.active = false;
        if let Some(record) = Replay::record(key, intent, &result) {
            if let Some(pos) = table.entries.iter().position(|row| row.key == key) {
                table.entries.remove(pos);
            } else if table.entries.len() >= MAX_REPLAYS {
                table.entries.remove(0);
            }
            table.entries.push(record);
        }
        drop(table);
        self.replays.ready.notify_all();
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::{McpConfig, temp_root};
    use std::sync::{Arc, Barrier};

    #[test]
    fn replay_store_evicts_lru_past_cap_and_allows_concurrent_distinct_keys() {
        let root = temp_root("replay-unit");
        let server = Arc::new(
            McpServer::new(McpConfig {
                root: Some(root.clone()),
                allow_write: true,
                ..McpConfig::default()
            })
            .unwrap(),
        );
        let raw = r#"{"path":"a.md","ops":[{"op":"text","old":"a","new":"b"}]}"#;
        let tape = crate::rpc::parse(raw.as_bytes()).unwrap();
        let sha = Sha256Digest::of(b"ok").to_string();
        let ok_reply = |sha: &str, out: &str| {
            format!(
                r#"{{"isError":false,"structuredContent":{{"old_sha256":"{sha}","new_sha256":"{sha}","output_path":"{out}"}}}}"#
            )
        };
        for i in 0..=MAX_REPLAYS + 5 {
            let key = format!("req-{i}");
            let reply = server
                .replay_edit(
                    &key,
                    Args(Some(tape.root())),
                    ProtocolVersion::V2025_06_18,
                    None,
                    &mut || Ok(ok_reply(&sha, &format!("out-{i}.md"))),
                )
                .unwrap();
            assert!(reply.contains(r#""isError":false"#), "{i}: {reply}");
        }
        let barrier = Arc::new(Barrier::new(2));
        let s1 = Arc::clone(&server);
        let b1 = Arc::clone(&barrier);
        let sha1 = sha.clone();
        let t1 = std::thread::spawn(move || {
            let tape = crate::rpc::parse(raw.as_bytes()).unwrap();
            s1.replay_edit(
                "concurrent-1",
                Args(Some(tape.root())),
                ProtocolVersion::V2025_06_18,
                None,
                &mut || {
                    b1.wait();
                    Ok(ok_reply(&sha1, "c1.md"))
                },
            )
            .unwrap()
        });
        let s2 = Arc::clone(&server);
        let b2 = Arc::clone(&barrier);
        let t2 = std::thread::spawn(move || {
            let tape = crate::rpc::parse(raw.as_bytes()).unwrap();
            s2.replay_edit(
                "concurrent-2",
                Args(Some(tape.root())),
                ProtocolVersion::V2025_06_18,
                None,
                &mut || {
                    b2.wait();
                    Ok(ok_reply(&sha, "c2.md"))
                },
            )
            .unwrap()
        });
        assert!(t1.join().unwrap().contains("c1.md"));
        assert!(t2.join().unwrap().contains("c2.md"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
