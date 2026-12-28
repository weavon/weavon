# weavon

Rust document conversion library compatible with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> across Markdown,
HTML, LaTeX, DOCX, EPUB, Typst, and embedded PDF.

- [Website](https://weavon.org/)
- [Repository](https://github.com/weavon/weavon)
- [Architecture](https://github.com/weavon/weavon/blob/main/docs/ARCHITECTURE.md)
- [Native features](https://github.com/weavon/weavon/blob/main/docs/NATIVE_FEATURES.md)
- [Known differences](https://github.com/weavon/weavon/blob/main/docs/ISSUES.md)
- [Changelog](https://github.com/weavon/weavon/blob/main/CHANGELOG.md)

## Quick start

```rust
fn main() -> weavon::Result<()> {
    let html = weavon::convert("# Hello", "markdown", "html")?;
    assert_eq!(html, "<h1 id=\"hello\">Hello</h1>");
    Ok(())
}
```

Use `weavon::convert_bytes` for binary output formats such as `docx` or `epub`,
and `weavon::pipeline::convert_bytes` when you need custom reader, writer, or
compatibility options.

## Readers and writers

Use `weavon::formats` to get one reader or one writer by its format name:

```rust
use weavon::{Context, ReaderOptions, Sources, WriterOptions};

let reader = weavon::formats::text_reader("json").unwrap();
let writer = weavon::formats::writer("json").unwrap();
let mut context = Context::pure();
let input = r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[]}"#;
let doc = reader
    .read(&Sources::from_text(input), &ReaderOptions::default(), &mut context)
    .unwrap();
let output = writer.write(&doc, &WriterOptions::default(), &mut context).unwrap();
assert_eq!(output.into_bytes(), input.as_bytes());
```

## Cargo features

The default feature `all-formats` enables every Pandoc format family. Disable
default features to compile only the families you need:

```toml
[dependencies]
weavon = { version = "0.3", default-features = false, features = ["format-markdown", "format-html"] }
```

Available features include `format-markdown`, `format-html`, `format-latex`,
`format-office`, `format-epub`, `format-xml`, `format-academic`, `format-wiki`,
`format-markup`, `citeproc`, and `reader-pdf` (opt-in, not in `all-formats`).
See [docs/ARCHITECTURE.md](https://github.com/weavon/weavon/blob/main/docs/ARCHITECTURE.md)
for the complete feature table.

## License

Dual-licensed under [MIT](https://github.com/weavon/weavon/blob/main/LICENSE-MIT)
or [Apache-2.0](https://github.com/weavon/weavon/blob/main/LICENSE-APACHE).
See [THIRD_PARTY_NOTICES.md](https://github.com/weavon/weavon/blob/main/THIRD_PARTY_NOTICES.md)
for third-party attributions.
