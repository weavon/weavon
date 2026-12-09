# Changelog

This file records each notable change to Weavon. The version numbers follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### CLI and packaging

- Print the current Pandoc compatibility version (`3.14`) in
  `weavon setup --as-pandoc`.
- Package self-contained third-party `NOTICE.md` files in all split and ported
  crates.
- Keep the Lua heap and the host memory of a Lua script together inside one
  memory limit (256 MiB in native `--sandbox` mode). Before, a script that
  filled host memory first could then fill the Lua heap to the full limit
  again.
- On Windows, give a plain `C:\...` path, without the `\\?\` prefix, from
  `pandoc.system.with_temporary_directory`. Before, a Lua filter that joined
  that folder with `/a.txt` got "Invalid argument".
- On Windows, report a file name that Windows refuses, such as a URL with a
  space, as `invalid argument (Invalid argument)`, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> on Windows
  does.
- In a debug build, the LaTeX reader uses less stack for each level of a
  declaration such as `\scshape` or `\bf`. Before, nested `\scshape` inside
  the default nesting limit overflowed, in a Windows debug build, the thread
  size that the documentation of `Limits` names as safe.

### AsciiDoc

- In native mode, the AsciiDoc writer selects the constrained mark (`_a_`)
  only where Asciidoctor reads it, and the unconstrained mark (`__a__`) in
  other places. Formats next to a combining mark, `{plus}`, `;`, `:`, a macro
  such as `image:` or a format of another kind now show as formats in
  Asciidoctor. `tools/asciidoc-grid/grid.py` checks this in CI.

### <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> compatibility

- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the Org reader for two blank lines in a list item. They end
  the item only when it holds only its marker line. An item with more content
  stays open (#91).
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the Org reader for definition text before a block, a comment
  or a silent block in a definition list item. The text stays a paragraph
  (#92).
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the AsciiDoc writer for short table rows, omitting
  trailing empty `|` cells instead of padding them to the column count.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the AsciiDoc writer for table cell wrapping under
  `--wrap=auto` and `--columns`, separating body rows with a blank line when
  any row exceeds the column width.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the AsciiDoc writer for list items starting with a
  table or other non-paragraph block, emitting `{blank}` and `+` list
  continuations.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the AsciiDoc writer for non-image `Figure` blocks,
  rendering their inner blocks without adding the figure caption or anchor.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the AsciiDoc writer for table cell `RowSpan` values,
  preserving spans exceeding the row count and emitting split continuation
  cells across multi-row headers and footers.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in TeX math scripts and symbols. Unbraced superscripts
  and subscripts now consume one token (`x^23` sets `2` as the exponent), and
  `upgreek` letters, `\fint`, and amsmath spacing aliases such as `\thinspace`,
  `\medspace`, `\thickspace`, `\negthinspace`, `\negmedspace`, and
  `\negthickspace` now convert in MathML, OMML, and HTML (`#29`, `#36`).
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the HTML and LaTeX writers. The HTML writer now adds the
  `U+FE0E` text presentation selector after `↔` (`#35`), and the LaTeX writer
  separates a literal hyphen from a following dash so `\---` writes `-\/--`
  (`#31`).
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the Markdown reader. Raw TeX commands validate Beamer
  overlay syntax before consuming `<...>` (`#30`), unindented code fences after
  a nested list item stay in the outer item when not preceded by a blank line
  (`#32`), smart quotes track the innermost open quote type and accept quotes
  after `|| ` (`#33`, `#34`), and a lone trailing backslash line after a list
  item emits `LineBreak` without an extra `SoftBreak` (`#41`).
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> syntax highlighting in `bash`, `sh`, `haskell`, and `lua`.
  Shell bracket expressions handle hyphens and option names keep punctuation
  such as colons (`#37`, `#38`), Haskell matches known function names ahead of
  type signatures (`#39`), and Lua highlights bare library methods after `:`
  (`#40`).
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for all 351 ranked commands and environments of the
  LaTeX reader in 15 fixed probe contexts, each with one fixed argument list
  (usually `{word}`). Argument validation, `\cites` key parsing, metadata commands,
  float and subfloat captions and labels, `booktabs` and `longtable` rules,
  `siunitx` v3 units and uncertainties, `listings` and `minted` attributes,
  macro expansion depth and error locations, `\def` parameter delimiters,
  verbatim conditionals, iterative smart quotes, `\input` and `\include`
  boundaries, local `.sty` loading, and `--verbose` diagnostics align with
  <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in Lua filter error handling, tracebacks, metadata cycles,
  and system calls (`#60`). `pandoc` module errors raise `PandocError` userdata,
  C closures preserve caller frames across tail calls and nested `walk` calls,
  `pandoc.system.command` and `with_temporary_directory` OS failures exit with
  code 1 outside `pcall`, POSIX symlink and NUL-byte errors match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->,
  environment-less `xdg` and temporary directory helpers resolve user defaults,
  pre-1970 file timestamps preserve negative Unix seconds, cyclic metadata
  tables report stack overflow errors, and deep changed-object chains surface
  inner errors.
- Share copy-on-write AST subtrees across Lua filter walks, account shared Rust
  AST memory against `RuntimeLimits::max_memory`, and interrupt long Lua and
  LPeg C loops (`string.*`, `table.*`, `lpeg`, and `re`) on deadlines,
  cancellation tokens, and instruction limits (`#60`).
- Keep AsciiDoc table cells that end in a hard break on their row (`#42`).
- Write CRLF line endings for `--eol=native` on Windows (`#43`).
- Keep `U+2018` and `U+201D` curly quotes in Djot writer text (`#44`).
- Complete <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> Lua scripting parity (`#66`): classic custom writers
  (`-t script.lua` and `pandoc.write_classic` including `CaptionedImage`),
  `pandoc lua` CLI options (`-e`, `-i`, `-l`, `-v`, `-W`, `-E`, stdin, and
  interactive terminal REPL), `pandoc.read` with non-empty `read_env`, source
  list joining, format-table extension validation, and `Sources` userdata in
  custom readers, legacy text encodings (`CP1250`–`CP1258`, `ISO-8859-2`..`16`,
  `KOI8-R`/`U`, `MacRoman`, `Shift_JIS`, `EUC-JP`, `GBK`, `Big5`, `EUC-KR` with
  `//IGNORE` and `//TRANSLIT`), `ReaderOptions`/`WriterOptions` abbreviations,
  skylighting style tables, and `tostring`, trailing newlines in fragment
  writers (`asciidoc`, `asciidoctor`, `asciidoc_legacy`, `context`, `haddock`,
  `muse`, `t2t`, `textile`, `vimdoc`, and `org`), and `pandoc.utils.make_sections`
  without a fixed 1,000-level distance cap.
- Reuse per-worker-thread Lua states across documents in parallel `weavon build`
  and `weavon watch` runs, with compiled filter chunks and full reset of
  globals, metatables, `package.loaded`, registry entries, open files,
  `PANDOC_STATE`, option tables, and resource counters between documents (`#66`).
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in the Org reader for lists in footnotes,
  definition items, blocks in list items, indented LaTeX environments, captioned
  images, blocks on a footnote label line, and included files without a final
  newline.

### Embedded PDF

- Find installed system CJK fonts in native mode when the font pack for the
  document's language is absent. The search covers the standard font folders
  of Windows, macOS and Linux, chooses the face of the document's language
  from a CJK collection such as Noto Sans CJK, and keeps an installed font
  pack first. `--sandbox` and `WEAVON_NO_SYSTEM_FONTS=1` disable the search.
- Match Simplified and Traditional Chinese separately, and choose the Regular
  weight in a collection that also holds lighter or heavier faces. Font names
  are normalized to NFC, so decomposed macOS names match.
- Embed fonts with CFF outlines as subsets: OpenType CFF, CID-keyed CFF (such
  as Noto Sans CJK and Hiragino), CFF2 variable fonts at their default
  instance, and faces of `.otc` collections. A short Chinese, Japanese or
  Korean document with Noto Sans CJK or Hiragino gives a PDF of 16 to 22 KB
  instead of 5 to 18 MB. A CID-keyed font with a charset that gives two
  glyphs one CID now also loads.
- A CFF font that the subsetter refuses no longer goes into the PDF. The
  warning `W_PDF_FONT_DAMAGED` names the font and the cause, and the text
  uses the next font. Only a valid font that is too large for the CFF format
  embeds whole, with `W_PDF_FONT_NOT_SUBSET`.
- Typeset Chinese, Japanese, and Korean paragraphs and table cells with
  Knuth-Plass line breaking using stretchable and shrinkable inter-character
  spacing (`kanjiskip`) without horizontal glyph distortion.
- Add automatic quarter-em spacing between CJK ideographs or kana and Latin
  letters or digits (`text-autospace`, enabled by default and skipping Korean
  Hangul particles, superscript footnote markers, punctuation, explicit source
  spaces, and line edges).
- Compress adjacent fullwidth punctuation pairs and trim opening and closing
  punctuation at line starts and line ends (`text-spacing-trim`), using the
  freed width as first-priority justification space, and preserve balanced
  centering for Traditional Chinese punctuation glyphs.
- Enforce CLReq, JLReq, and KLReq kinsoku line-start, line-end, and
  indivisible-sequence rules (`——`, `……`, `！？`), with CSS and `-V` controls
  for `text-autospace`, `text-spacing-trim`, `line-break` (`loose`, `normal`,
  `strict`), `word-break` (`normal`, `keep-all`), `text-indent` (including
  `ic`), `text-emphasis` (`dot`, `circle`, `double-circle`, `triangle`,
  `sesame`, `filled`/`open`, `over`/`under`), and HTML `<ruby>`/`<rb>`/`<rt>`/`<rp>`
  annotations.
- Distribute `col_span` widths across spanned columns in tables, adapt cell
  padding and readable table font size for wide portrait tables, and split
  wider merged-column tables across span-safe horizontal bands without
  overflow or dropped cells.

### Deprecated

- `weavon build --clean` is deprecated because it deletes planned outputs in
  book mode and cleans markup in batch mode. It keeps its v0.3.0 behaviour and
  prints a deprecation warning naming `--clean-output` and `--clean-markup`.

### CLI and onboarding

- Add a tested C99 quick start in `crates/weavon-c/README.md` and bundle it in
  `weavon-c` release archives.
- Add top-level `weavon::convert` and `weavon::convert_bytes` convenience
  functions and a tested quick start in `crates/weavon/README.md`.
- Standardize documentation, `weavon doctor`, and CLI help on `--compat=pandoc`
  and use one consistent Docker command (`notes.md -o notes.pdf` without the
  redundant `--pdf-engine=embedded`) across `README.md`, `docs/INTEGRATIONS.md`,
  and `site/install.html`.
- Use `-s` in the README and `weavon --help` HTML quick-start examples so they
  write a complete HTML page with `<meta charset="utf-8">`, and document in
  `weavon setup --as-pandoc`, `README.md`, and the install page that `pandoc`
  keeps Pandoc's `pdflatex` default while `weavon` uses the built-in PDF engine.
- Add automatic shell `PATH` registration to `install.sh` (with
  `--no-modify-path` and `WEAVON_NO_MODIFY_PATH=1` opt-outs) and shorten the
  Windows PowerShell drop-in command to
  `irm https://weavon.org/install.ps1 | iex; weavon setup --as-pandoc`.
- Standardize `--pdf-standard` and `--pdf-check` help text, diagnostics, and
  documentation on `pdfa-2u`, `pdfa-2b`, and `pdfua-1` while continuing to
  accept the short `a-2u`, `a-2b`, and `ua-1` spellings.
- Print concrete next commands in `weavon setup` and `weavon setup --as-pandoc`
  when a Homebrew `pandoc` or an earlier writable `PATH` directory is detected
  (including `brew unlink pandoc && weavon setup --as-pandoc`).
- Report `filters` (the key written in `weavon.yaml`) instead of `lua-filters`
  when an untrusted project file lists `.lua` entries under `filters:`.
- Point unknown option errors in native mode to `weavon --help-all` and
  `weavon help convert` instead of `weavon --help`, and note in `weavon --help`
  that `--compat=pandoc` disables native options and subcommands.
- Point unknown input and output format errors in native mode to
  `weavon --list-input-formats` and `weavon --list-output-formats` alongside
  any near-match suggestion.
- Print the Weavon version for `weavon version` in native mode when no file
  named `version` exists in the working directory.
- Skip rendered sibling outputs (such as `.html` and `.docx` next to `.md`)
  when `weavon build .` walks a folder into a separate output directory, print
  a stderr notice naming each skipped file, and report real CLI options instead
  of `output-file` on batch output collisions.
- Protect existing untracked files from being overwritten or deleted by
  `weavon build` (and `--clean-output`) unless `--force` is passed. Generated
  outputs are recorded by SHA-256 in `.weavon-generated`; output folders made
  by v0.3.0 (marked with `.weavon-output` and holding no source files) are
  adopted once with a notice and recorded in `.weavon-generated` on the first
  build.
- `weavon build` removes the output of a source file that you deleted, and
  `--clean-output` also removes each recorded output that the build does not
  make. A file that changed after Weavon wrote it stays, and each refusal says
  whether Weavon did not write the file or the file changed. The next build
  records the outputs of an interrupted build, and no build writes through a
  symbolic link. `weavon build -o FILE` now stops with a hint to use
  `--output-dir`.

## [0.3.0] - 2026-12-07

This release moves compatibility mode to <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->, adds major embedded PDF,
PDF reading, document workflow, and legacy filter features, hardens
multilingual, CLI, and security behavior, lowers the minimum Rust version to
<!-- fact:msrv -->1.88<!-- /fact -->, and finishes with faster conversions and a smaller single binary.
Measured results are in [the benchmark tables](docs/BENCHMARKS.md#weavon-v030).

### <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> compatibility

- Target <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in compatibility mode. `pandoc --version` prints
  `pandoc <!-- fact:pandoc_version_num -->3.14<!-- /fact -->`, and `PANDOC_VERSION` is <!-- fact:pandoc_version_num -->3.14<!-- /fact -->. `--compat=pandoc-3.13` stays
  as an alias of `--compat=pandoc-<!-- fact:pandoc_version_num -->3.14<!-- /fact -->`, so <!-- facts:history-start -->v0.2.0<!-- facts:history-end --> scripts keep working.
- Match <!-- fact:conformance_of -->66,073 of 66,119<!-- /fact --> non-skipped baseline units of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->
  (<!-- fact:conformance_pct -->99.93%<!-- /fact -->). Of these, <!-- fact:conformance_byte_identical -->65,958<!-- /fact --> units are byte-identical. The other <!-- fact:conformance_deliberate -->46<!-- /fact --> units
  differ on purpose, and the conformance harness shows 0 regressions.
- Support the `PANDOC_DATA_DIRS` lookup order for templates, filters,
  defaults, metadata, reference documents, and CSL styles.
- Follow the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> changes in readers, writers, and highlighting. Some
  examples are deferred LaTeX footnotes in tables and captions, CommonMark
  math comments, XLSX number formats and rich text, PPTX groups and SmartArt,
  and CSV syntax highlighting.
- Support the TeX math commands `\less`, `\greater`, and `\tag*{...}` (matching
  <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in MathML, OMML, and HTML, and rendering unparenthesized equation
  numbers in `--docx-live-fields` labeled `#eq:` blocks). The embedded PDF engine
  draws `\cdot` with a fallback glyph when the font has none.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> across chained Markdown abbreviations (`vs. Mr. Jones`),
  smart quotes after abbreviations (`C.E.O.'s`), trailing two-space hard line
  breaks in tight list items, all 39 DocBook raw HTML block tags, pipe table
  math/HTML preservation, and nested strikeout/subscript runs.
- Match <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> in RST nested emphasis (`*a **b** c*`), standalone LaTeX
  `babel` `provide=*` across all 41 Babel-provided languages (including `ja`,
  `zh`, `ko`, `ar`, `he`, `ru`, and `uk`), Haskell and JavaScript/TypeScript
  syntax highlighting classes, Japanese DOCX `<w:t>` run splitting, AsciiDoc
  table width rounding and example lists, Org headerless tables, and `man` /
  MediaWiki raw-inline spacing.
- Match Pandoc in the DOCX reader so that a heading and a leading metadata
  paragraph keep their edge spaces and line breaks, and an empty heading
  stays. An empty heading takes an identifier, so the identifiers of later
  headings and the links to them now match. Native mode still trims them.
- Keep DOCX code blocks and block quotes inside list items, and continue a
  list correctly after them.

### Embedded PDF

- Support CSS Paged Media with `@page`, `break-inside`, `target-counter`,
  and flexbox.
- Break lines with the Knuth-Plass algorithm, hyphenate words, and apply
  microtypography.
- Read TrueType and OpenType font collections (`.ttc`, `.otc`, `ttcf`
  versions 1.0 and 2.0) in `weavon-font`. `Collection` lists the faces and
  selects a face by weight, slope and width. `Face::parse_index` and
  `FaceData::new_index` read one face. `Face::standalone_sfnt` extracts one
  face as a standalone font, with valid table checksums and
  `head.checkSumAdjustment`. `Face::cid_system_info` reads the `ROS`
  (Registry, Ordering and Supplement) of a CID-keyed CFF font. A damaged
  `ttcf` 2.0 header or CFF charset range gives an error.
- Accept font collections for `mainfont`, `monofont`, `CJKmainfont` and
  `pdf-font`. Add `#N` to a path to select face N, for example
  `-V mainfont=/fonts/msyh.ttc#1`. Without an index, `mainfont` uses the
  regular face and the real bold face of the collection.
- Embed CID-keyed CFF fonts (for example Hiragino and Noto Sans CJK). The
  glyphs go into the PDF by CID, from the charset of the font. The
  `/CIDSystemInfo` of the PDF gives the `ROS` of the font. A bold face comes
  only from the file of the selected `mainfont`.
- Permit the font files that the command line names under `--sandbox`. This
  includes a `-V` or `-M` value (also from a defaults file) of `mainfont`,
  `monofont`, `CJKmainfont`, or `pdf-font`, and the font packs of the user
  data folder. A font path in the metadata of the document stays blocked.
  Only the font loader reads these files through `Host::read_font`, so an
  image or an include that names one stays blocked. A font pack reads only
  when it stays in the font pack folder after resolving links.
- Add PDF assembly with `--pdf-prepend` and `--pdf-append`, watermarks with
  `--pdf-watermark`, and Bates numbers with `--pdf-bates`.
- Add `weavon redact --verify`, which checks that the redacted text is gone.
- Run built-in structural compliance checks for PDF/A-2u and PDF/UA-1 with
  `--pdf-check` (does not replace external validators such as veraPDF).
- Accept `-V pdf-max-pages=N`, with a cap of 10,000 pages.
- Fix tables with code, lists, and row spans, the table of contents,
  numbering, abstracts, captions, landscape pages, paper sizes, SVG
  clipping, and Typst table cell placement.
- Render colored syntax highlighting inside embedded PDF code blocks using the
  active highlight style and custom `--syntax-definition` files (while
  respecting `--no-highlight` and `monochrome` styles, PDF/A-2u color spaces,
  and PDF/UA-1 tagging).
- Harden SVG `<text>` and `<tspan>` rendering in embedded PDF with multi-span
  horizontal positioning, `text-anchor` alignment, whitespace preservation, and
  selectable Unicode text extraction.
- Propagate PDF/UA `/O /Layout /WritingMode` (`/RlTb` and `/LrTb`) between the
  embedded PDF writer and PDF reader so mixed RTL and LTR paragraphs keep exact
  logical reading order regardless of CSS text alignment.
- Read untagged and academic PDF files by their layout, with headings,
  columns, lists, tables, and footnotes.

### Document workflows

- Write live Word citation and cross-reference fields with
  `--docx-live-fields`. Round trip CriticMarkup between Markdown and Word
  tracked changes and comments.
- Import pages exported from Notion and Confluence, and normalize Google Docs
  HTML. Optimize build assets with `--optimize-assets`.
- Draw native data charts with `x_charts`. Add Mermaid ER, class, state, and
  Gantt diagrams to `x_diagrams`.
- Add `weavon merge` for mail merge from a template and rows of data.
- Add structured loss reports with `--loss-report` and `weavon audit`.
- Keep a persistent `.weavon-cache` for incremental builds, and scroll the
  editor and `weavon preview` together in both directions.
- Record the source span of each block and of key inlines (links, images,
  code, math, emphasis) in the Markdown, CommonMark, LaTeX, HTML and Typst
  readers. The spans are in a side table, so the AST, its JSON form and
  conversions without spans do not change. `weavon lint` and `weavon lsp`
  use the spans for exact ranges of findings, the outline, definitions and
  hover, in each of these formats.
- A `W005` or `W009` finding has the range of the link destination or the
  citation key, so the LSP quick fix replaces only that text.
- Support `syntax-definitions` in `weavon.yaml` book configs, include syntax
  highlighting CSS and responsive `.columns` / `.column` flexbox CSS in HTML
  books, resolve cross-chapter `@sec:` and `#id` targets in multi-file and
  book-project `weavon lint` runs, and format Markdown grid tables containing
  code blocks cleanly in `weavon fmt` and `weavon fmt --check`.
- In native mode, read the output of a JSON filter that uses
  `pandoc-api-version` 1.22 by removing `Null` blocks and converting
  implicit figures into `Figure` blocks. Pass `--filter-api=1.22` (or set
  `filter-api` in `weavon.yaml`) to also write `pandoc-api-version` 1.22.2.1
  JSON to external, WebAssembly, and Lua `run_json_filter` filters,
  downgrading every `Figure` block across the document and exposing
  `PANDOC_API_VERSION=1.22.2.1` and `PANDOC_VERSION=2.19.2`. Give a clear
  error for another unsupported version, hint `--filter-api=1.22` when a
  filter fails with a version mismatch, and give a filter the
  `PANDOC_API_VERSION` variable. Explain a failed `must_be_at_least` check
  of a Lua filter. Compatibility mode keeps the messages and options of
  Pandoc.

### C ABI, bindings, and distribution

- Add `weavon_convert_ex` with the `WeavonConvertOptions` struct. Initialize
  the struct with `weavon_convert_options_default`.
- Add cancel tokens (`weavon_cancel_token_new`, `weavon_cancel_token_cancel`,
  `weavon_cancel_token_is_cancelled`, `weavon_cancel_token_free`), timeouts
  with `timeout_ms`, and the status codes 5 (`WEAVON_ERR_CANCELLED`) and 6
  (`WEAVON_ERR_TIMEOUT`). Add `weavon_list_input_formats` and
  `weavon_list_output_formats`.
- End a text fragment with one trailing newline in each interface, as the
  command line does.
- Add `timeout_ms` to the Python package, with `WeavonCancelledError` and
  `WeavonTimeoutError` in both the `ctypes` and the PyO3 backends.
- Add `ResultCode.CANCELLED` (5) and `ResultCode.TIMEOUT` (6) to the Node.js
  package, and export the AST types and builders as `weavon/ast`.
- Expose the structured Pandoc warning log in WebAssembly and Node.js through
  the additive `weavon_wasm_convert_with_log` / `convertWithLog` API (leaving
  existing `convert()` output unchanged), and wire common Pandoc options
  (`html_math_method`, `toc`, `number_sections`, `shift_heading_level_by`,
  `wrap`, `metadata`, `variables`, `highlight_style`, and related writer flags)
  into `weavon-wasm` and `bindings/node`.
- Build Linux PyPI wheels against `manylinux_2_28` (for RHEL/Rocky/Alma 9 and
  Amazon Linux 2023 compatibility) alongside a source distribution (`sdist`).
- Publish prebuilt static Linux musl binaries (`x86_64-unknown-linux-musl`
  and `aarch64-unknown-linux-musl`) and prebuilt C ABI library archives.
- Publish the workspace crates on crates.io, so `cargo install weavon-cli`
  works. Source installs skip Zopfli compression unless `WEAVON_ZOPFLI=1` is
  set, so they build fast.
- Lower the minimum supported Rust version (MSRV) from 1.99 to <!-- fact:msrv -->1.88<!-- /fact --> across
  all <!-- fact:crates -->61<!-- /fact --> workspace crates, WebAssembly, and Python and Node.js native
  bindings.

### Command line

- Group the commands in `weavon --help`. `weavon help convert` and
  `weavon convert --help` explain the conversion options, and
  `weavon --help-all` prints every native and Pandoc option.
- Suggest the nearest command, option, format, or extension after a typing
  error.
- Write `weavon build` output into `dist/` when no `--output-dir` is given.
  The input walk skips the output folder, earlier Weavon output folders, and
  the `dist`, `target`, and `node_modules` folders, so `weavon build .` never
  reads its own output.
- Read `pdf-css` from the book subfolder and accept `--toc=false` in book
  builds.
- Add proxy support and `--from DIR` offline installation for
  `weavon setup --fonts`.
- Pandoc compatibility mode stays unchanged by these changes.

### Security, multilingual support, and bug fixes

- Harden multilingual and complex-script handling across CJK, Korean NFC and
  NFD, Arabic, Persian, Urdu, and Hebrew RTL, Thai, Devanagari, Vietnamese,
  Romanian, Cyrillic, Greek, and emoji ZWJ sequences across readers, writers,
  font shaping, and embedded PDF layout.
- Enforce `--sandbox` for Typst `#include`, `#import`, and `#read`, and for
  Org `#+INCLUDE:`.
- Fix a crash in `weavon lsp` and `weavon mcp` on an unfinished `.bib`
  entry.
- Fix a panic in the RST reader on a trailing backslash.
- Reject deeply nested Org and RST lists quickly, instead of a scan that
  takes quadratic time.
- Handle macOS APFS `ENOATTR` errors cleanly when reading compressed system
  files.
- Validate the arguments of `weavon mcp` tools strictly, and log the root
  folder and the authentication state of `weavon mcp --http`.
- Detect short lossless `VP8L` WebP images under 30 bytes in `weavon-archive`
  (#23), update cached PPTX media entries when native mode rasterizes reused
  SVG slides to PNG (#24), and project PDF linear gradient bands in gradient
  space under non-conformal transforms (#25).
- Close gaps in `weavon redact`, configuration trust, server binding,
  diagnostics, and `weavon merge` that a security review found.

### Speed and binary size

- Make the hot paths faster in the Markdown, CommonMark, HTML, and LaTeX
  readers and writers, the Pandoc JSON codec, the syntax highlighter, and
  the DOCX reader. JSON input that is already canonical passes through with
  one validation pass.
- Keep the shipped macOS ARM64 `dist` binary at <!-- fact:binary_size_bytes -->8,979,200 bytes<!-- /fact --> (<!-- fact:binary_size_mb -->8.98 MB<!-- /fact -->) after
  adding embedded PDF syntax highlighting, SVG text hardening, and WebAssembly
  log support.
- Split hot code and cold code into 10 internal crates, so that the hot code
  compiles for speed and the cold code compiles for size. The
  [architecture decision record](docs/ARCHITECTURE.md#adr-hot-and-cold-split-crates)
  explains the split and the plan to remove it.
- Compact cold tables, share one sort routine for cold call sites, discard
  unused unwind data on Linux, and use smaller linker settings on Windows.

### Contributors

Thanks to @MedicV2 (PRs #9 to #19), @Felix2180 (PR #20), @OnurrUgur
(PRs #23 to #25), and @tomscytale (PR #1) for their pull requests in this
release, and thanks to everyone who reported issues.

## [0.2.0] - 2026-12-04

### Wave 2. Compatibility and shared code

- Reuse Unicode general category tables across the workspace. Use Weavon's
  own XML and ZIP parsers in document conversion and its JSON codec in the
  CLI paths that used `serde_json`.
- Match more Pandoc 3.13 cases for defaults files, structured logs, metadata,
  Markdown tables, and EPUB chapter templates. See the
  [closed cases](docs/ISSUES.md).
- Route sandboxed Lua file access through the host and bound Lua
  execution. Add `Host::fetch` for bounded HTTP requests and support
  extraction of the main article from a web page.

### Wave 3. Embedded PDF and Office files

- Extend `--pdf-engine=embedded` with subset Unicode fonts, line breaking,
  bidirectional text, math, and vector images. The engine writes tagged PDF
  and can declare PDF/A-2u and PDF/UA-1 in its metadata.
- Add the `weavon-font` and `weavon-vector` crates. Render supported SVG
  artwork in PDF and rasterize SVG where the output format requires pixels.
- Warn when the embedded engine cannot render a raw LaTeX construct. Use
  `--pdf-fallback=document` to report that the document needs an external
  engine. Convert with an external engine for content such as TikZ.
- Preserve source package parts during native DOCX-to-DOCX and
  PPTX-to-PPTX conversions. Unchanged packages can make a lossless round
  trip. Edited parts can require regeneration.
- Improve reading order and table recovery in born-digital PDFs.

### Wave 4. Filters and native bindings

- Accept `--filter FILE.wasm` in native mode. `weavon-wasm-filter` runs
  reactor modules and WASI Preview 1 command modules with limits on memory,
  instructions, and output. The interpreter blocks access to host files
  and sockets.
- Add PyO3 and Node-API modules for in-process conversion and document tree
  filters. The native modules have their own Cargo manifests. The registry
  workflows build Python wheels with the C library and bundle WebAssembly
  for npm.
- Allow explicitly configured native HTTP services to run sandboxed Lua
  filters. Keep filter limits in the conversion context.

### Wave 5. Editor and publishing tools

- Add `weavon mcp` for the Model Context Protocol, `weavon lsp` for the
  Language Server Protocol, and `weavon preview` for a local server that
  reloads the document when it changes.
- Add `weavon extract` for Markdown, JSON, or chunks. Connect an external
  optical character recognition tool to extract text from scanned PDF pages.
- Add `weavon redact` for selected sensitive data and metadata.
  Add `weavon git-setup` to configure text diffs for Office and PDF files.
- Include tables from CSV, TSV, XLSX, and JSON through `x_include`.
  Select columns, ranges, or JSON values at build time.
- Build PDF, EPUB, DOCX, and HTML books from one project file. Optionally
  write an HTML search index. Reuse compiled templates across book builds.
- Add starter templates for papers, résumés, books, slides, invoices,
  and reports.

### Wave 6. Conversion performance and release

- Load abbreviations and translations only when the conversion needs them.
  Reduce work in the DOCX reader and the syntax highlighter.
- On Apple Silicon ARM64 with macOS, the stripped `dist` binary is
  9,256,784 bytes (9.26 MB, 8.83 MiB). It is 120,736 bytes smaller than
  the v0.1.0 binary in this comparison. It links only to
  `/usr/lib/libSystem.B.dylib` on macOS.
- On the quiet 1 MB workloads, median conversion times are 15.3x to 49.7x
  as fast as Pandoc 3.13. See [the benchmark tables](https://github.com/weavon/weavon/blob/v0.2.0/docs/BENCHMARKS.md#weavon-v020)
  for times, memory use, and the v0.1.0 comparison.
- Match 65,891 of 65,937 Pandoc 3.13 baseline units (99.93%). The other
  46 units differ on purpose.
- Set the project site to [weavon.org](https://weavon.org/). Install with
  `curl -fsSL https://weavon.org/install.sh | sh`. The workspace, bindings,
  package manifests, and VS Code extension use version `0.2.0`.

## [0.1.0] - 2026-12-02

This is the first release of Weavon, a Rust document converter that is
compatible with Pandoc 3.13. Every result in this section is a measured
result of `v0.1.0`.

### Project name

The project changed its name from Randoc to Weavon before the first release.
The crates, the program, the C, WebAssembly, Python, and Node interfaces, the
configuration files, and the environment variables now use the names
`weavon`, `Weavon`, and `WEAVON_*`. The repository is
<https://github.com/weavon/weavon>.

### Installation and distribution

- On macOS and Linux, one command installs Weavon.
  `curl -fsSL https://weavon.org/install.sh | sh` detects the
  operating system and the processor, downloads the matching archive from
  the GitHub Release, checks its SHA-256 checksum, and installs `weavon`
  into `~/.local/bin`. With `--as-pandoc` the script also makes a `pandoc`
  link to `weavon`, and `--uninstall` removes both.
- On Windows, `irm https://weavon.org/install.ps1 | iex` does
  the same job. The script works in Windows PowerShell 5.1 and in
  PowerShell 7, checks the SHA-256 checksum, installs `weavon.exe`, and
  adds its folder to the user `PATH` one time.
- Rust users can install with
  `cargo binstall --git https://github.com/weavon/weavon weavon-cli`,
  because the crate metadata points to the release archives.
- GitHub Actions users can install Weavon on Linux, macOS, and Windows
  runners with `weavon/weavon@v0.1.0` and optional `as-pandoc: true`.
- Each GitHub Release has archives for 5 targets, a `.sha256` file for each
  archive, and a `SHA256SUMS.txt` file that holds all the checksums. The
  `publish.yml` workflow publishes the Python package, the npm package, the
  crates, and the VS Code extension as separate opt-in jobs using Trusted
  Publishing where supported.
- The published container image (`ghcr.io/weavon/weavon`) copies the `dist`
  release binary (`panic = "abort"`, exit code 62 on an internal error, so
  run long-lived servers with `--restart` or behind a supervisor). Building
  from source with `docker build --build-arg WEAVON_SOURCE=source .` uses
  `--profile dist-lib` (`panic = "unwind"`) so `weavon server` catches
  unexpected panics in process and returns HTTP 500 without restarting.

### Command-line tools

- `weavon init` writes a starter `weavon.yaml` with three profiles named
  `web`, `pdf`, and `llm`. If a `weavon.yaml` is already present, the
  command leaves it alone unless you add `--force`.
- `weavon setup` turns on drop-in mode. With `--as-pandoc` it makes a
  `pandoc` link to `weavon`, and on Windows that link is a hard link or a
  copy. With `--unlink` it removes the `pandoc` link, but only when the
  link points to `weavon`. With no flag it prints the drop-in status and
  the commands for drop-in mode and shell completions.
- Compat mode reads `init` and `setup` as input file names, as Pandoc does,
  so `pandoc init` still converts a file called `init`.
- `weavon completions bash|zsh|fish|powershell` prints a completion script
  for the subcommands, the options, the input and output formats, and the
  PDF engines. Weavon builds these scripts from its own option tables, and
  `weavon completions --help` shows the install command for each shell.
- `weavon doctor` reports on the `pandoc` program on the `PATH`. It tells
  you whether `pandoc` is Weavon in drop-in mode, another program, or
  missing, and it gives a hint for each case. `weavon doctor --json` adds
  the fields `pandoc_on_path` and `pandoc_is_weavon`.
- `weavon --help` starts with quick start examples and a list of the
  commands. `weavon --compat=pandoc-3.13 --help` and `pandoc --help` keep
  the help text of Pandoc 3.13.

### Formats and features

- Weavon reads all 52 input formats and writes all 77 output formats of
  Pandoc 3.13, with all 90 extensions.
- Lua 5.4.8 filters, custom readers, and custom writers run with LPeg 1.1.0,
  and all 468 names of the Pandoc 3.13 Lua interface are available.
- JSON filters work.
- Citations follow CSL 1.0.2. Weavon includes its own default style and
  locales, so `--citeproc` works without `--csl`.
- PDF output goes through the 15 external engines of `--pdf-engine`.
- `--embed-resources` and `--self-contained` embed resources in HTML output.
- Code highlighting covers all 194 of 194 Pandoc 3.13 built-in languages,
  combining 62 KDE language definitions (plus the shared Alerts helper) and
  132 original Rust definitions embedded in `clean-syntaxes.zlib`, with 0
  differences across 13,986 replay cases.
- The conversion server runs as `weavon server`, `weavon-server`, or
  `pandoc-server`, over HTTP or as a CGI program (`pandoc-server.cgi`).
- Weavon runs as `pandoc` through a link, and the first line of `--version`
  is then `pandoc 3.13`.

### Native mode and developer workflows

These features follow [ADR 34](docs/ADR.md#adr-34-developer-wishlist-native-extensions-spanned-diagnostics-llmrag-ingestion-and-semantic-diff).
Each feature that a user can see is active only in native mode. Compat mode,
which `--compat=pandoc-3.13` or the program name `pandoc` selects, keeps the
behavior of Pandoc 3.13.

- Weavon has two modes. `CompatMode` selects compat mode or native mode
  before Weavon reads a defaults file, and each extension that exists only
  in native mode has the prefix `x_`.
- The AST and core crates hold the foundations, which are the Myers
  semantic diff, `SourceMap` and `SpanTable` source spans, SARIF 2.1.0
  diagnostics, `CancelToken`, the input format sniffer, and
  `weavon::Pipeline`.
- Native subcommands cover `weavon init`, `weavon setup`, `weavon build`,
  `weavon watch`, `weavon chunk`, `weavon diff`, `weavon lint`,
  `weavon fmt`, `weavon inspect`, `weavon doctor`, `weavon completions`,
  and `weavon server`.
- Weavon finds the project configuration in `weavon.yaml` and applies named
  profiles with `--profile`. `--print-config` prints each value and where it
  came from. Keys that run programs or write files need `--trust-config`.
- Batch conversion runs in parallel (`weavon build`, `--output-dir`, `-j`).
  Weavon also sniffs the format of standard input, gives "did you mean?"
  hints, and supports `--diagnostics=human|json|sarif`.
- LLM and RAG ingestion uses `--main-content`, `--clean`, `--base-url`,
  `-t llm-markdown`, `weavon chunk`, and `--emit-llms-txt`.
- `weavon diff` writes DOCX redlines as native `<w:ins>` and `<w:del>`
  tracked changes, and it also writes CriticMarkup, HTML, Markdown, JSON, or
  PDF redlines.
- The `-f obsidian` preset turns on `x_callouts`, `x_alerts`, `x_embeds`,
  `x_block_refs`, and `x_tags`. Callouts become canonical HTML5 and DOCX
  callouts, and 5 static site writers are new (`docusaurus-mdx` with
  `x_mdx_safe`, `mkdocs-md`, `hugo-md`, `starlight-md`, and `myst-md`).
- `x_include` transcludes files. It stays inside the project root and stops
  at cycles and at a size budget.
- `x_crossref` numbers figures, tables, equations, listings, and sections
  before `--citeproc` runs.
- `x_diagrams` draws Mermaid flowcharts and sequence diagrams, Graphviz DOT,
  and D2 as SVG with pure-Rust renderers and a content-hash cache.
- Citation lockfiles are new.
  `--resolve-citations=off|lockfile|update` resolves `doi:`, `arxiv:`,
  `pmid:`, and `isbn:` keys through `weavon-citations.lock.json`, and the
  `lockfile` mode makes no network request.
- DOCX, EPUB, ODT, and PPTX output is byte-identical on each run when
  `SOURCE_DATE_EPOCH` is set.
- `--preserve-yaml-types` keeps the source text of a YAML scalar, so `3.10`
  stays `3.10`.
- Native mode handles more XLSX and PPTX input. The XLSX reader
  resolves absolute part paths (from `openpyxl` and `pandas`) and joins
  rich-text runs, and the PPTX reader reads the shapes inside group shapes.
- `weavon watch` converts again when a file that the conversion reads
  changes. With `--sandbox` it watches only the input files and
  `weavon.yaml`. It writes the output to a new temporary file and then
  renames that file.

### Embedding, sandbox, and limits

These features start Phase 3 of docs/VISION.md.

- The `weavon-c` crate provides a C ABI (`cdylib` and `staticlib`) with the
  header `include/weavon.h`. Its functions are `weavon_convert`,
  `weavon_diff`, `weavon_chunk`, `weavon_lint`, `weavon_result_free`, and a
  version function. Each call runs with `PureHost::sandboxed()` (no files, no
  network, and no processes), with 64 MiB input and output limits, on its own
  thread with an 8 MiB stack. A panic gives `WEAVON_ERR_PANIC`.
  `weavon_result_free` takes a pointer to the result and clears it, so a
  second call does nothing.
- The `weavon` crate has Cargo features. The default feature `all-formats`
  turns on `format-markdown`, `format-html`, `format-latex`,
  `format-office`, `format-epub`, `format-xml`, `format-academic`,
  `format-wiki`, `format-markup`, and `citeproc`.
- The workers of `weavon build` share file bytes and parsed bibliographies
  through `weavon::cache::BatchCache`. The cache keeps only regular files, at
  most 16 MiB for each file and 512 MiB in total. Each worker has its own
  working directory and environment (`ScopedNativeHost`).
- `PolicyHost` in `weavon-core` lets an embedder limit a host to read roots,
  write roots, a URL host allow list, and a process allow list.
- Lua filters have a deadline and a cancel hook.
- `Limits::max_macro_expansions` limits LaTeX macro expansion. The default
  stays 1,000,000, and the error code is `E_LATEX_MACRO_LIMIT`.
- `x_diagrams` SVGs go into the media bag for DOCX, ODT, PPTX, and EPUB
  output, and text writers keep `data:` URI images.

### Embedded PDF engine and native server

These features start Phase 4 of docs/VISION.md.

- An embedded PDF 1.7 engine in pure Rust is available as
  `--pdf-engine=embedded` in native mode. It writes the PDF directly from
  the document tree. Because it needs no TeX Live and runs no external
  program, it works with `--sandbox` and with an empty `PATH`. The crate has
  `#![forbid(unsafe_code)]`. The engine writes `/Outlines` bookmarks,
  internal and external links, tables with repeated header rows, code
  blocks, callouts, footnotes, and page numbers. It uses the standard PDF
  fonts Helvetica and Courier with the WinAnsi encoding, so it embeds no
  font data. With `SOURCE_DATE_EPOCH` set, the PDF bytes are the same on
  each run. Raw LaTeX gives the warning `W_PDF_UNSUPPORTED_RAW_LATEX`.
- `weavon diff old.md new.md -o redline.pdf` writes a PDF redline that draws
  insertions and deletions as colored, underlined, and struck-through text.
- `weavon-server` and `weavon-c` write PDF inside the process. In native
  mode, `weavon_convert` with the output format `pdf` uses the embedded
  engine.
- `weavon server` and `weavon-server` have native routes. `GET /healthz`
  gives the health state, and `GET /metrics` gives Prometheus counters
  (`weavon_requests_total`, `weavon_conversions_total`,
  `weavon_errors_total`, `weavon_timeouts_total`, and `weavon_in_flight`).
  `POST /v1/convert`, `/v1/diff`, `/v1/chunk`, and `/v1/lint` take the raw
  request body, with no JSON wrapper and no Base64, and give the raw output
  bytes. `/v1/convert?to=pdf` and `/v1/diff` with `"to": "pdf"` write PDF.
  Each error has a JSON body, and `weavon server --help` lists these routes.
  `--compat=pandoc-3.13` turns them off.
- Server conversions stop cooperatively. Each conversion job has a
  `CancelToken`, which the server cancels when the request deadline passes
  or when the server stops. The long loops in the PDF layout, the semantic
  diff, and the chunker check the token.
- `pandoc-server`, `pandoc-server.cgi`, and `--compat=pandoc-3.13` keep the
  routes, the bytes, and the help text of Pandoc 3.13.

### Images, accessible PDF, SVG math, and WebAssembly

These features continue Phase 4 of docs/VISION.md.

- The embedded PDF engine compresses its content streams with Flate. The
  compressed bytes depend only on the input, so `SOURCE_DATE_EPOCH` output
  stays the same on each run.
- The embedded PDF engine embeds images. A JPEG file goes into the PDF
  without change. A PNG file is decoded, and its transparent pixels go into
  a `/SMask` soft mask. The `width` and `height` attributes set the size. An
  image that the engine cannot read gives the warning
  `W_PDF_IMAGE_FALLBACK`, and the PDF shows the alt text instead. Limits on
  pixels, decoded bytes, image count, and decode attempts keep broken or
  very large images from using too much memory.
- Each embedded PDF carries `PDF/UA` tags for accessibility. The file has a
  structure tree with headings, paragraphs, lists, tables, links, notes, and
  figures with alt text, an XMP metadata stream, and the document language.
  Page numbers, rules, and repeated table headers are artifacts.
- In native mode, HTML conversion can turn TeX math into SVG, so the HTML
  needs no MathJax. You can ask for it with `--math-svg`,
  `--math-method=svg` (with `mathsvg` as an alias), `html-math-method: svg`
  (or `mathsvg`) in a defaults file, `math=svg` on the server, or
  `"math": "svg"` in WASM. `--compat=pandoc-3.13` refuses these options.
- The WebAssembly crate `weavon-wasm` comes with an ESM wrapper
  (`crates/weavon-wasm/js/weavon.mjs`, with TypeScript types) that gives
  `convert`, `convertBytes`, `diff`, `chunk`, `lint`, and `sniffFormat`.
  Each call runs in a sandbox with no files, no network, and no processes.
  With the tuned `dist` profile, the core bundle for Markdown and HTML is
  4,415,781 bytes raw (4.21 MiB) and 1,952,445 bytes (1.86 MiB) gzipped,
  converting 100 KB Markdown to HTML in 9.62 ms and 100 KB CommonMark to
  HTML in 6.48 ms in Node.js v22.23.2. Adding `--features pdf` (PDF writer
  and PDF reader) gives 4,899,614 bytes raw (4.67 MiB) and 2,133,909 bytes
  (2.04 MiB) gzipped. The `dist-wasm` profile shrinks the core bundle to
  1,798,658 bytes (1.72 MiB) gzipped at 1.42x slower speed, so the website
  playground and Node bindings keep `dist`.

### PDF input, bindings, and editor plugins

- The opt-in Cargo feature `reader-pdf` reads born-digital PDF files
  (`weavon_pdf::read_pdf`). The reader parses PDF 1.0 to 1.7, with classic
  cross-reference tables, cross-reference streams, and object streams. A
  tagged PDF gives its blocks from the structure tree, and an untagged page
  gives headings, paragraphs, lists, tables, and code blocks from the
  layout.
- A page with images and no text can go to an OCR engine through the
  `PdfPageFallback` hook (`read_pdf_with_fallback`). With no hook, the page
  gives the warning `W_PDF_SCANNED_PAGE_NEEDS_OCR`.
- The PDF reader limits its work on hostile input on each surface, even when
  the caller sets no deadline. Budgets for each document limit the content
  tokens, the lexed content bytes, the form XObject runs, the kept text, the
  text runs, the decoded stream bytes, the parse work, the font work, and
  the text of the `/ToUnicode` CMaps. A page or a document above a budget
  gives the warning `W_PDF_PAGE_TRUNCATED`, and the reader keeps the text
  before the limit.
- PDF input is a native feature. `--compat=pandoc-3.13` gives the error of
  Pandoc 3.13 for `-f pdf`, `-f PDF`, and `-f pdf+smart` on the command
  line, the server, the C ABI, WASM, Python, and Node.
- The Python package in `bindings/python` calls the C ABI through `ctypes`,
  with no subprocess and no dependency. It gives `convert`, `diff`, `chunk`,
  `lint`, a typed Pandoc AST, `walk` for filters written in Python, and a
  drop-in `pypandoc` module, and each error that it raises is a
  `WeavonError`.
- The Node package in `bindings/node` runs the `dist` WebAssembly module
  inside the process, with no subprocess and no npm dependency. It gives the
  same operations, a typed AST with builders, `walk`, `transform`,
  TypeScript types, and the `weavon/vite` plugin for Vite and Rollup. A
  panic traps inside the WebAssembly instance while the Node process
  continues, and the Vite plugin resets automatically.
- Editor and repository integrations ship in `plugins/vscode` (VS Code
  extension), `plugins/weavon.nvim` (Neovim plugin), and `.pre-commit-hooks.yaml`
  (`weavon-lint`, `weavon-fmt`, and `weavon-fmt-write`).
- CI tests the installers, the ecosystem suites, the Python package with
  `weavon-c`, both WASM bundles, the Node package and Vite plugin, and the
  VS Code extension.

### Panics, binary size, and performance

All size and speed optimizations keep `--compat=pandoc-3.13` output
byte-equal to Pandoc 3.13.

- The `dist` CLI profile sets `panic = "abort"`, removes unwind tables and
  landing pads (saving about 2.2 MB), tunes `opt-level = "s"` on the 11 hot
  crates with `opt-level = 3` on `zlib-rs`, and targets
  `MACOSX_DEPLOYMENT_TARGET=12.0` on macOS. The panic hook prints a
  diagnostic and exits with code 62 on an internal error, while Lua errors
  never unwind Rust frames.
- The `dist-lib` profile inherits `dist` and keeps `panic = "unwind"` for
  the C ABI (`weavon-c`), Python bindings (`bindings/python`), and
  source-built Docker images (`docker build --build-arg WEAVON_SOURCE=source .`),
  and can also be used for `weavon server` builds that prefer in-process
  `catch_unwind` HTTP 500 recovery over supervisor restarts (see
  [`docs/SERVER.md`](docs/SERVER.md)).
- The stripped ARM64 `dist` binary is 9,377,504 bytes (8.94 MiB, 9.38 MB),
  and the shipped ARM64 binary before `strip` is 9,432,128 bytes (9.43 MB).
  The stripped binary is 20.8 times smaller than Pandoc 3.13 (195.35 MB),
  18.6% smaller than Carta 0.0.16 binary alone (11.52 MB), and 42.7% smaller
  than Carta plus its required `syntax/` directory (16.37 MB).
- Compact 32-byte AST nodes using `CompactString` cut allocation overhead
  and peak memory across readers and writers. Embedded syntax definitions,
  CSL styles, CSL locales, and templates stay compressed in the binary and
  decompress on first use.
- On a quiet Apple M1 (21 interleaved `posix_spawn` runs, all 11 outputs
  byte-equal to Pandoc 3.13), Weavon beats Pandoc 3.13 by 16.8x to 46.1x in
  wall time and 4.2x to 17.5x in peak RSS, beats Carta 0.0.16 on all 11
  cases in speed (1.13x to 1.77x faster default, 1.22x to 1.67x with
  `--mathml`) and peak RSS (1.04x to 3.66x lower), and beats ferrodoc 1.0.1
  on all 10 supported cases in speed (1.20x to 3.82x faster) and peak RSS
  (1.04x to 3.00x lower). Cold start (`--version`) takes 2.65 ms and
  2.5 MiB RSS. Five-run interleaved peak RSS medians confirm Weavon uses the
  least memory on the three tightest cases as well.
- [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md) gives the method, medians,
  instruction counts, commands, and raw data.

### Compatibility results

- In the conformance harness, 65,891 of 65,937 units are equal (99.93%), with
  0 regressions.
- In the Pandoc 3.13 test suite, 2,228 of 2,231 tests pass. The 3 failures are
  the GPL shell completion scripts.
- In the real-document corpus, 690 of 690 units are equal.
- In the server parity suite, 25 of 25 groups are equal over HTTP and CGI
  (50 of 50 checks).
- In the full server matrix, 67,813 of 67,828 units are equal over HTTP and
  CGI (99.98%). The 15 other units differ on purpose, as rows I-JSON-01,
  I-SERVER-04, and I-CLI-09 of `docs/ISSUES.md` explain.

### Known differences

Some formats, options, and default data give different results from Pandoc
3.13. The [README](README.md) lists the differences that users can see, and
[`docs/ISSUES.md`](docs/ISSUES.md) lists all known differences.

[Unreleased]: https://github.com/weavon/weavon/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/weavon/weavon/releases/tag/v0.3.0
[0.2.0]: https://github.com/weavon/weavon/releases/tag/v0.2.0
[0.1.0]: https://github.com/weavon/weavon/releases/tag/v0.1.0
