# CLI conversion and workflows

Weavon's command line converts documents between formats, runs as a drop-in `pandoc` <!-- fact:pandoc_version_num -->3.15<!-- /fact --> executable, checks and formats Markdown, extracts and chunks text for retrieval, redacts PII, builds multi-target projects, and merges CSV datasets into documents.

## Sub-features

- `cli-convert` writes standalone HTML with MathML from Markdown with YAML front matter.
- `cli-compat` speaks <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> when invoked through a `pandoc` symlink or `--compat=pandoc`.
- `cli-lint` passes clean Markdown with exit code 0 and reports structured JSON findings with exit code 1 on heading skips and missing alt text.
- `cli-check` passes a clean document with exit code 0 and exits 1 on a finding that `--fail-on` names.
- `cli-fmt` rewrites Markdown into canonical form.
- `cli-audit` reports degraded or dropped elements before conversion.
- `cli-chunk` splits Markdown into JSON Lines chunks with heading paths and metadata.
- `cli-extract` turns standalone HTML back into clean Markdown.
- `cli-redact` previews findings with `--dry-run` and checks the output with `--verify`.
- `cli-build` scaffolds a book project with `weavon init --template book` and builds HTML, PDF, and DOCX targets.
- `cli-merge` renders one output file per CSV row from a Mustache template.

## How to get to it (user POV)

- Run `weavon <input> -o <output>` in a terminal.
- Invoke the binary through a `pandoc` symlink or pass `--compat=pandoc`.
- Run `weavon lint`, `weavon check`, `weavon fmt`, `weavon audit`, `weavon chunk`, `weavon extract`, `weavon redact`, `weavon init`, `weavon build`, or `weavon merge`.

## Driving it with verify-weavon

Preconditions:

- `.claude/skills/verify/scripts/verify-weavon doctor` reports the path and version of the `weavon` program that you built.
- `.claude/skills/verify/scripts/verify-weavon doctor` reports `"healthy": true`.

- **Run full CLI suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive cli`. All 11 checks report `PASS` and exit code is 0.
- **Standalone HTML conversion.** `weavon sample.md -s -o sample.html` exits 0 and writes `<title>Verification Sample</title>`, `<em>Markdown</em>`, and `<math` tags into `<evidence-dir>/cli/sample.html`.
- **Pandoc drop-in mode.** Symlinking the binary as `pandoc` and running `pandoc --version` prints `pandoc <!-- fact:pandoc_version_num -->3.15<!-- /fact -->` on line 1, and converting `*compat*` writes `<p><em>compat</em></p>`.
- **Lint positive and negative paths.** Clean input exits 0 with `[]`. Input with an H1-to-H3 jump and empty image alt text exits 1 and emits JSON findings containing `W001` and `W002`.
- **Check positive and negative paths.** `weavon check sample.md --checks lint,injection --fail-on any` exits 0. `weavon check skipped.md --checks lint --fail-on any --format json` exits 1 on an H1-to-H3 jump and reports `W001`.
- **Format, audit, chunk, and extract.** `weavon fmt` normalizes spacing and list markers, `weavon audit sample.md -t plain` reports `math-degraded`, `weavon chunk --max-tokens 64` emits 2 JSONL chunks with nested `heading_path`, and `weavon extract sample.html --clean` recovers title and table content.
- **Redact dry-run and verify.** `weavon redact sample.md --dry-run --report json` counts `"email": 1` without writing a file. `weavon redact sample.md -o redacted.md --verify` exits 0, removes `alice@example.com`, and writes `REDACTED`. Running it again exits 4 and preserves the file.
- **Project scaffold and merge.** `weavon init --template book` followed by `weavon build --target html,pdf,docx` writes `index.html`, `book.pdf`, and `book.docx`. `weavon merge` with a 2-row CSV writes `Ada.html` and `Grace.html`.

## Gotchas

- `weavon check` exits 0 on warnings by default, because `--fail-on` defaults to `error`. Its default checks for a Markdown file are `fonts` and `injection`, so name `lint` in `--checks`.
- `weavon init --template book` writes a `weavon.yaml` that uses `output-dir` and `x_include`, and records its trust in `$XDG_STATE_HOME/weavon/trust`. The suite sets `XDG_STATE_HOME` to a folder in the work folder, so a run does not write to the trust folder of the user.
- `weavon redact` writes `\[REDACTED\]` in Markdown output because the Markdown writer escapes literal square brackets. Assert absence of the original PII and presence of `REDACTED`.
- Output format flags differ across subcommands (`-t` on `diff` and `audit`, `--diagnostics` on `lint`, `--report` on `redact`, `--format` on `preview`). Always match the exact flag for each subcommand.
