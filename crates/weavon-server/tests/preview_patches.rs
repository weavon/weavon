//! The preview after an edit, for a client that applies patches.
//!
//! Each test keeps a copy of the page as such a client does, and compares the
//! copy with the page of a preview that renders the full document.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed step stops the test with a panic"
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::Value;
use weavon_server::preview::{PreviewConfig, PreviewFormat, PreviewHandle, start_preview};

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
    stream.read_to_string(&mut raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    body.to_owned()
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
        let mut payload = vec![0; usize::try_from(len).unwrap()];
        self.0.read_exact(&mut payload).unwrap();
        serde_json::from_slice(&payload).unwrap()
    }
}

const LINE: &str = " data-source-line=\"";

/// Returns the start of the first tag with a source line.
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

/// A client that applies patches.
struct Client {
    handle: PreviewHandle,
    socket: Socket,
    page: String,
    extension: &'static str,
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
        }
    }

    /// Changes the document. Returns whether the client got a patch, after
    /// it compared its page with a full render.
    fn update(&mut self, text: &str) -> bool {
        self.handle.update(&format!("doc.{}", self.extension), text);
        let message = self.socket.message();
        let addr = self.handle.local_addr();
        let is_patch = message["type"] == "patch";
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
        // A new preview has no earlier page, so it renders the full document.
        let new = preview();
        new.update(&format!("doc.{}", self.extension), text);
        let full = new.local_addr();
        assert_eq!(self.page, get(full, "/content"), "in the client\n{text}");
        assert_eq!(get(addr, "/content"), self.page, "in the server\n{text}");
        let blocks = |addr| -> Value {
            let map: Value = serde_json::from_str(&get(addr, "/sourcemap")).unwrap();
            map["blocks"].clone()
        };
        assert_eq!(blocks(addr), blocks(full), "{text}");
        is_patch
    }
}

const MARKDOWN: &str = "---\ntitle: Book\n---\n\nIntroduction of the book.\n\n# First\n\nOne *plain* paragraph.\nIt has two lines.\n\n- item one\n- item two\n\nA paragraph with a [link][site] and `code`.\n\nSome code follows.\n\n```python\nx = 1\ny = 2\n```\n\n## Second\n\nAnother paragraph, see [First].\n\nMore code follows.\n\n```rust\nfn main() {}\n```\n\nA table follows.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nThe text of a note.[^n]\n\n[^n]: The note.\n\n[site]: https://example.org\n\n# Last\n\nThe last paragraph.\n";

const TYPST: &str = "#let name = \"Weavon\"\n\n= First <first>\n\nOne _plain_ paragraph.\nIt has two lines.\n\n- item one\n- item two\n\nThe name is #name here.\n\n```python\nx = 1\ny = 2\n```\n\n== Second\n\nAnother paragraph, see @first.\n\n```rust\nfn main() {}\n```\n\nSome $x^2$ math.\n\n= Last\n\nThe last paragraph.\n";

const LATEX: &str = "\\documentclass{article}\n\\newcommand{\\name}{Weavon}\n\\begin{document}\n\n\\section{First}\\label{first}\n\nOne \\emph{plain} paragraph.\nIt has two lines.\n\n\\begin{itemize}\n\\item item one\n\\item item two\n\\end{itemize}\n\nThe name is \\name{} here.\n\n\\begin{verbatim}\nx = 1\n\\end{verbatim}\n\n\\subsection{Second}\n\nAnother paragraph, see \\ref{first}.\n\nSome $x^2$ math.\n\n\\section{Last}\n\nThe last paragraph.\n\n\\end{document}\n";

/// An edit, and whether the client gets a patch for it.
type Edit = (&'static str, &'static str, bool);

fn check(extension: &'static str, document: &str, edits: &[Edit]) {
    for (old, new, is_patch) in edits {
        let changed = document.replacen(old, new, 1);
        assert_ne!(changed, document, "{old:?} is not in the document");
        let mut client = Client::open(extension, document);
        assert_eq!(client.update(&changed), *is_patch, "{old:?} to {new:?}");
        // The way back starts from the state that the edit left.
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
            // The notes of the document follow this paragraph.
            ("The last", "The very last", false),
            ("| 1 | 2 |", "| 1 | 3 |", true),
            ("# First", "# Primary", false),
            ("## Second", "### Second", false),
            ("title: Book", "title: Novel", false),
            ("The note.", "The changed note.", false),
            ("a note.[^n]", "a note.", false),
            ("https://example.org", "https://example.com", false),
            ("see [First]", "see [Last]", false),
            ("Another paragraph", "[site]", false),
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
fn an_edit_at_the_end_of_a_document_gives_the_page_of_a_full_render() {
    let markdown = "# Title\n\nSome text.\n\nThe last paragraph.\n";
    let last: &[Edit] = &[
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

/// The numbers of a linear congruential generator.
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

/// Changes one paragraph of the document at a time. An edit can leave a
/// document that must always render in full, so the document starts again
/// after some edits.
fn check_random_edits(extension: &'static str, document: &str, pieces: &[&str], seed: u64) {
    const STEPS: usize = 100;
    let mut random = Random(seed);
    let mut text = document.to_owned();
    let mut client = Client::open(extension, &text);
    let mut patches = 0;
    // Half of the new paragraphs are plain ones, the first in the list.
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
    let message = socket.message();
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
