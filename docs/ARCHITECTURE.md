# Architecture

Weavon converts a document in three steps, as Pandoc does.

1. A **reader** parses the input into a document tree (`weavon_ast::Pandoc`).
2. Filters and transformations change the tree.
3. A **writer** renders the tree in the output format.

## Workspace crates

The <!-- fact:crates -->76<!-- /fact --> workspace members are in [`Cargo.toml`](../Cargo.toml). Each crate link opens its manifest and dependency list. [`adr/0006-crates.md`](adr/0006-crates.md) gives the layer of each crate and the dependencies that each layer permits, and `tools/adr/check_crates.py` checks them. The publish workflow publishes each crate except `weavon-harness` and `weavon-testkit` to crates.io (<!-- fact:crates_published_of -->74 of 76<!-- /fact -->).

### Core and library

| Crate | Role |
| --- | --- |
| [`weavon-alloc`](../crates/weavon-alloc/Cargo.toml) | Global allocator of the `weavon` program, with the count for the memory limit and the arena for one conversion, the check of the macOS functions that the program finds at their first call, and the macOS call that reads an access control list through an open folder. |
| [`weavon-ast`](../crates/weavon-ast/Cargo.toml) | Document tree, JSON codec, and tree traversal. |
| [`weavon-companion-ipc`](../crates/weavon-companion-ipc/Cargo.toml) | Bounded frames and typed sessions for Weavon companions and browser workers. |
| [`weavon-base`](../crates/weavon-base/Cargo.toml) | Resource limits, digests, JSON, XML, and document math with no dependencies and no `std`. A Deflate codec is behind the feature `deflate`, which only tests turn on. |
| [`weavon-buildutil`](../crates/weavon-buildutil/Cargo.toml) | Build-time compression helper for embedded data tables. |
| [`weavon-core`](../crates/weavon-core/Cargo.toml) | Reader and writer interfaces, conversion context, host access, hosts, and limits. |
| [`weavon-data`](../crates/weavon-data/Cargo.toml) | Embedded templates, document labels, language aliases, and citation data. |
| [`weavon-layout`](../crates/weavon-layout/Cargo.toml) | Text layout, indentation, and line wrapping. |
| [`weavon-opc-kernel`](../crates/weavon-opc-kernel/Cargo.toml) | ZIP archives, Office packages, exact XML edits, and part identities with no `std` and no system access. It copies each entry that an edit does not change byte for byte. |
| [`weavon`](../crates/weavon/Cargo.toml) | Public library, registry of document formats, Cargo format features, and batch cache. |
| [`weavon-scene`](../crates/weavon-scene/Cargo.toml) | Format-neutral layout model of a source document, its link to the document tree, and the access to it through the conversion context. |
| [`weavon-pages`](../crates/weavon-pages/Cargo.toml) | Positioned pages, page boxes, the binary page form, and a page list with a memory budget. |
| [`weavon-understand`](../crates/weavon-understand/Cargo.toml) | Reading order, headings, lists, tables, and figures of positioned pages, as a document tree with the page and the box of each block. |
| [`weavon-align`](../crates/weavon-align/Cargo.toml) | Link of a filtered document tree to the layout model of its source document. |
| [`weavon-templates`](../crates/weavon-templates/Cargo.toml) | Template parser and renderer, with pipes and partials. |

### Format readers and writers

| Crate | Role |
| --- | --- |
| [`weavon-asciidoc`](../crates/weavon-asciidoc/Cargo.toml) | AsciiDoc formats. |
| [`weavon-bibtex`](../crates/weavon-bibtex/Cargo.toml) | BibTeX, BibLaTeX, RIS, and EndNote XML bibliography formats. |
| [`weavon-commonmark`](../crates/weavon-commonmark/Cargo.toml) | Readers for CommonMark, GitHub Flavored Markdown (GFM), and CommonMark with extensions. |
| [`weavon-djot`](../crates/weavon-djot/Cargo.toml) | Djot documents. |
| [`weavon-docx`](../crates/weavon-docx/Cargo.toml) | Microsoft Word documents. |
| [`weavon-epub`](../crates/weavon-epub/Cargo.toml) | EPUB publications. |
| [`weavon-html`](../crates/weavon-html/Cargo.toml) | HTML and HTML slide writers. |
| [`weavon-html-reader`](../crates/weavon-html-reader/Cargo.toml) | HTML reader. |
| [`weavon-ipynb`](../crates/weavon-ipynb/Cargo.toml) | Jupyter notebooks. |
| [`weavon-latex`](../crates/weavon-latex/Cargo.toml) | LaTeX and Beamer writers. |
| [`weavon-latex-reader`](../crates/weavon-latex-reader/Cargo.toml) | LaTeX reader. |
| [`weavon-light`](../crates/weavon-light/Cargo.toml) | Lightweight text and outline formats, including Textile, Muse, and OPML. |
| [`weavon-markdown`](../crates/weavon-markdown/Cargo.toml) | Pandoc Markdown readers. |
| [`weavon-markdown-writer`](../crates/weavon-markdown-writer/Cargo.toml) | Markdown, CommonMark, GFM, plain text, and Markua writers. |
| [`weavon-native`](../crates/weavon-native/Cargo.toml) | Reader and writer for the Haskell text form of the document tree. |
| [`weavon-odt`](../crates/weavon-odt/Cargo.toml) | OpenDocument text formats. |
| [`weavon-office`](../crates/weavon-office/Cargo.toml) | Excel spreadsheet reader and PowerPoint presentation reader and writer. |
| [`weavon-org`](../crates/weavon-org/Cargo.toml) | Emacs Org documents. |
| [`weavon-pod`](../crates/weavon-pod/Cargo.toml) | Perl Plain Old Documentation (POD). |
| [`weavon-roff`](../crates/weavon-roff/Cargo.toml) | Roff formats, including man pages. |
| [`weavon-rst`](../crates/weavon-rst/Cargo.toml) | reStructuredText documents. |
| [`weavon-rtf`](../crates/weavon-rtf/Cargo.toml) | Rich Text Format documents. |
| [`weavon-tabular`](../crates/weavon-tabular/Cargo.toml) | Comma-separated and tab-separated tables. |
| [`weavon-tail-writers`](../crates/weavon-tail-writers/Cargo.toml) | Additional writers, including ConTeXt, Texinfo, and chunked HTML. |
| [`weavon-typst`](../crates/weavon-typst/Cargo.toml) | Typst documents. |
| [`weavon-wiki`](../crates/weavon-wiki/Cargo.toml) | Wiki formats, including MediaWiki, DokuWiki, and Jira. |
| [`weavon-xmlformats`](../crates/weavon-xmlformats/Cargo.toml) | XML formats, including DocBook, JATS, BITS, FictionBook, and TEI. |

### Conversion and service components

| Crate | Role |
| --- | --- |
| [`weavon-archive`](../crates/weavon-archive/Cargo.toml) | Bounded ZIP, XML, media, and office package helpers. |
| [`weavon-c`](../crates/weavon-c/Cargo.toml) | C ABI (`cdylib` and `staticlib`) for sandboxed in-memory conversion, diff, chunks, and lint, with the header `include/weavon.h`. |
| [`weavon-citeproc`](../crates/weavon-citeproc/Cargo.toml) | Citation Style Language (CSL) processing and CSL JSON reader and writer. |
| [`weavon-cos`](../crates/weavon-cos/Cargo.toml) | PDF objects read at random offsets with limits, cross-reference tables and streams, stream filters, and the append-only incremental writer. |
| [`weavon-folio`](../crates/weavon-folio/Cargo.toml) | Folio and Purl terminal animation for Weavon. |
| [`weavon-embed`](../crates/weavon-embed/Cargo.toml) | HTML resource embedding. |
| [`weavon-font`](../crates/weavon-font/Cargo.toml) | Pure-Rust TrueType and OpenType font parser, subsetter, bidirectional layout, line breaking, and shaping. |
| [`weavon-highlight`](../crates/weavon-highlight/Cargo.toml) | Syntax highlighting engine with original Rust definitions and permissively licensed KDE definitions. |
| [`weavon-index`](../crates/weavon-index/Cargo.toml) | Persistent BM25 search index and contract entity table of a document corpus, with incremental updates and CJK word segmentation. |
| [`weavon-lua`](../crates/weavon-lua/Cargo.toml) | Lua 5.4 and LPeg, Lua filters, and custom readers and writers. |
| [`weavon-math`](../crates/weavon-math/Cargo.toml) | Math conversion, including TeX math to MathML, convert-time SVG (`--math-svg`), and document inlines. |
| [`weavon-pdf`](../crates/weavon-pdf/Cargo.toml) | PDF conversion through external engines, and the embedded AST-direct PDF 1.7 engine of ADR 31 (`--pdf-engine=embedded`). |
| [`weavon-server`](../crates/weavon-server/Cargo.toml) | HTTP/1.1 document conversion service, with the Pandoc routes and the native `/healthz`, `/metrics`, and `/v1/` routes. |
| [`weavon-tagsoup`](../crates/weavon-tagsoup/Cargo.toml) | HTML tag tokenizer and renderer. |
| [`weavon-trust`](../crates/weavon-trust/Cargo.toml) | PDF signatures, with byte ranges, CMS verification, signing through key backends, and detection of changes after signing. |
| [`weavon-typeset`](../crates/weavon-typeset/Cargo.toml) | Page layout of the document tree, with CSS paged media, line breaking, tables, math, and fonts. It gives each page as a typed display list. |
| [`weavon-vector`](../crates/weavon-vector/Cargo.toml) | Pure-Rust SVG subset parser, vector scene IR, PDF operator emitter, anti-aliased rasterizer, and PNG encoder. |
| [`weavon-wasm`](../crates/weavon-wasm/Cargo.toml) | WebAssembly module for browsers, with a linear-memory ABI, a sandboxed JSON API, and the ESM wrapper `js/weavon.mjs`. |
| [`weavon-wasm-filter`](../crates/weavon-wasm-filter/Cargo.toml) | Sandboxed pure-Rust WebAssembly filter interpreter for `--filter FILE.wasm`. |
| [`weavon-yaml`](../crates/weavon-yaml/Cargo.toml) | YAML parser for metadata and settings. |

### Program and test harness

| Crate | Role |
| --- | --- |
| [`weavon-cli`](../crates/weavon-cli/Cargo.toml) | The `weavon` command-line program. |
| [`weavon-harness`](../crates/weavon-harness/Cargo.toml) | Test tool that runs Weavon and Pandoc and compares their output. It is not published. |
| [`weavon-testkit`](../crates/weavon-testkit/Cargo.toml) | Checks that the tests of the format crates share. Only dev dependencies name it, and it is not published. |

### Hot and cold crates

These crates hold code that moved out of a parent crate, so that the code
can compile at a different optimization level. The API of `weavon-ast-core` is stable.
The other split crates are internal. Each split crate has one parent, except
`weavon-layout-core`, which both `weavon-layout` and `weavon-latex-core` use.
`weavon-ast-cold` names the types of `weavon-ast-core`.
[ADR 36](ADR.md#adr-36-hot-and-cold-split-crates) explains why they exist.

| Crate | Parent | Role |
| --- | --- | --- |
| [`weavon-ast-core`](../crates/weavon-ast-core/Cargo.toml) | `weavon-ast` | Hot AST types, traversal, Unicode categories, the fast JSON codec, checked slices, and packed name tables. |
| [`weavon-layout-core`](../crates/weavon-layout-core/Cargo.toml) | `weavon-layout` | Hot streaming layout sink and Unicode display widths. |
| [`weavon-highlight-core`](../crates/weavon-highlight-core/Cargo.toml) | `weavon-highlight` | Hot highlighting tokenizer and regular expression engine. |
| [`weavon-html-core`](../crates/weavon-html-core/Cargo.toml) | `weavon-html` | Hot HTML writer loops and highlighted code output. |
| [`weavon-latex-core`](../crates/weavon-latex-core/Cargo.toml) | `weavon-latex` | Hot LaTeX writer loops and escaping. |
| [`weavon-latex-reader-core`](../crates/weavon-latex-reader-core/Cargo.toml) | `weavon-latex-reader` | Hot LaTeX tokenizer, token stream, and inline parser. |
| [`weavon-markdown-core`](../crates/weavon-markdown-core/Cargo.toml) | `weavon-markdown` | Hot Pandoc Markdown block, pipe table, and inline parser. |
| [`weavon-tagsoup-core`](../crates/weavon-tagsoup-core/Cargo.toml) | `weavon-tagsoup` | Hot HTML tag lexer. |
| [`weavon-ast-cold`](../crates/weavon-ast-cold/Cargo.toml) | `weavon-ast` | Drop code of the document types, which the released program contains once. |
| [`weavon-commonmark-cold`](../crates/weavon-commonmark-cold/Cargo.toml) | `weavon-commonmark` | Cold metadata, attribute, path, and source position code. |
| [`weavon-html-reader-cold`](../crates/weavon-html-reader-cold/Cargo.toml) | `weavon-html-reader` | Cold Google Docs cleanup, main content extraction, URI resolution, and table grid code. |

## Server mode

Use `weavon server` to start the HTTP/1.1 conversion service. The program
names `weavon-server` and `pandoc-server` also start it. The names
`pandoc-server.cgi` and `weavon-server.cgi` serve one Common Gateway
Interface (CGI) request and then stop. `weavon-server` uses `std::net` for
TCP and has separate worker pools for connections and conversions. `ServerLimits` sets the maximum request and response body
sizes. The server uses deadlines and a restricted conversion context.
See [ADR 26](ADR.md#adr-26-http11-transport-with-no-http-dependency) and
the [security policy](../SECURITY.md).

In native mode (`weavon server` and `weavon-server`), the server also
answers native routes on the same address and port. `GET /healthz` and
`GET /metrics` (Prometheus text) run on the connection worker, without a
conversion job. `GET /healthz` gives 503 when no conversion process can start. `POST /v1/convert`, `/v1/chunk`, and `/v1/lint` take the raw
request body and return the raw output bytes. `POST /v1/diff` takes a JSON
request body (`{"old": "...", "new": "...", "to": "html"}`) and returns the
diff output directly. Each `/v1/` error has a JSON body `{"error":"..."}`. Each conversion job has a
`CancelToken`. The connection worker cancels it when the request deadline
passes, and a server stop cancels all jobs. `pandoc-server`, the CGI
programs, and `--compat=pandoc` serve only the Pandoc routes.

## Embedded PDF engine

`weavon-pdf` writes PDF 1.7 directly from the AST with
`--pdf-engine=embedded` (native mode only). `weavon-typeset` makes the pages,
and `weavon-pdf` writes them as PDF. The engine has four main parts.

1. In `weavon-typeset`, `font.rs`, `font_index.rs`, `system_fonts.rs`, and
   `weavon-font` load bundled Croscore fonts plus system or user-supplied
   TrueType, OpenType, TrueType Collection (`.ttc`), and CID CFF fonts, and
   compute glyph metrics.
2. In `weavon-typeset`, `layout.rs`, `knuth_plass.rs`, `hyphen.rs`, `css.rs`,
   and `math.rs` walk the AST, apply CSS Paged Media rules, break lines with
   Knuth-Plass and hyphenation, and lay out math and tables. Each page is a
   list of typed drawing operations (`display.rs`). Fills go to a background
   layer and text goes to a foreground layer. `tags.rs` puts each piece of
   content in a marked-content sequence and builds the structure tree. The
   layout asks for each image through the trait `Graphics` (`graphics.rs`),
   and it reads only the size of the image.
3. In `weavon-pdf`, `embedded/pdf.rs` writes the drawing operations as PDF
   operators. It also writes the objects, the font subsets, the page tree,
   the image objects with their `/SMask` soft masks, the link annotations,
   the `/Outlines` tree, the PDF/UA structure tree, the XMP metadata, the
   cross-reference table, and the trailer. Content and image streams use
   Flate compression. `embedded/image.rs` loads JPEG, PNG, GIF, WebP, and SVG
   images within limits on size, stored bytes, decoded bytes, and attempts.
   `embedded/page_import.rs` handles `--pdf-prepend` and `--pdf-append` page
   merging. `embedded/pdf/conformance.rs` proves the PDF/UA-1 checks of
   `compliance.rs` from the typed state of the writer. When it cannot prove
   them, the engine checks the finished file.
4. In `weavon-pdf`, `embedded.rs` and `embedded/presets.rs` read the settings (`papersize`,
   `margin`, `fontsize`, `pagestyle`, and preset styles) from template
   variables and document metadata.
5. `assembly.rs` joins the structure trees of the merged files with
   `merge_tags` of `weavon-cos`, and it settles the PDF/UA-1 claim.

A long document uses up to eight threads (`EmbeddedPdfOptions::threads`).
While the layout draws a paragraph, workers break the next paragraphs of prose
(`layout/prose.rs`). Then workers compress the page contents. Only the thread
of the layout gives numbers to fonts and records glyphs, so the file has the
same bytes for each number of threads. A short document uses one thread.

The engine runs no program and reads only the host clock, so it works with
a sandboxed host. `SOURCE_DATE_EPOCH` fixes the dates and the file
identifier. The layout checks the deadline and the cancel token, the page
limit, and the output limit while it runs. Both crates have
`#![forbid(unsafe_code)]`.

## Native architecture (ADRs 28 to 34)

[ADRs 28 through 34](ADR.md) describe the native features and the parts of
the conversion pipeline that they share.

- **Dual conversion modes (ADR 28).** `--compat=pandoc` and `pandoc` symlink
  invocations preserve strict
  <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> compatibility, while default native mode delivers DOCX styles,
  comments, tracked changes, merged table cells, PPTX writing, and source spans
  across readers.
- **Typed AST and native filters (ADR 29).** Rust, Python, Node, and
  WASM bindings expose the typed AST and in-process native filter callbacks
  plus sandboxed WASM filter modules (`weavon-wasm-filter`).
- **Sandboxed Lua and bounded expansion (ADR 30).** Lua 5.4 and `lpeg`
  run behind the `Host` virtual filesystem (`io.open` and `mediabag` emulation)
  with CPU and memory caps while preserving Quarto and R Markdown API parity,
  paired with step limits on LaTeX macro expansion and filters.
- **Embedded PDF engine and built-in media rendering (ADR 31).** An
  AST-direct PDF backend with bundled Croscore fonts, system and downloadable
  font packs, tagged PDF/UA-1 and PDF/A-2u output, explicit diagnostics for
  unsupported `\usepackage` preambles and TikZ fallback, built-in SVG
  rasterization, and convert-time MathML and SVG math.
- **Cargo features and shared state (ADR 32).** Cargo features select the
  format families in a build. The browser has separate WebAssembly builds
  with and without PDF support. The `createWeavonOnDemand` wrapper can
  load the full module when a call needs more formats or citations.
  Batch jobs share parsed bibliographies, CSL styles, and templates. The `.weavon-cache` folder stores results
  between runs.
- **Original MIT assets and normalized archive checks (ADR 33).**
  Original MIT templates and default office package parts ship out of the box,
  and DOCX, PPTX, ODT, and EPUB verification compares normalized XML trees and
  archive entries instead of raw compressed `zlib` byte streams.
- **Native developer workflows (ADR 34).** A shared `weavon::Pipeline`
  reads one `CompatMode` value at the command-line boundary. A `SpanTable` side
  table holds source spans by node path without changing Pandoc AST types; the
  Markdown, CommonMark, LaTeX, HTML, and Typst readers fill it when requested.
  Spanned diagnostics, project configuration (`weavon.yaml`), transclusion,
  batch mode, `weavon fmt`, `weavon lint`, `weavon diff`, `weavon chunk`,
  `weavon extract`, `weavon redact`, `weavon merge`, `weavon audit`,
  `weavon lsp`, `weavon mcp`, LLM output, dialect presets, and citation
  lockfiles build on these parts. Compat mode turns each native feature off.

## Shared contracts

All crates depend on these items. Do not change them as part of the work on
one format. Make a change to one of them as a separate change, so that a
maintainer can review its effect on all crates.

- In `weavon-ast`, all types, the JSON form, and `walk`.
- In `weavon-core`, `Reader`, `Writer`, `TextReader`, `BinaryReader`,
  `TextWriter`, `BinaryWriter`, `Sources`, `ReaderOptions`, `WriterOptions`,
  `Extension`, `Extensions`, `FormatSpec`, `Error`, `LogMessage`, `Context`,
  `Host`, and `Limits`.
- The registry in `crates/weavon/src/formats.rs`.
- The root `Cargo.toml`, `scripts/`, and `spec/`.
- `weavon-harness` and the case file format.

## Rules for a reader or a writer

- **Options.** Read the settings from `ReaderOptions` or `WriterOptions`. Check
  an extension with `options.extensions.contains(Extension::Smart)`. Do not
  read global state or environment variables.
- **System access.** Use the `Context` for each file read, network request,
  clock read and random value. Do not call `std::fs`, `std::env`, `std::time`
  or `std::process` in a reader or a writer. This rule makes sandbox mode and
  WebAssembly possible.
- **Warnings.** Report a warning with `context.report(LogMessage::...)`. The
  text of each message must be equal to the Pandoc text. Do not print to
  standard error.
- **Errors.** Return `weavon_core::Error`. The variant decides the exit code.
  The `Display` text must be equal to the Pandoc text.
- **No panics.** Input is not trusted. Code that input can reach has no
  `unwrap()`, `expect()`, `todo!()`, `unimplemented!()` or `panic!()`. Index a
  slice only when the index is proven to be in range. Prefer `get`.
- **Nesting.** Stop at `context.limits.max_nesting_depth` levels and treat
  deeper input as plain text or return `Error::Parse`. Recursion without a
  depth count is a defect.
- **Archives.** Obey `context.limits` for the size and the number of entries.
  Reject an entry path that is absolute or that contains `..`.
- **Size limits.** Refuse an input above `context.limits.max_input_size`
  bytes before you read or open it. Stop when the tables of one document need
  more than `context.limits.max_table_cells` cells and columns that the input
  does not write (a span attribute or a short row can ask for them).
- **Haskell `show`.** Use `weavon_core::shared::show_string` and `show_char`
  (also `weavon_ast::json`) for the text that Pandoc writes with `show`.
- **No `unsafe`.** The workspace forbids `unsafe` code. `weavon-lua` uses
  `deny` to permit the audited Lua C interface in ADRs 11 and 19. `weavon-c`
  uses `deny` to permit audited `unsafe` code only at the FFI (foreign
  function interface) pointer boundary in `crates/weavon-c/src/lib.rs`
  (ADR 29). `weavon-wasm` permits audited `unsafe` code only at the
  linear-memory ABI boundary in `crates/weavon-wasm/src/abi.rs` (ADR 29).
  `weavon-alloc` permits it only in its `GlobalAlloc` implementation over
  the system allocator and in its arena (ADR 40), in `lazy_imports.rs`,
  which calls the C code of ADR 48, and in `macos_acl.rs`, which calls the
  two macOS functions of ADR 39. Each exception has a `SAFETY` comment.
- **Threads.** Start helper threads with `weavon_core::parallel::with_helpers`.
  All conversions of a process share one thread for each core. The output must
  be the same for each number of threads, and also when no helper starts. Give
  a thread a depth limit that its stack can hold, and let the calling thread do
  the parts that go deeper.
- **Strings.** Use `weavon_ast::Text` for strings in the tree.
- **General logic.** Implement the rule of the format. Do not add a special
  case for one test.

## How a format crate connects

A format crate exports two functions.

```rust
/// Returns the reader for a format name of this crate, for example "markdown" or "gfm".
pub fn reader(format: &str) -> Option<weavon_core::Reader>;
/// Returns the writer for a format name of this crate.
pub fn writer(format: &str) -> Option<weavon_core::Writer>;
```

To connect a new format crate, add one line for it to the `members` list of
the root `Cargo.toml` and one line to `crates/weavon/src/formats.rs`.

## System access of the host

Each system access is a method of the trait `Host`. The methods cover files,
directories, the working directory, the environment, processes, the clock
and the network.
Each method has a default body that returns an error of the kind
`Unsupported`, so a host refuses a method that it does not implement.
`NativeHost` uses the real system; it keeps environment changes in a table
of the program and gives them to `run_process`. `PureHost` answers from its
file map and its environment map. The `--sandbox` host of the program reads
only the files that the command line names. For the embedded PDF engine,
these include the font files of `-V` and `-M` values of `mainfont`,
`monofont`, `CJKmainfont` and `pdf-font`, but never a font path in the
metadata of the document. In native `--sandbox` mode, Lua filters and custom
scripts run with a 500-million work-step budget (VM instructions, C loops, and
host calls; exit code 83), a 256 MiB combined Lua and host memory limit (exit
code 83), and a 30-second wall-clock deadline (exit code 4). The deadline
starts again for each Lua filter file and each custom reader or writer call,
and only when the caller set no deadline of its own. ADR 18 lists the methods.

`weavon-core` has three more hosts in `crates/weavon-core/src/context/`.

- `PolicyHost` (`policy.rs`) wraps a host with read roots, write roots, a URL
  host allow list, and a process allow list. It refuses a write through a
  dangling symbolic link, and it refuses the removal or rename of a write
  root. It is an embedder API (ADR 30), so its tests are its only in-repo
  callers.
- `RecordingHost` (`recording.rs`) records each file that a conversion reads.
  `weavon watch` uses the record to know which files to watch.
- `ScopedNativeHost` (`scoped.rs`) keeps its own working directory and
  environment, so one host does not change the state of another host. It has
  a process deadline. On Unix, at the deadline it kills the whole process
  group of the child.

## Cargo features

The `weavon` crate has one Cargo feature for each group of formats. The
default feature `all-formats` turns on all of them.

| Feature | Formats |
| --- | --- |
| `format-markdown` | Pandoc Markdown, CommonMark, and GFM, with YAML metadata |
| `format-html` | HTML reader and writers |
| `format-latex` | LaTeX reader and writers |
| `format-office` | DOCX, ODT, PPTX, XLSX, RTF, CSV, and TSV |
| `format-epub` | EPUB (also turns on `format-html`) |
| `format-xml` | DocBook, JATS, and other XML formats, and Jupyter notebooks |
| `format-academic` | BibTeX, Typst, Org, and reStructuredText |
| `format-wiki` | Wiki formats |
| `format-markup` | Native, roff, POD, AsciiDoc, Djot, light formats, and the additional writers |
| `citeproc` | CSL citation processing |
| `reader-pdf` | Born-digital PDF reader (opt-in on the `weavon` library crate; enabled by default in `weavon-cli` and native bindings) |
| `next` | The code of the next release (opt-in; not included in `all-formats`) |

`cargo check -p weavon --no-default-features` builds the library with no
format crate. CI (continuous integration) checks the feature sets. It also
checks the size of the dist binary and the minimum Rust version with and
without `next`, so `main` can hold the code of the next release before it is on
by default. The `next` feature of `weavon-cli` turns on `next` in `weavon`.
The default features of `weavon-cli` are `lua`, `server`, `pdf-edit`,
`office-edit`, `index`, and `folio`. Omit `folio` to build without the terminal
animations. Set `WEAVON_MOTION=off` to turn them off at run time.
CI builds `weavon-cli` with
`--no-default-features` and with each feature alone.

## Batch cache

`weavon::cache::BatchCache` lets the workers of `weavon build` share file
bytes and parsed bibliographies. Each worker wraps its host in
`CachedHost::new(ScopedNativeHost::new(), ...)`, so a working directory change
of one worker does not change the other workers. `CachedHost::with_read_policy`
limits the file reads of the citation filter and of the writer to the project,
the input folders, the resource path, the data folders, and the files that an
option names. With `--sandbox`, the only data folder is the `--data-dir`
folder. The citation filter gets the limit through the `read_roots` setting,
and the writer gets it after the filters. The cache has these limits.

- It keeps only regular files, at most 16 MiB for each file.
- All entries together hold at most 512 MiB (`MAX_CACHED_TOTAL_BYTES`).
- It keeps at most 100,000 seen entries and 10,000 parsed entries.

A sandboxed inner host bypasses the cache. On each cache hit, the cache sends
the bibliography warnings again, so a batch document gets the same warnings
as a single conversion.

## C ABI

`crates/weavon-c/include/weavon.h` declares these functions.

- Conversion: `weavon_convert`, `weavon_convert_with_options`,
  `weavon_convert_ex`, `weavon_convert_with_reference_doc`,
  `weavon_convert_with_diagnostics`, and `weavon_convert_options_default`.
- Diagnostics: `weavon_diagnostics_count`, `weavon_diagnostics_get`, and
  `weavon_diagnostics_free`.
- Other operations: `weavon_diff`, `weavon_diff_ex`, `weavon_chunk`,
  `weavon_chunk_ex`, `weavon_lint`, `weavon_inspect`, `weavon_extract`,
  `weavon_check`, and `weavon_document_options_default`.
- Format lists: `weavon_list_input_formats` and
  `weavon_list_output_formats`.
- Cancel tokens: `weavon_cancel_token_new`, `weavon_cancel_token_cancel`,
  `weavon_cancel_token_is_cancelled`, and `weavon_cancel_token_free`.
- Memory and version: `weavon_result_free` and `weavon_version`.

Each operation follows these rules.

1. It uses `PureHost::sandboxed()`, with no files, no network, and no
   processes.
2. It applies the `max_input_size` and `max_output_size` of
   `Limits::restricted()` (64 MiB each).
3. It runs on its own scoped thread with an 8 MiB stack.
4. It catches a panic and returns `WEAVON_ERR_PANIC` (3).

New callers use `weavon_convert_ex`. It takes a `WeavonConvertOptions`
struct, which `weavon_convert_options_default` fills with safe defaults. The
struct holds the mode, the native options, `timeout_ms`, and an optional
`WeavonCancelToken`. Cancellation and timeouts are cooperative. Weavon
checks the token and the deadline between pipeline stages and at checkpoints
inside readers and writers. A cancelled call returns `WEAVON_ERR_CANCELLED`
(5), and a call that passes its deadline returns `WEAVON_ERR_TIMEOUT` (6).
When both apply, `WEAVON_ERR_CANCELLED` wins.

`weavon_result_free` takes a pointer and sets the result to zero, so a second
call does nothing. An unknown diff or lint format gives
`WEAVON_ERR_INVALID_ARG`. A caught panic can still print the default Rust
panic message on standard error. The shared library uses the `dist-lib`
profile, which keeps `panic = "unwind"` so that a panic cannot stop the host
program.

## WebAssembly module

`weavon-wasm` builds for `wasm32-unknown-unknown`. The default feature
`core-bundle` has the Markdown and HTML formats. The `pdf` feature adds the
embedded PDF engine, and `all-formats` adds all formats.

1. `src/abi.rs` exports `weavon_wasm_alloc`, `weavon_wasm_dealloc`, an
   export for each operation, and the result accessors. It is the only file
   with `unsafe` code.
2. `src/api.rs` decodes the JSON request, runs the operation with a
   sandboxed host, and limits the document and files to 16 MiB and the
   output to 32 MiB by default. A conversion can set `maxInputBytes` or
   `maxOutputBytes` to allow up to 64 MiB.
3. `js/weavon.mjs` copies each request into linear memory, calls the
   export, and copies the result out. After a trap, the wrapper starts
   a new instance on the next call.

With the `dist` profile, the module with the `pdf` feature is <!-- fact:wasm.pdf_dist_wasm.raw_mb -->8.10 MB<!-- /fact -->, or
<!-- fact:wasm.pdf_dist_wasm.gzip_mb -->3.52 MB<!-- /fact --> with gzip. The `pdf` feature has the PDF writer and the PDF reader
(ADR 32).

## PDF reader

The `reader-pdf` Cargo feature (opt-in on the `weavon` library crate, enabled
by default in `weavon-cli`) adds `weavon_pdf::read_pdf` and
`read_pdf_with_fallback` (ADR 34 item 6). Native mode only uses it.

1. `reader/document.rs` reads the cross-reference data, the objects, the
   object streams, and the page tree. A file with broken cross-reference
   data gets one scan for objects.
2. `reader/content.rs` runs the content streams and the form XObjects. It
   gives one text run for each shown string, with its position, size, and
   style.
3. `reader/tags.rs` turns the structure tree of a tagged PDF into blocks.
   `reader/layout.rs` gives the blocks of each page that the tree does not
   cover. The reader and `extract --stream` use `weavon_pages::layout`
   to find the columns in each part of the page. They use the same font
   maps and baseline shifts for superscripts and subscripts. A warning
   (`W_PDF_LAYOUT_UNCERTAIN`) gives the page and position of overlapping
   text when the reading order is unclear.
4. A page with images and no text goes to the `PdfPageFallback` hook. With
   no hook, it gives `W_PDF_SCANNED_PAGE_NEEDS_OCR`. `reader/page_copy.rs`
   copies one page to a PDF file of its own, for example for an OCR program.

The reader treats each file as hostile. A parsed object shares its data
through `Rc`, so the object cache and the inherited page attributes copy
pointers. The cache keeps each failed parse too. `reader/budget.rs` holds
the budgets of one document. They limit the content tokens, the lexed
content bytes, the form XObject runs, the kept text, the text runs, the
font work, and the text of the `/ToUnicode` CMaps. A shown string grows
only to the text budget that is left. `Document` limits the decoded stream bytes (64 MiB, each filter
output included) and the parse work (4 times the source bytes plus 1 MiB).
These limits do not need a deadline. A used budget gives
`W_PDF_PAGE_TRUNCATED`, and the reader keeps the text before the limit.

## Python and Node bindings

The WebAssembly module, the Node-API addon and the PyO3 extension run one
request engine, `weavon_wasm::api`. A host gives a `Session` with its
callbacks and its limits to `api::run`. The request is JSON, and each
document goes next to it as bytes.

The addon of `bindings/node/native` is `weavon.node`. Without the addon,
the package loads the WASM module. The extension of `bindings/python/native`
is `weavon._native`. Without the extension, the package loads `libweavon_c`
with `ctypes`, which has fewer options and no callbacks. No package starts a
subprocess. Each package gives a typed Pandoc AST, and a bottom-up `walk` for
filters in the host language. Both packages map the C ABI status codes 5
and 6 to their own errors. Python raises `WeavonCancelledError` and
`WeavonTimeoutError`, and Node.js gives `ResultCode.CANCELLED` and
`ResultCode.TIMEOUT`. The Node package contains `core.mjs` and
`core.d.ts`, which are copies of the files in `crates/weavon-wasm/js/`. A
test checks that the copies do not change. `transform` in Node sends
`compat` to `parse` and to `render`, so compat mode refuses the same input
as `convert`.

## JSON values

`weavon_ast::json::parse_value` parses one JSON value with a depth limit and
gives the error texts of `aeson`. The result is a `JsonTape`; its root is a
`JsonValue`, and `JsonValue::kind` gives a `JsonKind`. Use it for JSON that
is not a Pandoc document, for example CSL JSON.

## Input preparation

The program decodes text input as UTF-8, removes a byte order mark and removes
each carriage return before it calls a text reader, as Pandoc does. A reader
gets `Sources`, which holds one named text for each input file.

## Output

A text writer returns the text as the Pandoc writer function gives it, with
no final newline for a fragment. The program adds one newline when the output
is not standalone and the text does not end with a newline. Thus an empty
document gives one newline. The C ABI, the WebAssembly module, and the PyO3
module add the same final newline to a text fragment, so each interface
gives the same text. Standalone output comes from the template and is
written as it is.

## Stack depth

The `weavon` program runs the conversion on a thread with a 1 GiB stack and
sets `max_nesting_depth` to 16384. A library user gets the default limit of 128
levels, which is safe on a thread with a 2 MB stack.

A C call of Lua, a recursive walk of an LPeg pattern and the captures of an
LPeg match read the stack that is left on their thread. Each one stops with a
Lua error before the stack ends.

## ADR. Hot and cold split crates

[ADR 36](ADR.md#adr-36-hot-and-cold-split-crates) records this decision.
Stable Rust sets the optimization level for a whole crate. So the hot code or
the cold code of a mixed crate moves into a separate internal crate, and the
`[profile.dist.package.*]` tables of the root `Cargo.toml` give each crate its
level. The split is temporary. When Rust stabilizes `#[optimize(size)]` and
`#[optimize(speed)]`, the code moves back into its parent crate.

`tools/measure/dist_build.py` holds the recipe of the released program. The
release, benchmark, size and speed workflows and the size gate use it. The
recipe adds linker flags for each target to the `dist` profile. It also builds
the standard library again without the code for stack traces. That step needs
`RUSTC_BOOTSTRAP=1`, which the recipe sets for this program only. A plain
`cargo build --profile dist` works with stable Rust and gives a larger program.

The recipe links the program for Apple silicon with
`tools/measure/lazy_link.py`. The program then finds most macOS functions at
their first call and not at its start. `weavon selftest` looks up each of these
functions, and the recipe fails when the build machine does not have one.
[ADR 48](ADR.md#adr-48-the-program-for-apple-silicon-finds-macos-functions-at-their-first-call-2026-12-22)
records this decision. The same step puts the functions of
`tools/measure/function_order.txt` at the start of the code, so a conversion
loads fewer pages.
[ADR 49](ADR.md#adr-49-the-code-of-a-conversion-is-at-the-start-of-the-program-for-apple-silicon-2027-01-01)
records this decision. The step also leaves out the unwind tables, as
[ADR 50](ADR.md#adr-50-the-program-for-apple-silicon-has-no-unwind-tables-2027-01-01)
records.

On each target except arm64 Linux, the recipe sets the level of each hot
function instead of each hot crate. The attribute
`#[cfg_attr(weavon_dist, optimize(speed))]` marks these functions, and a plain
build ignores it.
[ADR 51](ADR.md#adr-51-the-program-for-apple-silicon-and-x86-64-linux-has-a-level-for-each-hot-function-2027-01-02)
records this decision, and
[ADR 53](ADR.md#adr-53-each-release-target-has-the-size-recipe-2027-01-02)
records the steps of the other targets.

## Licence boundary

Pandoc is GPL-2.0-or-later. Weavon is MIT OR Apache-2.0. Do not read Pandoc
source code to write Weavon code, and do not copy Pandoc test files. Use the
Pandoc manual, the documented interfaces and the output of the oracle.
Libraries with permissive licences (for example `doclayout`, `doctemplates`,
`commonmark-hs`, `pandoc-types`, and `citeproc`, all BSD) can be studied,
used as dependencies and ported. Follow the reuse rule in
`docs/PRIOR_ART.md`. Check the licence first, record the choice in `docs/PRIOR_ART.md` and
`docs/ADR.md`, and keep the attribution in `THIRD_PARTY_NOTICES.md`.
