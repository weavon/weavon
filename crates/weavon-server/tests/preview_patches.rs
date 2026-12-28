//! The preview after an edit, for a client that applies patches.
//!
//! Each test keeps a copy of the page as such a client does, and compares the
//! copy with the page of a preview that renders the full document.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed step stops the test with a panic"
)]

use std::collections::HashSet;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use weavon_ast::json::{JsonKind, JsonValue, parse_value};
use weavon_server::preview::{PreviewConfig, PreviewFormat, PreviewHandle, start_preview};
use weavon_server::ws;

fn preview() -> PreviewHandle {
    start_preview(PreviewConfig {
        input: None,
        from: None,
        format: PreviewFormat::Html,
        addr: "127.0.0.1:0".to_owned(),
    })
    .unwrap()
}

fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
    let mut raw = String::new();
    stream
        .take(MAX_PREVIEW_BYTES + 1)
        .read_to_string(&mut raw)
        .unwrap();
    assert!(
        raw.len() as u64 <= MAX_PREVIEW_BYTES,
        "oversized preview response"
    );
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    body.to_owned()
}

const MAX_PREVIEW_BYTES: u64 = 16 * 1024 * 1024;
const MASK: [u8; 4] = [0x37, 0xFA, 0x21, 0x3D];

fn preview_json(text: &str) -> Value {
    fn convert(value: JsonValue<'_>) -> Value {
        match value.kind() {
            JsonKind::Null => Value::Null,
            JsonKind::Bool(flag) => Value::Bool(flag),
            JsonKind::Number(number) => Value::Number(number.parse().unwrap()),
            JsonKind::String(text) => Value::from(text),
            JsonKind::Array => Value::Array(value.items().map(convert).collect()),
            JsonKind::Object => Value::Object(
                value
                    .entries()
                    .map(|(key, item)| (key.to_owned(), convert(item)))
                    .collect(),
            ),
        }
    }

    let tape = parse_value(text, 16).expect("invalid preview JSON");
    convert(tape.root())
}

struct Socket(TcpStream);

impl Socket {
    fn open(addr: SocketAddr, path: &str) -> Self {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        Socket(stream)
    }

    fn message(&mut self) -> Value {
        loop {
            let message = self.any_message();
            if message["type"] != "connected" {
                return message;
            }
        }
    }

    fn any_message(&mut self) -> Value {
        loop {
            let (opcode, payload) = self.frame();
            match opcode {
                ws::TEXT => return preview_json(std::str::from_utf8(&payload).unwrap()),
                ws::PING => self.pong(&payload),
                _ => assert_eq!(opcode, ws::PONG, "an opcode the preview does not send"),
            }
        }
    }

    fn pong(&mut self, payload: &[u8]) {
        self.send(ws::PONG, payload);
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) {
        let mut frame = vec![0x80 | opcode, 0x80 | u8::try_from(payload.len()).unwrap()];
        frame.extend(MASK);
        frame.extend(payload.iter().zip(MASK.iter().cycle()).map(|(a, b)| a ^ b));
        self.0.write_all(&frame).unwrap();
    }

    fn frame(&mut self) -> (u8, Vec<u8>) {
        let mut head = [0; 2];
        self.0.read_exact(&mut head).unwrap();
        let extra = match head[1] & 0x7F {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let mut bytes = [0; 8];
        self.0.read_exact(&mut bytes[8 - extra..]).unwrap();
        let len = if extra == 0 {
            u64::from(head[1] & 0x7F)
        } else {
            u64::from_be_bytes(bytes)
        };
        assert!(len <= MAX_PREVIEW_BYTES, "oversized preview frame: {len}");
        let mut payload = vec![0; usize::try_from(len).unwrap()];
        self.0.read_exact(&mut payload).unwrap();
        (head[0] & 0x0F, payload)
    }
}

#[test]
fn a_client_answers_a_ping_and_waits_for_the_next_message() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = Socket(TcpStream::connect(listener.local_addr().unwrap()).unwrap());
    let (mut server, _) = listener.accept().unwrap();
    for payload in [&b""[..], b"ping"] {
        ws::write_frame(&mut server, ws::PING, payload).unwrap();
    }
    ws::write_frame(&mut server, ws::TEXT, br#"{"type":"reload"}"#).unwrap();
    assert_eq!(client.any_message(), json!({"type": "reload"}));
    for payload in [&b""[..], b"ping"] {
        let answer = ws::read_message(&mut server, 125).unwrap();
        assert_eq!(answer, (ws::PONG, payload.to_vec()));
    }
}

const LINE: &str = " data-source-line=\"";

fn tag_at(page: &str, line: &Value) -> usize {
    let attribute = format!("{LINE}{line}\"");
    let at = page.find(&attribute).expect("an element with the line");
    page[..at].rfind('<').unwrap()
}

fn shift_lines(html: &str, delta: i64) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(at) = [
        "data-source-line=\"",
        "data-source-line-end=\"",
        "data-wv-line=\"",
    ]
    .iter()
    .filter_map(|name| rest.find(name).map(|at| at + name.len()))
    .min()
    {
        let len = rest[at..].find('"').unwrap();
        let line: i64 = rest[at..at + len].parse().unwrap();
        out.push_str(&rest[..at]);
        out.push_str(&(line + delta).to_string());
        rest = &rest[at + len..];
    }
    out + rest
}

struct Client {
    handle: PreviewHandle,
    socket: Socket,
    page: String,
    extension: &'static str,
    steps: Vec<Value>,
}

impl Client {
    fn open(extension: &'static str, text: &str) -> Self {
        let handle = preview();
        handle.update(&format!("doc.{extension}"), text);
        let addr = handle.local_addr();
        Client {
            socket: Socket::open(addr, "/ws?patch"),
            page: get(addr, "/content"),
            handle,
            extension,
            steps: Vec::new(),
        }
    }

    fn update(&mut self, text: &str) -> bool {
        let (is_patch, differences) = self.compare(text);
        assert!(differences.is_empty(), "{differences:#?}\n{text}");
        is_patch
    }

    fn compare(&mut self, text: &str) -> (bool, Vec<String>) {
        self.handle.update(&format!("doc.{}", self.extension), text);
        let message = self.socket.message();
        let addr = self.handle.local_addr();
        let is_patch = message["type"] == "patch";
        let before = self.page.clone();
        if is_patch {
            let from = tag_at(&self.page, &message["from"]);
            let until = match &message["until"] {
                Value::Null => self.page.len(),
                line => tag_at(&self.page, line),
            };
            let after = shift_lines(&self.page[until..], message["delta"].as_i64().unwrap());
            self.page = [
                &self.page[..from],
                message["html"].as_str().unwrap(),
                &after,
            ]
            .concat();
        } else {
            assert_eq!(message["type"], "reload");
            self.page = get(addr, "/content");
        }
        assert_eq!(message["version"], self.handle.version());
        let new = preview();
        new.update(&format!("doc.{}", self.extension), text);
        let full = new.local_addr();
        let blocks = |addr| preview_json(&get(addr, "/sourcemap"))["blocks"].clone();
        let page = get(full, "/content");
        self.steps
            .push(json!({"before": before, "message": message, "after": page}));
        let mut differences = Vec::new();
        for (place, shown) in [("client", &self.page), ("server", &get(addr, "/content"))] {
            if *shown != page {
                differences.push(format!("in the {place}: {shown}\nin a full render: {page}"));
            }
        }
        let (shown, all) = (blocks(addr), blocks(full));
        if shown != all {
            differences.push(format!("source map: {shown}\nin a full render: {all}"));
        }
        (is_patch, differences)
    }
}

const MARKDOWN: &str = "---\ntitle: Book\n---\n\nIntroduction of the book.\n\n# First\n\nOne *plain* paragraph.\nIt has two lines.\n\n- item one\n- item two\n\nA paragraph with a [link][site] and `code`.\n\nSome code follows.\n\n```python\nx = 1\ny = 2\n```\n\n## Second\n\nAnother paragraph, see [First].\n\nMore code follows.\n\n```rust\nfn main() {}\n```\n\nA table follows.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nThe text of a note.[^n]\n\n[^n]: The note.\n\n[site]: https://example.org\n\n# Last\n\nThe last paragraph.\n";

const TYPST: &str = "#let name = \"Weavon\"\n\n= First <first>\n\nOne _plain_ paragraph.\nIt has two lines.\n\n- item one\n- item two\n\nThe name is #name here.\n\n```python\nx = 1\ny = 2\n```\n\n== Second\n\nAnother paragraph, see @first.\n\n```rust\nfn main() {}\n```\n\nSome $x^2$ math.\n\n= Last\n\nThe last paragraph.\n";

const LATEX: &str = "\\documentclass{article}\n\\newcommand{\\name}{Weavon}\n\\begin{document}\n\n\\section{First}\\label{first}\n\nOne \\emph{plain} paragraph.\nIt has two lines.\n\n\\begin{itemize}\n\\item item one\n\\item item two\n\\end{itemize}\n\nThe name is \\name{} here.\n\n\\begin{verbatim}\nx = 1\n\\end{verbatim}\n\n\\subsection{Second}\n\nAnother paragraph, see \\ref{first}.\n\nSome $x^2$ math.\n\n\\section{Last}\n\nThe last paragraph.\n\n\\end{document}\n";

type Edit<'a> = (&'a str, &'a str, bool);

fn check(extension: &'static str, document: &str, edits: &[Edit<'_>]) {
    for (old, new, is_patch) in edits {
        let changed = document.replacen(old, new, 1);
        assert_ne!(changed, document, "{old:?} is not in the document");
        let mut client = Client::open(extension, document);
        assert_eq!(client.update(&changed), *is_patch, "{old:?} to {new:?}");
        client.update(document);
    }
}

#[test]
fn a_markdown_edit_gives_the_page_of_a_full_render() {
    check(
        "md",
        MARKDOWN,
        &[
            ("One *plain*", "One very *plain*", true),
            ("Introduction of", "A long introduction of", true),
            ("two lines.", "two lines.\nNow three.", true),
            (
                "two lines.\n\n",
                "two lines.\n\nA new **paragraph**.\n\n",
                true,
            ),
            ("- item two\n", "- item two\n- item three\n", true),
            ("- item one\n- item two\n\n", "", true),
            ("A table follows.\n\n", "", true),
            ("x = 1", "x = 100", true),
            ("fn main() {}", "fn main() {\n}", true),
            ("The last", "The very last", false),
            ("| 1 | 2 |", "| 1 | 3 |", true),
            ("# First", "# Primary", false),
            ("## Second", "### Second", false),
            ("title: Book", "title: Novel", false),
            ("The note.", "The changed note.", false),
            ("a note.[^n]", "a note.", false),
            ("https://example.org", "https://example.com", false),
            ("see [First]", "see [Last]", false),
            ("Some code follows.", "Code of [Last] follows.", false),
            ("Another paragraph", "[site]", false),
            ("A table follows.", "A <b>table</b> follows.", false),
            ("Another paragraph", "```\nAnother paragraph", false),
            ("Another paragraph", "<!-- Another paragraph", false),
            ("Another paragraph", "<div>\n\nAnother paragraph", false),
            ("Another paragraph", "[^n] Another paragraph", false),
            ("```rust\nfn main() {}\n```\n\n", "", false),
            ("A table follows.", "# Last", false),
            ("A table follows.", "[A]: https://example.org", false),
        ],
    );
}

#[test]
fn an_edit_beside_raw_html_loads_the_page() {
    check(
        "md",
        "# Title\n\nSome <b>bold text.\n\nMore text.\n\nThe end.\n",
        &[("Some", "Much", false), ("The end", "An end", true)],
    );
}

#[test]
fn an_edit_at_the_end_of_a_document_gives_the_page_of_a_full_render() {
    let markdown = "# Title\n\nSome text.\n\nThe last paragraph.\n";
    let last: &[Edit<'_>] = &[
        ("The last", "The very last", true),
        ("The last paragraph.\n", "", true),
        ("last paragraph.\n", "last paragraph.\n\nOne more.\n", true),
        ("last paragraph.\n", "last paragraph.\n\n\n", true),
        ("last paragraph.\n", "last paragraph.", true),
        ("Some text.\n\nThe last paragraph.\n", "", true),
    ];
    check("md", markdown, last);
    check(
        "md",
        &markdown
            .replace('\n', "\r\n")
            .replace("last paragraph.\r\n", "last paragraph.\n"),
        &last[..1],
    );
    let latex = "\\documentclass{article}\n\\begin{document}\n\nSome text.\n\nThe last paragraph.\n\n\\end{document}\n";
    check(
        "tex",
        latex,
        &[
            ("The last", "The very last", true),
            ("The last paragraph.\n\n", "", false),
            ("Some text.\n\n", "", false),
        ],
    );
}

#[test]
fn a_typst_edit_gives_the_page_of_a_full_render() {
    check(
        "typ",
        TYPST,
        &[
            ("One _plain_", "One very _plain_", true),
            (
                "two lines.\n\n",
                "two lines.\n\nA new *paragraph*.\n\n",
                true,
            ),
            ("- item two\n", "- item two\n- item three\n", true),
            ("Some $x^2$ math.\n\n", "", true),
            ("The last", "The very last", true),
            ("The name is", "The full name is", true),
            ("\"Weavon\"", "\"Preview\"", false),
            ("= First", "= Primary", false),
            ("<first>", "<other>", false),
            ("Another paragraph", "Another #name paragraph", false),
            ("Another paragraph", "#let name = \"Other\"", false),
            ("Another paragraph", "/* Another paragraph", false),
            ("Another paragraph", "Another $ paragraph", false),
        ],
    );
}

#[test]
fn a_latex_edit_gives_the_page_of_a_full_render() {
    check(
        "tex",
        LATEX,
        &[
            ("One \\emph{plain}", "One very \\emph{plain}", true),
            (
                "two lines.\n\n",
                "two lines.\n\nA \\textbf{new} paragraph.\n\n",
                true,
            ),
            (
                "\\item item two\n",
                "\\item item two\n\\item item three\n",
                true,
            ),
            ("Some $x^2$ math.\n\n", "", true),
            ("The last", "The very last", true),
            ("The name is", "The full name is", true),
            ("{Weavon}", "{Preview}", false),
            ("\\section{First}", "\\section{Primary}", false),
            ("\\label{first}", "\\label{other}", false),
            ("Another paragraph", "\\renewcommand{\\name}{Other}", false),
            ("Another paragraph", "Another { paragraph", false),
            (
                "Another paragraph",
                "Another\\footnote{Note.} paragraph",
                false,
            ),
            ("Another paragraph", "\\begin{quote} Another", false),
        ],
    );
}

struct Case {
    name: &'static str,
    extension: &'static str,
    document: String,
    edit: (&'static str, &'static str),
}

fn latex(name: &'static str, definition: &str, new: &'static str) -> Case {
    Case {
        name,
        extension: "tex",
        document: format!(
            "\\documentclass{{article}}\n\\begin{{document}}\n\n\\section{{One}}\\label{{s1}}\n\n{definition}\n\nIntro.\n\n\\section{{Two}}\n\nPlain word here.\n\n\\section{{Three}}\n\nEnd.\n\n\\end{{document}}\n"
        ),
        edit: ("word here", new),
    }
}

fn typst(name: &'static str, rule: &str, new: &'static str) -> Case {
    Case {
        name,
        extension: "typ",
        document: format!(
            "= First\n\n{rule}\n\nIntro.\n\n= Second\n\nPlain text here.\n\n= Third\n\nEnd.\n"
        ),
        edit: ("Plain text here.", new),
    }
}

fn markdown(
    name: &'static str,
    text: &str,
    rest: &str,
    edit: (&'static str, &'static str),
) -> Case {
    Case {
        name,
        extension: "md",
        document: format!("# First\n\nIntro.\n\n# Second\n\n{text}\n\n# Third\n\nEnd.\n{rest}"),
        edit,
    }
}

/// Documents that change `\emph` in a group of more than one paragraph. Most of
/// them have a `}` before the change that does not close the group.
fn group_cases() -> Vec<Case> {
    const RENEW: &str = "\\renewcommand{\\emph}[1]{HI #1}";
    let quote = "\\begin{quote}\nQ.\n\\end{quote}";
    let new = "\\newcommand{\\emph}[1]{HI #1}\n\nText.";
    let mut groups = vec![
        (
            "comment before a quotation",
            "",
            format!("Some % }}\n\n{{\n\n{quote}\n\n{RENEW}"),
        ),
        (
            "comment before a new command",
            "",
            format!("Some % }}\n\n{{\n\n\\section{{A}}\n\n{new}"),
        ),
    ];
    for (name, preamble, text) in [
        ("comment", "", "Some % }"),
        ("escape", "", "Some \\}"),
        ("verbatim", "", "\\begin{verbatim}\n}\n\\end{verbatim}"),
        (
            "lstlisting",
            "",
            "\\begin{lstlisting}\n}\n\\end{lstlisting}",
        ),
        ("alltt", "", "\\begin{alltt}\n}\n\\end{alltt}"),
        ("verb", "", "Some \\verb|}| text"),
        ("verb with a star", "", "Some \\verb*+}+ text"),
        ("lstinline", "", "Some \\lstinline[language=C]|}| text"),
        ("mintinline", "", "Some \\mintinline{c}|}| text"),
        (
            "address with a percent sign",
            "",
            "See \\href{a%b}{c%}\n} text",
        ),
        ("condition", "", "Some \\iffalse } \\fi text"),
        ("character code", "", "Some \\char`\\} text"),
        ("stray brace", "", "Some } text"),
        (
            "own verbatim argument",
            "\\NewDocumentCommand{\\code}{v}{#1}",
            "Some \\code|}| text",
        ),
        (
            "own environment",
            "\\lstnewenvironment{py}{}{}",
            "\\begin{py}\n}\n\\end{py}",
        ),
        (
            "lstinline with a bracket in an option",
            "",
            "Some \\lstinline[morekeywords={]a}]|}| text",
        ),
        (
            "lstinline with a star and a bracket in an option",
            "",
            "Some \\lstinline*[morekeywords={]a}]|}| text",
        ),
        (
            "mintinline with a bracket in an option",
            "",
            "Some \\mintinline[foo={]a}]{c}|}| text",
        ),
        (
            "mintinline with a star and a bracket in an option",
            "",
            "Some \\mintinline*[foo={]a}]{c}|}| text",
        ),
        ("verb with tabs", "", "Some \\verb\t}\t text"),
        ("verb with a star and tabs", "", "Some \\verb*\t}\t text"),
        ("verb with U+00A0", "", "Some \\verb\u{a0}}\u{a0} text"),
        ("verb with U+2003", "", "Some \\verb\u{2003}}\u{2003} text"),
        ("verb with U+000C", "", "Some \\verb\u{c}}\u{c} text"),
        ("verb with U+000B", "", "Some \\verb\u{b}}\u{b} text"),
        ("verb with U+0085", "", "Some \\verb\u{85}}\u{85} text"),
        ("verb with U+3000", "", "Some \\verb\u{3000}}\u{3000} text"),
        ("lstinline after a tab", "", "Some \\lstinline\t|}| text"),
    ] {
        groups.extend([
            (
                name,
                preamble,
                format!("{text}\n\n{{\n\n\\section{{A}}\n\n{RENEW}"),
            ),
            (
                name,
                preamble,
                format!("{{\n\n{text}\n\n\\section{{A}}\n\n{RENEW}"),
            ),
            (
                name,
                preamble,
                format!("{{\n{text}\n\n\\section{{A}}\n\n{RENEW}"),
            ),
            (
                name,
                preamble,
                format!("{{\n\n\\section{{A}}\n\n{text}\n\n\\section{{B}}\n\n{RENEW}"),
            ),
            (name, preamble, format!("{{\n\n{text}\n\n{RENEW}")),
        ]);
    }
    for open in ["\\bgroup", "Some { \\begingroup a }"] {
        let text = format!("{open}\n\n\\section{{A}}\n\n{RENEW}");
        groups.push(("group that a command starts", "", text));
    }
    for (name, preamble, open) in [
        ("letter after a command", "", "\\bgroup a \\egroup\u{e9}"),
        (
            "colon in a command",
            "\\ExplSyntaxOn",
            "\\bgroup a \\egroup:x",
        ),
        (
            "command that starts a group",
            "\\newcommand{\\op}{\\bgroup}",
            "\\op",
        ),
        ("name of an open brace", "\\let\\op={", "\\op"),
        ("name of a group command", "\\let\\op\\bgroup", "\\op"),
    ] {
        let text = format!("{open}\n\n\\section{{A}}\n\n{RENEW}");
        groups.push((name, preamble, text));
    }
    let long_code = format!("{{ \\verb|{}}}|", "x".repeat(9000));
    let text = format!("{long_code}\n\n\\section{{A}}\n\n{RENEW}");
    groups.push(("long verb", "", text));
    let case = |name, preamble: &str, text: &str, end: &str| {
        let mut case = latex(name, text, "\\emph{word} here");
        case.document = case
            .document
            .replace("Intro.\n", &format!("Intro.\n\n{end}\n"))
            .replace(
                "\\begin{document}",
                &format!("{preamble}\n\\begin{{document}}"),
            );
        case
    };
    let mut cases: Vec<_> = groups
        .into_iter()
        .map(|(name, preamble, text)| case(name, preamble, &text, "}"))
        .collect();
    for (start, end) in [
        ("\\begin{sloppypar}", "\\end{sloppypar}"),
        ("\\begin {sloppypar}", "\\end{sloppypar}"),
        (
            "\\begin{sloppypar}\n\\iffalse\n\\end{sloppypar}\n\\fi",
            "\\end{sloppypar}",
        ),
        (
            "\\let\\start\\begin\n\\start{sloppypar}",
            "\\end{sloppypar}",
        ),
        ("\\begin{obeylines}", "\\end{obeylines}"),
    ] {
        for text in [
            format!("{start}\n\n\\section{{A}}\n\n{RENEW}"),
            format!("{start}\n\nText.\n\n\\section{{A}}\n\n{RENEW}"),
            format!("{start}\n\n{RENEW}\n\n\\section{{A}}"),
        ] {
            cases.push(case(start, "", &text, end));
        }
    }
    cases.push(case(
        "command that starts an environment",
        "\\newcommand{\\op}{\\begin{sloppypar}}",
        &format!("\\op\n\n\\section{{A}}\n\n{RENEW}"),
        "\\end{sloppypar}",
    ));
    for (name, lead) in [
        (
            "verbatim preamble",
            "{\nUse \\verb@\\documentclass@ and \\verb|\\begin{document}|.",
        ),
        (
            "verbatim class and start in a comment",
            "{\nUse \\verb|\\documentclass| and \\verb@x@. % \\begin{document}",
        ),
        (
            "class in a condition",
            "\\iffalse\n\\documentclass{article}\n\\fi\n{\n\\verb x % \\begin{document}",
        ),
        (
            "class in a condition after a package",
            "\\RequirePackage{a} \\iffalse\n\\documentclass{article}\n\\fi\n{\n\\verb x % \\begin{document}",
        ),
        (
            "class in an equation",
            "$a\n\\documentclass{article}$\n{\n\\verb x % \\begin{document}",
        ),
        (
            "class in an argument",
            "\\newcommand{\\x}{\n\\documentclass{article}\n}\n{\n\\verb x % \\begin{document}",
        ),
        (
            "class with a longer name",
            "\\documentclassx{article}\n{\n\\verb x % \\begin{document}",
        ),
    ] {
        cases.push(Case {
            name,
            extension: "tex",
            document: format!(
                "{lead}\n\n\\section{{A}}\n\n{RENEW}\n\nText.\n\n}}\n\n\\section{{B}}\n\nPlain word here.\n\n\\section{{C}}\n\nEnd.\n"
            ),
            edit: ("word here", "\\emph{word} here"),
        });
    }
    cases
}

fn cases() -> Vec<Case> {
    const EMPH: &str = "\\emph{word} here";
    const SITE: &str = "\n[site]: https://example.org\n\n[pic]: https://example.org/p.png\n";
    let mut cases = vec![
        latex("emph", "\\renewcommand{\\emph}[1]{HI #1}", EMPH),
        latex(
            "textbf",
            "\\renewcommand{\\textbf}[1]{HI #1}",
            "\\textbf{word} here",
        ),
        latex(
            "textit",
            "\\renewcommand{\\textit}[1]{HI #1}",
            "\\textit{word} here",
        ),
        latex(
            "textrm",
            "\\renewcommand{\\textrm}[1]{HI #1}",
            "\\textrm{word} here",
        ),
        latex(
            "textsc",
            "\\renewcommand{\\textsc}[1]{HI #1}",
            "\\textsc{word} here",
        ),
        latex(
            "textsf",
            "\\renewcommand{\\textsf}[1]{HI #1}",
            "\\textsf{word} here",
        ),
        latex(
            "texttt",
            "\\renewcommand{\\texttt}[1]{HI #1}",
            "\\texttt{word} here",
        ),
        latex(
            "underline",
            "\\renewcommand{\\underline}[1]{HI #1}",
            "\\underline{word} here",
        ),
        latex(
            "href",
            "\\renewcommand{\\href}[2]{HI #2 (#1)}",
            "\\href{https://example.com}{word} here",
        ),
        latex(
            "url",
            "\\renewcommand{\\url}[1]{HI #1}",
            "\\url{https://example.com} here",
        ),
        latex("dots", "\\renewcommand{\\dots}{ELLIPSIS}", "\\dots here"),
        latex("ldots", "\\renewcommand{\\ldots}{ELLIPSIS}", "\\ldots here"),
        latex("item", "\\renewcommand{\\item}{ITEM!}", "\\item word here"),
        latex(
            "emph with a note",
            "\\renewcommand{\\emph}[1]{#1\\footnote{BOOM}}",
            EMPH,
        ),
        latex(
            "emph with a reference",
            "\\renewcommand{\\emph}[1]{\\ref{s1} #1}",
            EMPH,
        ),
        latex("let", "\\let\\emph\\textbf", EMPH),
        latex("def", "\\def\\emph#1{REPLACED:#1}", EMPH),
        latex("global def", "\\global\\def\\emph#1{HI #1}", EMPH),
        latex(
            "RenewDocumentCommand",
            "\\RenewDocumentCommand{\\emph}{m}{HI #1}",
            EMPH,
        ),
        latex(
            "DeclareDocumentCommand",
            "\\DeclareDocumentCommand{\\emph}{m}{HI #1}",
            EMPH,
        ),
        latex(
            "DeclareRobustCommand",
            "\\DeclareRobustCommand{\\emph}[1]{HI #1}",
            EMPH,
        ),
        latex(
            "RenewCommandCopy",
            "\\RenewCommandCopy{\\emph}{\\textbf}",
            EMPH,
        ),
        latex("tilde", "\\def~{TILDE}", "word~here"),
        typst("show", "#show \"magic\": [BOOM]", "Plain magic here."),
        typst(
            "show strong",
            "#show \"magic\": strong",
            "Plain magic here.",
        ),
        typst(
            "set smartquote",
            "#set smartquote(enabled: false)",
            "Plain \"text\" here.",
        ),
        typst("set enum", "#set enum(numbering: \"a)\")", "+ one\n+ two"),
        typst(
            "an assignment between the marks of a raw block in math",
            "#let s = \"nope\"\n\nA $```$ #(s = \"magic\") $```$ b.\n\nTwo.\n\n#show s: [BOOM]",
            "Plain magic here.",
        ),
        markdown(
            "code to link",
            "Alpha `[site]` here.",
            SITE,
            ("`[site]`", "[site]"),
        ),
        markdown(
            "code to heading",
            "Alpha `[First]` here.",
            "",
            ("`[First]`", "[First]"),
        ),
        markdown(
            "code to image",
            "Alpha `![pic]` here.",
            SITE,
            ("`![pic]`", "![pic]"),
        ),
        markdown(
            "code to collapsed link",
            "Alpha `[site][]` here.",
            SITE,
            ("`[site][]`", "[site][]"),
        ),
        markdown(
            "attribute to link",
            "Alpha [x](https://a.org \"[site]\") here.",
            SITE,
            ("[x](https://a.org \"[site]\")", "[site]"),
        ),
        markdown(
            "escape to heading",
            "Alpha \\[First\\] here.",
            "",
            ("\\[First\\]", "[First]"),
        ),
        markdown(
            "math to heading",
            "Alpha $x [First] y$ here.",
            "",
            ("$x [First] y$", "x [First] y"),
        ),
        markdown(
            "math block to heading",
            "Alpha.\n\n$$\nx [First] y\n$$",
            "",
            ("$$\nx [First] y\n$$", "x [First] y"),
        ),
        markdown(
            "entity to heading",
            "Alpha &#91;First] here.",
            "",
            ("&#91;First]", "[First]"),
        ),
        markdown(
            "image text to link",
            "Alpha ![see site](p.png) here.",
            SITE,
            ("see site", "see [site]"),
        ),
        markdown(
            "heading of the part to link",
            "Alpha.",
            "\n[second]: https://example.org\n",
            ("Alpha.", "See [Second]."),
        ),
        markdown(
            "text that is not a link",
            "Alpha.",
            "\n[second]: https://example.org\n",
            ("Alpha.", "See [Second](a b c)."),
        ),
        markdown(
            "source line of the user",
            "Alpha.\n\n[Gamma]{data-source-line=\"99\"}",
            "",
            ("Intro.", "Intro.\n\nMore."),
        ),
        markdown(
            "wv line of the user",
            "Alpha.\n\n::: {data-wv-line=\"50\"}\nGamma\n:::",
            "",
            ("Intro.", "Intro.\n\nMore."),
        ),
        markdown(
            "source line of the edit",
            "Alpha.",
            "",
            ("Alpha.", "[Alpha]{source-line=\"99\"}."),
        ),
    ];
    const WORD: &str = "Plain magic here.";
    for (name, rules, text) in [
        (
            "selector that a block changes",
            "#let s = \"nope\"\n\nOne.\n\n#{ s = \"magic\" }\n\nTwo.\n\n#show s: [BOOM]",
            WORD,
        ),
        (
            "selector that a group changes",
            "#let s = \"nope\"\n\nOne.\n\n#(s = \"magic\")\n\nTwo.\n\n#show s: [BOOM]",
            WORD,
        ),
        (
            "selector that a condition changes",
            "#let s = \"nope\"\n\nOne.\n\n#if true { s = \"magic\" }\n\nTwo.\n\n#show s: [BOOM]",
            WORD,
        ),
        (
            "selector that grows",
            "#let s = \"mag\"\n\nOne.\n\n#(s += \"ic\")\n\nTwo.\n\n#show s: [BOOM]",
            WORD,
        ),
        (
            "changed replacement",
            "#let r = [SAFE]\n\nOne.\n\n#{ r = [BOOM] }\n\nTwo.\n\n#show \"magic\": r",
            WORD,
        ),
        (
            "changed quotation marks",
            "#let q = true\n\nOne.\n\n#{ q = false }\n\nTwo.\n\n#set smartquote(enabled: q)",
            "Plain \"text\" here.",
        ),
        (
            "changed numbers of a list",
            "#let fmt = \"1.\"\n\nOne.\n\n#{ fmt = \"a)\" }\n\nTwo.\n\n#set enum(numbering: fmt)",
            "+ one\n+ two",
        ),
        (
            "changed dictionary",
            "#let d = (k: \"nope\")\n\nOne.\n\n#{ d.insert(\"k\", \"magic\") }\n\nTwo.\n\n#show d.k: [BOOM]",
            WORD,
        ),
        (
            "changed array",
            "#let a = (\"nope\",)\n\nOne.\n\n#{ a.push(\"magic\") }\n\nTwo.\n\n#show a.last(): [BOOM]",
            WORD,
        ),
        (
            "changed selector of strong text",
            "#let s = \"nope\"\n\nOne.\n\n#{ s = \"magic\" }\n\nTwo.\n\n#show s: strong",
            WORD,
        ),
        (
            "call that changes an array",
            "#let a = (\"magic\", \"nope\")\n\nOne.\n\n#a.pop()\n\nTwo.\n\n#show a.last(): [BOOM]",
            WORD,
        ),
        (
            "change in the content of a call",
            "#let s = \"nope\"\n\nOne #emph[two #(s = \"magic\")].\n\nTwo.\n\n#show s: [BOOM]",
            WORD,
        ),
        (
            "change in a loop",
            "#let s = \"nope\"\n\nOne.\n\n#for x in (\"a\", \"magic\") { s = x }\n\nTwo.\n\n#show s: [BOOM]",
            WORD,
        ),
        (
            "assignment after a comment",
            "#let s = \"nope\"\n\nOne.\n\n#(s /*\n*/ = \"magic\")\n\nTwo.\n\n#show s: [BOOM]",
            WORD,
        ),
        (
            "set in a group",
            "#(set enum(numbering: \"a)\"))",
            "+ one\n+ two",
        ),
        ("show in a group", "#(show \"magic\": [BOOM])", WORD),
        (
            "set in a condition",
            "#if set enum(numbering: \"a)\") { }",
            "+ one\n+ two",
        ),
        (
            "function with a set rule",
            "#let setup() = set enum(numbering: \"a)\")\n\nOne.\n\n#setup()",
            "+ one\n+ two",
        ),
        (
            "function with a set rule after a comment",
            "#let setup() = // The numbers\n  set enum(numbering: \"a)\")\n\nOne.\n\n#setup()",
            "+ one\n+ two",
        ),
        (
            "function with a show rule",
            "#let setup = () => show \"magic\": [BOOM]\n\nOne.\n\n#setup()",
            WORD,
        ),
        (
            "function of a block with a set rule",
            "#let setup = { () => set enum(numbering: \"a)\") }\n\nOne.\n\n#setup()",
            "+ one\n+ two",
        ),
        (
            "heading rule with a set rule",
            "#show heading: it => set enum(numbering: \"a)\")",
            "+ one\n+ two",
        ),
    ] {
        cases.push(typst(name, rules, text));
    }
    for (name, rules, text) in [
        (
            "emph with a condition",
            "\\newif\\ifbig\n\\renewcommand{\\emph}[1]{\\ifbig BOOM\\else #1\\fi}\n\nOne.\n\n\\bigtrue\n\nTwo.",
            EMPH,
        ),
        (
            "emph with a switch",
            "\\newtoggle{big}\n\\renewcommand{\\emph}[1]{\\iftoggle{big}{BOOM}{#1}}\n\nOne.\n\n\\toggletrue{big}\n\nTwo.",
            EMPH,
        ),
        (
            "emph with a counter",
            "\\newcounter{c}\n\\renewcommand{\\emph}[1]{\\arabic{c} #1}\n\nOne.\n\n\\setcounter{c}{7}\n\nTwo.",
            EMPH,
        ),
        (
            "emph with the value of a counter",
            "\\newcounter{c}\n\\renewcommand{\\emph}[1]{\\ifnum\\value{c}=1 BOOM\\else #1\\fi}\n\nOne.\n\n\\setcounter{c}{1}\n\nTwo.",
            EMPH,
        ),
        ("short verb", "\\MakeShortVerb{\\|}", "|word| here"),
        ("obeylines", "\\obeylines", "word\nhere"),
    ] {
        cases.push(latex(name, rules, text));
    }
    for (name, code) in [
        ("identifier of code", "[Alpha]{id=cb1 title=\"a-b\"}"),
        ("identifier of a code line", "[Alpha]{id=cb1-1}"),
    ] {
        let block = "```{.python .numberLines}\nx = 1\n```";
        let mut case = markdown(name, "Alpha.", "", ("Alpha.", code));
        case.document = case
            .document
            .replace("Intro.", block)
            .replace("Alpha.", &format!("Alpha.\n\n{block}"));
        cases.push(case);
    }
    cases.extend([
        Case {
            name: "emph in a fragment",
            extension: "tex",
            document: "\\section{One}\n\n\\renewcommand{\\emph}[1]{BIG #1}\n\n\\section{Two}\n\nPlain word here.\n\n\\section{Three}\n\nEnd.\n".to_owned(),
            edit: ("word here", EMPH),
        },
        Case {
            name: "macro of the preamble that defines emph",
            extension: "tex",
            document: "\\documentclass{article}\n\\newcommand{\\setup}{\\renewcommand{\\emph}[1]{HI ##1}}\n\\begin{document}\n\n\\section{One}\n\n\\setup\n\nIntro.\n\n\\section{Two}\n\nPlain word here.\n\n\\end{document}\n".to_owned(),
            edit: ("word here", EMPH),
        },
        Case {
            name: "definition in a group of more paragraphs",
            extension: "tex",
            document: "\\section{One}\n\n{\n\n\\renewcommand{\\emph}[1]{HI #1}\n\nIntro.\n\n}\n\n\\section{Two}\n\nPlain word here.\n\n\\section{Three}\n\nEnd.\n".to_owned(),
            edit: ("word here", EMPH),
        },
        Case {
            name: "copy of a definition command",
            extension: "tex",
            document: "\\documentclass{article}\n\\let\\change\\renewcommand\n\\begin{document}\n\n\\section{One}\n\n\\change{\\emph}[1]{HI #1}\n\nIntro.\n\n\\section{Two}\n\nPlain word here.\n\n\\end{document}\n".to_owned(),
            edit: ("word here", EMPH),
        },
        Case {
            name: "emph that compares its text",
            extension: "tex",
            document: "\\section{One}\n\n\\renewcommand{\\emph}[1]{\\ifstrequal{#1}{a test}{HI}{\\textit{#1}}}\n\n\\section{Two}\n\nPlain \\emph{a word} here.\n\n\\section{Three}\n\nEnd.\n".to_owned(),
            edit: ("a word}", "a test}"),
        },
        Case {
            name: "assignment",
            extension: "typ",
            document: "#let count = 1\n\n= One\n\n#{ count = 2 }\n\nIntro.\n\n= Two\n\nThe count is #count.\n".to_owned(),
            edit: ("count = 2", "count = 3"),
        },
        Case {
            name: "assignment on more lines",
            extension: "typ",
            document: "#let count = 1\n\n= One\n\n#(\n  count = 2\n)\n\nIntro.\n\n= Two\n\nThe count is #count.\n".to_owned(),
            edit: ("count = 2", "count = 3"),
        },
        Case {
            name: "argument of a call that changes a dictionary",
            extension: "typ",
            document: "#let d = (k: \"nope\")\n\n= One\n\n#d.insert(\"k\", \"first\")\n\nIntro.\n\n= Two\n\nThe value is #d.k.\n".to_owned(),
            edit: ("\"first\"", "\"other\""),
        },
        Case {
            name: "assignment in the arguments of a call",
            extension: "typ",
            document: "#let count = 1\n\n= One\n\n#text(\n  count = 2\n)\n\nIntro.\n\n= Two\n\nThe count is #count.\n".to_owned(),
            edit: ("count = 2", "count = 3"),
        },
        Case {
            name: "strong text after an open mark",
            extension: "typ",
            document: "Some *open text.\n\nPlain text here.\n\nEnd.\n".to_owned(),
            edit: ("Plain text here.", "Plain *strong* text here."),
        },
        Case {
            name: "mark in a word after an open mark",
            extension: "typ",
            document: "Some *open text.\n\nPlain text here.\n\nEnd.\n".to_owned(),
            edit: ("Plain text here.", "Plain a*b here."),
        },
        Case {
            name: "mark that a later part closes",
            extension: "typ",
            document: "Intro.\n\nPlain text here.\n\nSome *strong* text.\n\nEnd.\n".to_owned(),
            edit: ("text here", "*text here"),
        },
        Case {
            name: "show in a block of more paragraphs",
            extension: "typ",
            document: "= First\n\n#[\n\nIntro.\n\n#show \"magic\": [BOOM]\n\nMore.\n\n]\n\n= Second\n\nPlain text here.\n\n= Third\n\nEnd.\n".to_owned(),
            edit: ("Plain text here.", "Plain magic here."),
        },
        Case {
            name: "show after a paragraph",
            extension: "typ",
            document: "Intro paragraph.\n\n#show \"magic\": [BOOM]\n\nSecond intro.\n\nThird paragraph.\n".to_owned(),
            edit: ("Third paragraph", "Third magic paragraph"),
        },
        Case {
            name: "code to link in the last part",
            extension: "md",
            document: "# First\n\nAlpha `[site]` here.\n\nBeta.\n\n[site]: https://example.org\n".to_owned(),
            edit: ("`[site]`", "[site]"),
        },
    ]);
    for (name, text) in [
        ("line comment before a block", "Some // ]"),
        ("comment before a block", "Some /* ] */ text"),
        ("escape before a block", "Some \\] text"),
        ("raw text before a block", "Some `]` text"),
        ("string before a block", "Some #\"]\" text"),
    ] {
        let block = "#[\n\nIntro.\n\n#show \"magic\": [BOOM]\n\nMore.\n\n]";
        cases.push(typst(name, &format!("{text}\n\n{block}"), WORD));
    }
    cases.extend(group_cases());
    cases
}

#[test]
fn an_edit_that_gets_its_meaning_from_a_different_part_gives_the_page_of_a_full_render() {
    let failed: Vec<String> = cases()
        .into_iter()
        .filter_map(|case| {
            let (old, new) = case.edit;
            let changed = case.document.replacen(old, new, 1);
            assert_ne!(changed, case.document, "{}", case.name);
            let mut client = Client::open(case.extension, &case.document);
            let (is_patch, differences) = client.compare(&changed);
            (!differences.is_empty()).then(|| {
                let kind = if is_patch { "patch" } else { "reload" };
                format!(
                    "{} {} ({kind}): {differences:#?}",
                    case.extension, case.name
                )
            })
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} cases:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn a_definition_in_the_body_keeps_the_patches_that_it_cannot_change() {
    let latex = "\\documentclass{article}\n\\begin{document}\n\n\\section{One}\n\nFirst text.\n\n\\section{Two}\n\n\\renewcommand{\\emph}[1]{HI #1}\n\nSecond text.\n\n\\section{Three}\n\nThird text.\n\n\\section{Four}\n\nThe end.\n\n\\end{document}\n";
    check(
        "tex",
        latex,
        &[
            ("First text", "First \\emph{new} text", true),
            ("Third text", "Third new text", true),
            ("Third text", "Third \\emph{new} text", true),
        ],
    );
    for text in [
        "Some % }",
        "Some % {",
        "The set $\\{ x \\}$ and \\{",
        "Some \\verb|{| and \\url{https://example.org/a%20b}",
        "Some \\verb\t{\t and \\verb*|{| and \\nolinkurl{a%b}",
        "Some \\lstinline[morekeywords={]a}]|{| and \\mintinline{c}|{|",
        "See \\href{https://example.org/a%20b}{\\textbf{this}} page",
        "\\begin{verbatim}\nint f() {\n\n}\n}\n\\end{verbatim}",
        "{\\small Some \\textbf{text}} % the end",
    ] {
        check(
            "tex",
            &latex.replace("First text.", text),
            &[("Third text", "Third \\emph{new} text", true)],
        );
    }
    let class = "\\documentclass{article}";
    let start = "\\begin{document}";
    let long = "\\newcommand{\\note}[1]{First.\n\n#1}";
    let equation = "\\newcommand{\\be}{\\begin{equation}}";
    let options = "% Options\n\\PassOptionsToPackage{unicode}{hyperref}\n\n\\RequirePackage{x}\n";
    for (before, after) in [
        ("", long),
        ("", equation),
        (options, long),
        (options, equation),
        ("\\makeatletter\n\\makeatother\n", ""),
    ] {
        let preamble = format!("{before}{class}\n{after}\n{start}");
        check(
            "tex",
            &latex.replace(&format!("{class}\n{start}"), &preamble),
            &[("Third text", "Third new text", true)],
        );
    }
    let typst = "= One\n\nFirst text.\n\n= Two\n\n#show \"new\": [BOOM]\n\nSecond text.\n\n= Three\n\nThird text.\n";
    check(
        "typ",
        typst,
        &[
            ("First text", "First new text", true),
            ("Third text", "Third new text", true),
        ],
    );
    let document = typst.replace("First text.", "First #\"[\" text. // [");
    check("typ", &document, &[("Third text", "Third new text", true)]);
}

#[test]
fn an_edit_of_a_long_typst_document_with_rules_is_a_patch() {
    let mut document = "// Show the names.\n#let name = \"Weavon\"\n#let count = 0\n#let conf(doc) = {\n  set text(size: 11pt)\n  show raw: set text(size: 9pt)\n  doc\n}\n#set enum(numbering: \"a)\")\n#show heading: set text(blue)\n#show \"magic\": strong\n\n".to_owned();
    for n in 0.. {
        if document.len() > 200 << 10 {
            break;
        }
        document += &format!(
            "== Section {n}\n\nParagraph {n} of #name shows a #link(\"https://example.org/{n}\")[link].\n\nText {n} has *strong* words.\n\nSome #emph[words] follow.\n\n+ one of {n}\n+ two of {n}\n\n"
        );
        if n % 50 == 0 {
            document += "#{ count += 1 }\n\n";
        }
    }
    let document = document + "The count is #count.\n";
    check(
        "typ",
        &document,
        &[
            ("Text 3 has", "Text 3 has magic and", true),
            ("Text 300 has", "Text 300 has magic and", true),
            ("one of 601\n", "one of 601\n+ more\n", true),
            ("count += 1", "count += 2", false),
        ],
    );
}

#[test]
fn an_edit_of_a_paragraph_with_a_link_or_of_code_with_brackets_is_a_patch() {
    let document = "# One\n\nA [link](https://example.org) here.\n\nA list [sic] of words.\n\n```python\nx[0] = 1\n```\n\nThe end.\n";
    check(
        "md",
        document,
        &[
            ("here.", "over here.", true),
            ("x[0] = 1", "x[1] = 1", true),
            ("The end", "An end", true),
            ("A list", "One list", true),
            ("[sic]", "[so]", false),
        ],
    );
}

fn node(test: &str, steps: &[Value]) {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/preview_client.mjs");
    let file = std::env::temp_dir().join(format!("weavon-preview-{test}-{}", std::process::id()));
    std::fs::write(&file, Value::from(steps).to_string()).unwrap();
    let run = Command::new("node")
        .args(["--test", "--test-reporter=tap"])
        .arg(script)
        .env("WEAVON_PREVIEW_STEPS", &file)
        .output();
    std::fs::remove_file(&file).unwrap();
    match run {
        Err(error) if error.kind() == ErrorKind::NotFound => eprintln!("skipped: no Node.js"),
        run => {
            let run = run.unwrap();
            let report = String::from_utf8_lossy(&run.stdout);
            assert!(run.status.success(), "{report}");
        }
    }
}

#[test]
fn the_client_script_shows_the_page_of_a_full_render() {
    let mut steps = Vec::new();
    for case in cases() {
        let (old, new) = case.edit;
        let mut client = Client::open(case.extension, &case.document);
        client.compare(&case.document.replacen(old, new, 1));
        steps.append(&mut client.steps);
    }
    for (extension, document, old, new) in [
        ("md", MARKDOWN, "One *plain*", "One very *plain*"),
        (
            "md",
            MARKDOWN,
            "two lines.",
            "two lines.\n\nA new paragraph.",
        ),
        ("md", MARKDOWN, "- item one\n- item two\n\n", ""),
        ("typ", TYPST, "two lines.", "two lines.\n\nA new paragraph."),
        (
            "typ",
            TYPST,
            "The last paragraph.\n",
            "The last.\n\nOne more.\n",
        ),
        ("tex", LATEX, "two lines.", "two lines.\n\nA new paragraph."),
        ("tex", LATEX, "Some $x^2$ math.\n\n", ""),
    ] {
        let mut client = Client::open(extension, document);
        let is_patch = client.update(&document.replacen(old, new, 1));
        assert!(is_patch, "{old:?} to {new:?}");
        steps.append(&mut client.steps);
    }
    node("client", &steps);
}

#[test]
fn a_query_selects_patches_or_reloads() {
    let handle = preview();
    let addr = handle.local_addr();
    let text = |count| format!("# One\n\nParagraph {count}.\n\nThe end.\n");
    handle.update("doc.md", &text(0));
    for (count, (path, expected)) in [
        ("/ws?patch", "patch"),
        ("/ws?patch=1", "patch"),
        ("/ws?patch=true", "patch"),
        ("/ws?PATCH", "patch"),
        ("/ws?Patch=TRUE", "patch"),
        ("/ws?foo=1&patch", "patch"),
        ("/ws", "reload"),
        ("/ws?patch=0", "reload"),
        ("/ws?patch=false", "reload"),
        ("/ws?patches", "reload"),
        ("/ws?patch=", "reload"),
        ("/ws?patch=yes", "reload"),
        ("/ws?patch=%31", "patch"),
        ("/ws?%70atch=tr%75e", "patch"),
        ("/ws?patch=0&patch=1", "patch"),
        ("/ws?patch=1&patch=0", "reload"),
        ("/ws?patch&patch=0", "reload"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut socket = Socket::open(addr, path);
        handle.update("doc.md", &text(count + 1));
        assert_eq!(socket.message()["type"], expected, "{path}");
    }
}

#[test]
fn a_client_that_asks_for_patches_first_gets_the_version_and_the_server() {
    let first = preview();
    first.update("doc.md", MARKDOWN);
    let connected = |handle: &PreviewHandle| {
        let mut socket = Socket::open(handle.local_addr(), "/ws?patch");
        socket
            .0
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        socket.any_message()
    };
    let message = connected(&first);
    assert_eq!(message["type"], "connected");
    assert_eq!(message["version"], 1);
    assert!(message["server"].is_string(), "{message}");
    assert_eq!(connected(&first), message);
}

#[test]
fn servers_that_start_in_a_row_have_different_names() {
    const STARTS: usize = 100;
    let handles: Vec<PreviewHandle> = (0..STARTS).map(|_| preview()).collect();
    let names: HashSet<String> = handles
        .iter()
        .map(|handle| {
            let mut socket = Socket::open(handle.local_addr(), "/ws?patch");
            socket.any_message()["server"].to_string()
        })
        .collect();
    assert_eq!(names.len(), STARTS);
}

#[test]
fn a_page_that_the_client_script_loads_holds_its_version() {
    let handle = preview();
    handle.update("doc.md", "Some text.\n");
    let page = get(handle.local_addr(), "/content");
    assert!(page.starts_with("<p "), "{page}");
    assert_eq!(
        get(handle.local_addr(), "/content?v=1"),
        format!("<meta name=\"weavon-version\" content=\"1\">{page}")
    );
    for path in [
        "/content?v=",
        "/content?v",
        "/content?v=1&v=",
        "/content?v=x",
        "/content?v=+1",
        "/content?v=%2B1",
        "/content?v=-1",
        "/content?v=1.0",
    ] {
        assert_eq!(get(handle.local_addr(), path), page, "{path}");
    }
}

#[test]
fn an_edit_that_closes_an_earlier_tag_or_comment_gives_the_page_of_a_full_render() {
    for (start, end) in [
        ("<!-- open", "-->"),
        ("<div class", ">"),
        ("<div class=\"a", "\">"),
        ("Text <b title='a", "'>"),
    ] {
        let document = format!("{start} words\n\nMiddle.\n\nNow here.\n\nLast words.\n");
        for new in [end.to_owned(), format!("Now {end} here.")] {
            Client::open("md", &document).update(&document.replace("Now here.", &new));
        }
    }
    let document = "<b title=\"a words\n\nNow here.\n\nThen a > b.\n\nLast words.\n";
    Client::open("md", document).update(&document.replace("words\n\nNow", "words\"\n\nNow"));
    for (start, end) in [
        ("<b title='a", "'>"),
        ("<!-- open", "-->"),
        ("<?pi", "?>"),
        ("<div class=\"a", "\">"),
        ("<div class", ">"),
        ("</div", ">"),
        ("<span class=\"a", "\">"),
        ("<script type=\"x", "\">"),
    ] {
        for count in 0..=4 {
            let escape = "\\".repeat(count);
            let document =
                format!("Text {escape}{start} words\n\nMiddle.\n\nNow here.\n\nLast words.\n");
            check(
                "md",
                &document,
                &[("Now here.", &format!("Now {end} here."), count % 2 == 1)],
            );
        }
        for text in [
            format!("Text ![{start}](a.png) words"),
            format!("Text^[{start}] words"),
            format!("Text \\foo{{{start}}} words"),
            format!("Text `{start}` ![{start}](a.png) words"),
            format!("Text `\\`\\\\{start} words"),
            format!("Text ${start}$ words"),
            format!("Text ``{start}` words"),
        ] {
            let document = format!("{text}\n\nMiddle.\n\nNow here.\n\nLast words.\n");
            Client::open("md", &document)
                .update(&document.replace("Now here.", &format!("Now {end} here.")));
        }
    }
    let code = "Here `<b title='a` and $a<b$ and `\\\\<b` hold.\n\n```c\nif (a <b) {} // <!-- <?pi\n```\n\nNow here.\n\nLast words.\n";
    check("md", code, &[("Now here.", "Now '> here.", true)]);
    let document = "Here a < b and Vec\\<T> hold.\n\nNow here.\n\nLast words.\n";
    check("md", document, &[("Now here.", "Now a > b here.", true)]);
}

#[test]
fn an_edit_that_ends_an_earlier_tag_with_mixed_quotation_marks_gives_the_page_of_a_full_render() {
    let mut texts = Vec::new();
    for tag in [
        "<b", "<div", "<span", "<script", "<style", "<a", "</div", "\\\\<b",
    ] {
        texts.push(format!("Text {tag} x=a'b\" c='d> words"));
        texts.push(format!("Text {tag} x=a\"b' c=\"d> words"));
    }
    texts.extend(
        [
            "\u{4e2d}\u{6587} <b x=a'b\" c='d> words",
            "Text <b x=a'b\" c='d> e",
            "Text <b x=a' b=\"c'd> words",
            "Text <b x=a\" b='c\"d> words",
            "Text <b x=a' b=c\" d='e> words",
            "Text <b x=a\" b=c' d=\"e> words",
            "Text <b y= x=\"a c=\" d> words",
            "Text <b/x='a> words",
            "Text <\u{e9} title='a words",
            "Text <code>&lt;b x</code> and <b title='a words",
            "\\newcommand{\\x}{a<b}\n\nText $\\x$ and <b title='a words",
        ]
        .map(str::to_owned),
    );
    let failed: Vec<String> = texts
        .iter()
        .flat_map(|text| [(text, "'>"), (text, "\">")])
        .filter_map(|(text, end)| {
            let document = format!("{text}\n\nMiddle.\n\nNow here.\n\nLast words.\n");
            let changed = document.replace("Now here.", &format!("Now {end} here."));
            let (_, differences) = Client::open("md", &document).compare(&changed);
            (!differences.is_empty()).then(|| format!("{text:?} {end}: {differences:#?}"))
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} texts:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn an_edit_after_a_complete_tag_is_a_patch() {
    for text in [
        "Text <img src=\"a.png\" alt='b' width=50%> words",
        "Text <a href=\"https://example.org/a>b\">it's</a> words",
        "Text <br/> and <input disabled> it's",
        "<img\n  src=\"a.png\"\n  alt=\"b\">",
        "See <https://example.org/Zorn's_lemma> and $x<y$ and $a <b$",
        "<!-- it's a \"comment\" -->\n\nText",
    ] {
        let document = format!("{text}\n\nNow here.\n\nLast words.\n");
        check("md", &document, &[("Now here.", "Now '> \"> here.", true)]);
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % limit
    }
}

fn check_random_edits(extension: &'static str, document: &str, pieces: &[&str], seed: u64) {
    const STEPS: usize = 100;
    let mut random = Random(seed);
    let mut text = document.to_owned();
    let mut client = Client::open(extension, &text);
    let mut patches = 0;
    let piece = |random: &mut Random| {
        let count = if random.below(2) == 0 {
            2
        } else {
            pieces.len()
        };
        pieces[random.below(count)].to_owned()
    };
    for step in 0..STEPS {
        if step % 10 == 0 {
            text = document.to_owned();
            client.update(&text);
        }
        let mut stanzas: Vec<String> = text.split("\n\n").map(str::to_owned).collect();
        let at = random.below(stanzas.len());
        match random.below(6) {
            0 if stanzas.len() > 8 => {
                stanzas.remove(at);
            }
            1 => stanzas.insert(at, piece(&mut random)),
            2 => stanzas[at] = piece(&mut random),
            3 => {
                let to = random.below(stanzas.len());
                stanzas.swap(at, to);
            }
            _ => {
                let places: Vec<usize> = stanzas[at]
                    .match_indices(' ')
                    .map(|(place, _)| place)
                    .collect();
                if !places.is_empty() {
                    let place = places[random.below(places.len())];
                    stanzas[at].insert_str(place, " word");
                }
            }
        }
        let changed = stanzas.join("\n\n");
        if changed != text {
            patches += usize::from(client.update(&changed));
            text = changed;
        }
    }
    assert!(patches > STEPS / 8, "{patches} patches");
}

#[test]
fn random_markdown_edits_give_the_page_of_a_full_render() {
    let pieces = [
        "A new paragraph with words.",
        "Some **strong** text, $a + b$ and `code`.",
        "## Second",
        "Setext\n======",
        "1. one\n2. two",
        "- a\n\n    more of a",
        "    indented code",
        "> A quotation\n> on two lines",
        "```python\ndef f(x):\n    return x\n```",
        "```\nplain code",
        "---",
        "--- ---\na   b\n--- ---",
        "Term\n:   Definition",
        ":   Definition",
        "Table: A caption",
        "| A | B |\n|---|---|\n| 1 | 2 |",
        "![A picture](a.png)",
        "::: note",
        ":::",
        "<div class=\"a\">",
        "</div>",
        "<!-- a comment",
        "end of a comment -->",
        "See [First], [site] and [this][site].",
        "[First]: https://example.net",
        "# A title {#custom}",
        "A [span]{#first .note} and a [mark]{.x}.",
        "`<b>raw</b>`{=html} text",
        "```{.python #cb1}\nx = 1\n```",
        "Text with a note.^[An inline note.]",
        "Again a note.[^n]",
        "[^n]: Another note.",
        "(@) An example",
        "* * *",
        "\\newcommand{\\name}{x}",
        "Use $\\name$ here.",
        "Ends with a backslash\\",
        "Ünïcödé “text” — ok.",
    ];
    for seed in 1..=2 {
        check_random_edits("md", MARKDOWN, &pieces, seed);
    }
}

#[test]
fn random_typst_edits_give_the_page_of_a_full_render() {
    let pieces = [
        "A new paragraph with words.",
        "Some *strong* text, $a + b$ and `code`.",
        "== Second",
        "+ one\n+ two",
        "/ Term: Definition",
        "```python\ndef f(x):\n    return x\n```",
        "#quote[A quotation]",
        "#block[\nAn open block",
        "]",
        "/* a comment",
        "end of a comment */",
        "// a comment",
        "$ x = 1 $",
        "Open $ math",
        "#let name = \"Other\"",
        "Use #name here.",
        "See @first.",
        "= Label <other>",
        "#footnote[A note]",
        "#figure(table([a]), caption: [A caption])",
        "#set heading(numbering: \"1.\")",
    ];
    for seed in 1..=2 {
        check_random_edits("typ", TYPST, &pieces, seed);
    }
}

#[test]
fn random_latex_edits_give_the_page_of_a_full_render() {
    let pieces = [
        "A new paragraph with words.",
        "Some \\textbf{strong} text, $a + b$ and \\texttt{code}.",
        "\\subsection{Second}",
        "\\begin{enumerate}\n\\item one\n\\item two\n\\end{enumerate}",
        "\\begin{quote}\nA quotation\n\\end{quote}",
        "\\begin{quote}",
        "\\end{quote}",
        "\\begin{lstlisting}[language=Python]\nx = 1\n\\end{lstlisting}",
        "% a comment",
        "Words % a comment",
        "\\newcommand{\\other}{x}",
        "Use \\name{} and \\other{} here.",
        "See \\ref{first} and \\ref{eq}.",
        "\\begin{equation}\\label{eq}\nx = 1\n\\end{equation}",
        "Text\\footnote{A note.} here.",
        "\\cite{key}",
        "\\bfseries Bold to the end",
        "An open { group",
        "A closed } group",
        "\\begin{table}\\caption{A caption}\\begin{tabular}{l}a\\end{tabular}\\end{table}",
        "\\appendix",
    ];
    for seed in 1..=2 {
        check_random_edits("tex", LATEX, &pieces, seed);
    }
}

#[test]
fn a_client_that_does_not_ask_for_patches_gets_a_reload() {
    let handle = preview();
    handle.update("doc.md", MARKDOWN);
    let mut socket = Socket::open(handle.local_addr(), "/ws");
    handle.update(
        "doc.md",
        &MARKDOWN.replace("One *plain*", "One very *plain*"),
    );
    let message = socket.any_message();
    assert_eq!(message["type"], "reload");
    assert_eq!(message["version"], 2);
    assert!(get(handle.local_addr(), "/content").contains("One very "));
}

#[test]
fn a_document_that_reads_a_file_shows_a_change_of_the_file() {
    let folder = std::env::temp_dir().join(format!("weavon-preview-reads-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let part = folder.join("part.tex");
    std::fs::write(&part, "The first text.\n").unwrap();
    let name = folder.join("doc.tex").to_string_lossy().into_owned();
    let text = format!(
        "Plain words here.\n\n\\input{{{}}}\n\nMore words.\n",
        part.display()
    );
    let handle = preview();
    handle.update(&name, &text);
    let before = get(handle.local_addr(), "/content");
    std::fs::write(&part, "The second text.\n").unwrap();
    handle.update(&name, &text.replace("Plain words", "Plain new words"));
    let after = get(handle.local_addr(), "/content");
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(before.contains("The first text."), "{before}");
    assert!(after.contains("The second text."), "{after}");
}

#[test]
fn a_block_after_windows_line_ends_has_its_source_line() {
    let handle = preview();
    handle.update(
        "doc.md",
        "# Title\r\n\r\nSome text.\r\n\r\nThe last paragraph.\r\n",
    );
    let page = get(handle.local_addr(), "/content");
    let last = "<p data-source-line=\"5\" data-source-line-end=\"5\">The last";
    assert!(page.contains(last), "{page}");
}

#[test]
fn the_page_and_its_header_have_the_same_version() {
    let handle = preview();
    for count in 1..4 {
        handle.update("doc.md", &format!("Paragraph {count}.\n"));
        let mut stream = TcpStream::connect(handle.local_addr()).unwrap();
        write!(stream, "GET /content HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        assert!(
            raw.contains(&format!("Server-Timing: v;dur={count}\r\n")),
            "{raw}"
        );
        assert!(raw.contains(&format!("Paragraph {count}.")), "{raw}");
    }
}

#[test]
fn a_client_gets_only_the_positions_of_a_different_client() {
    let handle = preview();
    let addr = handle.local_addr();
    let mut sender = Socket::open(addr, "/ws?patch");
    let mut receiver = Socket::open(addr, "/ws?patch");
    for socket in [&mut sender, &mut receiver] {
        assert_eq!(socket.any_message()["type"], "connected");
    }
    for ignored in [
        "{\"type\":\"scroll\" NOT VALID JSON \0",
        r#"{"type":"scroll""#,
        r#"{"type":"scroll"}"#,
        r#"{"type":"scroll","line":0}"#,
        r#"{"type":"scroll","line":"3"}"#,
        r#"{"type":"scroll","line":3,"endLine":2}"#,
        r#"{"type":"scroll","line":3,"file":7}"#,
        r#"{"type":"scroll","line":3} {}"#,
        r#"{"type":"scroll","line":3,"type":"reload","version":99}"#,
        r#"{"type":"cursor","line":-1}"#,
        r#"{"type":"cursor","line":3,"jump":"yes"}"#,
        r#"{"type":"reload","version":99}"#,
        r#"[{"type":"scroll","line":3}]"#,
        "3",
    ] {
        sender.send(ws::TEXT, ignored.as_bytes());
        let position = json!({"type": "scroll", "line": 5});
        sender.send(ws::TEXT, position.to_string().as_bytes());
        assert_eq!(receiver.any_message(), position, "after {ignored}");
    }
    for position in [
        json!({"type": "scroll", "line": 3, "endLine": 4, "file": "doc.md"}),
        json!({"type": "cursor", "line": 3, "source": "preview", "jump": true}),
    ] {
        sender.send(ws::TEXT, position.to_string().as_bytes());
        assert_eq!(receiver.any_message(), position);
    }
}

#[test]
fn a_client_that_does_not_read_delays_no_other_client() {
    const EDITS: u64 = 240;
    let preview = preview();
    let addr = preview.local_addr();
    let text = |edit: u64| {
        let long = format!("edit{edit} words ").repeat(1_800);
        format!("# Title\n\nintro\n\n{long}\n\nend\n")
    };
    preview.update("doc.md", &text(0));
    let silent = ["/ws?patch", "/ws?patch", "/events?patch"].map(|path| {
        let mut stream = TcpStream::connect(addr).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )
        .unwrap();
        stream.read_exact(&mut [0; 16]).unwrap();
        stream
    });
    let mut reader = Socket::open(addr, "/ws?patch");
    let mut slowest = Duration::ZERO;
    for edit in 1..=EDITS {
        let started = Instant::now();
        preview.update("doc.md", &text(edit));
        let message = reader.message();
        slowest = slowest.max(started.elapsed());
        assert_eq!(message["version"], preview.version());
        assert!(
            message["html"]
                .as_str()
                .is_some_and(|html| html.contains(&format!("edit{edit} "))),
            "edit {edit} gives no patch"
        );
    }
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(slowest < Duration::from_secs(9), "{slowest:?}");
    }

    // The server closes a client that has too much text to read.
    for mut stream in silent {
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let end = std::io::copy(&mut stream, &mut std::io::sink());
        let is_open = end.is_err_and(|error| {
            matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
        });
        assert!(!is_open, "the stream stays open");
    }
}

fn watch(input: &Path) -> PreviewHandle {
    start_preview(PreviewConfig {
        input: Some(input.to_owned()),
        from: None,
        format: PreviewFormat::Html,
        addr: "127.0.0.1:0".to_owned(),
    })
    .unwrap()
}

/// Returns each different page until a page contains `text` or the time ends.
fn pages_until(preview: &PreviewHandle, text: &str) -> Vec<String> {
    let end = Instant::now() + Duration::from_secs(20);
    let mut pages = Vec::new();
    while Instant::now() < end {
        let page = get(preview.local_addr(), "/content");
        let is_last = page.contains(text);
        if pages.last() != Some(&page) {
            pages.push(page);
        }
        if is_last {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pages
}

fn shows(preview: &PreviewHandle, text: &str) -> bool {
    pages_until(preview, text)
        .last()
        .is_some_and(|page| page.contains(text))
}

#[cfg(unix)]
#[test]
fn a_pipe_in_place_of_the_input_does_not_stop_later_updates() {
    let folder = std::env::temp_dir().join(format!("weavon-preview-pipe-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let input = folder.join("doc.md");
    let replace_input = |new: &str| std::fs::rename(folder.join(new), &input).unwrap();
    std::fs::write(&input, "first\n").unwrap();
    std::fs::write(folder.join("new.md"), "second\n").unwrap();
    let made = Command::new("mkfifo").arg(folder.join("pipe")).status();
    assert!(made.unwrap().success());

    let preview = watch(&input);
    assert!(shows(&preview, "first"));
    replace_input("pipe");
    let shows_error = shows(&preview, "not a regular file");
    replace_input("new.md");
    let shows_new_text = shows(&preview, "second");
    std::fs::remove_dir_all(&folder).unwrap();
    if !(shows_error && shows_new_text) {
        // A watcher that waits for the pipe never ends, and a drop waits for it.
        std::mem::forget(preview);
        panic!("error: {shows_error}, new text: {shows_new_text}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_input_shows_no_text_of_its_target() {
    let base = std::env::temp_dir().join(format!("weavon-preview-link-{}", std::process::id()));
    let folder = base.join("folder");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(base.join("outside.md"), "secret\n").unwrap();
    let input = folder.join("doc.md");
    std::fs::write(&input, "first\n").unwrap();
    let preview = watch(&input);
    assert!(shows(&preview, "first"));
    for (target, new_text) in [
        (base.join("outside.md"), "second"),
        ("../outside.md".into(), "third"),
        ("/etc/passwd".into(), "fourth"),
    ] {
        std::os::unix::fs::symlink(&target, folder.join("link")).unwrap();
        std::fs::rename(folder.join("link"), &input).unwrap();
        let pages = pages_until(&preview, "wv-error");
        assert!(
            pages.last().is_some_and(|page| page.contains("wv-error")),
            "{}: {pages:?}",
            target.display()
        );
        for text in ["secret", "root:"] {
            assert!(!pages.concat().contains(text), "{pages:?}");
        }
        std::fs::write(folder.join("new.md"), new_text).unwrap();
        std::fs::rename(folder.join("new.md"), &input).unwrap();
        let pages = pages_until(&preview, new_text);
        assert!(
            pages.last().is_some_and(|page| page.contains(new_text)),
            "{pages:?}"
        );
    }
    drop(preview);
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn an_input_above_the_size_limit_shows_an_error() {
    const LIMIT: u64 = 64 << 20;
    let folder = std::env::temp_dir().join(format!("weavon-preview-size-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let input = folder.join("doc.md");
    std::fs::File::create(&input)
        .unwrap()
        .set_len(LIMIT + 1)
        .unwrap();
    let preview = watch(&input);
    let page = get(preview.local_addr(), "/content");
    std::fs::write(&input, "small\n").unwrap();
    let shows_new_text = shows(&preview, "small");
    drop(preview);
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(
        page.contains("the file is larger than 67108864 bytes"),
        "{page:.200}"
    );
    assert!(shows_new_text);
}
