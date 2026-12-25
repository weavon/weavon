//! Measures the time from an edit to the new content in a preview client.
//!
//! Each step adds a word, a line or a paragraph to one section of a long
//! document. The clock starts before [`PreviewHandle::update`] and stops when
//! a client holds the changed blocks. On some steps, a second preview renders
//! the same text with no earlier state, and the two pages must be equal.
//!
//! Run it with `cargo run --release -p weavon-server --example preview_latency`.
//! Add `-- --file` to write each edit to the file that the preview watches.

use std::error::Error;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use weavon_server::preview::{PreviewConfig, PreviewFormat, PreviewHandle, start_preview};
use weavon_server::ws;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const STEPS: usize = 200;
const SIZES: [usize; 3] = [50 << 10, 200 << 10, 500 << 10];

struct Syntax {
    name: &'static str,
    file: &'static str,
    head: &'static str,
    section: fn(usize) -> String,
    tail: &'static str,
}

const SYNTAXES: [Syntax; 3] = [
    Syntax {
        name: "markdown",
        file: "book.md",
        head: "---\ntitle: Book\n---\n\n",
        section: |n| {
            format!(
                "## Section {n}\n\nParagraph {n} has *emphasis*, `code` and a [link](https://example.org/{n}).\nIt continues on a second line of the source.\n\nEDIT{n}. A second paragraph has **strong** text and $x^{n}$ math.\n\n- item one of {n}\n- item two of {n}\n\n> A quotation in section {n}.\n\n```python\ndef f{n}(x):\n    return x + {n}\n```\n\n| A | B |\n|---|---|\n| {n} | two |\n\n"
            )
        },
        tail: "",
    },
    Syntax {
        name: "typst",
        file: "book.typ",
        head: "#set heading(numbering: \"1.\")\n#let name = \"Weavon\"\n\n= Book\n\n#let count = 0\n#(count += 1)\n\n",
        section: |n| {
            format!(
                "== Section {n}\n\nParagraph {n} of #name has _emphasis_, `code` and a #link(\"https://example.org/{n}\")[link].\nIt continues on a second line of the source.\n\nEDIT{n}. A second paragraph has *strong* text and $x^{n}$ math.\n\n- item one of {n}\n- item two of {n}\n\n```python\ndef f{n}(x):\n    return x + {n}\n```\n\n"
            )
        },
        tail: "",
    },
    Syntax {
        name: "latex",
        file: "book.tex",
        head: "\\documentclass{article}\n\\begin{document}\n\n",
        section: |n| {
            format!(
                "\\section{{Section {n}}}\n\nParagraph {n} has \\emph{{emphasis}}, \\texttt{{code}} and a \\href{{https://example.org/{n}}}{{link}}.\nIt continues on a second line of the source.\n\nEDIT{n}. A second paragraph has \\textbf{{strong}} text and $x^{{{n}}}$ math.\n\n\\begin{{itemize}}\n\\item item one of {n}\n\\item item two of {n}\n\\end{{itemize}}\n\n\\begin{{quote}}\nA quotation in section {n}.\n\\end{{quote}}\n\n"
            )
        },
        tail: "\\end{document}\n",
    },
];

fn preview(input: Option<PathBuf>) -> Result<PreviewHandle> {
    Ok(start_preview(PreviewConfig {
        input,
        from: None,
        format: PreviewFormat::Html,
        addr: "127.0.0.1:0".to_owned(),
    })?)
}

fn get(addr: SocketAddr, path: &str) -> Result<String> {
    let mut stream = TcpStream::connect(addr)?;
    write!(stream, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw)?;
    let (head, body) = raw.split_once("\r\n\r\n").ok_or("no response head")?;
    if !head.starts_with("HTTP/1.1 200") {
        return Err(head.to_owned().into());
    }
    Ok(body.to_owned())
}

const MASK: [u8; 4] = [0x37, 0xFA, 0x21, 0x3D];

struct Socket(TcpStream);

impl Socket {
    fn open(addr: SocketAddr, path: &str) -> Result<Self> {
        let mut stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        )?;
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        Ok(Socket(stream))
    }

    fn message(&mut self) -> Result<String> {
        loop {
            let (opcode, payload) = self.frame()?;
            match opcode {
                ws::TEXT => return Ok(String::from_utf8(payload)?),
                ws::PING => self.pong(&payload)?,
                ws::PONG => {}
                _ => {
                    return Err(format!("the preview sent a frame with the opcode {opcode}").into());
                }
            }
        }
    }

    fn pong(&mut self, payload: &[u8]) -> Result<()> {
        let mut frame = vec![0x80 | ws::PONG, 0x80 | u8::try_from(payload.len())?];
        frame.extend(MASK);
        frame.extend(payload.iter().zip(MASK.iter().cycle()).map(|(a, b)| a ^ b));
        Ok(self.0.write_all(&frame)?)
    }

    fn frame(&mut self) -> Result<(u8, Vec<u8>)> {
        let mut head = [0; 2];
        self.0.read_exact(&mut head)?;
        let len = match head[1] & 0x7F {
            126 => {
                let mut len = [0; 2];
                self.0.read_exact(&mut len)?;
                u64::from(u16::from_be_bytes(len))
            }
            127 => {
                let mut len = [0; 8];
                self.0.read_exact(&mut len)?;
                u64::from_be_bytes(len)
            }
            len => u64::from(len),
        };
        let mut payload = vec![0; usize::try_from(len)?];
        self.0.read_exact(&mut payload)?;
        Ok((head[0] & 0x0F, payload))
    }
}

fn source(syntax: &Syntax, size: usize) -> (String, usize) {
    let mut text = syntax.head.to_owned();
    let mut sections = 0;
    while text.len() < size {
        text.push_str(&(syntax.section)(sections));
        sections += 1;
    }
    text.push_str(syntax.tail);
    (text, sections)
}

fn main() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("weavon-preview-{}", std::process::id()));
    let is_watched = std::env::args().any(|arg| arg == "--file");
    std::fs::create_dir_all(&folder)?;
    println!("format    KiB  sections  steps  patches  p50 ms  p95 ms  max ms");
    for syntax in &SYNTAXES {
        for size in SIZES {
            let (mut text, sections) = source(syntax, size);
            let file = folder.join(syntax.file);
            std::fs::write(&file, &text)?;
            let handle = preview(is_watched.then(|| file.clone()))?;
            if !is_watched {
                handle.update(syntax.file, &text);
            }
            let mut socket = Socket::open(handle.local_addr(), "/ws?patch")?;
            if !socket.message()?.contains(r#""type":"connected""#) {
                return Err("no connected message".into());
            }
            let mut times = Vec::with_capacity(STEPS);
            let mut patches = 0;
            for step in 0..STEPS {
                let section = step * 7919 % sections;
                let marker = format!("EDIT{section}.");
                let word = format!("word{step}");
                let place = text.find(&marker).ok_or("no marker")?;
                let after = place + marker.len() + 1;
                match step % 3 {
                    0 => text.insert_str(after, &format!("{word} ")),
                    1 => text.insert_str(after, &format!("{word}\n")),
                    _ => text.insert_str(place, &format!("A paragraph with {word}.\n\n")),
                }
                let start = Instant::now();
                if is_watched {
                    std::fs::write(&file, &text)?;
                } else {
                    handle.update(syntax.file, &text);
                }
                let message = socket.message()?;
                let shown = if message.contains(r#""type":"patch""#) {
                    patches += 1;
                    message
                } else {
                    get(handle.local_addr(), "/content")?
                };
                times.push(start.elapsed());
                if !shown.contains(&word) {
                    return Err(format!("step {step}: the client does not have the edit").into());
                }
                if step % 20 == 0 {
                    let full = preview(None)?;
                    full.update(syntax.file, &text);
                    let page = |handle: &PreviewHandle| get(handle.local_addr(), "/content");
                    if page(&handle)? != page(&full)? {
                        return Err(format!("step {step}: the pages are not equal").into());
                    }
                }
            }
            times.sort_unstable();
            let ms = |at: usize| times[at.min(STEPS - 1)].as_secs_f64() * 1e3;
            println!(
                "{:<9} {:>3}  {:>8}  {:>5}  {:>7}  {:>6.2}  {:>6.2}  {:>6.2}",
                syntax.name,
                size >> 10,
                sections,
                STEPS,
                patches,
                ms(STEPS / 2),
                ms(STEPS * 95 / 100),
                ms(STEPS - 1),
            );
        }
    }
    std::fs::remove_dir_all(&folder)?;
    Ok(())
}
