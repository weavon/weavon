# PDF editor

This crate is the engine of the [PDF editor](https://weavon.org/pdf-reflow.html)
on weavon.org. It recovers the text and the structure of a PDF, lays the text
out again after each edit, and writes PDF and DOCX files. It runs in the
browser as WebAssembly. The `weavon` program does not contain it.

## What the editor keeps

- The editor sets the text on letter pages with one or two columns. It keeps
  headings, lists, footnotes, and tables, and writes a formula as a line of
  Unicode text.
- It uses its own fonts and leaves out images, drawings, form fields, and
  annotations. Word can break lines and pages at other places.
- A PDF embeds Arimo and DejaVu Sans, which cover Latin, Greek, Cyrillic,
  Hebrew, Arabic, and mathematical text. Chinese, Japanese, and Korean text
  uses the fonts of the PDF reader.
- A file can have up to 32 MiB and 1,024 pages. A scanned page needs OCR first.

## How it works

`src/main.rs` exports one function with an operation number and two arguments.
`site/pdf-reflow-worker.js` holds the JavaScript side of these calls.

1. A worker recovers the document and returns a packed text model. It gets
   15 seconds for the work.
2. The page opens the model in its own instance of the engine. An edit measures
   one row again and moves only the rows after it in the same chapter. A chapter
   has 8 source pages.
3. Each download runs in a new worker, which lays out the whole document again.
   It stops with an error when a column does not start where the editor shows it.

The module has no imports. The policy of the page sets `connect-src 'none'`,
and the workers inherit it, so the code that reads a document has no network
access. One more worker downloads the engine and the samples. It never gets a
document.

## Build and test

Run these commands from the repository root.

```sh
cargo test --manifest-path companions/Cargo.toml -p weavon-web-reflow --offline
python3 -B tools/site/stage_reflow.py --offline
python3 -m http.server --directory site
```

The second command writes the engine and the samples to `site/`, where Git
ignores them. The Pages workflow runs the same script before it uploads the
site. The script replaces the folders of your computer with fixed names in the
module. The same source, compiler, and folder give the same bytes. In another
folder the functions have another order, because Cargo makes their names from
the absolute path of the core crates.

To convert a file without a browser, run the program with an input and the name
of the output. It writes `copy.pdf` and `copy.docx`.

```sh
cargo run --manifest-path companions/Cargo.toml -p weavon-web-reflow -- report.pdf copy
```

[`NOTICE.md`](NOTICE.md) lists the fonts and the sample document.
