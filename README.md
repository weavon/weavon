<p align="center">
  <a href="https://weavon.org/">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="assets/weavon-wordmark-dark.png">
      <source media="(prefers-color-scheme: light)" srcset="assets/weavon-wordmark-light.png">
      <img src="assets/weavon-wordmark-light.png" width="740" alt="weavon">
    </picture>
  </a>
</p>

<p align="center">Drop-in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> in one <!-- fact:binary_size_mb -->11.33 MB<!-- /fact --> Rust binary, with a built-in PDF engine that needs no TeX.</p>

<p align="center"><a href="https://github.com/weavon/weavon/releases/tag/v0.3.3"><img alt="Release v0.3.3" src="https://img.shields.io/badge/release-v0.3.3-0b0b0b"></a> <a href="https://weavon.org/dashboard.html"><img alt="100.00% of stored Pandoc 3.15 conformance tests pass" src="https://img.shields.io/badge/Pandoc%203.15%20conformance%20tests-100.00%25-0b0b0b"></a> <a href="#license"><img alt="License MIT or Apache-2.0" src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-262626"></a></p>

```sh
# Convert Markdown to HTML, Word, and PDF. The PDF needs no TeX installation.
weavon notes.md -s -o notes.html
weavon notes.md -o notes.docx
weavon notes.md -o notes.pdf
```

<p align="center"><a href="https://weavon.org/"><strong>Website</strong></a> · <a href="https://weavon.org/playground.html">Playground</a> · <a href="https://weavon.org/pdf-reflow.html">PDF editor</a> · <a href="https://weavon.org/benchmarks.html">Benchmarks</a> · <a href="https://weavon.org/dashboard.html">Compatibility</a> · <a href="https://weavon.org/install.html">Install</a> · <a href="docs/NATIVE_FEATURES.md">Native features</a> · <a href="docs/INTEGRATIONS.md">Integrations</a> · <a href="https://github.com/weavon/weavon/tree/main/docs">Docs</a></p>

Weavon converts documents between formats such as Markdown, Word, HTML,
LaTeX, and PDF. The Rust binary includes a PDF engine, so you can write PDFs
without installing TeX. In native mode, Weavon reads <!-- fact:native_inputs -->67<!-- /fact --> formats
and writes <!-- fact:native_outputs -->86<!-- /fact -->. Run it as `pandoc` or pass `--compat=pandoc` to use
the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> command line with <!-- fact:compat_inputs -->52<!-- /fact --> input formats and <!-- fact:compat_outputs -->77<!-- /fact --> output formats.

Weavon <!-- fact:weavon_version_v -->v0.3.3<!-- /fact --> passes <!-- fact:conformance_of -->67,395 of 67,395<!-- /fact --> stored <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> test units
(<!-- fact:conformance_pct -->100.00%<!-- /fact -->). Of these, <!-- fact:conformance_byte_identical -->67,262<!-- /fact --> produce identical bytes.
See [Differences from Pandoc](#differences-from-pandoc) before you switch
an existing workflow.

Start with [installation](#quick-install) or [try a conversion](#quick-start).
The [native features guide](docs/NATIVE_FEATURES.md) covers document search,
Word redlines, mail merge, redaction, and publishing.

## What changed in <!-- fact:weavon_version_v -->v0.3.3<!-- /fact --> (compared with <!-- facts:history-start -->v0.2.0<!-- facts:history-end -->)

Weavon <!-- fact:weavon_version_v -->v0.3.3<!-- /fact --> (<!-- fact:release_date -->2026-12-26<!-- /fact -->) targets <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
Use `weavon pdf sign` to sign a PDF and `weavon setup git` to merge Word files
in Git. Run `weavon check` to check citations, PDF signatures, PDF/X profiles,
or Factur-X invoices. Use `weavon diff --matrix` to compare clauses across
several documents.

The [changelog](CHANGELOG.md#033---2026-12-26) lists every item.

| Area | <!-- facts:history-start -->Weavon v0.2.0<!-- facts:history-end --> | <!-- fact:weavon_release_v -->Weavon v0.3.3<!-- /fact --> |
| --- | --- | --- |
| Pandoc target | <!-- facts:history-start -->Pandoc 3.13 (65,891 of 65,937 units, 99.93%)<!-- facts:history-end --> | <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> (<!-- fact:conformance_of -->67,395 of 67,395<!-- /fact --> units, <!-- fact:conformance_pct -->100.00%<!-- /fact -->, <!-- fact:conformance_regressions -->0<!-- /fact --> regressions) via `--compat=pandoc` and the `pandoc` link of `weavon setup pandoc` |
| Embedded PDF engine | Croscore fonts, presets, SVG vectors, basic layout | Word to PDF with open substitutes for the Office fonts (`weavon setup --fonts office`), CSS Paged Media, Knuth-Plass line breaking, hyphenation, microtypography, `.ttc` font collections, CID CFF CJK fonts, RTL fixes, PDF merge (`--pdf-prepend`, `--pdf-append`), watermarks, Bates numbers, and built-in PDF/A-2u and PDF/UA-1 checks |
| PDF reader and redaction | Tagged PDF and basic tables | Layout-aware academic multi-column PDF reader, encrypted PDF input, and `weavon redact --verify`. A redacted DOCX file keeps only the document body, and the report counts the headers, footers, comments, tracked changes, and custom XML parts that it omits |
| Publishing and workflows | Batch build, watch, diff, chunk, MCP, LSP, HTML books | Persistent `.weavon-cache`, `weavon merge` mail merge, live Word citation fields (`--docx-live-fields`), CriticMarkup round-trips, Notion (`-f notion`), Confluence (`-f confluence`), and Google Docs HTML import, `x_charts`, expanded Mermaid diagrams, Pikchr diagrams, calendar, contact, subtitle, and OpenDocument spreadsheet and presentation input, `weavon audit` loss reports with one `W_PDF_MATH_FALLBACK` event for each formula that the PDF engine cannot typeset, bidirectional preview scroll sync, and terminal progress for long conversions, `weavon build`, and `weavon watch` |
| Office and PDF editing | DOCX and PPTX round-trip | `weavon edit` replaces text, fills templates, and adds comments, tracked changes, rows, slides, and charts in DOCX, XLSX, and PPTX files. `weavon pdf` rotates, crops, merges, repairs, fills forms, stamps, signs, optimizes, and redacts PDF files. After `weavon setup git`, `git merge` merges Word files |
| Checks and search | `weavon lint`, `weavon diff`, and `weavon extract` | `weavon check --checks injection` finds hidden instructions to AI models in documents, PDF files, and mail. `weavon check --evidence` saves the input and findings in a signed ZIP file. `weavon check` also checks citations, PDF signatures, PDF/X profiles, and Factur-X invoices. `weavon diff --matrix` puts the clauses of many documents side by side. `weavon preflight` finds page layout problems. `weavon index`, `weavon grep`, and `weavon read` search a folder of documents and read one part in a token limit |
| Filters and source spans | Lua 5.4, JSON 1.23, WebAssembly filters | Bidirectional `1.22` JSON filter support (`--filter-api=1.22`) and exact source spans in `weavon lint` and `weavon lsp` |
| Command line, multilingual, and fixes | Single flat help list, basic script coverage | `--max-memory` for one native conversion, a memory limit for each `weavon server` conversion and `weavon mcp` tool call, `weavon mcp --max-input`, grouped `weavon --help` with typo suggestions, `weavon build` `dist/` defaults, proxy and `--from DIR` font setup, CJK, RTL, and emoji ZWJ fixes (with opt-in `shaper-harfrust` for Thai and Devanagari), stricter `--sandbox` for Typst and Org includes, LSP, MCP, and RST crash fixes, and a fix for macOS APFS `ENOATTR` errors |
| Bindings, packages, and Rust version | <!-- facts:history-start -->5 release targets, Rust 1.99<!-- facts:history-end -->, Python ctypes, Node.js WASM | <!-- fact:release_targets -->7<!-- /fact --> release targets with static Linux musl, Rust <!-- fact:msrv -->1.88<!-- /fact --> MSRV, `cargo install weavon-cli` on crates.io, prebuilt C ABI archives with cancel and timeout (`weavon_convert_ex`), Python and Node.js timeouts, and `weavon/ast` |

On <!-- fact:bench_where -->a GitHub Actions macOS ARM64 runner<!-- /fact -->, <!-- fact:measured_version_v -->v0.3.3<!-- /fact --> is <!-- fact:speed_geomean_x -->28x<!-- /fact --> faster than
<!-- fact:measured_pandoc -->Pandoc 3.15<!-- /fact --> as the geometric mean of <!-- fact:wall_count -->11<!-- /fact --> workloads, with a range of
<!-- fact:speed_range -->17x to 43x<!-- /fact -->. Markdown to HTML takes
<!-- fact:wall.md-html.weavon_ms -->52.29 ms<!-- /fact -->, and DOCX to JSON takes <!-- fact:wall.docx-json.weavon_ms -->34.19 ms<!-- /fact -->. The shipped macOS ARM64 binary is
<!-- fact:binary_size_mb -->11.33 MB<!-- /fact -->.
Weavon targets a sub-10 MB binary on Apple silicon by `v0.4.0`.

## Quick install

On macOS and Linux, one line installs the `weavon` program into
`~/.local/bin`.

```sh
curl -fsSL https://weavon.org/install.sh | sh
```

Add `--as-pandoc` to use Weavon as Pandoc right away. The installer then also
makes `~/.local/bin/pandoc` a link to Weavon, so each `pandoc` command runs
Weavon in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> mode.

```sh
curl -fsSL https://weavon.org/install.sh | sh -s -- --as-pandoc
```

On Windows, run the installer in PowerShell with the first line. Use the
second line in its place to also add a `pandoc` command.

```powershell
irm https://weavon.org/install.ps1 | iex
irm https://weavon.org/install.ps1 | iex; weavon setup pandoc
```

The installers download the prebuilt program of the latest release from the
[release page](https://github.com/weavon/weavon/releases) and check its
SHA-256 checksum before they install it. Prebuilt programs cover these
targets.

- macOS, `aarch64-apple-darwin` and `x86_64-apple-darwin`.
- Linux GNU, `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`.
  These programs are built on Ubuntu 22.04 and need `GLIBC_2.35` or newer.
- Static Linux musl, `x86_64-unknown-linux-musl` and
  `aarch64-unknown-linux-musl`. These programs run on Alpine, in scratch
  containers, and on Linux systems with a glibc older than 2.35.
- Windows, `x86_64-pc-windows-msvc`.

`install.sh` picks the musl target on musl Linux, or when `ldd` reports a
glibc older than 2.35. Set `WEAVON_TARGET` to choose a target yourself.

To check an archive that you download yourself, put `SHA256SUMS.txt` from the
same release in the same folder and run
`sha256sum --check --ignore-missing SHA256SUMS.txt`, or
`shasum -a 256 --check --ignore-missing SHA256SUMS.txt` on macOS. The command
prints `OK` after the archive name. On Windows, run this command in PowerShell
with the name of your archive in place of `ARCHIVE.zip`. It prints `True` when
the archive matches its row in `SHA256SUMS.txt`, and `False` when it does not.

```powershell
$f = 'ARCHIVE.zip'; "$((Get-FileHash $f).Hash)  $f" -in (Get-Content SHA256SUMS.txt)
```

To verify that a downloaded release archive or package came from this
repository's release workflow, run
`gh attestation verify --repo weavon/weavon --signer-workflow weavon/weavon/.github/workflows/release.yml -- ARCHIVE`.
From a repository checkout, you can also check both the digest and the
attestation in one command with
`python3 -B scripts/verify_release_download.py ARCHIVE --checksums SHA256SUMS.txt`.

Homebrew installs from the Weavon tap on macOS and Linux, together with the
shell completions for bash, zsh and fish.

```sh
brew install weavon/tap/weavon
```

Scoop installs Weavon on Windows.

```powershell
scoop bucket add weavon https://github.com/weavon/scoop-bucket
scoop install weavon/weavon
```

Arch Linux users can install the prebuilt Linux binary and shell completions
from the AUR.

```sh
yay -S weavon-bin
```

On macOS, Linux and Windows, mise installs the prebuilt program from the
GitHub release and checks its SHA-256 checksum.

```sh
mise use -g github:weavon/weavon
```

The release page has `.deb` and `.rpm` packages for each Linux GNU target.
Each package installs `/usr/bin/weavon` and
the shell completions for bash, zsh and fish. Download the package for your
CPU. Replace `VERSION` with the release number and `x86_64` with your CPU
architecture. Use `apt` on Debian or Ubuntu and `dnf` on Fedora.

```sh
sudo apt install ./weavon-vVERSION-x86_64-unknown-linux-gnu.deb
sudo dnf install ./weavon-vVERSION-x86_64-unknown-linux-gnu.rpm
```

### Install from crates.io

Weavon is on [crates.io](https://crates.io/crates/weavon-cli). Cargo builds
the `weavon` program from source, or `cargo binstall` downloads the
prebuilt release archive.

```sh
cargo install --locked weavon-cli
cargo binstall weavon-cli
```

A source install compresses the embedded data with `flate2`, so the build
stays fast. The release workflow sets `WEAVON_ZOPFLI=1` to use Zopfli
compression, which makes a slightly smaller program but takes much longer
to build. Set the same variable if you want the release size from a source
build.

To use Weavon as a Rust library, add the `weavon` crate to your project.
Turn off the default features and select only the formats that you need.

```sh
cargo add weavon --no-default-features --features format-markdown,format-html
```

### GitHub Actions and containers

In GitHub Actions, one step installs Weavon on Linux, macOS and Windows
runners. With `as-pandoc: true`, later steps that find `pandoc` on the
`PATH` use Weavon. For tools that bundle Pandoc, see the
[Quarto and R Markdown settings](docs/INTEGRATIONS.md#quarto-r-markdown-and-make).

```yaml
- uses: weavon/weavon@v0.3.3
  with:
    as-pandoc: true
```

The container image is published on GitHub Container Registry at
`ghcr.io/weavon/weavon`. Docker Hub does not have it, and the `weavon/`
namespace on Docker Hub is not related to this project. The image has no shell
and no TeX, and it still writes PDF with the built-in engine.

```sh
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/data" ghcr.io/weavon/weavon notes.md -o notes.pdf
```

### Use Weavon as `pandoc`

After a Homebrew, Scoop or Cargo install, or after you unpack a release
archive, one command makes a `pandoc` link to Weavon.

```sh
weavon setup pandoc
```

The command makes the link in the folder of the `weavon` program. When that
folder is not writable, it makes the link in `~/.local/bin` instead (on
Windows, in the folder that `install.ps1` uses). When another `pandoc` comes
first on the `PATH` in a folder that you can write to, the link goes in that
folder, so the `pandoc` command runs Weavon at once. Use `--dir DIR` to pick
the folder yourself.

When the folder already has a `pandoc` that is another program, the command
renames that program to `pandoc.weavon-saved` and keeps its bytes.
`weavon setup pandoc --undo` removes the link and renames the saved program
back to `pandoc`. Plain `weavon setup` prints the drop-in status and the
commands for drop-in mode, font packs, and shell completions.

Under the name `pandoc`, `pandoc notes.md -o notes.pdf` keeps Pandoc's
`pdflatex` default and requires TeX. Run `weavon notes.md -o notes.pdf` to use
the built-in PDF engine without TeX.

<details>
<summary>Build from source and install shell completions</summary>

A source build needs Rust <!-- fact:msrv -->1.88<!-- /fact --> or later and a C compiler.

```sh
git clone https://github.com/weavon/weavon
cd weavon
cargo build --release -p weavon-cli
```

Weavon writes completion scripts for zsh, bash, fish and PowerShell. For zsh,
add `fpath=(~/.zfunc $fpath)` before `compinit` in `~/.zshrc`.

```sh
mkdir -p ~/.zfunc && weavon completions zsh > ~/.zfunc/_weavon
mkdir -p ~/.local/share/bash-completion/completions && weavon completions bash > ~/.local/share/bash-completion/completions/weavon
mkdir -p ~/.config/fish/completions && weavon completions fish > ~/.config/fish/completions/weavon.fish
weavon completions powershell >> $PROFILE
```

</details>

## Quick start

Save a Markdown file as `notes.md`. Run either of the first two commands
in the same folder, then open `notes.html` or `notes.pdf`. The other examples
use your own project files.

```sh
# Convert Markdown to a complete HTML page.
weavon notes.md -s -o notes.html

# Write a PDF with no TeX installation.
weavon notes.md -o notes.pdf

# Write a starter weavon.yaml with the profiles web, pdf and llm.
weavon init

# Convert a whole folder in parallel with the web profile.
weavon build docs/ --output-dir site/ --profile web

# Join files of different formats into one Word document.
weavon build notes.md data.csv chart.svg -o report.docx

# Compare two versions as Word tracked changes.
weavon diff contract-v1.docx contract-v2.docx -o redline.docx
```

Run `weavon --help` to see examples. Use `weavon help reading` to browse commands
for reading documents or `weavon help old` to look up an older name. For help
with one command, run `weavon help convert` or `weavon convert --help`. Use
`weavon --help-all` for the full option list. Run `weavon help agent` to read
the [CLI and MCP guide](skills/weavon/SKILL.md) offline.

### Understand an error

If a command fails, check the input path and run the command with `--help`
to see which options it accepts. Run `weavon help exit-codes` to look up
the exit status. For scripts, use `--error-format=json` to read errors on
standard error without changing the output format of a successful conversion.

### Build a project

`weavon init` does not overwrite an existing `weavon.yaml` unless you add
`--force`, and `--dir PATH` writes the file into another folder.
`weavon build` writes into `dist/` unless you give `--output-dir DIR`, and the
output folder mirrors the input tree. The input walk skips hidden entries,
the output folder, earlier Weavon output folders, and the common build
folders `dist`, `target`, and `node_modules`. So `weavon build .` never reads
its own output.

## Native mode and Pandoc compatibility mode

Weavon has two modes. The name of the program and the `--compat` option
select the mode.

| | Native mode | Pandoc compatibility mode |
| --- | --- | --- |
| How to start it | Run `weavon`. | Run the program as `pandoc`, or pass `--compat=pandoc`. |
| Behavior | Accepts the Pandoc command line and adds the native commands and `x_` extensions. | Behaves as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Native features are off. |
| Configuration | Reads `weavon.yaml` from the input folder or a parent folder. | Reads no configuration file. |
| PDF output | Uses the embedded engine when you give no `--pdf-engine`. | Uses `pdflatex` when you give no `--pdf-engine`, as Pandoc does. |
| HTML math | MathML by default. | MathML by default, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. |

Versioned `--compat` aliases from earlier releases also remain accepted, so
scripts from <!-- facts:history-start -->v0.2.0<!-- facts:history-end --> keep working. In compatibility mode, the first line of
`pandoc --version` is `pandoc 3.15`, and the second line names Weavon.
Compatibility mode makes no network request that Pandoc does not make.

If you compare output with Pandoc 3.10 or older, add
`--math-method=plain` for the older `<span>` math.

We compare Weavon with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. The table gives the <!-- fact:weavon_version_v -->v0.3.3<!-- /fact --> results.

| Test | Result | Evidence |
| --- | --- | --- |
| Conformance harness (Weavon test cases with Pandoc results) | <!-- fact:conformance_of -->67,395 of 67,395<!-- /fact --> units pass (<!-- fact:conformance_pct -->100.00%<!-- /fact -->, <!-- fact:conformance_byte_identical -->67,262<!-- /fact --> byte-identical), with <!-- fact:conformance_regressions -->0<!-- /fact --> regressions. <!-- fact:conformance_deliberate -->0<!-- /fact --> units differ on purpose. | [`spec/baseline.json`](spec/baseline.json) |
| Input formats | <!-- fact:input_formats_of -->52 of 52<!-- /fact --> pass, <!-- fact:input_formats_partial -->0<!-- /fact --> partial, 0 fail | [`spec/capabilities.json`](spec/capabilities.json) |
| Output formats | <!-- fact:output_formats_of -->76 of 77<!-- /fact --> pass, <!-- fact:output_formats_partial -->0<!-- /fact --> partial, 0 fail (`pdf` has no oracle comparison) | [`spec/capabilities.json`](spec/capabilities.json) |
| Extensions | <!-- fact:extensions_of -->90 of 90<!-- /fact --> pass | [`spec/capabilities.json`](spec/capabilities.json) |
| Options | <!-- fact:options_of -->108 of 109<!-- /fact --> pass, <!-- fact:options_partial -->0<!-- /fact --> partial, 0 fail | [`spec/capabilities.json`](spec/capabilities.json) |
| Real documents (<!-- fact:corpus_docs -->230<!-- /fact --> open-license documents, <!-- fact:corpus_formats -->3<!-- /fact --> output formats) | <!-- fact:corpus_of -->678 of 690<!-- /fact --> equal | [`spec/corpus.json`](spec/corpus.json) |
| <!-- fact:pandoc_testsuite_oracle -->Pandoc 3.15<!-- /fact --> test suite (run outside this repository) | <!-- fact:pandoc_testsuite_of -->2,387 of 2,419<!-- /fact --> pass. [`docs/PANDOC_TESTSUITE.md`](docs/PANDOC_TESTSUITE.md#results) gives the cause of each of the <!-- fact:pandoc_testsuite_failing -->32<!-- /fact --> failures. | [`spec/pandoc-testsuite.json`](spec/pandoc-testsuite.json) |
| Server mode over HTTP and CGI (recorded for <!-- fact:weavon_version_v -->v0.3.3<!-- /fact -->) | <!-- fact:server_matrix_of -->68,137 of 68,150<!-- /fact --> units equal (<!-- fact:server_matrix_pct -->99.98%<!-- /fact -->). <!-- fact:server_deliberate -->13<!-- /fact --> units differ on purpose. <!-- fact:server_groups_of -->94 of 98<!-- /fact --> parity groups pass over both transports, and the other groups differ only by these units. | [`tools/server/`](tools/server/) |
| Lua 5.4 API names | <!-- fact:lua_of -->468 of 468<!-- /fact --> equal (<!-- fact:lua_pct -->100%<!-- /fact -->) | [`crates/weavon-lua/MODULES.md`](crates/weavon-lua/MODULES.md) |

A unit is equal when its output, its warnings and its exit code are equal to
those of Pandoc. The <!-- fact:server_deliberate -->13<!-- /fact --> server units that do not match are intentional differences,
explained in [Differences from Pandoc](#differences-from-pandoc). The test
suite has <!-- fact:pandoc_testsuite_regressions -->0<!-- /fact --> regressions against `spec/pandoc-testsuite-baseline.json`.
The tests of the shell completion scripts fail on purpose, because Weavon writes
its own scripts. The other failures come from LaTeX input.
[`docs/PANDOC_TESTSUITE.md`](docs/PANDOC_TESTSUITE.md#results) gives the cause of each failure. The Pandoc test tree has <!-- fact:pandoc_testsuite_units -->4,417<!-- /fact --> tests.
<!-- fact:pandoc_testsuite_not_applicable -->1,998<!-- /fact --> of them are Haskell unit tests inside Pandoc. They are not
applicable to a black-box run, and the test suite numbers do not count them.

## PDF without TeX

In native mode, a `.pdf` output file uses the embedded engine. The engine
writes PDF 1.7 from the document tree inside the Weavon process. Local PDF
rendering runs no TeX, no browser, and no external program, so it works with
`--sandbox` and with an empty `PATH`. Fetching remote `https://` images uses
`curl` when network access is allowed (`--offline` disables all remote
fetches; `--sandbox` blocks remote image and secondary resource fetches while
still allowing command-line input URLs, as in Pandoc). These parts make local
rendering possible.

- **Fonts.** The engine embeds a subset of each font that a document uses.
  For Chinese, Japanese, Korean, Arabic, or more math glyphs, install a font
  pack with `weavon setup --fonts cjk`, `arabic`, `math`, or `all`.
  `weavon setup --fonts office` installs open fonts in place of Calibri,
  Cambria, Arial, Times New Roman, Courier New, Georgia, and Segoe UI. A Word
  to PDF conversion gives each paragraph its own font when it is installed, or
  else the open font. Without both, the core font takes the size that gives the
  width of the Word font. The widths of some pairs differ, and
  [`tools/fonts/README.md`](tools/fonts/README.md) gives the measurements.
  You can also give your own font file, for example `-V mainfont=/fonts/Inter.ttf`.
  TrueType, OpenType CFF, CID-keyed CFF and CFF2 variable fonts and font
  collections (`.ttc` and `.otc`) work.
- **Line breaking and CJK typography.** The engine breaks paragraphs and table
  cells with the Knuth-Plass algorithm, which chooses line breaks for the whole
  block together. It supports hyphenation, microtypography, stretchable
  inter-character CJK spacing, automatic CJK-Latin and CJK-digit spacing
  (`text-autospace`), fullwidth punctuation compression and line-edge trimming
  (`text-spacing-trim`), CLReq/JLReq/KLReq kinsoku rules, `text-emphasis`
  marks, `<ruby>` annotations, and portrait tables with merged columns.
- **Page layout.** The engine reads CSS Paged Media rules, for example
  `@page`, `break-inside`, `target-counter`, and flexbox.
- **Images and math.** The engine draws SVG images and TeX math as PDF
  vector graphics.
- **Accessibility and archiving.** The engine writes tagged PDF claiming
  PDF/A-2u and PDF/UA-1, and `--pdf-check` runs built-in structural compliance
  checks (it does not replace external validators such as veraPDF).

The engine supports a subset of raw LaTeX. A document with TikZ or with a
large LaTeX preamble needs an external engine such as `lualatex`. Two
options help you find these documents before a reader sees a wrong PDF.

```sh
# Stop with an error when the document has LaTeX that the engine cannot typeset.
weavon paper.md -o paper.pdf --pdf-fallback=document

# Stop with an error on any warning, for example in CI.
weavon paper.md -o paper.pdf --fail-if-warnings

# Use an external engine for a document that needs full LaTeX.
weavon paper.md -o paper.pdf --pdf-engine=lualatex
```

## Performance

<!-- fact:measured_release_v -->Weavon v0.3.3<!-- /fact --> converts Markdown, CommonMark, HTML, LaTeX, Pandoc JSON, and
DOCX faster than <!-- fact:measured_pandoc -->Pandoc 3.15<!-- /fact -->. The table gives the
median wall time in milliseconds and the peak resident set size (RSS) in
mebibytes on <!-- fact:bench_machine -->a GitHub Actions macos15 runner with Apple M1 (Virtual), 3 cores, and Darwin 24.6.0<!-- /fact -->.
Each number is the median of <!-- fact:wall_runs -->15<!-- /fact --> interleaved runs. RSS is the
memory that the operating system keeps for the process. Text workloads use
<!-- fact:wall_input_text -->1 MB<!-- /fact --> inputs, and `docx-json` uses a <!-- fact:wall_input_docx -->106 KB<!-- /fact --> compressed DOCX file. The suffix
`-nohl` means that syntax highlighting is off.

| Workload | Input | <!-- fact:measured_release_v -->Weavon v0.3.3<!-- /fact --> | <!-- fact:measured_pandoc -->Pandoc 3.15<!-- /fact --> | Speedup vs Pandoc |
| --- | ---: | ---: | ---: | ---: |
| `cm-json` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.cm-json.weavon_ms_num -->26.00<!-- /fact --> / <!-- fact:wall.cm-json.weavon_rss_num -->20.7<!-- /fact --> | <!-- fact:wall.cm-json.pandoc_ms_num -->796.95<!-- /fact --> / <!-- fact:wall.cm-json.pandoc_rss_num -->231.5<!-- /fact --> | <!-- fact:wall.cm-json.speedup_x -->30.6x<!-- /fact --> |
| `html-json` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.html-json.weavon_ms_num -->20.07<!-- /fact --> / <!-- fact:wall.html-json.weavon_rss_num -->15.6<!-- /fact --> | <!-- fact:wall.html-json.pandoc_ms_num -->788.89<!-- /fact --> / <!-- fact:wall.html-json.pandoc_rss_num -->181.7<!-- /fact --> | <!-- fact:wall.html-json.speedup_x -->39.3x<!-- /fact --> |
| `json-json` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.json-json.weavon_ms_num -->10.57<!-- /fact --> / <!-- fact:wall.json-json.weavon_rss_num -->7.9<!-- /fact --> | <!-- fact:wall.json-json.pandoc_ms_num -->175.65<!-- /fact --> / <!-- fact:wall.json-json.pandoc_rss_num -->121.9<!-- /fact --> | <!-- fact:wall.json-json.speedup_x -->16.6x<!-- /fact --> |
| `json-html` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.json-html.weavon_ms_num -->13.94<!-- /fact --> / <!-- fact:wall.json-html.weavon_rss_num -->9.5<!-- /fact --> | <!-- fact:wall.json-html.pandoc_ms_num -->278.49<!-- /fact --> / <!-- fact:wall.json-html.pandoc_rss_num -->131.5<!-- /fact --> | <!-- fact:wall.json-html.speedup_x -->20.0x<!-- /fact --> |
| `json-html-nohl` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.json-html-nohl.weavon_ms_num -->12.90<!-- /fact --> / <!-- fact:wall.json-html-nohl.weavon_rss_num -->8.9<!-- /fact --> | <!-- fact:wall.json-html-nohl.pandoc_ms_num -->235.73<!-- /fact --> / <!-- fact:wall.json-html-nohl.pandoc_rss_num -->127.8<!-- /fact --> | <!-- fact:wall.json-html-nohl.speedup_x -->18.3x<!-- /fact --> |
| `json-latex` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.json-latex.weavon_ms_num -->14.94<!-- /fact --> / <!-- fact:wall.json-latex.weavon_rss_num -->9.3<!-- /fact --> | <!-- fact:wall.json-latex.pandoc_ms_num -->296.93<!-- /fact --> / <!-- fact:wall.json-latex.pandoc_rss_num -->133.1<!-- /fact --> | <!-- fact:wall.json-latex.speedup_x -->19.9x<!-- /fact --> |
| `json-latex-nohl` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.json-latex-nohl.weavon_ms_num -->11.21<!-- /fact --> / <!-- fact:wall.json-latex-nohl.weavon_rss_num -->8.6<!-- /fact --> | <!-- fact:wall.json-latex-nohl.pandoc_ms_num -->227.68<!-- /fact --> / <!-- fact:wall.json-latex-nohl.pandoc_rss_num -->128.4<!-- /fact --> | <!-- fact:wall.json-latex-nohl.speedup_x -->20.3x<!-- /fact --> |
| `md-html` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.md-html.weavon_ms_num -->52.29<!-- /fact --> / <!-- fact:wall.md-html.weavon_rss_num -->30.3<!-- /fact --> | <!-- fact:wall.md-html.pandoc_ms_num -->1,932.81<!-- /fact --> / <!-- fact:wall.md-html.pandoc_rss_num -->224.3<!-- /fact --> | <!-- fact:wall.md-html.speedup_x -->37.0x<!-- /fact --> |
| `md-html-nohl` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.md-html-nohl.weavon_ms_num -->36.56<!-- /fact --> / <!-- fact:wall.md-html-nohl.weavon_rss_num -->29.2<!-- /fact --> | <!-- fact:wall.md-html-nohl.pandoc_ms_num -->1,578.00<!-- /fact --> / <!-- fact:wall.md-html-nohl.pandoc_rss_num -->206.7<!-- /fact --> | <!-- fact:wall.md-html-nohl.speedup_x -->43.2x<!-- /fact --> |
| `latex-json` | <!-- fact:wall_input_text -->1 MB<!-- /fact --> | <!-- fact:wall.latex-json.weavon_ms_num -->25.02<!-- /fact --> / <!-- fact:wall.latex-json.weavon_rss_num -->23.1<!-- /fact --> | <!-- fact:wall.latex-json.pandoc_ms_num -->969.23<!-- /fact --> / <!-- fact:wall.latex-json.pandoc_rss_num -->199.5<!-- /fact --> | <!-- fact:wall.latex-json.speedup_x -->38.7x<!-- /fact --> |
| `docx-json` | <!-- fact:wall_input_docx -->106 KB<!-- /fact --> | <!-- fact:wall.docx-json.weavon_ms_num -->34.19<!-- /fact --> / <!-- fact:wall.docx-json.weavon_rss_num -->15.7<!-- /fact --> | <!-- fact:wall.docx-json.pandoc_ms_num -->1,295.53<!-- /fact --> / <!-- fact:wall.docx-json.pandoc_rss_num -->207.9<!-- /fact --> | <!-- fact:wall.docx-json.speedup_x -->37.9x<!-- /fact --> |

<!-- fact:measured_release_v -->Weavon v0.3.3<!-- /fact --> runs <!-- fact:speed_range -->17x to 43x<!-- /fact --> as fast as <!-- fact:measured_pandoc -->Pandoc 3.15<!-- /fact --> on these <!-- fact:wall_count -->11<!-- /fact --> workloads,
uses <!-- fact:rss_range -->7x to 15x<!-- /fact --> lower peak RSS, and writes byte-identical output in all <!-- fact:wall_count -->11<!-- /fact -->
cases under `--compat=pandoc`. On cold start (`--version`), Weavon takes
<!-- fact:cold_start_ms -->5.26 ms<!-- /fact --> and <!-- fact:cold_start_rss_mib -->2.5 MiB<!-- /fact --> RSS against <!-- fact:pandoc_cold_start_ms -->101.04 ms<!-- /fact --> and <!-- fact:pandoc_cold_start_rss_mib -->34.7 MiB<!-- /fact --> for <!-- fact:measured_pandoc -->Pandoc 3.15<!-- /fact -->.

The shipped macOS ARM64 `dist` binary is <!-- fact:binary_size_bytes -->11,332,080 bytes<!-- /fact -->
(<!-- fact:binary_size_mb -->11.33 MB<!-- /fact -->, <!-- fact:binary_size_mib -->10.81 MiB<!-- /fact -->). On macOS it links only to `/usr/lib/libSystem.B.dylib`. The
WebAssembly module with the `pdf` feature (`weavon_wasm.wasm`) is <!-- fact:wasm.pdf_dist_wasm.raw_mb -->8.10 MB<!-- /fact -->,
or <!-- fact:wasm.pdf_dist_wasm.gzip_mb -->3.52 MB<!-- /fact --> with gzip.

The embedded PDF engine also starts and finishes faster than the other
engines that we measured. Each cell gives the median wall time and the median
peak RSS of one process.

| Workload | <!-- fact:measured_release_v -->Weavon v0.3.3<!-- /fact --> (`embedded`) | Typst | Tectonic | <!-- fact:measured_pandoc -->Pandoc 3.15<!-- /fact --> with Typst | <!-- fact:measured_pandoc -->Pandoc 3.15<!-- /fact --> with Tectonic |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cold start (`--version`) | <!-- fact:pdf.cold-start.weavon-embedded.ms -->4.59 ms<!-- /fact --> / <!-- fact:pdf.cold-start.weavon-embedded.mib -->2.5 MiB<!-- /fact --> | <!-- fact:pdf.cold-start.typst.ms -->10.70 ms<!-- /fact --> / <!-- fact:pdf.cold-start.typst.mib -->5.3 MiB<!-- /fact --> | <!-- fact:pdf.cold-start.tectonic.ms -->12.79 ms<!-- /fact --> / <!-- fact:pdf.cold-start.tectonic.mib -->6.0 MiB<!-- /fact --> | <!-- fact:pdf.cold-start.pandoc-typst.ms -->101.27 ms<!-- /fact --> / <!-- fact:pdf.cold-start.pandoc-typst.mib -->34.5 MiB<!-- /fact --> | <!-- fact:pdf.cold-start.pandoc-tectonic.ms -->81.52 ms<!-- /fact --> / <!-- fact:pdf.cold-start.pandoc-tectonic.mib -->34.5 MiB<!-- /fact --> |
| Short note (1 page) | <!-- fact:pdf.short-note.weavon-embedded.ms -->20.81 ms<!-- /fact --> / <!-- fact:pdf.short-note.weavon-embedded.mib -->10.9 MiB<!-- /fact --> | <!-- fact:pdf.short-note.typst.ms -->112.77 ms<!-- /fact --> / <!-- fact:pdf.short-note.typst.mib -->38.7 MiB<!-- /fact --> | <!-- fact:pdf.short-note.tectonic.ms -->363.13 ms<!-- /fact --> / <!-- fact:pdf.short-note.tectonic.mib -->224.8 MiB<!-- /fact --> | <!-- fact:pdf.short-note.pandoc-typst.ms -->192.36 ms<!-- /fact --> / <!-- fact:pdf.short-note.pandoc-typst.mib -->114.8 MiB<!-- /fact --> | <!-- fact:pdf.short-note.pandoc-tectonic.ms -->1,747.50 ms<!-- /fact --> / <!-- fact:pdf.short-note.pandoc-tectonic.mib -->255.9 MiB<!-- /fact --> |
| Technical report (8 sections) | <!-- fact:pdf.tech-report.weavon-embedded.ms -->34.90 ms<!-- /fact --> / <!-- fact:pdf.tech-report.weavon-embedded.mib -->11.7 MiB<!-- /fact --> | <!-- fact:pdf.tech-report.typst.ms -->168.20 ms<!-- /fact --> / <!-- fact:pdf.tech-report.typst.mib -->48.2 MiB<!-- /fact --> | <!-- fact:pdf.tech-report.tectonic.ms -->419.17 ms<!-- /fact --> / <!-- fact:pdf.tech-report.tectonic.mib -->227.3 MiB<!-- /fact --> | <!-- fact:pdf.tech-report.pandoc-typst.ms -->285.60 ms<!-- /fact --> / <!-- fact:pdf.tech-report.pandoc-typst.mib -->117.2 MiB<!-- /fact --> | <!-- fact:pdf.tech-report.pandoc-tectonic.ms -->2,052.90 ms<!-- /fact --> / <!-- fact:pdf.tech-report.pandoc-tectonic.mib -->258.3 MiB<!-- /fact --> |

These PDF rows come from <!-- fact:bench_where -->a GitHub Actions macOS ARM64 runner<!-- /fact --> on <!-- fact:wall_date -->2026-12-27<!-- /fact -->. Each
number is the median of <!-- fact:pdf_runs -->11<!-- /fact --> interleaved runs. Native Typst and Tectonic compile
their own source files, and Weavon and Pandoc convert the same Markdown file.

See [the full benchmark tables](docs/BENCHMARKS.md) for each
platform, the release archive sizes, and the method.

## Plugins and integrations

See the [integrations guide](docs/INTEGRATIONS.md) for editor setup,
CI examples, and instructions for tools that call `pandoc`.

- **VS Code.** The extension in [`plugins/vscode`](plugins/vscode/README.md)
  converts the open document, exports a PDF with no TeX, shows lint findings
  in the Problems panel, formats Markdown and writes a redline against an
  older file.
- **Neovim.** The plugin in [`plugins/weavon.nvim`](plugins/weavon.nvim/README.md)
  loads with lazy.nvim. It adds `:WeavonConvert`, `:WeavonPdf`,
  `:WeavonLint`, `:WeavonFmt` and `:WeavonDiff`, and it shows lint findings
  as native diagnostics.
- **Vim.** The plugin in [`plugins/vim-weavon`](plugins/vim-weavon/README.md)
  needs Vim 8.2 with jobs and channels. It adds the same commands and shows lint
  findings as signs and quickfix entries.
- **pre-commit.** The hooks `weavon-lint`, `weavon-fmt` and
  `weavon-fmt-write` run the `weavon` program on your PATH, so pre-commit
  installs no Python or Node environment for them.
- **Python and pypandoc.** Install with `pip install weavon`. The prebuilt
  wheels have the native extension and `libweavon_c` for macOS, Windows, and Linux
  (`manylinux_2_28`, which needs glibc 2.28 or newer), alongside a source
  distribution (`sdist`). The `weavon.compat`
  module provides pypandoc-style `convert_text`, `convert_file`,
  `get_pandoc_version`, `get_pandoc_formats`, and `get_pandoc_path`. Its
  `extra_args` accepts the conversion options of Pandoc, for example
  `--standalone`, `--citeproc`, `--template`, `--lua-filter`, and
  `--reference-doc`. An option that writes files, or a filter program, raises
  `CompatError` and needs the `weavon` CLI. `timeout_ms` sets a time limit, and
  the package raises `WeavonCancelledError` or `WeavonTimeoutError` when a
  conversion stops early.
- **Vite, Rollup and Node.js.** Install with `npm install weavon` on Node.js 22
  or later. The WebAssembly module of the package reads <!-- fact:native_inputs -->67<!-- /fact -->
  formats and writes <!-- fact:native_outputs -->86<!-- /fact --> formats in the process with
  no npm dependency and no subprocess. The package has TypeScript types and the
  `weavon/ast` AST builders. The optional Node-API addon in
  `bindings/node/native` also runs Lua filters. The `weavon/vite`
  plugin turns each Markdown or HTML file that you import into an ES module
  with the HTML, the front matter, and the source text. See
  [`bindings/node`](bindings/node/README.md) for details.
- **WebAssembly.** The `weavon-wasm` crate builds a browser module with an
  ESM wrapper (`crates/weavon-wasm/js/weavon.mjs`). It converts, diffs,
  chunks and checks documents in a sandbox. Build with the `pdf` feature
  to read and write PDF in the browser.
- **C and other languages.** The `weavon-c` crate gives a C ABI with the
  header `include/weavon.h`. Each release has prebuilt C library archives.
  `weavon_convert_ex` takes an options struct with a time limit and a cancel
  token.
- **Quarto, R Markdown and Make.** These tools run a program named `pandoc`.
  Make finds the drop-in link on the PATH, and Quarto and R Markdown find it
  through an environment variable that the integrations guide names.

The Python and Node.js packages both give a typed Pandoc AST and a `walk`
function, so you can write filters in the host language.

## Pandoc features

Weavon supports these features of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

- Lua 5.4 filters, custom readers and custom writers (`--lua-filter`,
  `-f FILE.lua`, `-t FILE.lua`, `pandoc lua`), with LPeg 1.1.0. A custom
  writer can use `pandoc.scaffolding.Writer`, and a custom format can give
  its own `Extensions` and `Template`.
- JSON filters (`--filter`). Native mode also supports `--filter-api=1.22`
  to send `pandoc-api-version` 1.22.2.1 JSON to legacy Pandoc 2 filters.
- Citations (`--citeproc`) with CSL 1.0.2 styles. Weavon includes its own
  default style and locales, so `--citeproc` works without `--csl`.
- PDF output through the 15 external engines of `--pdf-engine`. Native mode
  adds a built-in engine (`--pdf-engine=embedded`) that needs no TeX
  installation.
- Syntax highlighting for <!-- fact:highlight_languages -->195<!-- /fact --> languages, using <!-- fact:highlight_kde_defs -->62<!-- /fact --> KDE language definitions
  (plus the shared Alerts helper) and <!-- fact:highlight_rust_defs -->132<!-- /fact --> Rust definitions written for
  Weavon, embedded in the program in compressed groups.
- A server mode that is compatible with `pandoc-server`. Start it with
  `weavon server`, or run the program as `pandoc-server` or
  `pandoc-server.cgi`.

## Beyond Pandoc

Native mode starts when you run the program as `weavon`. It accepts the same
command line as compatibility mode and adds the workflows below. Each
native-only extension has the prefix `x_`, and Pandoc has no extension with
this prefix. The [native features guide](docs/NATIVE_FEATURES.md) gives full
syntax and examples, and
[ADR 34](docs/ADR.md#adr-34-developer-wishlist-native-extensions-spanned-diagnostics-llmrag-ingestion-and-semantic-diff)
gives the design.

- **Project settings and batch conversion.** Weavon finds `weavon.yaml` in the input folder
  or in a parent folder, and named profiles select a target
  (`--profile NAME`). `--print-config` prints each effective value and its
  origin. Keys that run programs or write files apply only from a file
  that you trust with `weavon trust`. The `x_include` extension includes
  other files, and it stays inside the project root and stops at cycles
  and at a size budget. `weavon build` and `--output-dir` convert many files in parallel
  (`-j N`), and the workers share file bytes and parsed bibliographies. The
  persistent `.weavon-cache` folder lets a later build skip the files that
  did not change. `weavon watch` converts again when a file that the
  conversion reads changes. Standard input with no `-f` gets its format from
  its content. `--diagnostics=human|json|sarif` selects the diagnostic
  output (SARIF 2.1.0).
- **Document workflows.** With `--docx-live-fields`, Word output keeps
  citations and cross-references as live fields that Word can update.
  CriticMarkup makes a round trip between Markdown and Word tracked changes.
  `weavon merge` fills a template from rows of data, for example to write
  one letter for each person in a list. Native mode imports Notion exports
  with `-f notion` and Confluence exports with `-f confluence`, and the HTML
  reader (`-f html`) cleans up Google Docs HTML.
- **LLM and RAG ingestion.** `--main-content` keeps only the main article of
  an HTML page, `--clean` removes raw HTML, attributes and wrappers, and
  `--base-url` resolves relative links. `-t llm-markdown` applies these
  settings in one step. `weavon chunk` writes JSON Lines chunks with heading
  breadcrumbs and token estimates for retrieval-augmented generation (RAG).
  `--emit-llms-txt` writes `llms.txt` and `llms-full.txt` for a batch.
- **Semantic diff and Word redlines.** `weavon diff OLD NEW` compares two
  documents block by block and word by word. It writes Word tracked changes
  (native `<w:ins>` and `<w:del>` in DOCX), CriticMarkup, HTML with `<ins>`
  and `<del>`, Markdown, JSON, or PDF.
- **Obsidian and static site dialects.** `-f obsidian` turns on
  `x_callouts`, `x_alerts`, `x_embeds`, `x_block_refs` and `x_tags`, and
  callouts become canonical HTML5 and DOCX callouts. Five writers produce
  static site Markdown. They are `docusaurus-mdx` (with `x_mdx_safe`),
  `mkdocs-md`, `hugo-md`, `starlight-md` and `myst-md`.
- **Authoring and CI quality.** `x_crossref` numbers figures, tables,
  equations, listings and sections before `--citeproc` runs. `x_diagrams`
  draws Mermaid flowcharts, sequence, ER, class, state, and Gantt diagrams,
  Graphviz DOT, D2, and Pikchr as SVG in pure Rust, with no browser and no Graphviz
  program. `x_charts` draws bar, stacked bar, line, scatter, area,
  pie, donut, histogram, and box charts from inline data or from a CSV, TSV,
  XLSX, or JSON file. `--resolve-citations=lockfile` resolves `doi:`, `arxiv:`, `pmid:`
  and `isbn:` keys from `weavon-citations.lock.json` with no network
  request. `weavon lint` runs 10 accessibility and document checks in each
  input format and writes SARIF 2.1.0. `weavon audit` and `--loss-report`
  show the content that a conversion drops, degrades or flattens, with the
  source line and column when available, as text, JSON or SARIF 2.1.0.
  The summary counts recorded events.
  `weavon fmt` formats Markdown and refuses output whose document tree
  differs from the input. `weavon inspect` prints the format, the extensions
  and the tree, and `weavon doctor` checks the environment. With
  `SOURCE_DATE_EPOCH` set, DOCX, EPUB, ODT and PPTX output is byte-identical
  on each run.
- **PDF tools.** With the embedded engine, `--pdf-prepend` and
  `--pdf-append` add existing PDF files before or after the new pages.
  `--pdf-watermark` adds a watermark, and `--pdf-bates` adds Bates numbers.
  `--pdf-check` runs built-in structural compliance checks for PDF/A-2u and
  PDF/UA-1 (not an external veraPDF certification). `weavon redact --verify`
  checks the redacted result before writing it. Every literal term must
  match the input. Review the result before sharing it.
- **Slide handouts.** In development builds on `main`, native PPTX exports
  omit speaker notes and hidden slides. Use `-f pptx+x_notes` or
  `-f pptx+x_hidden` to include either one. A PPTX round trip keeps both.
- **Editor services.** `weavon lsp` gives editor diagnostics with exact
  source ranges, `weavon serve FILE` shows a live preview that scrolls together
  with the editor, and `weavon mcp` connects tools through the Model Context
  Protocol.
- **Native server.** `weavon serve` and `weavon-server` add native routes on
  the same address and port. `GET /healthz` gives the health state, and
  `GET /metrics` gives Prometheus counters. `POST /v1/convert`, `/v1/chunk`,
  and `/v1/lint` take raw input bytes and return raw output bytes, with no
  JSON wrapper and no Base64. `POST /v1/diff` accepts a JSON request body
  (`{"old": "...", "new": "...", "to": "html"}`) and returns the diff output
  directly. With `to=pdf`, the server writes
  PDF in the process. A request deadline or a server stop cancels the
  conversion job. `--compat=pandoc` turns off the native routes, and
  `pandoc-server` always behaves as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. See
  [`docs/SERVER.md`](docs/SERVER.md) for routes, limits, and production build
  profiles.
- **Embedding.** The `weavon-c` crate gives a C ABI (`include/weavon.h`) for
  conversion, diff, chunks and lint, and conversion includes PDF through the
  embedded engine. Each call runs in a sandbox with no files, no network and
  no processes, and with input and output limits of 64 MiB. The `weavon`
  library has one Cargo feature for each group of formats (for example
  `format-markdown`), so an embedder can build only the formats that it
  needs. `PolicyHost` limits the files, URL hosts and programs that a
  conversion can use.
- **SVG math.** `--math-svg` converts TeX math to SVG during HTML
  conversion, so the page needs no MathJax. The server takes `math=svg`.
- **PDF input.** The `weavon` program reads born-digital PDF in native mode
  by default. For the Rust library crate `weavon`, enable the opt-in Cargo
  feature `reader-pdf`. A tagged PDF gives its blocks from the structure tree, and
  an untagged page gives headings, paragraphs, lists and tables from the
  layout, also for academic papers with columns. The reader has no OCR
  (optical character recognition) model. A page with images and no text goes
  to a `PdfPageFallback` hook, or gives the warning
  `W_PDF_SCANNED_PAGE_NEEDS_OCR`. `weavon extract` reads such pages with
  your own OCR program through `--ocr CMD`, or with a signed OCR pack.
  Check `complete` in `weavon extract --format json` for unread pages. This
  build has no official root key for packs, so `weavon setup ocr` needs
  `--from DIR` and `--root-key FILE` from a source that you trust.

These commands show the native workflows.

```sh
# Convert a folder in parallel with the "web" profile of weavon.yaml.
weavon build docs/ --output-dir site/ -j 8 --profile web

# Convert again each time that the input or a file that it reads changes.
weavon watch notes.md -o notes.html

# Turn a web page into clean Markdown, then into chunks for a vector store.
weavon page.html --main-content -t llm-markdown -o page.md
weavon extract chunks page.md --max-tokens 512 -o chunks.jsonl

# Write a Word document with tracked changes between two versions.
weavon diff contract-v1.docx contract-v2.docx --author "Legal" -o redline.docx

# Write a PDF with no TeX installation, and a PDF redline.
weavon paper.md -o paper.pdf
weavon diff old.md new.md -o redline.pdf

# Start the HTTP server in one terminal.
weavon serve --port 3030

# In a second terminal, send a Markdown file and save the PDF.
curl --data-binary @paper.md "http://localhost:3030/v1/convert?to=pdf" -o paper.pdf

# Draw diagrams, number cross-references, and resolve citations offline.
weavon -f markdown+x_diagrams+x_crossref paper.md --citeproc \
  --resolve-citations=lockfile -o paper.html

# Check documents in CI without changing the input files.
weavon check lint paper.md --format sarif > lint.sarif
weavon check audit paper.md --to docx --format sarif --fail-on degraded > loss.sarif
weavon fmt --check docs/*.md
```

## Differences from Pandoc

**In compat mode, Weavon prints the stop message and the GHC call stack
of Pandoc for the JSON numbers below. Native mode keeps its own error.**
Each of the <!-- fact:conformance_total -->67,395<!-- /fact --> units of the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> conformance baseline
passes, these units included. Pandoc's built-in reference DOCX, ODT,
and PPTX files and its default EPUB stylesheet are GPL-licensed, so Weavon
ships its own styles. The harness gives the files of the oracle to Weavon for
the units that use these defaults, so these units compare the rest of the
output.

- **4 units crash Pandoc on extreme JSON numbers.** On two JSON number cases
  with a negative exponent (read and end-to-end), <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> aborts inside Haskell's
  `scientific` library with `magnitude: with negative argument`. Compat mode
  prints the same text. Native mode rejects the integer with exit code 64.

In the server matrix (<!-- fact:server_matrix_of -->68,137 of 68,150<!-- /fact --> passing, <!-- fact:server_matrix_pct -->99.98%<!-- /fact -->), the
<!-- fact:server_deliberate -->13<!-- /fact --> remaining units differ on purpose. `I-JSON-01` in
[`docs/ISSUES.md`](docs/ISSUES.md) covers the same JSON number crash of the oracle, `I-SERVER-04` covers
the nesting limit of the server, and `I-CLI-09` covers the version text.

The table below lists every user-visible difference from Pandoc, and
[`docs/ISSUES.md`](docs/ISSUES.md) tracks the full engineering log.

| Area | Difference | What to do |
| --- | --- | --- |
| Default citation style | The built-in style and locales are Weavon's own work. Some citations can differ from Pandoc's `default.csl`. | Use `--csl` with the style that you need. |
| DOCX, ODT, FODT, and PPTX styles | Weavon writes its own default styles, because the reference documents of Pandoc are GPL. The output bytes differ. | Use `--reference-doc` with your reference document. |
| EPUB stylesheet | Weavon uses its own default stylesheet. | Use `--css`. |
| Translated labels | Weavon has its own labels (for example "Abstract") for <!-- fact:translated_tags -->107<!-- /fact --> language tags. Some labels differ from Pandoc. | Put translation files in `DATADIR/translations/`. |
| Syntax highlighting | Weavon uses <!-- fact:highlight_kde_defs -->62<!-- /fact --> KDE language definitions (plus the shared Alerts helper) and <!-- fact:highlight_rust_defs -->132<!-- /fact --> Rust definitions written for Weavon. | Use `--syntax-definition FILE.xml` to add custom languages. |
| `--print-default-data-file` | Templates and some built-in data are available. Pandoc translation files are not. | Get other files from the Pandoc distribution. |
| Shell completion | Weavon makes its own completion scripts. | None. |
| LaTeX input | Some LaTeX commands that <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> reads give a different document. `I-LTXR-81` in [`docs/ISSUES.md`](docs/ISSUES.md) names the tests. | Compare the output when you convert a large LaTeX document. |
| Limits | Weavon stops with an error at limits for nesting depth, input size, table size, and archive size. Pandoc can use all memory or run without end on such input. | None for normal documents. |
| Error messages | Compat mode prints the Haskell call stack lines of Pandoc only for a program that a Lua filter cannot start and for the JSON integer stop. Some JSON and YAML error texts differ. | None. |
| Native Office round trips | Same-format conversion can preserve unchanged package parts. Edited content can require regeneration. Cross-format conversion can lose Office-specific features. | Check the output after a conversion that changes the document. |
| Embedded PDF and PDF input | The embedded engine supports a subset of LaTeX. The PDF reader has no optical character recognition (OCR) model for scanned pages. | Use `lualatex` for unsupported LaTeX. For scans, pass your own OCR program to `weavon extract` with `--ocr CMD`. |

## Safety

Weavon treats each input as untrusted. Its readers stop at limits instead of
stopping the program with a panic. The workspace has <!-- fact:crates -->76<!-- /fact --> crates, and the publish workflow publishes <!-- fact:crates_published -->74<!-- /fact --> of
them to crates.io. Each pure Rust crate sets
`#![forbid(unsafe_code)]`. <!-- fact:crates_unsafe_boundary -->4<!-- /fact --> crates permit audited `unsafe` code at a
boundary.

- `weavon-lua` calls the Lua C interface. The unchanged C sources of Lua
  5.4.8 and LPeg 1.1.0 are compiled into the program.
- `weavon-c` reads and writes C pointers at the C ABI.
- `weavon-wasm` reads and writes linear memory at its WebAssembly ABI.
- `weavon-alloc` serves each allocation request of the `weavon` program from
  the system allocator or from an arena, and counts the live heap for the
  memory limit.
  `crates/weavon-alloc/src/lazy_imports.rs` calls the C code of the program for
  Apple silicon that finds macOS functions at their first call.
  `crates/weavon-alloc/src/macos_acl.rs` calls the two macOS functions that
  read an access control list through an open folder.

`--sandbox` restricts file and network access, as in Pandoc. In <!-- fact:weavon_version_v -->v0.3.3<!-- /fact -->, the
sandbox also applies to Typst and Org include directives. The HTML writer is
not a sanitizer, so raw HTML in the input goes to the output, as in Pandoc.
[`SECURITY.md`](SECURITY.md) tells you how to report a vulnerability.
[`PRIVACY.md`](PRIVACY.md) explains what Weavon reads, when it uses the network,
and what stays on your computer.

## Implementation and provenance

Weavon is an independent Rust implementation of Pandoc's behavior, built with
heavy use of AI coding tools and written without Pandoc source code or test
files.

The repository contains no Pandoc Haskell source code and no Pandoc test files,
and project rules forbid reading Pandoc's Haskell source. Behavior is developed
against the Pandoc manual, documented interfaces, and <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> run as a
black-box test oracle. Pandoc runs only in the test tools, and the `weavon`
binary never calls it.

Several companion libraries that Pandoc uses have permissive licenses, and
Weavon ports parts of them, including `pandoc-types`, `doclayout`,
`doctemplates`, `commonmark-hs`, `citeproc`, `skylighting-core`, `tagsoup`,
`hslua`, and Pandoc's BSD-3-Clause default templates.
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) lists each item and its
license. GPL-licensed Pandoc assets, such as reference Office documents and
shell completion scripts, are excluded.

[`docs/PROVENANCE.md`](docs/PROVENANCE.md) answers the common questions of
compliance and legal reviewers.

## Build and test

```sh
cargo build --release -p weavon-cli
scripts/gate.sh
```

[`docs/CONTRIBUTING.md`](docs/CONTRIBUTING.md) covers provenance rules, AI
contributions, engineering standards, and verification commands. Contributors
using AI coding tools should also read [`AGENTS.md`](AGENTS.md).
[`docs/README.md`](docs/README.md) indexes the documentation and repository
layout, and [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) describes the
workspace crates.

## Ideas and feature requests

We would like to hear what you need. Share an idea or a feature request in
[GitHub Discussions](https://github.com/weavon/weavon/discussions/new?category=ideas).
Report a bug in [GitHub Issues](https://github.com/weavon/weavon/issues).

## Acknowledgments

Weavon owes its design to John MacFarlane and the Pandoc contributors. They
created Pandoc, designed the document model, format behavior, and command-line
interface that Weavon targets, and authored the permissively licensed companion
libraries (`pandoc-types`, `doclayout`, `doctemplates`, `commonmark-hs`,
`citeproc`, `skylighting`, and `emojis`) as well as Pandoc's BSD-3-Clause
default templates.

All upstream copyright notices and license texts are preserved in
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md),
[`third_party/licences/`](third_party/licences/), and per-crate `NOTICE.md`
files.

Weavon is an independent project and is not affiliated with or endorsed by John
MacFarlane or the Pandoc project.

## License

Weavon is available under the [MIT license](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at your option. Third-party material
keeps its own license, and
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) lists each item.
