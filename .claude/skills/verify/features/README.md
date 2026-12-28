# Weavon verification map

This directory is the maintained source for verifying the user-facing behavior of Weavon. Read this index before running checks, then follow the matching feature file as the recipe.

## Baseline preconditions

- Build the artifacts that the suite needs. The driver finds them in the build folder, and [`SKILL.md`](../SKILL.md#launch) gives the search order.
- Set `WEAVON_BIN`, `WEAVON_LIB_PATH`, or `WEAVON_WASM_PATH` only for an artifact in a different place.
- Install Poppler, so that `pdftoppm` is on `PATH`, before you run the `pdf` or `pdf-edit` suite. `PDFTOPPM` can name the program instead.
- Set isolated `--work-dir` and `--evidence-dir` paths per run (for example `/tmp/weavon-verify-work/$RUN_ID` and `/tmp/weavon-verify-evidence/$RUN_ID`) so concurrent runs never share state.
- Run `.claude/skills/verify/scripts/verify-weavon doctor` and confirm the expected version, mode, and runtime versions before driving features.
- Never drive a server, MCP endpoint, or preview instance that was not started by this verification run.

## Driving conventions

- Start every recipe from a clean `--work-dir` unless the recipe explicitly reuses a launched service.
- Treat every command and flag as literal. Keep quoted options and query parameters unchanged.
- Run automated suites through `.claude/skills/verify/scripts/verify-weavon drive <suite>`.
- Use `.claude/skills/verify/scripts/verify-weavon launch` for interactive or multi-step server checks, and always run `cleanup` afterward.
- Delete temporary fixtures during `cleanup`, and retain all proof artifacts in `--evidence-dir`.

## Proof and skip reporting

- Capture both the user action and the observable end state (exit code, stdout, stderr, HTTP status, headers, or saved output bytes).
- Verify binary outputs independently by inspecting `%PDF-1.7` and `%%EOF` bytes for PDFs and `word/document.xml` entries inside DOCX archives.
- Open the PNG file of each rendered page and describe what you see. Correct PDF bytes do not prove a correct page.
- Pair positive paths with negative boundary checks so a broken failure mode never passes silently.
- Record the suite name, check name, command, and saved artifact paths inside `<evidence-dir>/<suite>/result.json`.
- Report any missing artifact or runtime (such as an absent C library, WebAssembly module, or `pdftoppm`, or Node.js older than 22) as an unmet precondition failure rather than a pass.
- Do not claim an unverified entry point passed because a different entry point passed.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the user-visible behavior. It then uses four H2 sections in this order.

1. `Sub-features` lists short IDs with one line for each behavior.
2. `How to get to it (user POV)` lists every user entry point.
3. `Driving it with verify-weavon` starts with `Preconditions:` and uses labeled bullets pairing each user action with an exact command and observable result.
4. `Gotchas` lists traps that can waste or invalidate a verification run.

Keep internal implementation details out of the map. Name only user entry points, commands, required state, and observable proof.

## Features

- [CLI conversion and workflows](./cli-conversion-and-workflows.md) covers Markdown conversion, <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> drop-in mode, lint, check, format, audit, chunk, extract, redact, project init and build, and CSV merge.
- [Embedded PDF and DOCX](./embedded-pdf-and-docx.md) covers built-in PDF 1.7 presets, PDF/A-2u, PDF/UA-1, watermarks, Bates numbers, compliance checks, page renders, DOCX roundtrips, and semantic redline diffs.
- [Office and PDF edits](./office-and-pdf-edits.md) covers `weavon edit` on DOCX, XLSX, and PPTX files, `weavon pdf` page edits, stamps, and redaction, and `weavon check --preflight`.
- [Folder search](./folder-search.md) covers `weavon grep`, `weavon index`, and `weavon read`.
- [HTTP server and live preview](./http-server-and-preview.md) covers `weavon server` (`/healthz`, `/metrics`, `/v1/*`, Pandoc compat `/`) and `weavon preview` (`/content`, `/sourcemap`, `/sync`, `/cursor`, live reload, PDF `/document.pdf`).
- [MCP and LSP servers](./mcp-and-lsp-servers.md) covers `weavon mcp` over stdio (all 6 tools) and authenticated Streamable HTTP plus `weavon lsp` diagnostics, document symbols, and clean shutdown.
- [Language bindings](./language-bindings.md) covers the C ABI (`weavon.h` and `libweavon_c`), the Python package (`weavon` and `weavon.compat`), and the Node.js WebAssembly package (`bindings/node`).
