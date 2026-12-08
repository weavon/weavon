"""The measured facts of the Weavon website.

Each number here comes from a receipt in the repository:

- `spec/capabilities.json`, `spec/corpus.json` and `spec/pandoc-testsuite.json`
  (read at build time by `build_site.py`),
- `docs/SERVER.md` and `docs/ISSUES.md` (server matrix),
- `crates/weavon-lua/MODULES.md` (Lua API names) and
  `spec/inventory/highlight-languages.json` (highlighting), which
  `build_site.py` checks against `LUA` and `HIGHLIGHT_LANGUAGES`,
- `docs/BENCHMARKS.md` (all benchmark tables and raw release JSON),
- `README.md` (install, features, differences from Pandoc),
- the quiet Apple M1 run for v0.3.0 on 2026-12-07 (`WALL_ROWS`, `COLD_START`,
  `BINARY_SIZES`, `WASM_BUNDLES`, `PDF_ENGINES_*`), which ran the stripped
  `dist` Weavon v0.3.0 binary against Pandoc 3.14,
- the quiet Apple Silicon run for v0.2.0 on 2026-12-04 (`COMPETITOR_*`,
  `V010_WALL_BY_SLUG`), which ran Weavon v0.2.0 alongside Weavon v0.1.0,
  Carta 0.0.16, ferrodoc 1.0.1, and Pandoc 3.13. Weavon v0.3.0 was not part
  of that run, so its rows keep their own version labels.

`tools/measure/test_site_seo.py` checks the release rows against the raw
data in `benchmarks/results/0.1.0-macos-arm64.json` and verifies every site
table and claim against this module.
"""

from __future__ import annotations

SITE_URL = "https://weavon.org"
ORIGIN = f"{SITE_URL}/"
REPO_URL = "https://github.com/weavon/weavon"
IDEAS_URL = f"{REPO_URL}/discussions/new?category=ideas"
ISSUES_URL = f"{REPO_URL}/issues"

# Deterministic pinned commit recorded in generated JSON so `build_site.py --check`
# stays reproducible across commits and CI runners. It names the site source,
# not the build that the benchmarks measured.
SITE_COMMIT = "97ca2ee"
SITE_DATE = "2026-12-07"
WEAVON_VERSION = "0.3.0"
RELEASE_DATE = "2026-12-07"
PANDOC_VERSION = "3.14"

# The release and the date of the conformance measurement.
MEASURED_RELEASE = f"v{WEAVON_VERSION}"
MEASURED_DATE = "2026-12-07"

CONFORMANCE = {
    "passing": 66073,
    "total": 66119,
    "byteIdentical": 65958,
    "skipped": 420,
    "deliberate": 46,
    "regressions": 0,
    "note": "Each of the 46 deliberate units has a GPL data part or an oracle crash.",
}

# Recorded for v0.2.0 against Pandoc 3.13 (`docs/SERVER.md`; the 50 checks and
# the deliberate groups are rows I-SERVER-02, I-JSON-01, I-SERVER-04 and
# I-CLI-09 of `docs/ISSUES.md`).
SERVER = {
    "recordedFor": "v0.2.0",
    "oracle": "Pandoc 3.13",
    "parityGroups": 25,
    "parityGroupsEqual": 25,
    "checks": 50,
    "checksEqual": 50,
    "contractCases": 120,
    "contractCasesEqual": 120,
    "matrixEqual": 67813,
    "matrixTotal": 67828,
    "deliberate": 15,
    "deliberateGroups": [
        {"id": "I-JSON-01", "units": 6, "reason": "The oracle crashes in the Haskell library scientific on extreme JSON integer exponents."},
        {"id": "I-SERVER-04", "units": 8, "reason": "The server nesting limit of Weavon stops input that Pandoc reads without a limit."},
        {"id": "I-CLI-09", "units": 1, "reason": "The version text names Weavon."},
    ],
}

# The upstream Pandoc 3.13 test suite run, recorded for v0.2.0 (`spec/pandoc-testsuite.json`).
TESTSUITE_LABEL = "Pandoc 3.13 test suite, recorded for v0.2.0"

LUA = {"equal": 468, "total": 468}
HIGHLIGHT_LANGUAGES = 194
CRATES = 61
CRATES_PUBLISHED = 60  # every workspace crate except the unpublished `weavon-harness`
CRATES_FORBID_UNSAFE = 58
CRATES_UNSAFE_BOUNDARY = ("weavon-c", "weavon-lua", "weavon-wasm")
DYNAMIC_LIBS_MACOS = ("/usr/lib/libSystem.B.dylib",)

# Cold start (`--version`) in the v0.3.0 run on 2026-12-07 (21 runs each).
COLD_START = {
    "date": "2026-12-07",
    "weavonVersion": "0.3.0",
    "pandocVersion": "3.14",
    "weavonMs": 5.04,
    "weavonRssMiB": 2.8,
    "pandocMs": 34.28,
    "pandocRssMiB": 36.8,
}

# The differences that a user can see (README "Differences from Pandoc").
DIFFERENCES = [
    ("Default citation style", "The built-in style and locales are Weavon's own work. Some citations can differ from Pandoc's default.csl.", "Use `--csl` with the style that you need."),
    ("DOCX, ODT, FODT, and PPTX styles", "Weavon writes its own default styles, because the reference documents of Pandoc are GPL. The output bytes differ.", "Use `--reference-doc` with your reference document."),
    ("EPUB stylesheet", "Weavon uses its own default stylesheet.", "Use `--css`."),
    ("Translated labels", "Weavon has its own labels (for example Abstract) for 107 language tags. Some labels differ from Pandoc.", "Put translation files in `DATADIR/translations/`."),
    ("Syntax highlighting", "Weavon uses 62 KDE language definitions (plus the shared Alerts helper) and 132 Rust definitions written for Weavon.", "Use `--syntax-definition FILE.xml` to add custom languages."),
    ("`--print-default-data-file`", "Templates and some built-in data are available. Pandoc translation files are not.", "Get other files from the Pandoc distribution."),
    ("Shell completion", "Weavon makes its own completion scripts.", "None."),
    ("Limits", "Weavon stops with an error at limits for nesting depth, input size, table size, and archive size. Pandoc can use all memory or run without end on such input.", "None for normal documents."),
    ("Error messages", "Weavon does not print the Haskell call stack lines of Pandoc. Some JSON and YAML error texts differ.", "None."),
    ("Native Office round trips", "Same-format conversion can preserve unchanged package parts. Edited content can require regeneration. Cross-format conversion can lose Office-specific features.", "Check the output after a conversion that changes the document."),
    ("Embedded PDF and PDF input", "The embedded engine supports a subset of LaTeX. The PDF reader needs an external OCR (optical character recognition) command for scanned pages.", "Use `lualatex` for unsupported LaTeX or `weavon extract --ocr CMD` for scans."),
]

# Quiet Apple M1 medians for v0.3.0 against Pandoc 3.14 (1 MB inputs, 106 KB DOCX).
WALL_METHOD = {
    "date": "2026-12-07",
    "machine": "Apple M1 (Darwin 27.0.0, arm64), with a 1-minute load average of 5.12 at the start and 4.09 at the end",
    "os": "macOS (arm64)",
    "weavonBuild": "Weavon v0.3.0 stripped dist profile (8,995,752 bytes, 9.00 MB, 8.58 MiB, 261,032 bytes or 2.8% smaller than v0.2.0, linking only `/usr/lib/libSystem.B.dylib`) with opt-level z by default, fat LTO, one codegen unit, and panic abort (exit code 62 on internal error). The dist-lib profile keeps panic unwind for the C ABI, Python bindings, and source-built containers.",
    "pandoc": "pandoc 3.14, the official arm64 macOS release binary (196,964,448 bytes), run without GHCRTS",
    "runs": "Each of the 11 workloads has 21 timed Weavon runs and 7 interleaved Pandoc 3.14 runs after 2 warm-up runs. Peak RSS is the median of 3 `/usr/bin/time -l` runs.",
    "recheck": "All 11 workloads ran sequentially in one quiet session with 11 of 11 outputs verified byte-identical to Pandoc 3.14.",
    "binaryLocation": "Each stripped binary ran locally with identical staged inputs.",
    "output": "The `--compat=pandoc-3.14` output is byte-equal to Pandoc 3.14 in all 11 conversion cases.",
}

# Verified v0.3.0 quiet 11-workload medians: (name, weavon_ms, pandoc_ms, weavon_rss_mib, pandoc_rss_mib).
WALL_ROWS = [
    ("CommonMark to JSON", 16.25, 1005.89, 23.6, 238.0),
    ("HTML to JSON", 10.81, 741.71, 19.7, 351.1),
    ("JSON to JSON", 4.98, 119.32, 5.1, 138.2),
    ("JSON to HTML", 8.39, 242.75, 9.4, 141.8),
    ("JSON to HTML, no highlighting", 6.21, 192.17, 8.7, 144.2),
    ("JSON to LaTeX", 8.53, 207.33, 9.0, 141.4),
    ("JSON to LaTeX, no highlighting", 6.77, 181.72, 8.3, 144.7),
    ("Markdown to HTML", 23.07, 2643.17, 32.3, 291.1),
    ("Markdown to HTML, no highlighting", 20.37, 2423.74, 31.3, 259.4),
    ("LaTeX to JSON", 23.59, 823.11, 19.7, 180.4),
    ("DOCX (106 KB) to JSON", 22.19, 1336.57, 15.2, 360.3),
]
# The workload key of each `WALL_ROWS` entry, in the same order.
WALL_SLUGS = ["cm-json", "html-json", "json-json", "json-html", "json-html-plain", "json-latex", "json-latex-plain", "md-html", "md-html-plain", "latex-json", "docx-json"]

# Paired v0.2.0 medians from the 2026-12-04 quiet Apple Silicon run (ms, peak RSS MiB).
# Paired with WALL_ROWS (v0.3.0) so post-dist updates only touch WALL_ROWS and BINARY_SIZES.
V020_WALL_BY_SLUG = {
    "cm-json": (28.51, 27.1),
    "html-json": (19.53, 20.0),
    "json-json": (7.87, 9.3),
    "json-html": (13.95, 11.1),
    "json-html-plain": (9.52, 10.2),
    "json-latex": (14.41, 10.7),
    "json-latex-plain": (9.89, 9.9),
    "md-html": (62.61, 29.3),
    "md-html-plain": (44.82, 28.2),
    "latex-json": (26.06, 27.3),
    "docx-json": (54.65, 35.9),
}

# Paired v0.1.0 medians in the 2026-12-04 v0.2.0 run (ms, peak RSS MiB).
V010_WALL_BY_SLUG = {
    "cm-json": (49.37, 36.9),
    "html-json": (20.17, 21.4),
    "json-json": (7.49, 10.1),
    "json-html": (11.55, 10.8),
    "json-html-plain": (9.21, 10.0),
    "json-latex": (13.96, 10.7),
    "json-latex-plain": (11.78, 10.1),
    "md-html": (55.75, 29.1),
    "md-html-plain": (47.09, 28.2),
    "latex-json": (24.47, 36.5),
    "docx-json": (53.83, 32.8),
}

# Release comparison between v0.2.0 and v0.3.0 in plain language.
# Lead with substantial improvements, additions, and fixes; place speed and size at the end.
# Tuple: (area, v0.2.0, v0.3.0).
V02_VS_V03_ROWS = [
    ("Pandoc target", "Pandoc 3.13 (65,891 of 65,937 units, 99.93%)", "Pandoc 3.14 (66,073 of 66,119 units, 99.93%, 0 regressions) with `--compat=pandoc-3.13` kept as an alias"),
    ("Embedded PDF engine", "Croscore fonts, presets, SVG vectors, basic layout", "CSS Paged Media, Knuth-Plass line breaking, hyphenation, microtypography, colored code highlighting, SVG `<text>` and `<tspan>` hardening, `.ttc` font collections, CID CFF CJK fonts, prepend and append, watermarks, Bates numbers, and built-in PDF/A-2u and PDF/UA-1 checks"),
    ("PDF reading and redaction", "Tagged PDF and basic tables, basic redaction", "Layout-aware academic multi-column PDF reader with PDF/UA `/WritingMode` RTL and LTR fidelity and `weavon redact --verify`"),
    ("Document workflows", "Batch build, watch, diff, chunk, MCP, LSP, HTML books", "Persistent `.weavon-cache`, `weavon merge` mail merge, live Word citation fields, CriticMarkup round-trips, Notion, Confluence, and Google Docs HTML import, `x_charts`, expanded Mermaid diagrams, `weavon audit` loss reports, book `syntax-definitions` and `.columns` CSS, cross-chapter `weavon lint`, grid-table code formatting in `weavon fmt`, and bidirectional preview scroll sync"),
    ("Filters and source spans", "Lua 5.4, JSON 1.23, sandboxed WebAssembly filters", "Bidirectional 1.22 JSON filter support (`--filter-api=1.22`) and exact source spans for lint and LSP"),
    ("CLI, multilingual, and fixes", "Flat help output, baseline script handling", "Grouped `weavon --help` with typo hints, `weavon build` `dist/` defaults, proxy and `--from DIR` font setup, CJK, RTL, Thai, Devanagari, and emoji ZWJ hardening, `\\tag*` math, 41-language LaTeX `babel`, chained abbreviations, stricter `--sandbox` for Typst and Org includes, LSP, MCP, and RST crash fixes, lossless WebP, PPTX SVG cache, PDF gradient fixes, and macOS APFS `ENOATTR` resilience"),
    ("Bindings, releases, and Rust", "5 release targets, Rust 1.99, Python ctypes, Node.js WASM", "7 release targets with static Linux musl, Rust 1.88 MSRV, crates.io publishing, `manylinux_2_28` and `sdist` PyPI packages, C ABI cancel and timeouts, WASM `convertWithLog` and Pandoc options, Python and Node.js timeouts, and `weavon/ast`"),
    ("Speed vs Pandoc", "15.3x to 49.7x faster across 11 workloads", "24.0x to 119.0x faster across 11 workloads, and up to 2.71x faster than v0.2.0"),
    ("Stripped ARM64 binary", "9.26 MB (9,256,784 B)", "9.00 MB (8,995,752 B), 2.8% smaller with 10 hot and cold split crates"),
]

# Short feature highlights for v0.3.0 cards on the homepage and release summaries.
# Lead with substantial improvements, additions, and bug fixes; finish with speed and binary size.
# Tuple: (icon, title, summary).
V03_HIGHLIGHTS = [
    ("equal-ok", "Pandoc 3.14 parity at 99.93%", "Matches 66,073 of 66,119 test units with 0 regressions. Every remaining difference is an intentional GPL exclusion or an upstream Haskell crash."),
    ("pdf", "Print-grade embedded PDF and reading", "Adds CSS Paged Media, Knuth-Plass line breaking, colored code highlighting, SVG `<text>` hardening, `.ttc` font collections, CJK and RTL fixes, PDF merge, watermarks, Bates numbers, PDF/A and PDF/UA checks, and academic multi-column PDF reading."),
    ("layers", "Books, mail merge, charts, and audits", "Adds persistent incremental builds, book `syntax-definitions` and flexbox columns, cross-chapter `weavon lint`, `weavon fmt` grid-table code blocks, `weavon merge`, live Word citation fields, CriticMarkup, Notion, Confluence, and Google Docs import, `x_charts`, expanded Mermaid diagrams, `weavon audit`, and verified PDF redaction."),
    ("filter", "Legacy 1.22 filters, WASM logs, and Rust 1.88", "Adds bidirectional 1.22 JSON filters, WASM `convertWithLog` and Pandoc options, exact LSP and lint spans, `manylinux_2_28` PyPI wheels, Rust 1.88 support, crates.io installs, C, Python, and Node.js timeouts, and static musl binaries."),
    ("check", "CLI ergonomics, multilingual, and fixes", "Adds grouped `weavon --help` with typo suggestions, `weavon build` `dist/` defaults, proxy and offline `--from DIR` font setup, CJK, Korean, Arabic, Hebrew, Thai, Devanagari, and emoji ZWJ hardening, stricter `--sandbox` include checks, and community fixes for WebP, PPTX, SVG gradients, Excel, LSP, MCP, RST, and APFS."),
    ("gauge", "Up to 2.71x faster than v0.2", "Markdown to HTML drops from 62.61 ms to 23.07 ms, and DOCX to JSON drops from 54.65 ms to 22.19 ms, reaching 24.0x to 119.0x faster than Pandoc 3.14."),
    ("size", "Smaller 9.00 MB single binary", "Hot and cold crate splitting and compact tables shrink the stripped macOS ARM64 program by 261 KB from 9.26 MB while keeping all formats, syntax highlighting, and PDF engines built in."),
]

# Tuple: (key, name, bytes). The first row is the current release.
BINARY_SIZES = [
    ("weavon", "Weavon v0.3.0 (dist, stripped ARM64)", 8995752),
    ("weavon-0.2.0", "Weavon v0.2.0 (dist, stripped ARM64)", 9256784),
    ("weavon-0.1.0", "Weavon v0.1.0 (dist, stripped ARM64)", 9377520),
    ("carta", "Carta 0.0.16 (binary only)", 11523152),
    ("carta-full", "Carta 0.0.16 (binary plus syntax directory)", 16372808),
    ("ferrodoc", "ferrodoc 1.0.1 (narrower scope)", 4915952),
    ("pandoc", "Pandoc 3.14 release binary", 196964448),
    ("pandoc-3.13", "Pandoc 3.13 release binary", 195352064),
]
BINARY_BYTES = {key: size for key, _, size in BINARY_SIZES}

# The v0.3.0 GitHub Release binaries (measured directly from the published v0.3.0 release archives).
# Tuple: (platform, target, binary_name, binary_bytes, archive_ext, archive_bytes).
RELEASE_BINARY_VERSION = "0.3.0"
RELEASE_BINARY_SIZES = [
    ("macOS ARM64", "aarch64-apple-darwin", "weavon", 8979200, ".tar.gz", 6019291),
    ("macOS x86_64", "x86_64-apple-darwin", "weavon", 11821952, ".tar.gz", 6622458),
    ("Linux ARM64 (glibc)", "aarch64-unknown-linux-gnu", "weavon", 9195640, ".tar.gz", 6088961),
    ("Linux ARM64 (static musl)", "aarch64-unknown-linux-musl", "weavon", 9076176, ".tar.gz", 6159088),
    ("Linux x86_64 (glibc)", "x86_64-unknown-linux-gnu", "weavon", 11938760, ".tar.gz", 6517499),
    ("Linux x86_64 (static musl)", "x86_64-unknown-linux-musl", "weavon", 11821032, ".tar.gz", 6586763),
    ("Windows x86_64", "x86_64-pc-windows-msvc", "weavon.exe", 12153856, ".zip", 6715637),
]

# The v0.3.0 PDF engine run (`tools/bench/pdf_engines.py --runs 11 --warmup 2`).
# Typst was not installed on this host, so the Typst rows come from the earlier
# five-engine run in `PDF_ENGINES_EARLIER`.
PDF_ENGINES_METHOD = {
    "date": "2026-12-07",
    "machine": "Apple M1, Darwin 27.0.0, arm64, 1-minute load average 4.34 to 3.83",
    "runs": "2 warm-up runs followed by 11 interleaved timed rounds per workload. Max single-process RSS is the median of 3 `/usr/bin/time -l` runs (largest individual process peak, not simultaneous parent plus child memory).",
    "inputs": "Short note (934 B Markdown, 1,216 B LaTeX) and 8-section technical report (13,043 B Markdown, 14,221 B LaTeX) with tables, syntax-highlighted code blocks, footnotes, and display math.",
    "note": "Direct Tectonic runs compile native LaTeX source files while Weavon and Pandoc convert Markdown end to end. The stripped Weavon v0.3.0 `dist` binary (8,995,752 B) was measured alongside Homebrew Tectonic 0.17.0 with a warm TeX bundle cache and Pandoc 3.14. Typst was not installed on this host.",
    "command": "python3 tools/bench/pdf_engines.py --runs 11 --warmup 2",
}

# Tuple: (key, label, version, input_kind, binary_bytes, external_note).
PDF_ENGINES_FOOTPRINT = [
    ("weavon-embedded", "Weavon embedded PDF", "weavon 0.3.0", "markdown", 8995752, "0 external engines, 1 shared lib"),
    ("tectonic", "Tectonic native", "Tectonic 0.17.0", "latex", 19792672, "TeX bundle cache, 17 shared libs"),
    ("pandoc-tectonic", "Pandoc with Tectonic", "pandoc 3.14 + Tectonic 0.17.0", "markdown", 216757120, "1 external engine (tectonic) and TeX bundle, 19 shared libs"),
]

# Tuple: (workload_key, workload_label, engine_key, engine_label, median_ms, p95_ms, rss_mib, output_text).
PDF_ENGINES_ROWS = [
    ("cold-start", "Cold start (--version)", "weavon-embedded", "Weavon embedded PDF", 9.78, 20.91, 2.8, "weavon --version"),
    ("cold-start", "Cold start (--version)", "tectonic", "Tectonic native", 20.25, 32.42, 8.5, "tectonic --version"),
    ("cold-start", "Cold start (--version)", "pandoc-tectonic", "Pandoc with Tectonic", 57.82, 130.99, 36.7, "pandoc --version"),
    ("short-note", "Short note (1 page)", "weavon-embedded", "Weavon embedded PDF", 37.07, 55.72, 12.7, "31,144 B, 1p"),
    ("short-note", "Short note (1 page)", "tectonic", "Tectonic native", 257.45, 788.37, 228.1, "27,164 B, 1p"),
    ("short-note", "Short note (1 page)", "pandoc-tectonic", "Pandoc with Tectonic", 1387.37, 1769.76, 252.5, "28,301 B, 1p"),
    ("tech-report", "Technical report (8 sections)", "weavon-embedded", "Weavon embedded PDF", 54.83, 56.83, 14.4, "134,560 B, 10p"),
    ("tech-report", "Technical report (8 sections)", "tectonic", "Tectonic native", 288.30, 322.64, 229.4, "64,485 B, 9p"),
    ("tech-report", "Technical report (8 sections)", "pandoc-tectonic", "Pandoc with Tectonic", 1485.97, 1597.41, 252.7, "71,407 B, 10p"),
]

# The earlier five-engine PDF run with Typst, measured on 2026-12-05 with the
# pre-v0.3.0 build `target/dist/weavon` (9,437,664 B) and Pandoc 3.13.
PDF_ENGINES_EARLIER = {
    "method": {
        "date": "2026-12-05",
        "machine": "Apple M1, Darwin 27.0.0, arm64, 1-minute load average 2.77 to 2.77",
        "note": "A pre-v0.3.0 Weavon build (9,437,664 B) was measured alongside official Typst 0.15.1, Homebrew Tectonic 0.17.0 with a warm TeX bundle cache, and Pandoc 3.13. Direct Typst and Tectonic runs compile native source files.",
    },
    # Tuple: same shape as `PDF_ENGINES_ROWS`.
    "rows": [
        ("cold-start", "Cold start (--version)", "weavon-embedded", "Weavon embedded PDF", 4.80, 4.98, 2.7, "weavon --version"),
        ("cold-start", "Cold start (--version)", "typst", "Typst native", 6.85, 7.38, 8.6, "typst --version"),
        ("cold-start", "Cold start (--version)", "tectonic", "Tectonic native", 10.80, 11.08, 8.5, "tectonic --version"),
        ("cold-start", "Cold start (--version)", "pandoc-typst", "Pandoc with Typst", 35.71, 36.27, 36.5, "pandoc --version"),
        ("cold-start", "Cold start (--version)", "pandoc-tectonic", "Pandoc with Tectonic", 34.73, 37.13, 36.5, "pandoc --version"),
        ("short-note", "Short note (1 page)", "weavon-embedded", "Weavon embedded PDF", 23.84, 24.60, 8.9, "29,782 B, 1p"),
        ("short-note", "Short note (1 page)", "typst", "Typst native", 102.30, 138.23, 44.4, "40,645 B, 1p"),
        ("short-note", "Short note (1 page)", "tectonic", "Tectonic native", 233.88, 330.61, 228.2, "27,164 B, 1p"),
        ("short-note", "Short note (1 page)", "pandoc-typst", "Pandoc with Typst", 198.17, 207.94, 110.6, "40,616 B, 1p"),
        ("short-note", "Short note (1 page)", "pandoc-tectonic", "Pandoc with Tectonic", 1300.97, 2687.02, 251.7, "28,307 B, 1p"),
        ("tech-report", "Technical report (8 sections)", "weavon-embedded", "Weavon embedded PDF", 32.59, 34.23, 10.1, "127,001 B, 10p"),
        ("tech-report", "Technical report (8 sections)", "typst", "Typst native", 132.93, 135.47, 57.0, "170,778 B, 7p"),
        ("tech-report", "Technical report (8 sections)", "tectonic", "Tectonic native", 283.04, 284.92, 229.5, "64,484 B, 9p"),
        ("tech-report", "Technical report (8 sections)", "pandoc-typst", "Pandoc with Typst", 261.98, 296.84, 113.0, "177,571 B, 9p"),
        ("tech-report", "Technical report (8 sections)", "pandoc-tectonic", "Pandoc with Tectonic", 1474.02, 1578.70, 252.8, "71,409 B, 10p"),
    ],
}

# Paired 2026-12-01 in-process vs CLI comparison (pre-optimization release build),
# showing the process-start and file-read overhead avoided by library calls.
IN_PROCESS_ROWS = [
    ("CommonMark to JSON", 26.1, 36.4),
    ("HTML to JSON", 23.4, 32.3),
    ("JSON to HTML", 13.2, 22.2),
    ("JSON to LaTeX", 11.7, 20.6),
]

# Weavon v0.3.0 WebAssembly builds (wasm32-unknown-unknown), measured on 2026-12-07.
WASM_BUNDLES = [
    ("Core (Markdown and HTML, dist)", 4740697, 1936395),
    ("Core plus PDF (dist-wasm, --features pdf)", 5974369, 2583284),
    ("Core (Markdown and HTML, dist-wasm)", 4463336, 1843856),
]

# Node.js conversion speed of the shipped v0.3.0 npm WebAssembly package.
WASM_SPEED = {
    "release": "v0.3.0",
    "markdownToHtmlMinMs": 9.91,
    "markdownToHtmlMedianMs": 10.29,
    "commonmarkToHtmlMinMs": 5.06,
    "commonmarkToHtmlMedianMs": 5.16,
    "instantiateMs": 18.8,
    "inputKb": 100,
    "runtime": "Node.js v22.23.2",
}

# docs/BENCHMARKS.md, "Release 0.1.0". CPU time (user plus system time).
RELEASE_METHOD = {
    "date": "2026-11-30",
    "machine": "MacBookPro17,1, Apple M1 (4 performance cores and 4 efficiency cores), 16 GiB memory, mains power",
    "os": "macOS 27.0.1 (arm64)",
    "weavonBuild": "weavon 0.1.0 release candidate, dist profile (fat LTO, codegen-units 1, stripped), before the size work",
    "pandoc": "pandoc 3.13, the official arm64 macOS release binary, GHCRTS not set",
    "load": "Other programs ran during the measurement. The load average was 3.5 to 9.5 on 8 cores.",
    "metric": "CPU time of the child process (user plus system time), not wall time.",
    "raw": ["benchmarks/results/0.1.0-macos-arm64.json", "benchmarks/results/0.1.0-corpus-macos-arm64.json"],
}

RELEASE_SUMMARY = [
    ("Startup, --version, median CPU", "2.73 ms", "18.36 ms", "0.149"),
    ("Startup, empty Markdown to HTML, median CPU", "3.33 ms", "19.19 ms", "0.173"),
    ("Markdown to HTML, 1.29 MB input, median CPU", "556.6 ms", "3,103.1 ms", "0.179"),
    ("JSON to HTML, 8.19 MB input, median CPU", "245.9 ms", "1,686.7 ms", "0.143"),
    ("Corpus, 690 conversions in sequence, CPU", "5.82 s", "73.73 s", "0.079"),
    ("Corpus, median peak memory of one conversion", "7.2 MiB", "109.3 MiB", "0.065"),
]

# name, input bytes, Weavon median CPU ms, Pandoc median CPU ms, ratio text,
# Weavon peak MiB (median / max), Pandoc peak MiB (median / max), equal output.
RELEASE_ROWS = [
    ("startup-version", 0, 2.73, 18.36, "n/a", "2.9 / 2.9", "36.6 / 36.7", False),
    ("startup-empty-html", 0, 3.33, 19.19, "0.173 (0.166 to 0.178)", "4.5 / 4.6", "40.0 / 40.0", True),
    ("md-to-html-startup", 0, 3.36, 19.27, "0.174 (0.171 to 0.176)", "4.5 / 4.6", "40.0 / 40.0", True),
    ("md-to-html-x10", 12681, 9.62, 69.49, "0.138 (0.136 to 0.140)", "10.5 / 10.7", "115.1 / 115.2", True),
    ("md-to-html-x100", 127712, 57.97, 347.64, "0.166 (0.161 to 0.169)", "34.4 / 34.6", "136.2 / 136.2", True),
    ("md-to-html-x1000", 1287823, 556.58, 3103.08, "0.179 (0.174 to 0.180)", "252.0 / 254.3", "320.2 / 320.2", True),
    ("md-to-html-standalone-startup", 0, 7.20, 35.21, "0.203 (0.199 to 0.208)", "6.0 / 6.0", "108.3 / 108.3", True),
    ("md-to-html-standalone-x10", 12681, 13.95, 72.44, "0.190 (0.186 to 0.193)", "11.9 / 12.0", "116.6 / 116.6", True),
    ("md-to-html-standalone-x100", 127712, 66.87, 361.62, "0.184 (0.182 to 0.187)", "40.5 / 40.6", "136.6 / 136.7", True),
    ("md-to-html-standalone-x1000", 1287823, 623.61, 3238.52, "0.192 (0.182 to 0.194)", "305.5 / 306.3", "354.7 / 354.7", True),
    ("md-to-latex-startup", 0, 3.33, 18.84, "0.175 (0.169 to 0.183)", "4.6 / 4.6", "38.9 / 38.9", True),
    ("md-to-latex-x10", 12681, 9.28, 66.20, "0.138 (0.135 to 0.141)", "10.3 / 10.4", "114.8 / 114.8", True),
    ("md-to-latex-x100", 127712, 53.98, 325.03, "0.166 (0.160 to 0.167)", "33.4 / 33.6", "130.8 / 130.8", True),
    ("md-to-latex-x1000", 1287823, 507.06, 2857.84, "0.178 (0.175 to 0.180)", "240.9 / 241.3", "297.8 / 297.9", True),
    ("md-to-docx-startup", 0, 4.74, 32.47, "n/a", "6.9 / 7.0", "64.6 / 64.6", False),
    ("md-to-docx-x10", 12681, 10.48, 85.96, "n/a", "11.1 / 11.2", "119.3 / 119.3", False),
    ("md-to-docx-x100", 127712, 55.45, 383.96, "n/a", "28.6 / 28.7", "143.3 / 143.3", False),
    ("md-to-docx-x1000", 1287823, 521.20, 3345.42, "n/a", "197.0 / 197.1", "453.3 / 453.4", False),
    ("md-to-json-startup", 0, 3.30, 18.76, "0.172 (0.169 to 0.181)", "4.5 / 4.5", "38.5 / 38.5", True),
    ("md-to-json-x10", 12681, 7.41, 50.00, "0.146 (0.143 to 0.150)", "8.3 / 8.5", "109.6 / 109.6", True),
    ("md-to-json-x100", 127712, 39.24, 240.00, "0.163 (0.161 to 0.165)", "24.2 / 24.4", "117.6 / 117.7", True),
    ("md-to-json-x1000", 1287823, 371.83, 1996.43, "0.186 (0.184 to 0.189)", "169.3 / 169.7", "201.6 / 201.7", True),
    ("json-to-html-startup", 55, 3.36, 19.38, "0.174 (0.169 to 0.181)", "4.4 / 4.4", "39.9 / 39.9", True),
    ("json-to-html-x10", 81722, 6.46, 55.01, "0.115 (0.111 to 0.119)", "8.8 / 8.9", "115.0 / 115.0", True),
    ("json-to-html-x100", 817714, 26.95, 202.35, "0.133 (0.121 to 0.135)", "27.0 / 27.8", "137.0 / 137.0", True),
    ("json-to-html-x1000", 8188326, 245.93, 1686.74, "0.143 (0.137 to 0.146)", "227.7 / 227.8", "328.0 / 328.0", True),
    ("md-to-html-lua-identity-startup", 0, 5.51, 21.49, "0.252 (0.245 to 0.259)", "7.2 / 7.3", "44.0 / 44.0", True),
    ("md-to-html-lua-identity-x10", 12681, 13.86, 88.23, "0.156 (0.152 to 0.159)", "13.6 / 13.8", "116.2 / 116.3", True),
    ("md-to-html-lua-identity-x100", 127712, 80.68, 511.40, "0.158 (0.152 to 0.159)", "40.8 / 44.7", "138.4 / 138.4", True),
    ("md-to-html-lua-identity-x1000", 1287823, 782.34, 4887.11, "0.159 (0.155 to 0.163)", "295.7 / 333.6", "331.0 / 331.0", True),
    ("md-to-html-highlight-startup", 0, 3.37, 19.39, "0.174 (0.164 to 0.177)", "4.5 / 4.6", "40.2 / 40.2", True),
    ("md-to-html-highlight-x10", 11150, 13.06, 57.06, "0.227 (0.222 to 0.230)", "7.9 / 7.9", "68.7 / 68.7", True),
    ("md-to-html-highlight-x100", 111500, 94.94, 382.88, "0.248 (0.236 to 0.251)", "17.2 / 17.3", "173.0 / 173.0", True),
]

RELEASE_NOTES = [
    "startup-version prints the name and the licence of Weavon. This difference is deliberate.",
    "md-to-docx compares `word/document.xml`. The two files are equal after the removal of the whitespace between tags. The other DOCX parts come from the reference document of Weavon, which does not copy the GPL reference document of Pandoc.",
]

# mode, jobs, program, CPU s, elapsed wall s, documents per s, max peak MiB, equal outputs
CORPUS_ROWS = [
    ("sequential", 1, "Weavon", 5.82, 6.93, 31.00, 123.1, "645 / 690"),
    ("sequential", 1, "Pandoc", 73.73, 83.32, 2.58, 283.4, "645 / 690"),
    ("parallel", 4, "Weavon", 5.65, 1.64, 131.31, 123.2, "645 / 690"),
    ("parallel", 4, "Pandoc", 109.75, 34.00, 6.32, 283.3, "645 / 690"),
]

CORPUS_NOTE = (
    "Both programs stop with the same parse error (exit code 64) on 15 LaTeX documents in each of the 3 formats. "
    "These 45 conversions do not count as equal outputs in this table. All 645 other conversions give the same bytes. "
    "The corpus suite counts the 45 equal errors as passes and gives 690 of 690."
)

# The four-tool run on 2026-12-04. Weavon v0.3.0 was not part of this run, so
# every row keeps the Weavon v0.2.0 and Pandoc 3.13 labels of that day.
COMPETITOR_WEAVON = "0.2.0"
COMPETITOR_PANDOC = "3.13"
COMPETITOR_METHOD = {
    "date": "2026-12-04",
    "machine": "Apple Silicon ARM64, 16 GiB memory",
    "os": "macOS (arm64)",
    "runner": "Quiet interleaved medians across 11 conversion workloads for Weavon v0.2.0, Weavon v0.1.0, Carta 0.0.16, Pandoc 3.13, and 6 supported core workloads for ferrodoc 1.0.1.",
    "metric": "Median wall time in milliseconds and peak RSS in MiB from /usr/bin/time -l.",
    "parity": "Each output is compared byte for byte with the output of Pandoc 3.13.",
    "binaries": "Stripped ARM64 binaries of Weavon 0.2.0 (9.26 MB, 8.83 MiB, 1 dynamic library), Weavon 0.1.0 (9.38 MB), Carta 0.0.16 (11.52 MB binary plus its required 4.85 MB syntax directory, 16.37 MB total), ferrodoc 1.0.1 (4.92 MB, narrower scope), and Pandoc 3.13 (195.35 MB release binary).",
    "load": "Measured on a quiet Apple Silicon macOS machine on 2026-12-04. Weavon v0.3.0 and Pandoc 3.14 were measured separately on 2026-12-07.",
}

# Cold start (`--version`) in the same 2026-12-04 run.
COMPETITOR_COLD_START = {
    "date": "2026-12-04",
    "weavonMs": 2.65,
    "weavonRssMiB": 2.5,
    "cartaMs": 2.74,
    "cartaRssMiB": 3.4,
    "ferrodocMs": 2.20,
    "ferrodocRssMiB": 2.3,
    "pandocMs": 29.94,
    "pandocRssMiB": 36.7,
}

# key, name, version, size of the stripped ARM64 binary in bytes.
COMPETITOR_TOOLS = [
    ("weavon", "Weavon", COMPETITOR_WEAVON, 9256784),
    ("carta", "Carta", "0.0.16", 11523152),
    ("ferrodoc", "ferrodoc", "1.0.1", 4915952),
    ("pandoc", "Pandoc", COMPETITOR_PANDOC, 195352064),
]

# For each tool: (median wall ms, peak RSS MiB, difference). The difference
# is None when the output is byte-equal to Pandoc 3.13, a sentence when it
# differs, and REFERENCE for Pandoc itself. A tool not measured or unsupported
# in the v0.2.0 run has UNSUPPORTED and a sentence instead of the tuple.
REFERENCE = "reference"
UNSUPPORTED = "unsupported"
_API_HEADER = "Only the pandoc-api-version header differs."
_MATH_CARTA = "Math comes out as spans by default, while Pandoc 3.13 writes MathML."
_MATH_FERRODOC = "Math comes out as spans, and ferrodoc has no MathML option."
_MD_CARTA = "A footnote reference becomes a link."
_NOT_RUN_V020 = "Not included in the 2026-12-04 quiet run."

COMPETITOR_CASES = [
    ("cm-json", "CommonMark to JSON", "1 MB", {
        "weavon": (28.51, 27.1, None), "carta": (50.32, 49.4, None), "ferrodoc": (44.59, 47.3, _API_HEADER), "pandoc": (762.98, 229.3, REFERENCE)}),
    ("html-json", "HTML to JSON", "1 MB", {
        "weavon": (19.53, 20.0, None), "carta": (25.17, 39.6, "A code block gets its classes twice."), "ferrodoc": (UNSUPPORTED, _NOT_RUN_V020), "pandoc": (807.27, 383.2, REFERENCE)}),
    ("json-json", "JSON to JSON", "1 MB", {
        "weavon": (7.87, 9.3, None), "carta": (9.71, 11.2, None), "ferrodoc": (12.36, 11.1, None), "pandoc": (129.86, 141.4, REFERENCE)}),
    ("json-html", "JSON to HTML", "1 MB", {
        "weavon": (13.95, 11.1, None), "carta": (10.93, 12.0, _MATH_CARTA), "ferrodoc": (33.43, 14.8, _MATH_FERRODOC), "pandoc": (247.40, 155.0, REFERENCE)}),
    ("json-html-plain", "JSON to HTML, no highlighting", "1 MB", {
        "weavon": (9.52, 10.2, None), "carta": (10.79, 11.6, _MATH_CARTA), "ferrodoc": (29.56, 14.6, _MATH_FERRODOC), "pandoc": (202.81, 149.3, REFERENCE)}),
    ("json-latex", "JSON to LaTeX", "1 MB", {
        "weavon": (14.41, 10.7, None), "carta": (13.21, 12.5, None), "ferrodoc": (16.60, 11.2, None), "pandoc": (220.34, 153.6, REFERENCE)}),
    ("json-latex-plain", "JSON to LaTeX, no highlighting", "1 MB", {
        "weavon": (9.89, 9.9, None), "carta": (14.20, 12.2, None), "ferrodoc": (16.12, 11.0, None), "pandoc": (182.80, 151.9, REFERENCE)}),
    ("md-html", "Markdown to HTML", "1 MB", {
        "weavon": (62.61, 29.3, None), "carta": (62.97, 51.1, _MD_CARTA), "ferrodoc": (UNSUPPORTED, _NOT_RUN_V020), "pandoc": (2300.01, 262.2, REFERENCE)}),
    ("md-html-plain", "Markdown to HTML, no highlighting", "1 MB", {
        "weavon": (44.82, 28.2, None), "carta": (63.91, 50.8, _MD_CARTA), "ferrodoc": (UNSUPPORTED, _NOT_RUN_V020), "pandoc": (2227.26, 249.5, REFERENCE)}),
    ("latex-json", "LaTeX to JSON", "1 MB", {
        "weavon": (26.06, 27.3, None), "carta": (41.28, 37.9, "The text ^count-1 loses its caret."), "ferrodoc": (UNSUPPORTED, "ferrodoc has no LaTeX reader."), "pandoc": (574.36, 152.5, REFERENCE)}),
    ("docx-json", "DOCX to JSON", "106 KB", {
        "weavon": (54.65, 35.9, None), "carta": (95.48, 120.1, "A link loses its title."), "ferrodoc": (UNSUPPORTED, _NOT_RUN_V020), "pandoc": (1805.26, 463.2, REFERENCE)}),
]

COMPETITOR_NOTES = [
    "All rows in this table come from the 2026-12-04 run of Weavon v0.2.0, Carta 0.0.16, ferrodoc 1.0.1, and Pandoc 3.13. Weavon v0.3.0 was measured against Pandoc 3.14 on 2026-12-07, in the wall time table below.",
    "In this run, Weavon v0.2.0 ran 15.3x to 49.7x as fast as Pandoc 3.13 in median wall time and used 5.6x to 19.2x lower peak RSS while writing identical bytes in all 11 cases.",
    "Weavon v0.2.0 is faster than Carta 0.0.16 on 9 of 11 workloads and uses lower peak RSS than Carta on all 11 of 11 workloads (1.08x to 3.35x lower RSS).",
    "Carta 0.0.16 is 3.02 ms faster on highlighted JSON to HTML (10.93 vs 13.95 ms, though Carta skips MathML by default) and 1.20 ms faster on highlighted JSON to LaTeX (13.21 vs 14.41 ms) because weavon-highlight compiles with opt-level z to keep the single binary small.",
    "Compared with Weavon v0.1.0, v0.2.0 shrinks the stripped ARM64 binary by 120.7 KB (9,256,784 B vs 9,377,520 B), speeds up CommonMark to JSON by 1.73x (28.51 vs 49.37 ms), and cuts LaTeX to JSON peak RSS from 36.5 to 27.3 MiB.",
    "Against ferrodoc 1.0.1 across the 6 measured workloads, Weavon v0.2.0 is faster and uses lower peak RSS in all 6 of 6 cases while matching Pandoc 3.13 byte for byte in all 6 (ferrodoc matches 3 of 6 and has no LaTeX reader).",
    "On cold start (--version), Weavon v0.2.0 takes 2.65 ms and 2.5 MiB RSS against 2.74 ms for Carta 0.0.16 and 29.94 ms for Pandoc 3.13, while ferrodoc 1.0.1 starts in 2.20 ms (2.3 MiB) because it omits the LaTeX reader, Lua 5.4, citeproc, PDF, Office, and the HTTP server.",
]

# CLI subcommands (checked against `weavon --help`).
COMMANDS = [
    ("weavon init --template", "Scaffold a paper, resume, book, slides, invoice, or report project.", "./better-pandoc.html#workflows"),
    ("weavon build", "Build folders or multi-target books (`pdf`, `epub`, `docx`, `html` plus `search.json`).", "./better-pandoc.html#workflows"),
    ("weavon watch", "Rebuild automatically when an input or `x_include` file changes.", "./better-pandoc.html#workflows"),
    ("weavon preview", "Start a local hot-reload browser preview for HTML, slides, or PDF.", "./weavon-lsp.html"),
    ("weavon extract", "Extract documents, web URLs, or OCR-backed PDFs to Markdown, JSON, or chunks.", "./pdf-to-markdown-rust.html"),
    ("weavon chunk", "Split documents into token-estimated JSON Lines chunks with heading paths.", "./llm-rag-pipeline.html"),
    ("weavon diff", "Compare versions semantically into Word tracked changes, PDF redlines, or HTML.", "./docx-diff-tracked-changes.html"),
    ("weavon redact", "Scrub PII, secrets, and EXIF, PNG, or GIF metadata deterministically.", "./markitdown-alternative.html"),
    ("weavon lint", "Check accessibility and DocOps rules with text, JSON, or SARIF 2.1.0 output.", "./better-pandoc.html#quality"),
    ("weavon fmt", "Format Markdown and refuse output that alters the parsed AST.", "./better-pandoc.html#quality"),
    ("weavon mcp", "Run the Model Context Protocol server over stdio or Streamable HTTP.", "./weavon-mcp.html"),
    ("weavon lsp", "Run the Language Server Protocol server with diagnostics, outline, and preview.", "./weavon-lsp.html"),
    ("weavon server", "Drop in for `pandoc-server` with sandboxed Lua and raw-byte `/v1/convert` routes.", "./pandoc-server-rust.html"),
    ("weavon git-setup", "Configure Git textconv diffs for Office and PDF files in one command.", "./docx-to-markdown.html"),
    ("weavon setup", "Link Weavon as `pandoc` (`--as-pandoc`) or download SHA-256 verified font packs.", "./install.html"),
    ("weavon doctor", "Inspect the local environment, PDF engines, and installed font packs.", "./install.html"),
]
