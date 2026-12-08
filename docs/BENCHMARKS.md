# Benchmarks

The benchmark tool measures how much CPU time a Weavon program needs, and it
can also compare two programs, for example a branch and `main`. Gate 6 of
`docs/CONTRIBUTING.md` uses this comparison, and the gate requires that the
benchmarks of the changed paths are not more than 5% slower than `main`.

## Weavon v0.3.0

The v0.3.0 release comparison uses a quiet Apple Silicon ARM64 system with
macOS. The 10 text and JSON workloads use 1 MB inputs, and `docx-json` uses
a 106 KB compressed DOCX file. Each cell gives the median wall time in
milliseconds and the peak resident set size (RSS) in mebibytes. `-nohl`
disables syntax highlighting. `N/A` indicates that the comparison has no
result.

| Workload | Input | Weavon v0.3.0 | Weavon v0.2.0 | Pandoc 3.14 | Speedup vs Pandoc |
| --- | ---: | ---: | ---: | ---: | ---: |
| `cm-json` | 1 MB | 16.25 / 23.6 | 28.51 / 27.1 | 1,005.89 / 238.0 | 61.9x |
| `html-json` | 1 MB | 10.81 / 19.7 | 19.53 / 20.0 | 741.71 / 351.1 | 68.6x |
| `json-json` | 1 MB | 4.98 / 5.1 | 7.87 / 9.3 | 119.32 / 138.2 | 24.0x |
| `json-html` | 1 MB | 8.39 / 9.4 | 13.95 / 11.1 | 242.75 / 141.8 | 28.9x |
| `json-html-nohl` | 1 MB | 6.21 / 8.7 | 9.52 / 10.2 | 192.17 / 144.2 | 30.9x |
| `json-latex` | 1 MB | 8.53 / 9.0 | 14.41 / 10.7 | 207.33 / 141.4 | 24.3x |
| `json-latex-nohl` | 1 MB | 6.77 / 8.3 | 9.89 / 9.9 | 181.72 / 144.7 | 26.8x |
| `md-html` | 1 MB | 23.07 / 32.3 | 62.61 / 29.3 | 2,643.17 / 291.1 | 114.6x |
| `md-html-nohl` | 1 MB | 20.37 / 31.3 | 44.82 / 28.2 | 2,423.74 / 259.4 | 119.0x |
| `latex-json` | 1 MB | 23.59 / 19.7 | 26.06 / 27.3 | 823.11 / 180.4 | 34.9x |
| `docx-json` | 106 KB | 22.19 / 15.2 | 54.65 / 35.9 | 1,336.57 / 360.3 | 60.2x |

Weavon v0.3.0 runs 24.0x to 119.0x as fast as Pandoc 3.14 on these 11 workloads
and uses 8.3x to 27.1x lower peak RSS, with 11 of 11 outputs byte-identical to
Pandoc 3.14 under `--compat=pandoc-3.14`. Measured on 2026-12-07 on Apple M1
(Darwin 27.0.0, arm64, 1m load 5.12 to 4.09, 21 timed Weavon runs and 7
interleaved Pandoc 3.14 runs after 2 warm-ups). Cold start (`--version`) takes
5.04 ms and 2.8 MiB RSS for Weavon against 34.28 ms and 36.8 MiB for Pandoc 3.14.

The v0.3.0 speed work changed the hot paths of the Markdown, CommonMark,
HTML, and LaTeX readers and writers, the Pandoc JSON codec, the syntax
highlighter, and the DOCX reader. After these changes, the conformance
harness shows 0 regressions.

### Binary size of v0.3.0

| Build | Size |
| --- | ---: |
| Weavon v0.3.0, stripped macOS ARM64 `dist` binary | 8,995,752 B (9.00 MB, 8.58 MiB) |
| Weavon v0.2.0, stripped macOS ARM64 `dist` binary | 9,256,784 B (9.26 MB, 8.83 MiB) |
| Weavon v0.3.0, `weavon_wasm.wasm` core (`dist`) | 4,740,697 B (4.74 MB, 1.94 MB with gzip) |
| Weavon v0.3.0, `weavon_wasm.wasm` with `--features pdf` (`dist-wasm`) | 5,974,369 B (5.97 MB, 2.58 MB with gzip) |
| Weavon v0.3.0, `weavon_wasm.wasm` core (`dist-wasm`) | 4,463,336 B (4.46 MB, 1.84 MB with gzip) |

The v0.3.0 binary is 261,032 bytes (2.8%) smaller than the v0.2.0 binary.
Three changes give most of the reduction.

- Ten internal crates split hot code from cold code, so that each part
  compiles at the optimization level that fits it. The
  [architecture decision record](ARCHITECTURE.md#adr-hot-and-cold-split-crates)
  explains the split.
- Cold data tables are more compact, and the cold call sites share one sort
  routine.
- Linux release builds discard unused unwind data, and Windows release
  builds use smaller linker settings.

The release workflow builds binaries for all seven targets alongside five C ABI
shared library archives for the `v0.3.0` GitHub Release assets.

#### Published v0.3.0 release binaries across platforms

Measured directly from the published `v0.3.0` GitHub Release archives.

| Platform | Target | Binary | Binary size | Archive | Archive size |
| --- | --- | --- | ---: | --- | ---: |
| macOS ARM64 | `aarch64-apple-darwin` | `weavon` | 8,979,200 B (8.98 MB, 8.56 MiB) | `.tar.gz` | 6,019,291 B (6.02 MB) |
| macOS x86_64 | `x86_64-apple-darwin` | `weavon` | 11,821,952 B (11.82 MB, 11.27 MiB) | `.tar.gz` | 6,622,458 B (6.62 MB) |
| Linux ARM64 (glibc) | `aarch64-unknown-linux-gnu` | `weavon` | 9,195,640 B (9.20 MB, 8.77 MiB) | `.tar.gz` | 6,088,961 B (6.09 MB) |
| Linux ARM64 (static musl) | `aarch64-unknown-linux-musl` | `weavon` | 9,076,176 B (9.08 MB, 8.66 MiB) | `.tar.gz` | 6,159,088 B (6.16 MB) |
| Linux x86_64 (glibc) | `x86_64-unknown-linux-gnu` | `weavon` | 11,938,760 B (11.94 MB, 11.39 MiB) | `.tar.gz` | 6,517,499 B (6.52 MB) |
| Linux x86_64 (static musl) | `x86_64-unknown-linux-musl` | `weavon` | 11,821,032 B (11.82 MB, 11.27 MiB) | `.tar.gz` | 6,586,763 B (6.59 MB) |
| Windows x86_64 | `x86_64-pc-windows-msvc` | `weavon.exe` | 12,153,856 B (12.15 MB, 11.59 MiB) | `.zip` | 6,715,637 B (6.72 MB) |

### Embedded PDF engine

Measured on 2026-12-07 on Apple M1 (Darwin 27.0.0, arm64, 1m load 4.34 to 3.83,
11 interleaved rounds after 2 warm-ups, median single-process RSS across 3
`/usr/bin/time -l` runs) with the stripped v0.3.0 `dist` binary (8,995,752 B),
Tectonic 0.17.0 with a warm TeX bundle cache, and Pandoc 3.14. Typst was not
installed on this host.

| Workload | Weavon v0.3.0 (`embedded`) | Tectonic 0.17.0 | Pandoc 3.14 with Tectonic |
| --- | ---: | ---: | ---: |
| Cold start (`--version`) | 9.78 ms / 2.8 MiB | 20.25 ms / 8.5 MiB | 57.82 ms / 36.7 MiB |
| Short note (1 page) | 37.07 ms / 12.7 MiB (31,144 B) | 257.45 ms / 228.1 MiB (27,164 B) | 1,387.37 ms / 252.5 MiB (28,301 B) |
| Technical report (8 sections) | 54.83 ms / 14.4 MiB (134,560 B, 10p) | 288.30 ms / 229.4 MiB (64,485 B, 9p) | 1,485.97 ms / 252.7 MiB (71,407 B, 10p) |

The earlier five-engine comparison that also included Typst 0.15.1 is in
[Embedded PDF vs Typst and Tectonic](#embedded-pdf-vs-typst-and-tectonic)
(measured on 2026-12-05 with pre-v0.3.0 build `b8fc1f9` and Pandoc 3.13).

## Weavon v0.2.0

The 2026-12-04 release comparison uses a quiet Apple Silicon ARM64 system
with macOS. The 10 text and JSON workloads use 1 MB inputs, and `docx-json`
uses a 106 KB compressed DOCX file. Each result gives median wall time in
milliseconds and peak resident set size (RSS) in mebibytes. RSS measures
the memory that the operating system keeps resident for the process.
`-nohl` disables syntax highlighting. `N/A` indicates that the comparison
has no result.

| Workload | Input | Weavon v0.2.0 | Weavon v0.1.0 | Carta 0.0.16 | ferrodoc 1.0.1 | Pandoc 3.13 | Speedup vs Pandoc |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `cm-json` | 1 MB | 28.51 / 27.1 | 49.37 / 36.9 | 50.32 / 49.4 | 44.59 / 47.3 | 762.98 / 229.3 | 26.8x |
| `html-json` | 1 MB | 19.53 / 20.0 | 20.17 / 21.4 | 25.17 / 39.6 | N/A | 807.27 / 383.2 | 41.3x |
| `json-json` | 1 MB | 7.87 / 9.3 | 7.49 / 10.1 | 9.71 / 11.2 | 12.36 / 11.1 | 129.86 / 141.4 | 16.5x |
| `json-html` | 1 MB | 13.95 / 11.1 | 11.55 / 10.8 | 10.93 / 12.0 | 33.43 / 14.8 | 247.40 / 155.0 | 17.7x |
| `json-html-nohl` | 1 MB | 9.52 / 10.2 | 9.21 / 10.0 | 10.79 / 11.6 | 29.56 / 14.6 | 202.81 / 149.3 | 21.3x |
| `json-latex` | 1 MB | 14.41 / 10.7 | 13.96 / 10.7 | 13.21 / 12.5 | 16.60 / 11.2 | 220.34 / 153.6 | 15.3x |
| `json-latex-nohl` | 1 MB | 9.89 / 9.9 | 11.78 / 10.1 | 14.20 / 12.2 | 16.12 / 11.0 | 182.80 / 151.9 | 18.5x |
| `md-html` | 1 MB | 62.61 / 29.3 | 55.75 / 29.1 | 62.97 / 51.1 | N/A | 2300.01 / 262.2 | 36.7x |
| `md-html-nohl` | 1 MB | 44.82 / 28.2 | 47.09 / 28.2 | 63.91 / 50.8 | N/A | 2227.26 / 249.5 | 49.7x |
| `latex-json` | 1 MB | 26.06 / 27.3 | 24.47 / 36.5 | 41.28 / 37.9 | N/A | 574.36 / 152.5 | 22.0x |
| `docx-json` | 106 KB | 54.65 / 35.9 | 53.83 / 32.8 | 95.48 / 120.1 | N/A | 1805.26 / 463.2 | 33.0x |

Weavon v0.2.0 is 15.3x to 49.7x as fast as Pandoc 3.13 on these workloads.
Against v0.1.0, the largest time decrease is in `cm-json`, from 49.37 ms
to 28.51 ms. The `md-html` and `json-html` medians increased.
Carta has lower medians than Weavon v0.2.0 in `json-html` and
`json-latex`. These measurements compare conversion time and memory.
The [compatibility matrix](../spec/capabilities.json) reports conformance.

### Binary size

| Tool | Size | Build |
| --- | ---: | --- |
| Weavon v0.2.0 | 9,256,784 B (9.26 MB, 8.83 MiB) | Stripped ARM64 `dist` binary |
| Weavon v0.1.0 | 9,377,520 B | Stripped ARM64 baseline for this comparison |
| Carta 0.0.16 | 16.37 MB | Includes the `syntax/` directory |
| ferrodoc 1.0.1 | 4.92 MB | ARM64 binary |
| Pandoc 3.13 | 195.4 MB (195,352,064 B) | ARM64 binary |

The benchmarked macOS ARM64 v0.2.0 binary is 120,736 bytes smaller than its
v0.1.0 baseline. On macOS it links only to `/usr/lib/libSystem.B.dylib`.

#### Published v0.2.0 release binaries across platforms

CI builds for the five `v0.2.0` release targets vary by architecture and
executable format (Mach-O, ELF, PE). The local benchmarked macOS ARM64 `dist`
binary is 9,256,784 B (9.26 MB), and the published CI `aarch64-apple-darwin`
release binary is 9,321,696 B (9.32 MB).

| Platform | Target | Stripped binary | Archive download |
| --- | --- | ---: | ---: |
| macOS ARM64 | `aarch64-apple-darwin` | 9,321,696 B (9.32 MB, 8.89 MiB) | 5,960,847 B (5.96 MB `.tar.gz`) |
| macOS x86_64 | `x86_64-apple-darwin` | 11,923,016 B (11.92 MB, 11.37 MiB) | 6,483,049 B (6.48 MB `.tar.gz`) |
| Linux ARM64 (`GLIBC_2.35`) | `aarch64-unknown-linux-gnu` | 11,102,632 B (11.10 MB, 10.59 MiB) | 6,518,081 B (6.52 MB `.tar.gz`) |
| Linux x86_64 (`GLIBC_2.35`) | `x86_64-unknown-linux-gnu` | 13,695,232 B (13.70 MB, 13.06 MiB) | 6,920,710 B (6.92 MB `.tar.gz`) |
| Windows x86_64 | `x86_64-pc-windows-msvc` | 12,074,496 B (12.07 MB, 11.52 MiB) | 6,504,055 B (6.50 MB `.zip`) |

Linux GNU release archives and PyPI wheels target `GLIBC_2.35` (Ubuntu 22.04
or newer, Debian 12 or newer). Static Linux `musl` archives
(`x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`) are built by
`.github/workflows/release.yml` for releases after `v0.2.0`.

### Embedded PDF vs Typst and Tectonic

The script [`tools/bench/pdf_engines.py`](../tools/bench/pdf_engines.py)
benchmarks `weavon --pdf-engine=embedded` against locally installed `typst`,
`tectonic`, `pandoc --pdf-engine=typst`, and `pandoc --pdf-engine=tectonic`
across three workloads. They are cold start (`--version`), a 1-page short note (934 B
Markdown, 977 B Typst, 1,216 B LaTeX), and an 8-section technical report
(13,043 B Markdown, 12,825 B Typst, 14,221 B LaTeX) with multi-column tables,
code blocks, footnotes, and display math. Uninstalled engines are skipped
without estimating numbers.

```sh
python3 tools/bench/pdf_engines.py --runs 11 --warmup 2
python3 tools/bench/pdf_engines.py --runs 11 --warmup 2 --json "$TMPDIR/pdf-bench.json"
```

Measured on 2026-12-05 on Apple M1 (Darwin 27.0.0, arm64, 1m load 2.77 to 2.77)
using a local `target/dist/weavon` build from commit `b8fc1f9` (9,437,664 B,
distinct from the 9,256,784 B v0.2.0 benchmarked build above and the 9,321,696 B
published CI artifact), official `typst 0.15.1 (9dfd3a08)` (`aarch64-apple-darwin`),
Homebrew `Tectonic 0.17.0` (with warm TeX bundle cache), and `pandoc 3.13`.
Each runtime row is the median and p95 wall time across 11 interleaved rounds
after 2 warm-up runs; max single-process RSS is the median of 3 `/usr/bin/time -l`
runs (largest individual process peak, not simultaneous parent+child memory).
All five engines ran in one session with zero skipped engines.

#### Installed engines and footprint

| Engine | Version | Input | Binary size | External dependencies |
| --- | --- | --- | ---: | --- |
| Weavon (`--pdf-engine=embedded`, local build `b8fc1f9`) | `weavon 0.2.0` | `markdown` | 9,437,664 B (9.44 MB, 9.00 MiB) | 0 external engines, 1 shared lib |
| Typst (native `.typ`) | `typst 0.15.1 (9dfd3a08)` | `typst` | 45,029,488 B (45.03 MB, 42.94 MiB) | 0 external engines, 5 shared libs |
| Tectonic (native `.tex`) | `Tectonic 0.17.0` | `latex` | 19,792,672 B (19.79 MB, 18.88 MiB) | TeX bundle cache, 17 shared libs |
| Pandoc (`--pdf-engine=typst`) | `pandoc 3.13 + typst 0.15.1 (9dfd3a08)` | `markdown` | 240,399,664 B (240.40 MB, 229.26 MiB) | 1 external engine (`typst`), 7 shared libs |
| Pandoc (`--pdf-engine=tectonic`) | `pandoc 3.13 + Tectonic 0.17.0` | `markdown` | 215,162,848 B (215.16 MB, 205.20 MiB) | 1 external engine (`tectonic`) + TeX bundle, 19 shared libs |

#### Runtime and memory

| Workload | Engine | Median wall (ms) | p95 wall (ms) | Max single-process RSS (MiB) | Output PDF |
| --- | --- | ---: | ---: | ---: | ---: |
| Cold start (`--version`) | Weavon (`--pdf-engine=embedded`) | 4.80 | 4.98 | 2.7 | `weavon --version` |
| Cold start (`--version`) | Typst (native `.typ`) | 6.85 | 7.38 | 8.6 | `typst --version` |
| Cold start (`--version`) | Tectonic (native `.tex`) | 10.80 | 11.08 | 8.5 | `tectonic --version` |
| Cold start (`--version`) | Pandoc (`--pdf-engine=typst`) | 35.71 | 36.27 | 36.5 | `pandoc --version` |
| Cold start (`--version`) | Pandoc (`--pdf-engine=tectonic`) | 34.73 | 37.13 | 36.5 | `pandoc --version` |
| Short note (1 page) | Weavon (`--pdf-engine=embedded`) | 23.84 | 24.60 | 8.9 | 29,782 B, 1p |
| Short note (1 page) | Typst (native `.typ`) | 102.30 | 138.23 | 44.4 | 40,645 B, 1p |
| Short note (1 page) | Tectonic (native `.tex`) | 233.88 | 330.61 | 228.2 | 27,164 B, 1p |
| Short note (1 page) | Pandoc (`--pdf-engine=typst`) | 198.17 | 207.94 | 110.6 | 40,616 B, 1p |
| Short note (1 page) | Pandoc (`--pdf-engine=tectonic`) | 1,300.97 | 2,687.02 | 251.7 | 28,307 B, 1p |
| Technical report (8 sections, tables, code, math) | Weavon (`--pdf-engine=embedded`) | 32.59 | 34.23 | 10.1 | 127,001 B, 10p |
| Technical report (8 sections, tables, code, math) | Typst (native `.typ`) | 132.93 | 135.47 | 57.0 | 170,778 B, 7p |
| Technical report (8 sections, tables, code, math) | Tectonic (native `.tex`) | 283.04 | 284.92 | 229.5 | 64,484 B, 9p |
| Technical report (8 sections, tables, code, math) | Pandoc (`--pdf-engine=typst`) | 261.98 | 296.84 | 113.0 | 177,571 B, 9p |
| Technical report (8 sections, tables, code, math) | Pandoc (`--pdf-engine=tectonic`) | 1,474.02 | 1,578.70 | 252.8 | 71,409 B, 10p |

These rows compare five separate end-to-end workflows rather than identical
rendering work. `weavon --pdf-engine=embedded` renders Markdown directly to
PDF 1.7 with bundled Croscore font subsets and a subset of LaTeX math (10 pages,
32.59 ms, 10.1 MiB max single-process RSS). Native Typst compiles a `.typ`
fixture with full Typst typesetting, font discovery, and syntax highlighting
(7 pages, 132.93 ms, 57.0 MiB). Direct Tectonic compiles a native `.tex`
fixture using `tabular` and plain `verbatim` (9 pages, 283.04 ms, 229.5 MiB).
`pandoc --pdf-engine=typst` translates Markdown to Typst before spawning `typst`
(9 pages, 261.98 ms, 113.0 MiB), and `pandoc --pdf-engine=tectonic` translates
Markdown to LaTeX with `longtable` and highlighted code before invoking XeTeX
via Tectonic (10 pages, 1,474.02 ms, 252.8 MiB). On the 8-section Markdown
report, Weavon is 8.0x faster than Pandoc with Typst and 45.2x faster than
Pandoc with Tectonic, while using 4.1x less wall time than native Typst and
8.7x less than native Tectonic on equivalent fixtures.

### Release changes

Wave 2 reduced binary size and memory use. Wave 3 added font and vector
rendering for embedded PDF and preserved Office package parts. Wave 4
added sandboxed WebAssembly filters and native language bindings. Wave 5
added editor services, document tools, and live data books. Wave 6 moved
abbreviation and translation work off common conversion paths and reduced
work in the DOCX reader and the syntax highlighter.
See the [changelog](../CHANGELOG.md#020---2026-12-04) for details.

## Size and speed of v0.1.0

These measurements compare the tuned `dist` build of Weavon v0.1.0 against
Carta 0.0.16, ferrodoc 1.0.1, and Pandoc 3.13 on a quiet Apple M1. Every time
is wall time of the command-line program, so it includes process startup.

### Method

| Item | Value |
| --- | --- |
| Computer | MacBookPro17,1, Apple M1, 16 GiB memory, quiet machine (load average 3.15 at start to 2.25 at end) |
| Operating system | macOS 27.0.1 (arm64) |
| Date | 2026-12-02 |
| Weavon | `MACOSX_DEPLOYMENT_TARGET=12.0`, `dist` profile (`opt-level = "z"` default, `opt-level = "s"` on 11 hot crates, `opt-level = 3` on `zlib-rs`, fat LTO, `codegen-units = 1`, stripped, `panic = "abort"` with exit code 62 on internal error) |
| Competitors | Carta 0.0.16 (staged with its required 4.85 MB `syntax/` directory of 117 KDE XML files), ferrodoc 1.0.1 (omits LaTeX reader, Lua 5.4.8, citeproc, PDF, Office, and server), and official Pandoc 3.13 arm64 release binary (`env -u GHCRTS`) |
| Runs | 2 warm-up runs followed by 21 interleaved `posix_spawn` timed runs rotating tool order every round (1 warm-up and 3 timed runs for Pandoc 3.13). Peak RSS, page reclaims, and instructions retired come from `/usr/bin/time -l`. |
| Binary location | Stripped binaries staged in `/tmp` on APFS. |
| Output | `--compat=pandoc-3.13` output is byte-equal (`cmp`) to Pandoc 3.13 in all 11 conversion cases. |

The `dist` CLI profile and the published `ghcr.io/weavon/weavon` container
image set `panic = "abort"`, which saves about 2.2 MB and exits with code 62
on an internal error (run `weavon server` with `--restart` or behind a
supervisor). The `dist-lib` profile keeps `panic = "unwind"` for the C ABI
(`weavon-c`), Python bindings, and source-built Docker images
(`docker build --build-arg WEAVON_SOURCE=source .`), and can also be used to
build `weavon server` when in-process `catch_unwind` HTTP 500 recovery is
preferred over supervisor restarts (see [`docs/SERVER.md`](SERVER.md)). The
Node bindings (`bindings/node`) run the `dist` WebAssembly module, where a
panic traps inside the WebAssembly instance while the Node process continues,
and the Vite plugin resets automatically.

### Binary size (stripped ARM64)

| Tool | Version | Stripped bytes | Size (MiB) | Size (MB) | Comparison vs Weavon |
| --- | --- | ---: | ---: | ---: | --- |
| Weavon (`dist`, stripped ARM64) | 0.1.0 | 9,377,504 | 8.94 | 9.38 | Self-contained (`+server +lua`, 129 formats, all 194 highlight languages). Shipped ARM64 binary before `strip` is 9,432,128 bytes (9.43 MB). Down 29.5% from earlier 13.30 MB build. |
| Carta (binary only) | 0.0.16 | 11,523,152 | 10.99 | 11.52 | Weavon is 18.6% smaller. Binary alone highlights 0 code blocks. |
| Carta (binary plus `syntax/`) | 0.0.16 | 16,372,808 | 15.61 | 16.37 | Weavon is 42.7% smaller. Includes required 4.85 MB `syntax/` directory. |
| ferrodoc | 1.0.1 | 4,915,952 | 4.69 | 4.92 | Narrower scope (no LaTeX reader, Lua, citeproc, PDF, Office, or server). |
| Pandoc (oracle) | 3.13 | 195,352,064 | 186.30 | 195.35 | Weavon is 20.8 times smaller. |

Embedded data, including all 194 built-in Pandoc 3.13 highlight languages (62
KDE language definitions plus the shared Alerts helper, and 132 Rust
definitions written for Weavon in `clean-syntaxes.zlib`), CSL styles, locales,
and templates, is compressed inside the binary and unpacked on first use.

### Cold start (`--version`)

| Tool | Min wall (ms) | Median wall (ms) | Peak RSS (MiB) | Page reclaims | Instructions retired |
| --- | ---: | ---: | ---: | ---: | ---: |
| `/usr/bin/true` | 1.20 | 1.32 | 1.0 | 214 | 7.92 M |
| Weavon (`dist`) | 2.65 | 2.85 | 2.5 | 333 | 21.99 M |
| Carta 0.0.16 | 2.74 | 2.95 | 3.4 | 431 | 24.12 M |
| ferrodoc 1.0.1 | 2.20 | 2.35 | 2.3 | 350 | 17.27 M |
| Pandoc 3.13 | 29.94 | 33.81 | 36.7 | 3,608 | 219.74 M |

Weavon beats Carta 0.0.16 on every cold-start metric and beats Pandoc 3.13 by
11.3 times in minimum wall time (11.9 times median) and 14.7 times in peak RSS.
Weavon also touches fewer pages (333 vs 350 reclaims) and requires 26.9% fewer
dyld fixups (15,077 vs 20,636) than ferrodoc 1.0.1. The remaining 0.45 ms cold
start difference against ferrodoc comes from OS verification of the larger
feature-complete Mach-O image and eager symbol binding for embedded Lua 5.4.8
and the HTTP server.

### Head-to-head conversion benchmarks (all 11 cases)

Each cell reports `min / median` wall time across 21 interleaved runs, peak RSS
in MiB, instructions retired in millions, and exact byte equality (`cmp`)
against Pandoc 3.13. Inputs are 1 MB documents except DOCX (106 KB).

| Case | Weavon (`dist`) | Carta 0.0.16 (with `syntax/`) | ferrodoc 1.0.1 | Pandoc 3.13 | Weavon speedup |
| --- | --- | --- | --- | --- | --- |
| 1. CommonMark to JSON | 23.88 / 24.12 ms, 36.9 MiB, 305.8M, equal | 32.50 / 32.91 ms, 49.6 MiB, 413.2M, equal | 37.50 / 38.01 ms, 47.2 MiB, 526.3M, differs | 718.29 / 719.59 ms, 229.3 MiB, 8,716.5M, ref | 1.36x Carta, 1.57x ferrodoc, 30.1x Pandoc |
| 2. HTML to JSON | 18.16 / 18.36 ms, 21.3 MiB, 215.4M, equal | 23.39 / 23.59 ms, 39.7 MiB, 308.3M, differs | 42.99 / 43.37 ms, 38.1 MiB, 610.5M, differs | 721.39 / 723.92 ms, 373.2 MiB, 8,668.2M, ref | 1.29x Carta, 2.37x ferrodoc, 39.7x Pandoc |
| 3. JSON to JSON | 6.01 / 6.11 ms, 10.1 MiB, 69.4M, equal | 8.45 / 8.55 ms, 11.3 MiB, 103.2M, equal | 10.74 / 10.84 ms, 11.2 MiB, 135.8M, equal | 122.21 / 123.11 ms, 141.4 MiB, 1,280.9M, ref | 1.41x Carta, 1.79x ferrodoc, 20.3x Pandoc |
| 4. JSON to HTML (highlighting on) | 10.06 / 10.24 ms, 10.8 MiB, 125.5M, equal | 16.51 / 16.75 ms, 15.4 MiB, 205.9M, differs | 31.39 / 31.72 ms, 14.9 MiB, 469.3M, differs | 232.91 / 236.07 ms, 155.0 MiB, 2,727.1M, ref | 1.64x Carta, 3.12x ferrodoc, 23.2x Pandoc |
| 5. JSON to HTML (highlighting off) | 7.88 / 8.00 ms, 10.0 MiB, 93.2M, equal | 9.58 / 9.68 ms, 11.7 MiB, 119.1M, differs | 28.01 / 28.16 ms, 14.6 MiB, 409.7M, differs | 188.37 / 196.47 ms, 149.3 MiB, 2,214.1M, ref | 1.22x Carta, 3.55x ferrodoc, 23.9x Pandoc |
| 6. JSON to LaTeX (highlighting on) | 12.54 / 12.65 ms, 10.8 MiB, 159.1M, equal | 18.85 / 19.07 ms, 15.7 MiB, 240.3M, equal | 15.04 / 15.17 ms, 11.2 MiB, 200.3M, equal | 211.19 / 222.67 ms, 153.7 MiB, 2,477.6M, ref | 1.50x Carta, 1.20x ferrodoc, 16.8x Pandoc |
| 7. JSON to LaTeX (highlighting off) | 10.39 / 10.81 ms, 10.2 MiB, 129.4M, equal | 11.74 / 12.32 ms, 12.2 MiB, 153.8M, equal | 14.50 / 15.77 ms, 10.9 MiB, 192.6M, equal | 190.91 / 193.80 ms, 151.9 MiB, 2,037.8M, ref | 1.13x Carta, 1.40x ferrodoc, 18.4x Pandoc |
| 8. Markdown to HTML (highlighting on) | 53.60 / 54.17 ms, 29.2 MiB, 710.6M, equal | 77.72 / 78.20 ms, 54.6 MiB, 1,115.5M, differs | 192.67 / 193.69 ms, 82.9 MiB, 2,866.6M, differs | 2,264.41 / 2,267.78 ms, 262.2 MiB, 27,456.5M, ref | 1.45x Carta, 3.59x ferrodoc, 42.2x Pandoc |
| 9. Markdown to HTML (highlighting off) | 44.72 / 45.10 ms, 28.2 MiB, 577.0M, equal | 60.36 / 61.14 ms, 51.2 MiB, 878.6M, differs | 170.85 / 171.64 ms, 84.5 MiB, 2,501.3M, differs | 2,063.54 / 2,070.69 ms, 249.5 MiB, 25,038.0M, ref | 1.35x Carta, 3.82x ferrodoc, 46.1x Pandoc |
| 10. LaTeX to JSON | 22.02 / 22.41 ms, 36.4 MiB, 283.8M, equal | 38.60 / 39.15 ms, 38.0 MiB, 568.3M, differs | Unsupported (exit 1) | 559.54 / 571.40 ms, 152.5 MiB, 6,826.8M, ref | 1.75x Carta, 25.4x Pandoc |
| 11. DOCX (106 KB) to JSON | 51.27 / 51.76 ms, 32.9 MiB, 697.5M, equal | 90.50 / 91.41 ms, 120.3 MiB, 1,223.7M, differs | 115.09 / 115.83 ms, 55.7 MiB, 1,649.0M, differs | 1,747.23 / 1,755.95 ms, 463.2 MiB, 22,029.9M, ref | 1.77x Carta, 2.24x ferrodoc, 34.1x Pandoc |

Weavon wins all 11 cases in minimum wall time, median wall time, peak RSS
(1.04x to 3.66x lower than Carta, 1.04x to 3.00x lower than ferrodoc, and 4.2x
to 17.5x lower than Pandoc), instructions retired, and exact Pandoc 3.13 parity
(11 of 11 vs 4 of 11 for default Carta and 3 of 11 for ferrodoc).

On the three tightest memory cases, 5 interleaved `/usr/bin/time -l` runs confirm
the peak RSS ordering with zero overlap between tools.

| Case | Weavon median (5 runs) | ferrodoc median (5 runs) | Carta median (5 runs) |
| --- | ---: | ---: | ---: |
| JSON to LaTeX (highlighting on) | 10.83 MiB (10.69 to 10.84) | 11.22 MiB (11.09 to 11.31) | 15.69 MiB (15.66 to 15.70) |
| JSON to LaTeX (highlighting off) | 10.16 MiB (10.16 to 10.17) | 10.88 MiB (10.88 to 10.91) | 12.20 MiB (12.12 to 12.22) |
| LaTeX to JSON | 36.39 MiB (36.38 to 36.41) | Unsupported | 37.97 MiB (37.88 to 39.86) |

When Carta runs with `--mathml` so its `json-html` outputs also match Pandoc
3.13 byte for byte, Weavon remains 1.68x faster minimum (1.67x median) with
highlighting on (10.10 / 10.26 ms vs 17.00 / 17.15 ms, 10.8 vs 15.5 MiB) and
1.23x faster minimum (1.22x median) with highlighting off (7.87 / 8.00 ms vs
9.65 / 9.75 ms, 10.0 vs 11.8 MiB).

### Conversion in one process

Library calls skip process startup and file reads. These paired medians of 15
calls of `weavon::pipeline::convert_bytes` from the 2026-12-01 baseline
(`release` build) show about 9 ms of process-start and file-read overhead
avoided inside a host process.

| Conversion (1 MB input) | In one process | Command line |
| --- | ---: | ---: |
| CommonMark to JSON | 26.1 ms | 36.4 ms |
| HTML to JSON | 23.4 ms | 32.3 ms |
| JSON to HTML | 13.2 ms | 22.2 ms |
| JSON to LaTeX | 11.7 ms | 20.6 ms |

### WebAssembly bundle

Measured on 2026-12-02 for `weavon-wasm` (`wasm32-unknown-unknown`) in Node.js
v22.23.2 on 100 KB inputs (20 timed iterations after 3 warm-up iterations).

| Profile and features | Raw bytes | `gzip -9` bytes | `gzip -9` MiB | Instantiate | 100 KB Markdown to HTML (min / med) | 100 KB CommonMark to HTML (min / med) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `dist` core (`core-bundle`, recommended) | 4,415,781 | 1,952,445 | 1.86 | 17.2 ms | 9.62 / 10.07 ms | 6.48 / 6.64 ms |
| `dist` with `--features pdf` | 4,899,614 | 2,133,909 | 2.04 | | | |
| `dist-wasm` core (all `"z"`) | 3,995,659 | 1,798,658 | 1.72 | 16.9 ms | 13.68 / 14.28 ms | 8.92 / 9.04 ms |

The tuned `dist` core bundle stays well under 2.0 MiB gzipped while running
1.42 times faster than `dist-wasm` on Markdown to HTML, and adding
`--features pdf` (PDF writer and PDF reader) brings the gzipped bundle to
2.04 MiB (4.67 MiB raw). The website playground and Node bindings use `dist`.

## First 0.1.0 measurement

These are the first measurements of Weavon 0.1.0 against Pandoc 3.13, taken
before the size and speed work. The raw data is in `benchmarks/results/0.1.0-macos-arm64.json` and
`benchmarks/results/0.1.0-corpus-macos-arm64.json`.

### Machine and programs

| Item | Value |
| --- | --- |
| Computer | MacBookPro17,1, Apple M1 (4 performance cores and 4 efficiency cores), 16 GiB memory, mains power |
| Operating system | macOS 27.0.1 (arm64) |
| Date | 2026-11-30 |
| Weavon | `weavon 0.1.0`, `dist` profile (`lto = "fat"`, `codegen-units = 1`, stripped), built from the code of commit `dce45b3` |
| Pandoc | `pandoc 3.13`, the official `arm64` macOS release binary |
| Pandoc runtime options | `GHCRTS` not set, so Pandoc has no heap limit |
| Load | Other programs of the owner ran during the measurement. The load average was 3.5 to 9.5 on 8 cores. |

The tool measures CPU time (user plus system time of the child process), not
wall time. CPU time changes less with load than wall time.

### Binary size

| Program | Size (bytes) | Size (MiB) |
| --- | ---: | ---: |
| First 0.1.0 measurement (`dist`) | 20,328,976 | 19.4 |
| Pandoc 3.13 | 195,370,176 | 186.3 |

The Weavon binary is 10.4% of the size of the Pandoc binary.

### Summary

| Measurement | Weavon | Pandoc | Weavon / Pandoc |
| --- | ---: | ---: | ---: |
| Startup, `--version`, median CPU | 2.73 ms | 18.36 ms | 0.149 |
| Startup, empty Markdown to HTML, median CPU | 3.33 ms | 19.19 ms | 0.173 |
| Markdown to HTML, 1.29 MB input, median CPU | 556.6 ms | 3,103.1 ms | 0.179 |
| JSON to HTML, 8.19 MB input, median CPU | 245.9 ms | 1,686.7 ms | 0.143 |
| Corpus, 690 conversions in sequence, CPU | 5.82 s | 73.73 s | 0.079 |
| Corpus, median peak memory of one conversion | 7.2 MiB | 109.3 MiB | 0.065 |

On each conversion benchmark, Weavon needs 11% to 25% of the CPU time of
Pandoc. The upper bound of each 95% confidence interval is below 0.26.

### Conversion benchmarks

The manifest is `benchmarks/launch.toml`. Each benchmark has at least 15 timed
runs of each program in alternating order. The input `doc-xN` repeats one
Markdown section N times. The ratio is the estimate of the CPU time of Weavon
divided by the CPU time of Pandoc, with its 95% confidence interval. The tool
gives a ratio only when the two outputs are equal.

| Benchmark | Input bytes | Weavon median CPU (ms) | Pandoc median CPU (ms) | Weavon / Pandoc (95% CI) | Weavon peak MiB (median / max) | Pandoc peak MiB (median / max) | Equal output |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| startup-version | 0 | 2.73 | 18.36 | n/a | 2.9 / 2.9 | 36.6 / 36.7 | No |
| startup-empty-html | 0 | 3.33 | 19.19 | 0.173 (0.166 to 0.178) | 4.5 / 4.6 | 40.0 / 40.0 | Yes |
| md-to-html-startup | 0 | 3.36 | 19.27 | 0.174 (0.171 to 0.176) | 4.5 / 4.6 | 40.0 / 40.0 | Yes |
| md-to-html-x10 | 12681 | 9.62 | 69.49 | 0.138 (0.136 to 0.140) | 10.5 / 10.7 | 115.1 / 115.2 | Yes |
| md-to-html-x100 | 127712 | 57.97 | 347.64 | 0.166 (0.161 to 0.169) | 34.4 / 34.6 | 136.2 / 136.2 | Yes |
| md-to-html-x1000 | 1287823 | 556.58 | 3103.08 | 0.179 (0.174 to 0.180) | 252.0 / 254.3 | 320.2 / 320.2 | Yes |
| md-to-html-standalone-startup | 0 | 7.20 | 35.21 | 0.203 (0.199 to 0.208) | 6.0 / 6.0 | 108.3 / 108.3 | Yes |
| md-to-html-standalone-x10 | 12681 | 13.95 | 72.44 | 0.190 (0.186 to 0.193) | 11.9 / 12.0 | 116.6 / 116.6 | Yes |
| md-to-html-standalone-x100 | 127712 | 66.87 | 361.62 | 0.184 (0.182 to 0.187) | 40.5 / 40.6 | 136.6 / 136.7 | Yes |
| md-to-html-standalone-x1000 | 1287823 | 623.61 | 3238.52 | 0.192 (0.182 to 0.194) | 305.5 / 306.3 | 354.7 / 354.7 | Yes |
| md-to-latex-startup | 0 | 3.33 | 18.84 | 0.175 (0.169 to 0.183) | 4.6 / 4.6 | 38.9 / 38.9 | Yes |
| md-to-latex-x10 | 12681 | 9.28 | 66.20 | 0.138 (0.135 to 0.141) | 10.3 / 10.4 | 114.8 / 114.8 | Yes |
| md-to-latex-x100 | 127712 | 53.98 | 325.03 | 0.166 (0.160 to 0.167) | 33.4 / 33.6 | 130.8 / 130.8 | Yes |
| md-to-latex-x1000 | 1287823 | 507.06 | 2857.84 | 0.178 (0.175 to 0.180) | 240.9 / 241.3 | 297.8 / 297.9 | Yes |
| md-to-docx-startup | 0 | 4.74 | 32.47 | n/a | 6.9 / 7.0 | 64.6 / 64.6 | No |
| md-to-docx-x10 | 12681 | 10.48 | 85.96 | n/a | 11.1 / 11.2 | 119.3 / 119.3 | No |
| md-to-docx-x100 | 127712 | 55.45 | 383.96 | n/a | 28.6 / 28.7 | 143.3 / 143.3 | No |
| md-to-docx-x1000 | 1287823 | 521.20 | 3345.42 | n/a | 197.0 / 197.1 | 453.3 / 453.4 | No |
| md-to-json-startup | 0 | 3.30 | 18.76 | 0.172 (0.169 to 0.181) | 4.5 / 4.5 | 38.5 / 38.5 | Yes |
| md-to-json-x10 | 12681 | 7.41 | 50.00 | 0.146 (0.143 to 0.150) | 8.3 / 8.5 | 109.6 / 109.6 | Yes |
| md-to-json-x100 | 127712 | 39.24 | 240.00 | 0.163 (0.161 to 0.165) | 24.2 / 24.4 | 117.6 / 117.7 | Yes |
| md-to-json-x1000 | 1287823 | 371.83 | 1996.43 | 0.186 (0.184 to 0.189) | 169.3 / 169.7 | 201.6 / 201.7 | Yes |
| json-to-html-startup | 55 | 3.36 | 19.38 | 0.174 (0.169 to 0.181) | 4.4 / 4.4 | 39.9 / 39.9 | Yes |
| json-to-html-x10 | 81722 | 6.46 | 55.01 | 0.115 (0.111 to 0.119) | 8.8 / 8.9 | 115.0 / 115.0 | Yes |
| json-to-html-x100 | 817714 | 26.95 | 202.35 | 0.133 (0.121 to 0.135) | 27.0 / 27.8 | 137.0 / 137.0 | Yes |
| json-to-html-x1000 | 8188326 | 245.93 | 1686.74 | 0.143 (0.137 to 0.146) | 227.7 / 227.8 | 328.0 / 328.0 | Yes |
| md-to-html-lua-identity-startup | 0 | 5.51 | 21.49 | 0.252 (0.245 to 0.259) | 7.2 / 7.3 | 44.0 / 44.0 | Yes |
| md-to-html-lua-identity-x10 | 12681 | 13.86 | 88.23 | 0.156 (0.152 to 0.159) | 13.6 / 13.8 | 116.2 / 116.3 | Yes |
| md-to-html-lua-identity-x100 | 127712 | 80.68 | 511.40 | 0.158 (0.152 to 0.159) | 40.8 / 44.7 | 138.4 / 138.4 | Yes |
| md-to-html-lua-identity-x1000 | 1287823 | 782.34 | 4887.11 | 0.159 (0.155 to 0.163) | 295.7 / 333.6 | 331.0 / 331.0 | Yes |
| md-to-html-highlight-startup | 0 | 3.37 | 19.39 | 0.174 (0.164 to 0.177) | 4.5 / 4.6 | 40.2 / 40.2 | Yes |
| md-to-html-highlight-x10 | 11150 | 13.06 | 57.06 | 0.227 (0.222 to 0.230) | 7.9 / 7.9 | 68.7 / 68.7 | Yes |
| md-to-html-highlight-x100 | 111500 | 94.94 | 382.88 | 0.248 (0.236 to 0.251) | 17.2 / 17.3 | 173.0 / 173.0 | Yes |

These notes explain the rows that have `No` in the column "Equal output".

- `startup-version` prints the name and the licence of Weavon. This
  difference is deliberate.
- `md-to-docx` compares `word/document.xml`. The two files are equal after
  the removal of the whitespace between tags. Pandoc writes blank lines and
  indentation inside `w:sectPr`, and Weavon does not. The other DOCX parts
  come from the reference document of Weavon, which does not copy the GPL
  reference document of Pandoc.

Peak memory is `ru_maxrss`. On macOS it includes the shared libraries.

### Real-document corpus

The corpus has 230 documents and 3 output formats (`json`, `html`,
`markdown`), so one pass has 690 conversions. Each program had one warm-up
pass and one timed pass in each mode.

| Mode | Jobs | Program | CPU (s) | Elapsed wall (s) | Documents/s | Max peak MiB | Equal outputs |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: |
| sequential | 1 | Weavon | 5.82 | 6.93 | 31.00 | 123.1 | 645 / 690 |
| sequential | 1 | Pandoc | 73.73 | 83.32 | 2.58 | 283.4 | 645 / 690 |
| parallel | 4 | Weavon | 5.65 | 1.64 | 131.31 | 123.2 | 645 / 690 |
| parallel | 4 | Pandoc | 109.75 | 34.00 | 6.32 | 283.3 | 645 / 690 |

Both programs stop with the same parse error (exit code 64) on 15 LaTeX
documents in each of the 3 formats. These 45 conversions do not count as
equal outputs here. All 645 other conversions give the same bytes. The corpus
suite (`tools/corpus/run.py`) counts the 45 equal errors as passes and gives
690 of 690.

### Commands

```sh
python3 tools/bench/make_inputs.py --oracle "$WEAVON_ORACLE_PANDOC" --out-dir BENCH/inputs
cp benchmarks/launch.toml BENCH/launch.toml
cargo build --profile dist -p weavon-cli
env -u GHCRTS python3 tools/bench/run.py --program target/dist/weavon \
  --compare "$WEAVON_ORACLE_PANDOC" --expect-equal --runs 15 --max-runs 30 \
  --benchmarks BENCH/launch.toml --out benchmarks/results/0.1.0-macos-arm64.json
env -u GHCRTS python3 tools/bench/corpus_throughput.py --program target/dist/weavon \
  --oracle "$WEAVON_ORACLE_PANDOC" --runs 1 \
  --out benchmarks/results/0.1.0-corpus-macos-arm64.json
python3 tools/bench/report.py benchmarks/results/0.1.0-*.json
```

`BENCH` is a folder outside the repository. The exit code of `run.py` is 1,
because `--expect-equal` finds the deliberate differences above.

## Files

| Path | Purpose |
| --- | --- |
| `tools/bench/suite.py` | Runs the full benchmark suite (12 Weavon vs Pandoc 3.14 workloads, 5-engine PDF comparison, 7-target release asset sizes, and WASM bundle sizes and speed) and writes one schema-v2 JSON result file. |
| `tools/bench/verify_results.py` | Validates schema-v2 result files: required fields, sample-to-median and spread arithmetic, and repository input SHA-256 digests. |
| `tools/bench/run.py` | Runs the benchmarks, writes the raw data, compares two programs. |
| `tools/bench/make_inputs.py` | Writes the files in `benchmarks/inputs/`. |
| `tools/bench/make_slow.py` | Makes a wrapper program that is slower by a known factor, to test the tool. |
| `tools/bench/test_run.py` | The unit tests. |
| `benchmarks/benchmarks.toml` | The benchmarks. |
| `benchmarks/inputs/` | The inputs. They are one Markdown section repeated 1, 10 and 100 times, and its JSON tree from the oracle. |
| `tools/bench/corpus_throughput.py` | Measures the conversion of the real-document corpus in sequence and in parallel. |
| `tools/bench/pdf_engines.py` | Benchmarks `weavon --pdf-engine=embedded` against locally installed Typst and Tectonic engines. |
| `tools/bench/report.py` | Writes the Markdown tables of the release results. |
| `benchmarks/launch.toml` | The benchmarks of the release measurement. |
| `benchmarks/results/` | The first baselines, `main.json` (Weavon) and `oracle.json` (Pandoc 3.13), and the release results `0.1.0-*.json`. |

The tools use Python 3.11 or later and only the standard library. `make_slow.py`
also needs a C compiler (`cc`).

## Commands

Build the release program one time. A benchmark is the only permitted reason
for a release build.

```sh
cargo build --release -p weavon-cli
```

Measure one program.

```sh
python3 tools/bench/run.py --program target/release/weavon --out "$TMPDIR/bench.json"
```

Compare the program under test with a reference program.

```sh
python3 tools/bench/run.py --program target/release/weavon \
    --compare "$TMPDIR/weavon-main" --filter json --runs 30 --max-runs 480 \
    --out "$TMPDIR/bench.json"
```

| Option | Meaning |
| --- | --- |
| `--program PATH` | The program under test. |
| `--compare PATH` | The reference program. Without it, the tool measures one program. |
| `--filter TEXT` | Run only the benchmarks whose name contains TEXT. The tool also runs the startup benchmark of each selected benchmark. |
| `--runs N` | The number of timed runs of each benchmark for each program. The default is 30. The minimum is 8. |
| `--max-runs M` | With `--compare`, give an inconclusive benchmark more runs, up to M (see "More runs and the error allowance"). The default is N. |
| `--alpha A` | With `--compare`, the error allowance of this invocation. The default is 0.01. |
| `--timeout S` | The time limit of one run in seconds. The default is 60. At the limit, the tool kills the process group of the run and reports an error. |
| `--benchmarks FILE` | Another benchmarks file. The default is `benchmarks/benchmarks.toml`. |
| `--out FILE` | The JSON file for the raw data. |

| Exit code | Meaning |
| --- | --- |
| 0 | Each comparison is `same`, `faster`, `new` or `not-supported`. |
| 1 | A benchmark is `slower`, or it is `lost-support`. Gate 6 fails. |
| 2 | A run failed. The cause is an exit code that is not 0, 21 or 22, or the time limit. |
| 3 | A comparison is `inconclusive`. The data cannot show that the slowdown is 5% or less. Gate 6 is not decided. |

Run the unit tests.

```sh
python3 -m unittest discover -s tools/bench
```

Write the inputs again after a change to the section text in
`make_inputs.py`.

```sh
python3 tools/bench/make_inputs.py --oracle "$WEAVON_ORACLE_PANDOC"
```

## The benchmarks file

A `[[benchmark]]` entry has a name, a command line, and a standard input. A
`[[series]]` entry expands to one benchmark for each scale, with the name
`NAME-xSCALE`, and to one startup benchmark, `NAME-startup`. The startup
benchmark uses the same arguments as the series, with an empty document
(`startup_stdin`) as input, so the startup cost and the conversion use the
same reader and writer. The comments at the top of `benchmarks/benchmarks.toml`
describe each key.

The tool gives each input on the standard input, not as a file argument, so
the command line is the same for each scale.

A program that exits with 21 (unknown input format) or 22 (unknown output
format) does not support the benchmark. The tool reports such a benchmark as
`not-supported` and does not time it. When the tool was written, Weavon
supported only the `json` reader and the `json` writer.

## The method

### What the tool measures

The machine runs many other jobs, so wall time is not stable. The tool therefore
measures the CPU time of the child process, which is the user time plus the
system time from `os.wait4`. It also records the wall time and the peak memory (`ru_maxrss`, in
bytes). For a ratio, a CPU time of 0 counts as 1 microsecond, the
resolution of the CPU time.

For each program and each benchmark, the tool takes two steps.

1. It runs the command one time and keeps the output. This run classifies the
   result (`ok`, `not-supported` or `error`). It records the exit code, the
   standard error, and the size and SHA-256 hash of the output. This run is also
   the warm-up run. Its time is not used.
2. It runs the command N times with the output sent to `/dev/null`.

The timed runs go in rounds. In each round, the tool runs each benchmark one
time for each program. The order of the two programs changes in each round,
so a change of machine load affects the two programs equally. Run i of the
program under test and run i of the reference are a pair.

Each run is in its own process group. At the time limit, the tool kills the
group, so a child process of the program also stops. A run counts as a
time-out only when SIGKILL ended it. A run that exits just before the limit is
a normal run. The standard error that the tool records has the repository root
replaced by `<repo>` and the home folder replaced by `~`.

### Startup and conversion

`startup-version` runs `--version`, and each series has its startup benchmark,
`NAME-startup`. The tool gives two derived values for each program in
`derived`.

- `conversion_cpu_seconds` is the minimum CPU time of a benchmark minus the
  minimum CPU time of its startup benchmark.
- `slope_cpu_seconds_per_section` is the least-squares slope of the minimum
  CPU time over the scales 1, 10, and 100. It is the CPU time for one more copy of
  the section, without the startup cost.

### The comparison rule

The data must prove the result, and a missing proof is not a pass.

1. For each pair, the tool calculates the ratio `program time / reference time`.
2. The quantity that the gate limits is the median of this ratio. The
   estimate is the median of the measured ratios.
3. The tool calculates a lower bound and an upper bound of the median ratio
   with the exact sign test. With the sorted ratios r(1) <= ... <= r(n), the
   lower bound is r(k) and the upper bound is r(n + 1 - k). k is the largest
   number with P(B <= k - 1) <= alpha, for B with a binomial distribution of n
   trials and probability 1/2. Each bound has a one-sided confidence of
   1 - alpha, 99% by default.

The sign test needs independent pairs. It needs no symmetry and no other form
of the distribution. An earlier version used the Wilcoxon signed-rank method.
That method also needs a symmetric distribution of the differences, and a
review showed an asymmetric case where its 99% claim failed. The test
`test_bounds_keep_the_confidence_for_an_asymmetric_distribution` checks that
case with the sign test.

| Verdict | Condition |
| --- | --- |
| `slower` | The lower bound is above 1.05. The data show a slowdown of more than 5%. |
| `same` | The upper bound is 1.05 or less. The data show that a slowdown is 5% or less. |
| `faster` | The upper bound is below 1/1.05. |
| `inconclusive` | Each other case. |
| `lost-support` | The reference runs the benchmark, and the program under test exits with 21 or 22. |
| `new` | The program under test runs the benchmark, and the reference exits with 21 or 22. |
| `not-supported` | Both programs exit with 21 or 22. |
| `error` | A run of one program failed. |

The tool uses pairs because the two runs of a pair are close in time, so a
slow change of the machine load affects both runs. A few very slow runs do not change the median
and the bounds much.

The table also shows the minimum CPU times. They are for information. The
verdict does not use them, because the minimum of 30 runs changed by up to
20% between two runs of the same program on this machine.

### More runs and the error allowance

The error allowance `alpha` (option `--alpha`, default 0.01) is the
probability of a false verdict for one benchmark in one direction. A false
verdict here is either a false `same` when the median ratio is above 1.05, or
a false `slower` when the median ratio is 1.05 or less. It is not a probability for the whole suite.

One invocation of the tool is one measurement plan with one allowance. With
`--max-runs M`, the tool looks at the data after N runs, then after 2N, 4N,
and so on, up to M. After each look, only the `inconclusive` benchmarks get
more runs. Each look uses alpha divided by K, where K is the number of looks,
so the error rate of the whole invocation stays at alpha or below.

A new invocation after an `inconclusive` result gets a new allowance, so
repeated tries raise the probability of a false pass above alpha. The review
gave an example. With log ratios that are symmetric around ln(1.06) and 8
pairs, three tries at 1% each give a false-pass probability of 1.13%. The
gate procedure therefore permits one invocation for each merge (see "How the
maintainers use the tool in the merge gate"). If more invocations are
necessary, declare the split before the first one, for example three
invocations with `--alpha 0.0033` each. The test
`test_declared_split_keeps_the_allowance_over_tries` checks this rule.

### Measured behaviour of the rule

These results are from an Apple M1 (4 performance cores and 4 efficiency
cores) with a load average of 490 to 690.

- Weavon compared with itself gave no `slower` result. This run used the
  sign test, `--filter json-to-json --runs 30 --max-runs 480`, and a load
  average of about 500. `json-to-json-x100` was `same` after 120 pairs,
  `json-to-json-x10` after 240 pairs, and `json-to-json-x1` after 480 pairs.
  `json-to-json-startup` was still `inconclusive` after 480 pairs, with an
  upper bound of 1.060. The exit code was 3, and the comparison took about
  70 seconds.
- The same comparison with the earlier signed-rank method, at a load average
  of about 660, gave 2 benchmarks `same`, 2 `inconclusive`, and no `slower`.
- Weavon compared with a wrapper from `make_slow.py --factor 1.3` gave
  `slower` for each of the 4 benchmarks after 30 pairs. The wrapper was
  calibrated on `json-to-json-x100`, and the run used
  `--runs 30 --max-runs 240` with the earlier signed-rank method. For
  `json-to-json-x100`, the bounds were 1.263 to 1.495, and the exit code
  was 1. A calibration for the factor 1.2 was refused, because the median cost of the
  wrapper alone (4.5 ms) was more than 20% of the program (18.1 ms).
- The table below shows a proportional slowdown, resampled from the 30
  samples of `json-to-json-x100` in `main.json`, with 200 trials for each row
  and the sign test. The samples of the two programs are independent here, so
  the pairs give no advantage.

| Pairs | Factor | `same` | `inconclusive` | `slower` |
| --- | --- | --- | --- | --- |
| 30 | 1.00 | 10% | 90% | 0% |
| 30 | 1.06 | 0.5% | 97% | 2.5% |
| 30 | 1.10 | 0% | 81.5% | 18.5% |
| 30 | 1.20 | 0% | 14% | 86% |
| 120 | 1.00 | 60% | 40% | 0% |
| 120 | 1.06 | 0% | 95.5% | 4.5% |
| 120 | 1.10 | 0% | 46.5% | 53.5% |
| 120 | 1.20 | 0% | 0% | 100% |
| 480 | 1.00 | 100% | 0% | 0% |
| 480 | 1.06 | 0% | 69% | 31% |
| 480 | 1.10 | 0% | 0% | 100% |
| 480 | 1.20 | 0% | 0% | 100% |

A slowdown of 10% or more did not pass in any trial. One trial of 200 at 30
pairs gave `same` for a 6% slowdown, which is within the allowance of 1%. The
sign test needs more pairs than the signed-rank method. At 120 pairs and no
slowdown, the sign test gave `same` in 60% of the trials, against 80.5% for
the signed-rank method. At 480 pairs, the sign test gave `same` in each trial.

## The raw data

The JSON file has the keys in the table below. It contains no local path,
because the programs appear as `PROGRAM` and `REFERENCE` in each `argv`, and
the benchmarks file is relative to the repository root.

| Key | Content |
| --- | --- |
| `schema` | The version of this format. Now 1. |
| `started`, `finished` | UTC time stamps. |
| `settings` | The runs, the maximum runs, the time limit, the filter, the benchmarks file, the threshold, the error allowance (`alpha`) and, with `--compare`, the method and the level of each look (`alpha_per_look`). |
| `environment` | OS, CPU model, core counts (also performance and efficiency cores on macOS), memory, Python version, load average at the start and at the end. |
| `programs` | For `program` and `reference`, the file name, the `--version` lines, the time of the last change of the program file, and the Git state (see below). |
| `benchmarks` | For each benchmark, the name, arguments, standard input (a file or a text), series, scale, startup benchmark. |
| `results` | For each program and benchmark, the status, exit code, standard error, output size and hash, the command (`argv`), each timed run (`cpu`, `user`, `sys`, `wall` in seconds, `maxrss` in bytes) and a summary (minimum and median). |
| `derived` | Conversion times and slopes for each program. |
| `comparison` | With `--compare`, one row for each benchmark with the estimate and the bounds of the ratio, the ratios of the minimums and the medians, the number of runs, the verdict and `same_output`. |

The `--version` lines do not contain a line that starts with
`User data directory:`, and the tool replaces the home folder with `~`.

The Git state is the state of the Git work tree that contains the program at
the time the tool runs. It has the fields `worktree_commit`,
`worktree_commit_time`, and `worktree_dirty`, which is true when
`git status --porcelain` shows a change, including an untracked file. The Git
state does not prove the build commit. A program file that is older
than `worktree_commit_time`, or a work tree with changes, can come from a
different commit.

`same_output` is false when the two programs write different bytes. The table
then shows `(output differs)`. The conformance harness, not this tool, decides
whether an output is correct.

## How the maintainers use the tool in the merge gate

1. Build the release program of `main` one time for each merge round. Copy it
   out of the target folder, for example to `"$TMPDIR/weavon-main"`.
2. Build the release program of the branch.
3. Run the comparison with a filter for the changed paths. Use the format name,
   for example `--filter markdown`. Use no filter when the change is in a
   shared crate.

   ```sh
   python3 tools/bench/run.py --program "$WEAVON_WT/NAME/target/release/weavon" \
       --compare "$TMPDIR/weavon-main" --filter markdown --runs 30 --max-runs 480 \
       --out "$TMPDIR/gate6-NAME.json"
   ```

4. Read the exit code.
   - Exit code 0 means that gate 6 passes.
   - Exit code 1 means that gate 6 fails.
   - Exit code 2 means that a run failed. Find the cause with the conformance
     harness.
   - Exit code 3 means that gate 6 is not decided. Record the result as "not decided". Do not run
     the tool again for this merge, except under a split of the allowance
     that you declared before the first invocation (see "More runs and the
     error allowance"). Gate 6 passes only with exit code 0.
5. One invocation with `--runs` and `--max-runs` is the whole gate measurement
   for one merge. Choose `--max-runs` before you start. Do not run a
   comparison again to remove a `slower` result. Keep each JSON file with the
   merge record.
6. A benchmark with the verdict `new` has no reference. Measure it with one
   program and keep the result as the first baseline of that benchmark.

## Limits

- **Load.** CPU time is more stable than wall time, but it is not constant. On
  a loaded machine, cache sharing and memory bandwidth change the CPU time.
  Under heavy load, a comparison needs hundreds of pairs before it can show
  that a slowdown is 5% or less (see "Measured behaviour of the rule").
- **Independent pairs.** The bounds assume that the pairs are independent and
  have the same distribution. When the load changes faster than one pair, this
  is not fully true, and the bounds can be too narrow.
- **Performance and efficiency cores.** macOS can run a process on an
  efficiency core, where the same work needs more CPU time. The tool cannot
  select the core type. The `taskpolicy -b` command keeps a process on the
  efficiency cores. Under this load, one comparison with it did not finish in
  3 minutes. The same comparison without it takes about 3 seconds. Thus the
  tool does not use it.
- **Short commands.** The startup benchmarks take 2 to 3 ms. The resolution of
  the CPU time is 1 microsecond, but the runs of one command spread over
  more than 1 ms.
- **Live comparison only.** The tool compares two programs in the same run. It
  does not compare a program with a stored JSON file, because the machine load
  is different at a different time. The files in `benchmarks/results/` are a
  record, not a gate input.
- **The slow wrapper.** `make_slow.py` adds a fixed CPU cost, not a cost in
  proportion to the work. The calibration uses medians of interleaved runs and
  refuses a calibration with a cost that is not positive. The real factor of a
  wrapper changes with the load. Use the wrapper to check the tool end to end.
  The unit tests check the detection of a proportional slowdown with resampled
  data from `main.json`.
- **Inputs.** The inputs are one generated document. They do not cover each
  reader and writer path. Add a series to `benchmarks.toml` when a new format
  needs a benchmark. Keep at most 6 files in `benchmarks/inputs/`.
- **Small differences.** The conversion time is a difference of two minimums.
  When the conversion is small, the noise can be larger than the conversion,
  and the value can be negative. Use the slope for small inputs.
- **Peak memory.** `ru_maxrss` is the peak resident memory. On macOS it
  includes shared libraries. The tool records it but does not compare it.

## Result file format

`tools/bench/suite.py` writes one JSON file per platform under
`benchmarks/results/<short-commit>-<platform>.json` (for example
`4aad83e-macos-arm64.json`, `4aad83e-linux-x86_64.json`, and
`4aad83e-windows-x86_64.json`). A committed result file must come from a
Benchmarks run on `main` or on a release tag. The GitHub Actions
workflow `.github/workflows/benchmarks.yml` runs the same command on macOS ARM64,
Linux x86_64, and Windows x86_64 on demand and for each release tag, verifying
every downloaded tool archive with a pinned SHA-256. Because pull requests merge
into `main` with a squash, recorded results for `main` follow a two-step flow:
after merging a change to `main` (or tagging a release), run the Benchmarks
workflow on `main`, then open a small follow-up pull request that adds the new
`main`-commit result files and removes any superseded branch-commit files.
`tools/bench/verify_results.py` enforces `git merge-base --is-ancestor <commit> HEAD`
so every committed result file traces to a reachable commit in history.

```sh
python3 tools/bench/suite.py --out benchmarks/results/<commit>-<platform>.json
python3 tools/bench/verify_results.py
```

Each result file uses `schema_version: 2` and `kind: "weavon-benchmark-result"`,
with these top-level keys:

| Key | Content |
| --- | --- |
| `schema_version`, `kind`, `measured_utc`, `platform_id` | Format version (`2`), file kind, UTC timestamp, and platform slug (`macos-arm64`, `linux-x86_64`). |
| `weavon` | `version`, 40-char Git `commit`, `short_commit`, `dirty`, build `profile`, `binary_bytes`, `binary_sha256`, and `shared_libs`. |
| `machine` | `os`, `os_family`, `arch`, `platform`, `cpu_model`, `core_count`, `memory_bytes`, `python`, `load_avg_start`, and `load_avg_end`. |
| `tools` | Exact `version`, `binary_bytes`, `sha256`, and `shared_libs` for each benchmarked binary (`weavon`, `pandoc`, `typst`, `tectonic`, `node`). |
| `settings` | Selected `suites`, run and warm-up counts, `interleaved: true`, `timeout_seconds`, and invoking `command`. |
| `workloads` | Ordered list covering `cold-start`, the 11 conversion workloads (`cm-json` through `docx-json`), the 3 five-engine PDF workloads (`pdf-cold-start`, `pdf-short-note`, `pdf-tech-report`), and the 3 WASM speed workloads (`wasm-instantiate`, `wasm-md-html`, `wasm-cm-html`). |
| `release_assets` | Release `tag`, `checksums_sha256`, and all 7 release targets with `archive_bytes`, `archive_sha256`, `binary_bytes`, and `binary_sha256`. |
| `wasm_bundles` | Raw bytes, `gzip -9` bytes, and `sha256` for `core-dist`, `pdf-dist-wasm`, and `core-dist-wasm`. |

Each `workloads[]` entry carries `id`, `suite`, `label`, `interleaved`, primary
`input` (`path`, `bytes`, `sha256`, or `null` for `--version` / instantiate), a
`tools` map, and `comparison` (`speedup_median`, `ratio_median`,
`paired_ratio_median`, `paired_ratio_spread`, `rss_ratio`, and `output_equal`).
Each `tools.<name>` entry records `tool`, exact `version`, repo-relative
`command`, `input`, `runs`, `warmup`, `samples_ms`, `median_ms`, `spread_ms`
(`min`, `p25`, `p75`, `p95`, `max`, `iqr`), `cpu_samples_ms` / `cpu_median_ms`
for CLI and PDF runs, `peak_memory_bytes`, `peak_memory_mib`,
`peak_memory_samples_bytes`, `peak_memory_method` (`wait4` on macOS, `gnu-time`
on Linux, `node-rss` for Node.js WASM), and `output_bytes` / `output_sha256`.
All summary values derive directly from their stored sample arrays, and
`tools/bench/verify_results.py` checks every field, median, spread, and input
SHA-256 against the repository.

### Suite inputs

The 1 MB and 106 KB suite conversion inputs (`benchmarks/inputs/suite-1m.*` and
`benchmarks/inputs/suite-106k.docx`) are one synthetic document with repeated
parts (`Part 1: the pump station` through `Part N`), not a mixed real-world
corpus. They are deterministic with no random seed and are regenerated by
running:

```sh
python3 tools/bench/make_inputs.py --suite --oracle "$WEAVON_ORACLE_PANDOC" --weavon target/dist/weavon
```

The generator uses fixed repeat counts (`md=830`, `html=340`, `json=125`,
`tex=530`, `docx=330`) from `make_inputs.SECTION` and writes the six PDF engine
fixtures under `benchmarks/inputs/pdf/` from `tools/bench/pdf_engines.py`.
`tools/bench/test_suite.py` regenerates the inputs and compares their SHA-256
digests so silent edits fail CI.
