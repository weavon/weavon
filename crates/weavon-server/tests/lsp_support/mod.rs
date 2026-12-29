//! A client that talks to `serve_lsp` over pipes, as an editor does.

use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use serde_json::{Value, json};

pub(crate) struct Client {
    input: Option<PipeWriter>,
    output: BufReader<PipeReader>,
    server: Option<JoinHandle<i32>>,
    next_id: u64,
    version: i32,
    /// The capabilities of the `initialize` response.
    pub(crate) capabilities: Value,
    /// The last diagnostics that the server published.
    pub(crate) diagnostics: Value,
}

impl Client {
    pub(crate) fn start(root: Option<&Path>, capabilities: Value) -> Self {
        let folders = root.map(|root| json!([{"uri": uri(root), "name": "w"}]));
        Self::start_with(json!({"capabilities": capabilities, "workspaceFolders": folders}))
    }

    pub(crate) fn start_uninitialized() -> Self {
        let (server_input, input) = std::io::pipe().unwrap();
        let (output, mut server_output) = std::io::pipe().unwrap();
        let thread = std::thread::Builder::new().stack_size(2 << 20);
        let server = thread.spawn(move || {
            weavon_server::serve_lsp(Box::new(server_input), &mut server_output, None).unwrap()
        });
        Client {
            input: Some(input),
            output: BufReader::new(output),
            server: Some(server.unwrap()),
            next_id: 0,
            version: 1,
            capabilities: Value::Null,
            diagnostics: Value::Null,
        }
    }

    /// Starts a server and sends `initialize` with some parameters.
    pub(crate) fn start_with(params: Value) -> Self {
        let mut client = Self::start_uninitialized();
        let result = client.request("initialize", params);
        client.capabilities = result["capabilities"].clone();
        client.notify("initialized", json!({}));
        client
    }

    fn send(&mut self, message: &Value) {
        let body = message.to_string();
        let input = self.input.as_mut().unwrap();
        write!(input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    }

    pub(crate) fn notify(&mut self, method: &str, params: Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Sends a request and returns the full response.
    pub(crate) fn response(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let message = self.read();
            if message["id"] == id {
                return message;
            }
            assert_eq!(message["method"], "textDocument/publishDiagnostics");
            self.diagnostics = message["params"]["diagnostics"].clone();
        }
    }

    /// Sends a request and returns its result.
    pub(crate) fn request(&mut self, method: &str, params: Value) -> Value {
        let mut response = self.response(method, params);
        assert!(response.get("error").is_none(), "{method}: {response}");
        response["result"].take()
    }

    fn read(&mut self) -> Value {
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert_ne!(
                self.output.read_line(&mut line).unwrap(),
                0,
                "the server stopped"
            );
            match line.trim_end().strip_prefix("Content-Length: ") {
                Some(number) => length = number.parse().unwrap(),
                None => break,
            }
        }
        let mut body = vec![0; length];
        self.output.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    pub(crate) fn open(&mut self, uri: &str, language: &str, text: &str) {
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": language, "version": 1, "text": text}}),
        );
    }

    pub(crate) fn change(&mut self, uri: &str, changes: Value) {
        self.version += 1;
        self.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": self.version}, "contentChanges": changes}),
        );
    }

    /// Sends a request with a position in a document.
    pub(crate) fn at(&mut self, method: &str, uri: &str, position: &Value) -> Value {
        self.request(
            method,
            json!({
                "textDocument": {"uri": uri},
                "position": position,
                "context": {"includeDeclaration": true},
            }),
        )
    }

    /// Sends a rename and returns the full response.
    pub(crate) fn rename(&mut self, uri: &str, position: &Value, name: &str) -> Value {
        self.response(
            "textDocument/rename",
            json!({"textDocument": {"uri": uri}, "position": position, "newName": name}),
        )
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        assert_eq!(self.request("shutdown", Value::Null), Value::Null);
        self.notify("exit", Value::Null);
        self.input = None;
        assert_eq!(self.server.take().unwrap().join().unwrap(), 0);
    }
}

/// A folder that the test deletes at its end.
pub(crate) struct Folder(pub(crate) PathBuf);

impl Folder {
    pub(crate) fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("weavon-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    /// Writes a file and returns its URI.
    pub(crate) fn write(&self, name: &str, text: &str) -> String {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        uri(&path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn uri(path: &Path) -> String {
    let path = path
        .to_str()
        .unwrap()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23");
    if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    }
}

/// Returns the LSP position, in UTF-16 units, of the start of `needle`.
pub(crate) fn position(text: &str, needle: &str) -> Value {
    let at = text.find(needle).unwrap();
    let start = text[..at].rfind('\n').map_or(0, |at| at + 1);
    json!({
        "line": text[..at].matches('\n').count(),
        "character": text[start..at].encode_utf16().count(),
    })
}

/// Applies LSP text edits to a text, from the last edit to the first.
pub(crate) fn apply(text: &str, edits: &Value) -> String {
    let offset = |position: &Value| {
        let line = position["line"].as_u64().unwrap() as usize;
        let units = position["character"].as_u64().unwrap() as usize;
        let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        let mut count = 0;
        let column = text[start..].char_indices().find(|(_, c)| {
            let found = count == units;
            count += c.len_utf16();
            found
        });
        start + column.map_or(text.len() - start, |(at, _)| at)
    };
    let mut edits: Vec<(usize, usize, &str)> = edits
        .as_array()
        .unwrap()
        .iter()
        .map(|edit| {
            let range = &edit["range"];
            let new_text = edit["newText"].as_str().unwrap();
            (offset(&range["start"]), offset(&range["end"]), new_text)
        })
        .collect();
    edits.sort_unstable();
    let mut out = text.to_owned();
    for (start, end, new_text) in edits.into_iter().rev() {
        out.replace_range(start..end, new_text);
    }
    out
}
