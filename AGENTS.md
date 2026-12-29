# Working on Weavon

Weavon is an independent Rust document converter licensed under `MIT OR Apache-2.0`. It is a drop-in replacement for <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> with a native mode that adds features. This file tells an AI coding tool or a new contributor how to set up, where things are, which rules apply, and how to prove a change.

Read [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) before you change code. [`docs/CONTRIBUTING.md`](docs/CONTRIBUTING.md) has the full merge gate, and [`docs/README.md`](docs/README.md) is the index of all documents and tools.

## Setup

- **Toolchain.** `rust-toolchain.toml` pins Rust <!-- fact:rust_toolchain -->1.99.1<!-- /fact --> with `rustfmt`, `clippy`, `llvm-tools`, and `rust-src` (the minimum supported Rust version is <!-- fact:msrv -->1.88<!-- /fact -->, checked by the CI job `msrv`). Source builds also need a C compiler. On Unix the harness starts each program through `perl` from the `PATH` that `WEAVON_HARNESS_PATH` sets. By default that `PATH` is the standard `PATH` of the system (`getconf PATH`), or the `PATH` of the harness when the standard `PATH` has no `perl`. Repository scripts and checks require Python 3.11 or later.
- **First build.** Run `./init.sh --quick`. It installs the `commit-msg` hook when Git `core.hooksPath` is unset, and builds the workspace. When `core.hooksPath` is set, copy `scripts/hooks/commit-msg` into that directory and make it executable. `./init.sh` without an option also runs the tests and the conformance baseline.
- **Machine settings.** `init.sh` reads the file that `WEAVON_ENV_FILE` names, or `.local/env.sh` when it exists. Put settings such as `CARGO_HOME` there. Git ignores `.local/`.
- **Limited memory.** A full build and test run needs much memory. On a machine with 16 GB, set `CARGO_BUILD_JOBS=2` and `RUST_TEST_THREADS=3`. On macOS, run a heavy or hostile input through `tools/measure/bin/limit-run MAX_MB SECONDS COMMAND`.

## Repository map

| Path | Content |
| --- | --- |
| `crates/` | The <!-- fact:crates -->74<!-- /fact --> workspace crates. `weavon-cli` is the program, `weavon` is the library, and `weavon-harness` is the conformance test tool. [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) lists each crate. |
| `crates/CRATE/tools/` | Generators and checks that belong to one crate |
| `crates/CRATE/fuzz/` | Fuzz targets of one crate. They are not workspace members. |
| `conformance/` | Differential test cases (`cases/`), stored oracle results (`expected/`), and input files (`fixtures/`). See [`conformance/README.md`](conformance/README.md). |
| `spec/` | `baseline.json` (each conformance unit that must pass), `capabilities.json`, the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> feature inventory in `inventory/`, the size limits of the release binaries in `size-budgets.json`, and harness settings |
| `scripts/` | `gate.sh` (the workspace gate that CI runs), `fuzz.sh`, and the `commit-msg` hook |
| `tools/` | Measurement, verification, and site tools for the whole workspace |
| `bindings/` | The Python package and the Node.js package |
| `plugins/vscode/` | The VS Code extension |
| `plugins/weavon.nvim/` | The Neovim plugin |
| `plugins/vim-weavon/` | The Vim plugin |
| `plugins/ocr/` | The offline optical character recognition (OCR) program for scanned pages |
| `plugins/packs/` | The WebAssembly plugin packs, in a Cargo workspace that the root `Cargo.toml` excludes |
| `packs/latex/` | The PGF driver and the LaTeX packages for the TeX engine `weavon-tex`. See [`packs/latex/README.md`](packs/latex/README.md). |
| `docker/` | The [sandbox Dockerfiles](docker/sandbox/README.md) for agents and runners |
| `devcontainer-feature/` | The [Weavon Dev Container Feature](devcontainer-feature/weavon/README.md) |
| `skills/` | The [Weavon agent skill](skills/weavon/SKILL.md) |
| `packaging/aur/` | The Arch User Repository (AUR) package for the static Linux binaries |
| `packaging/mcp/` | MCP Registry and Docker MCP Catalog manifests |
| `packaging/homebrew/` | The Homebrew formula of the `weavon/homebrew-tap` repository |
| `packaging/homebrew-core/` | The Homebrew formula that builds from source, for `homebrew-core` |
| `packaging/scoop/` | The Scoop manifest |
| `packaging/winget/` | The winget manifests |
| `packaging/linux/` | The install check of the `.deb` and `.rpm` packages |
| `benchmarks/` | Benchmark definitions, inputs, and recorded results |
| `changelog.d/` | One fragment file for each change that a user can see. `tools/changelog/join.py` joins them into `CHANGELOG.md`. |
| `companions/` | Separate builds for optional programs and the browser calculator |
| `web/` | Browser tools and the offline editor |
| `site/` | The source and the generated pages of weavon.org |
| `assets/` | The logo, avatar, and wordmark images |
| `docs/` | Architecture, short decision records (`ADR.md`), the full decision records of [`docs/adr/`](docs/adr/README.md), known differences (`ISSUES.md`), and user guides |
| `third_party/licences/` | The full licence text of each reused work |
| `.claude/skills/verify/` | The end-to-end verification driver |
| `.github/` | The CI and release workflows in `workflows/`, and the issue and pull request templates |
| `.cargo/` | `config.toml`, the compiler flags for `aarch64` builds |

## Repository boundaries

- **Strict black-box provenance.** No person and no agent reads, translates, or copies Pandoc's Haskell source code, Pandoc test files, or copyleft data to write Weavon code or tests. Verify compatibility by running the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> binary as a black box, alongside format specifications and permissively licensed companion libraries. Local black-box runners read a local `$WEAVON_PANDOC_SRC/test` directory at run time without copying any text into the repository. `tools/pandoc-testsuite/` discovers and runs command, golden, and reader cases from `test/`, `crates/weavon-data/tests/check_csl.py` replays citation commands from `test/command/*.md` under `--upstream` and `--upstream-locales`, and ignored crate parity tests run fixtures from `test/` and `data/default.csl` against Weavon and the oracle. Maintainer merges must pass `python3 -I tools/measure/licence_scan.py scan` with exit 0. Exit 1 is a hit, and exit 2 is a tool error, for example a missing index. The scan reads a hash index that is not in the repository, from `$WEAVON_ENV/licence-index`, or from `env/licence-index` next to the main clone when `WEAVON_ENV` is not set. So only maintainers can run it.
- **No unsafe Rust.** The workspace sets `#![forbid(unsafe_code)]`. Only audited FFI and ABI boundary files in `weavon-lua`, `weavon-c`, `weavon-wasm`, and `weavon-alloc`, and the global allocator in `weavon-alloc`, override that lint to `deny`, and every unsafe block requires a `SAFETY` comment.
- **Untrusted input safety.** Never use `unwrap()`, `expect()`, `panic!()`, `todo!()`, or `unimplemented!()` on reachable input paths. Enforce `context.limits`, archive caps, recursion depth limits, and deadlines before allocating.
- **System access through `Context` and `Host`.** Readers and writers never call `std::fs`, `std::env`, `std::time`, or `std::process` directly so `--sandbox`, `weavon-c`, `weavon-server`, and WebAssembly stay intact.
- **Keep compat mode and native mode separate.** Never change `--compat=pandoc` (or `argv[0] == pandoc`) output without verifying byte parity against <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Native-only extensions use the `x_` prefix and stay off in compat mode.

## The Pandoc oracle

<!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> is only the test oracle. The tests compare the output of Weavon with the output of Pandoc, and the `weavon` program never calls Pandoc.

- **You do not need Pandoc for the tests.** `conformance/expected/` stores the oracle results, so `cargo test` and CI run without a Pandoc binary.
- **You need Pandoc to add or record a case.** Download the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> release binary and set `WEAVON_ORACLE_PANDOC` to its path. The harness finds the oracle only through this variable or `--oracle`, so a `pandoc` link on the `PATH` never replaces it. `spec/inventory/oracle.json` records the version and the SHA-256 of the binary behind the stored results.
- **Cap the oracle heap.** Set `GHCRTS="-M3g"`. When Pandoc exits with code 251 (`Heap exhausted`), the oracle reached its own limit and the result is not a Weavon failure.
- **The oracle defines compat behaviour.** When the output of the oracle surprises you, keep the case.

## Checks

Run these commands on each crate that you change.

```sh
cargo fmt --all -- --check
cargo test -p CRATE
cargo clippy -p CRATE --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc -p CRATE --no-deps
```

For changes to `weavon-c`, run `cargo build -p weavon-c` before `cargo test -p weavon-c` so `libweavon_c.a` exists for the C99 link test.

Run `scripts/precheck.sh` before each commit to run each check that needs no build, and to see a missing licence index as `SKIP` and not as a failure.

Run the workspace gate before you open or update a pull request. CI runs this script along with binding, feature-isolation, WebAssembly, and packaging checks.

```sh
scripts/gate.sh
```

- `cargo test --workspace` includes the conformance suite (`each_unit_of_the_baseline_passes` in `crates/weavon-cli/tests/conformance.rs`). No unit of `spec/baseline.json` may regress.
- `scripts/gate.sh --update-spec` rewrites `spec/baseline.json` and `spec/capabilities.json`, then the generated `site/` files and each fact place that reads them. Only a maintainer runs it, after a merge.
- `scripts/gate.sh` also runs `python3 -B tools/site/build_site.py --check`, which verifies generated `site/` files and checks every tracked text file against the single-source facts (`--list-facts` lists every place for each fact).
- When you change `site/`, `tools/site/`, `README.md`, `install.sh`, or `install.ps1`, also run `python3 -B -m unittest tools/measure/test_facts.py tools/measure/test_site_seo.py`.
- When you change an installer, the GitHub Action, the `Dockerfile`, `packaging/`, or `plugins/`, also run `python3 -m unittest tools/measure/test_installers.py tools/measure/test_ecosystem.py`.
- To prove a change against the compiled program, the servers, the C ABI, or the bindings, use [`.claude/skills/verify/SKILL.md`](.claude/skills/verify/SKILL.md). Its driver is `.claude/skills/verify/scripts/verify-weavon`, and any tool can run it.
- When you change the PDF layout, compare the pages of the base program and of your program with `tools/validate/visual_gate.py`. The check needs `pdftoppm` and `pdftotext` from Poppler. It fails on a missing glyph, and on a page whose structural similarity (SSIM) to the base page is below its limit. When your change moves something on purpose, open each page that the check names and confirm the new layout.

  ```sh
  python3 -B tools/validate/corpus.py --weavon BASE_PROGRAM --out target/visual/base
  python3 -B tools/validate/corpus.py --weavon YOUR_PROGRAM --out target/visual/head
  python3 -B tools/validate/visual_gate.py --manifest target/visual/head/manifest.json --baseline target/visual/base/manifest.json --out target/visual/result.json
  ```
- To prove that a refactor keeps the behaviour, run `scripts/same-behaviour.sh BASE HEAD`. Add `--parts` or `--crates` to limit the run. The last line is `same-behaviour: 0 differences` when the behaviour is the same.
- To count the cleanup rules, run `python3 tools/check_repo_hygiene.py --count`. Add `--rule NAME` or `--crate NAME` to limit the output. When a change lowers a count, run the same script with `--tighten` and commit the lower baseline.

## Conformance harness

```sh
# Record oracle results for new cases. This step needs WEAVON_ORACLE_PANDOC.
cargo run -q -p weavon-harness -- record

# Compare Weavon with the stored results.
cargo build -p weavon-cli && cargo run -q -p weavon-harness -- run --baseline spec/baseline.json

# Show one unit with its input, the expected output, and the actual output.
cargo run -q -p weavon-harness -- show 'SUITE/FILE/CASE#UNIT'

# Add the units of your branch to the local baseline that `cargo test` checks.
target/debug/weavon-harness run --baseline target/harness/local-baseline.json --update-baseline
```

Group related cases in one TOML file in `conformance/cases/`. Take edge cases from the Pandoc manual, format specifications, and black-box oracle runs.

## Records to update with a change

- **`CHANGELOG.md`.** For each change that a user can see, add one fragment file to `changelog.d/`. [`changelog.d/README.md`](changelog.d/README.md) tells how to write it. Do not edit the `[Unreleased]` section in a pull request, because the gate check `changelog-fragments` fails on that edit.
- **`docs/ISSUES.md`.** Add a row for each difference from <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> that stays. Close the row when you correct the difference, then run `python3 -I tools/issues_tidy.py --check`. Do not change a row identifier, because code comments and tests name it.
- **Reused work.** Before you reuse a crate, a library, or a data file, check the licence, add a row to `docs/PRIOR_ART.md`, add a record to `docs/ADR.md`, add the attribution to `THIRD_PARTY_NOTICES.md`, and store the licence text in `third_party/licences/`.
- **A new crate.** Add it to the workspace members in the root `Cargo.toml` and to the crate list in `docs/ARCHITECTURE.md`. Add a new fuzz crate to the `exclude` list.
- **A moved file.** Search for the old path in `THIRD_PARTY_NOTICES.md`, `docs/`, and the `NOTICE.md` file of the crate, and correct each hit.
- **Generated files.** Do not edit these files by hand. Run the tool that writes them. Examples are `site/data/*.json` and the generated pages in `site/` (`tools/site/build_site.py`), `spec/baseline.json` and `spec/capabilities.json` (`scripts/gate.sh --update-spec`), and `crates/weavon-lua/MODULES.md`.

## Git and pull requests

- Make a branch from `main` and keep each pull request small and focused. Do not push to `main`. Each change needs a pull request, also from a maintainer.
- Use conventional commit messages, for example `fix(pdf): clamp table column widths`.
- Keep commit messages free of AI co-author trailers and tool attribution lines. The `commit-msg` hook removes them from the trailer block.
- See [`docs/CONTRIBUTING.md`](docs/CONTRIBUTING.md#ai-assisted-and-ai-generated-contributions) for AI model disclosure in pull request descriptions.
- Include a regression test that fails before the fix and passes after it.
- Do not commit private notes, plans, or machine settings. Keep them outside the repository or in `.local/`.
- A release is a maintainer task. [`docs/CONTRIBUTING.md`](docs/CONTRIBUTING.md#releases) has the steps.

## Core coding principles

- **Start from the data shape.** Define core types, states, and access patterns before writing control flow. Encode domain rules in typed structures, enums, tables, or state machines rather than scattered conditionals.
- **Make illegal states unrepresentable.** Parse and validate external data at system boundaries, then trust internal types and keep core logic pure.
- **Prefer deletion and small diffs.** Bias toward removing dead code, redundant helpers, and one-caller wrappers before adding new code. Aim for the simplest direct path that solves the problem, and avoid pushing files past 1,000 lines without decomposing by responsibility.
- **Subtract before adding, and migrate in one wave.** Clean out dead paths first. When introducing a better internal API, move callers and delete the old API together instead of keeping compatibility layers.
- **Fix root causes, not symptoms.** Reproduce bugs first and trace them to the first place the state went wrong. Do not silence broken invariants with defensive checks unless the state is genuinely valid.
- **Redesign cleanly when requirements shift.** Integrate new capabilities as first-class parts of the design rather than bolting special-case branches onto unrelated flows.
- **Make operations idempotent and isolate shared state.** Commands, caches, and batch writes should converge cleanly on retry or crash. Keep concurrent workers on separate files or branches rather than sharing mutable state.
- **Optimize for the reader and the user.** Choose clear user and developer ergonomics over implementation convenience. Keep call hierarchies flat, keep mutable scope small, and write comments only when a non-obvious reason cannot be shown in code.

## Verification and performance discipline

- **Sequence work into verifiable units.** Land small, focused changes and verify each unit before building on top of it.
- **Prove changes against the real artifact.** Never stop at "it compiles". Run the real CLI, binding, or test against real inputs and inspect the actual output, diagnostics, and exit code. For a layout change, render the page with `pdftoppm -r 100 -png`, open the PNG file, and describe what you see. A valid PDF file can still have clipped or overlapping text.
- **Test behavior, not implementation.** Write regression tests that fail before the fix and assert what callers observe, including absence, ordering, and error boundaries.
- **Explain every performance number.** Before claiming a speedup or size win, measure on a stripped `dist` build with repeated interleaved runs against the frozen baseline, verify identical output and zero errors, and identify what limits the result.
- **Build reusable checks and encode lessons.** Turn non-trivial checks into scripts, and encode recurring mistakes into types, lints, or tests instead of adding more prose rules.

## Structural enforcement

Each check in this table fails when a change breaks its rule. A name such as `docs-fmt` is a check of `scripts/gate.py`, and `scripts/gate.sh --check NAME` runs it alone. Where the check covers only a part of the rule, the row says so, and you check the rest yourself.

| Rule | Check |
| --- | --- |
| Command-line `-o` and `-t` override `weavon.yaml`. | `init_and_parent_config_do_not_hijack_explicit_output_extensions` tests `-o`, and `weavon_yaml_profiles_and_print_config` tests `-t`. Both are in `crates/weavon-cli/tests/`. |
| Native DOCX output keeps comments and tracked changes as `<w:comment*>`, `<w:ins>`, and `<w:del>` XML, not as text. | `comment_spans_write_word_comments_in_native_mode_and_stay_text_in_compat` and `diff_writes_word_redlines_that_read_back_as_tracked_changes` in `crates/weavon-docx/src/collab_tests.rs` |
| The macOS C library has the install name `@rpath/libweavon_c.dylib`. | `c-abi-rpath` for a local build, and `c-abi-library` for a release build |
| Each `--pdf-check` and `weavon redact --verify` test has a passing case and a failing case. | `cli_pdf_check_passes_valid_and_fails_non_compliant_pdfs` and `cli_redact_verify_markdown_docx_and_pdf_and_catches_injected_leaks` have both cases. No check finds a new test that has only one case. |
| `weavon fmt` keeps the document tree of each repository document. | `docs-fmt` covers the Markdown files in the root folder and in `docs/`. No check covers the Markdown files in other folders. |
| Optional readers, writers, and `weavon-pdf` add no dependency to a build without them. | `cargo-features` builds `weavon` with no default features and with each feature alone, and builds `weavon-cli` with each feature alone. It tests for an unwanted dependency only between the `server` feature and `weavon-lua`. |
| The program opens a local file that a user names through a helper that refuses a FIFO, a device, and a symbolic link out of the permitted folder. | `a_file_source_refuses_a_fifo_with_no_writer_at_once_and_a_device`, `a_read_refuses_a_fifo_and_a_folder_without_waiting`, and `sandbox_host_read_regular_file_rejects_symlinks_and_fifos_and_bounds_size` test the helpers. No check finds a new open in `weavon-cli` that does not use a helper. |
| `release.yml` and `publish.yml` build `weavon-c` with the same features, profile, and flags. | `CAbiFlagsTest` in `tools/measure/test_ecosystem.py`, which `ecosystem-tests` runs |

## Text style

Write documents, comments, diagnostics, and commit messages in plain, direct sentences in the active voice. Do not use hype or filler. Do not use em dashes, en dashes, exclamation marks, or a colon in the middle of a sentence. For feature ideas and design discussions, use [GitHub Discussions](https://github.com/weavon/weavon/discussions/new?category=ideas).
