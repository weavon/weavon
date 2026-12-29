use std::io;
use std::path::{Path, PathBuf, is_separator};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use weavon::PinnedRoot;
use weavon::ast::json::{JsonKind, JsonValue, JsonWriter};
use weavon::memory::LimitOptions;

use super::tools::{self, ToolError};
use super::{Fail, McpConfig, McpServer, ProtocolVersion};
use crate::rpc::{self, INTERNAL_ERROR, INVALID_PARAMS};
use crate::worker::{self, Decoder, Encoder, Isolation, Outcome};

/// The largest number of child processes of one server at one time.
pub const MAX_CHILDREN: usize = 4;

const KILL_GRACE: Duration = Duration::from_secs(1);

struct ChildPlace<'a>(&'a AtomicUsize);

impl<'a> ChildPlace<'a> {
    fn take(active: &'a AtomicUsize) -> Option<Self> {
        let before = active.fetch_add(1, Ordering::AcqRel);
        let place = Self(active);
        (before < MAX_CHILDREN).then_some(place)
    }
}

impl Drop for ChildPlace<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl McpServer {
    pub(super) fn call_in_child(
        &self,
        program: &Path,
        params: Option<JsonValue<'_>>,
        deadline: Option<Instant>,
        message_len: usize,
        version: ProtocolVersion,
    ) -> Result<String, Fail> {
        let limit = self.config.memory_limit();
        let over_memory = || {
            let error = ToolError::limit(limit.message(LimitOptions::MemoryAndInput));
            Ok(tools::failure(error, version))
        };
        let Some(_place) = ChildPlace::take(&self.children) else {
            let error = ToolError::new(
                "E_BUSY",
                weavon_ast::join_text!(
                    "The server runs ",
                    MAX_CHILDREN,
                    " tool calls at one time. Send the call again when one ends."
                ),
            );
            return Ok(tools::failure(error, version));
        };
        if params.map_or(0, json_text_floor) > limit.bytes() {
            return over_memory();
        }
        let params = params.map_or_else(
            || "null".to_owned(),
            |params| {
                let mut writer = JsonWriter::with_capacity(message_len);
                writer.value(params);
                writer.into_string()
            },
        );
        let time_left = deadline.map_or(self.config.timeout, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        let settings = ChildJob::settings(self);
        let head = ChildJob::job_head(time_left, version, &params);
        let kill_at = deadline.and_then(|deadline| deadline.checked_add(KILL_GRACE));
        let job = [head.as_slice(), params.as_bytes()];
        let max_payload = u64::try_from(self.config.max_response().saturating_add(RESULT_HEAD))
            .unwrap_or(u64::MAX);
        match worker::run_once(program, limit, "mcp", &settings, &job, kill_at, max_payload) {
            Outcome::Reply { payload, .. } => ChildJob::reply(payload)
                .unwrap_or_else(|error| Err((INTERNAL_ERROR, error.to_string()))),
            Outcome::MemoryStop => over_memory(),
            Outcome::Stopped => Ok(tools::failure(weavon::Error::Timeout.into(), version)),
            Outcome::Failed(detail) => {
                worker::log(&weavon_data::concat3("weavon mcp: ", &detail, "\n"));
                let error = ToolError::new("E_FATAL", "the conversion process failed");
                Ok(tools::failure(error, version))
            }
        }
    }
}

fn json_text_floor(value: JsonValue<'_>) -> u64 {
    if let Some(len) = value.str_len() {
        return len as u64;
    }
    match value.kind() {
        JsonKind::Array => value.items().map(json_text_floor).sum(),
        JsonKind::Object => value
            .entries()
            .map(|(key, value)| key.len() as u64 + json_text_floor(value))
            .sum(),
        _ => 0,
    }
}

pub(crate) struct ChildJob(McpServer);

const RESULT_HEAD: usize = 2 * size_of::<u64>();

impl ChildJob {
    pub(crate) fn new(settings: &[u8], scan: super::InjectionScan) -> io::Result<Self> {
        let mut settings = Decoder(settings);
        let root = if flag(&mut settings)? {
            let path = settings.str()?;
            let identity = [settings.u64()?, settings.u64()?];
            Some(pinned_root(path, identity)?)
        } else {
            None
        };
        let config = McpConfig {
            root: root.as_ref().map(|root| root.path().to_path_buf()),
            allow_write: flag(&mut settings)?,
            allow_network: flag(&mut settings)?,
            token: None,
            timeout: Duration::from_millis(settings.u64()?),
            max_input: settings.u64()?,
            max_memory: None,
            isolation: Isolation::InProcess,
        };
        let in_place = !settings.0.is_empty() && flag(&mut settings)?;
        if !settings.0.is_empty() {
            return Err(io::Error::other("the settings have too many bytes"));
        }
        Ok(Self(
            McpServer::with_root(config, root, scan).with_in_place(in_place),
        ))
    }

    fn settings(server: &McpServer) -> Vec<u8> {
        let config = &server.config;
        let mut settings = Encoder::default();
        settings.flag(server.pinned_root.is_some());
        if let Some(root) = &server.pinned_root {
            settings.str(&root.path().to_string_lossy());
            for number in root.identity() {
                settings.u64(number);
            }
        }
        settings.flag(config.allow_write);
        settings.flag(config.allow_network);
        settings.u64(u64::try_from(config.timeout.as_millis()).unwrap_or(u64::MAX));
        settings.u64(config.max_input);
        settings.flag(server.allow_in_place);
        settings.0
    }

    fn job_head(time_left: Duration, version: ProtocolVersion, params: &str) -> Vec<u8> {
        let mut head = Encoder::default();
        head.u64(u64::try_from(time_left.as_millis()).unwrap_or(u64::MAX));
        head.str(version.as_str());
        head.u64(params.len() as u64);
        head.0
    }

    fn reply(mut payload: Vec<u8>) -> io::Result<Result<String, Fail>> {
        let mut reply = Decoder(&payload);
        if !reply.flag()? {
            let code = reply.u64()?.cast_signed();
            return Ok(Err((code, reply.str()?.to_owned())));
        }
        if usize::try_from(reply.u64()?).ok() != Some(reply.0.len()) {
            return Err(io::Error::other("a bad reply length"));
        }
        payload.drain(..RESULT_HEAD);
        String::from_utf8(payload)
            .map(Ok)
            .map_err(|_| io::Error::other("a reply that is not UTF-8"))
    }
}

fn flag(settings: &mut Decoder<'_>) -> io::Result<bool> {
    match settings.u64()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(io::Error::other("a flag of the settings is not 0 or 1")),
    }
}

fn pinned_root(path: &str, identity: [u64; 2]) -> io::Result<PinnedRoot> {
    // After the Windows prefix `\\?\`, `Path::components` splits only at `\`.
    let has_parent_part = path.split(is_separator).any(|part| part == "..");
    let path = PathBuf::from(path);
    if !path.is_absolute() || has_parent_part {
        return Err(io::Error::other("the root is not a canonical path"));
    }
    if cfg!(unix) && identity[1] == 0 {
        return Err(io::Error::other("the root has no identity"));
    }
    Ok(PinnedRoot::from_parts(path, identity))
}

impl crate::worker::Job for ChildJob {
    fn run(&mut self, payload: &[u8]) -> worker::Reply {
        let result = (|| {
            let mut job = Decoder(payload);
            let deadline = Instant::now().checked_add(Duration::from_millis(job.u64().ok()?));
            let version = ProtocolVersion::parse(job.str().ok()?)?;
            let tape = rpc::parse(job.bytes().ok()?).ok()?;
            Some(self.0.call_tool(Some(tape.root()), deadline, version))
        })()
        .unwrap_or_else(|| Err((INVALID_PARAMS, "a bad job frame".to_owned())));
        let mut head = Encoder::default();
        head.flag(result.is_ok());
        let body = match result {
            Ok(text) => {
                head.u64(text.len() as u64);
                text.into_bytes()
            }
            Err((code, message)) => {
                head.u64(code.cast_unsigned());
                head.str(&message);
                Vec::new()
            }
        };
        worker::Reply {
            payload: head.0,
            body,
            last: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::worker::Job as _;

    use super::*;

    #[test]
    fn a_child_sends_no_result_over_the_response_limit() {
        let config = McpConfig {
            max_input: 64 << 10,
            ..McpConfig::default()
        };
        let server = McpServer::new(config).unwrap();
        let mut job =
            ChildJob::new(&ChildJob::settings(&server), crate::mcp::scan_injection).unwrap();
        let input = "[a](#x)\n\n".repeat(7000);
        let params = serde_json::json!({"name": "lint", "arguments": {"input": input}}).to_string();
        let head = ChildJob::job_head(Duration::from_secs(30), ProtocolVersion::LATEST, &params);
        let reply = job.run(&[head, params.into_bytes()].concat());
        let result = ChildJob::reply([reply.payload, reply.body].concat()).unwrap();
        assert_eq!(
            result,
            Err((INTERNAL_ERROR, "the response is too large".to_owned()))
        );
    }

    #[test]
    fn a_child_refuses_settings_that_its_server_does_not_write() {
        let dir = crate::mcp::temp_root("child-settings");
        let root = PinnedRoot::new(&dir).unwrap();
        let path = root.path().to_string_lossy().into_owned();
        let settings = |flags: [u64; 3], path: &str, id: [u64; 2], end: &[u8]| {
            let mut settings = Encoder::default();
            settings.u64(flags[0]);
            settings.str(path);
            for number in [id[0], id[1], flags[1], flags[2], 1000, 1000, 0] {
                settings.u64(number);
            }
            settings.0.extend(end);
            settings.0
        };
        let id = root.identity();
        let new = |settings: &[u8]| ChildJob::new(settings, crate::mcp::scan_injection).is_ok();
        assert!(new(&settings([1, 0, 1], &path, id, b"")));
        let sandbox: Vec<u8> = [0u64, 1, 1, 1000, 1000, 0]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        assert!(new(&sandbox));
        let old = &sandbox[..sandbox.len() - 8];
        let old_job = ChildJob::new(old, crate::mcp::scan_injection).unwrap();
        assert!(!old_job.0.allow_in_place);
        let relative = path.trim_start_matches(is_separator);
        let mut refused = vec![
            ("root flag", settings([2, 0, 1], &path, id, b"")),
            ("write flag", settings([1, 2, 1], &path, id, b"")),
            ("network flag", settings([1, 0, 255], &path, id, b"")),
            ("last byte", settings([1, 0, 1], &path, id, b"\0")),
        ];
        let separators = || ['/', '\\'].into_iter().filter(|c| is_separator(*c));
        for before in separators() {
            let parent = format!("{path}{before}..");
            refused.push(("last parent part", settings([1, 0, 1], &parent, id, b"")));
            for after in separators() {
                let parent = format!("{path}{before}..{after}a");
                refused.push(("parent part", settings([1, 0, 1], &parent, id, b"")));
            }
        }
        if cfg!(unix) {
            refused.push(("path", settings([1, 0, 1], relative, id, b"")));
            refused.push(("identity", settings([1, 0, 1], &path, [0; 2], b"")));
        }
        for (part, settings) in refused {
            assert!(!new(&settings), "{part}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_child_reads_no_file_in_a_folder_that_replaced_the_root_of_the_server() {
        let dir = crate::mcp::temp_root("child-root");
        for (folder, text) in [("above", "Inside."), ("other", "Outside.")] {
            std::fs::create_dir_all(dir.join(folder).join("root")).unwrap();
            std::fs::write(dir.join(folder).join("root/a.md"), text).unwrap();
        }
        let above = dir.join("above");
        let server = McpServer::new(McpConfig {
            root: Some(above.join("root")),
            ..McpConfig::default()
        })
        .unwrap();
        let read = || {
            let settings = ChildJob::settings(&server);
            let mut job = ChildJob::new(&settings, crate::mcp::scan_injection).unwrap();
            let params = r#"{"name":"read","arguments":{"path":"a.md"}}"#;
            let head = ChildJob::job_head(Duration::from_secs(30), ProtocolVersion::LATEST, params);
            let reply = job.run(&[head, params.into()].concat());
            ChildJob::reply([reply.payload, reply.body].concat())
                .unwrap()
                .unwrap()
        };
        assert!(read().contains("Inside."));
        std::fs::rename(&above, dir.join("kept")).unwrap();
        std::os::unix::fs::symlink("other", &above).unwrap();
        let through_link = read();
        std::fs::remove_file(&above).unwrap();
        std::fs::rename(dir.join("other"), &above).unwrap();
        for text in [through_link, read()] {
            assert!(!text.contains("Outside."), "{text}");
            assert!(text.contains("E_IO"), "{text}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_child_does_not_send_its_standard_error_to_the_caller() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("weavon-mcp-stderr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("weavon");
        let exe = std::env::current_exe().unwrap();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let sh = std::env::split_paths(&path)
            .map(|folder| folder.join("sh"))
            .find(|sh| sh.is_file() && !sh.to_string_lossy().contains(char::is_whitespace))
            .unwrap();
        let script = format!(
            "#!{}\nexec '{}' {} {}\n",
            sh.display(),
            exe.display(),
            worker::WORKER_ARGUMENT,
            worker::SECRET_CHILD
        );
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let server = McpServer::new(McpConfig {
            isolation: Isolation::Children(program.clone()),
            ..McpConfig::default()
        })
        .unwrap();
        let fmt = crate::mcp::tool_call("fmt", serde_json::json!({"input": "# A"}));
        let reply = crate::mcp::session(&server, "2025-06-18", &[fmt]).remove(0);
        let text = reply.to_string();
        for secret in [
            "hunter2",
            "/home/secret",
            &exe.to_string_lossy(),
            &dir.to_string_lossy(),
        ] {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
        let result = &reply["result"];
        assert_eq!(result["isError"], true, "{text}");
        assert_eq!(
            result["structuredContent"]["diagnostics"][0]["code"],
            "E_FATAL"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_server_runs_at_most_max_children_at_one_time() {
        let active = AtomicUsize::new(0);
        let places: Vec<_> = (0..MAX_CHILDREN)
            .map(|_| ChildPlace::take(&active).unwrap())
            .collect();
        assert!(ChildPlace::take(&active).is_none());
        assert_eq!(active.load(Ordering::Acquire), MAX_CHILDREN);
        drop(places);
        assert_eq!(active.load(Ordering::Acquire), 0);
        assert!(ChildPlace::take(&active).is_some());
    }
}
