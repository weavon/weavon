# Native features guide

Weavon starts in native mode when you run the `weavon` program. Native mode accepts the full Pandoc 3.14 command line and adds native formats, `x_` Markdown extensions, an embedded PDF engine, project configuration, and workflow subcommands. Running the binary as `pandoc` or passing `--compat=pandoc-3.14` turns all native features off.

In native mode, Weavon reads 56 input formats and writes 83 output formats. In Pandoc 3.14 compatibility mode, it reads 52 input formats and writes 77 output formats.

## Data charts with `x_charts`

The `x_charts` extension renders fenced `chart` or `weavon-chart` code blocks into vector SVG charts in pure Rust. Enable it on the input format with `-f markdown+x_charts`.

Supported chart types for `type` (also accepted as `chart` or `kind`) are `bar` (aliases `bars` and `column`), `line` (alias `lines`), `scatter` (aliases `points` and `xy`), and `area`. Invalid specs or blocked external files emit a `W_CHART_UNSUPPORTED` warning and keep the original code block in the output.

### Inline row objects

Pass a YAML or JSON mapping inside a fenced `chart` block. With a `data` list of row objects, the first column becomes the horizontal axis unless you select columns with `x` and `y`.

````markdown
```chart
type: bar
title: Quarterly revenue and cost
x_label: Quarter
y_label: USD (millions)
data:
  - quarter: Q1
    revenue: 12
    cost: 8
  - quarter: Q2
    revenue: 19
    cost: 11
  - quarter: Q3
    revenue: 15
    cost: 9
```
````

Convert the file to HTML or PDF with `x_charts` turned on.

```sh
weavon -f markdown+x_charts report.md -o report.html
weavon -f markdown+x_charts report.md -o report.pdf
```

You can also pass inline data as a label-to-number mapping (`data: { Q1: 12, Q2: 19 }`), top-level `x` and `y` lists, or a `series` list with `name`, optional `color`, and `values` (or `points`).

````markdown
```chart
type: line
title: Monthly active users
labels: [Jan, Feb, Mar, Apr]
series:
  - name: Web
    color: "#2563eb"
    values: [120, 145, 168, 192]
  - name: Mobile
    color: "#16a34a"
    values: [80, 110, 140, 175]
```
````

### External CSV, TSV, XLSX, and JSON sources

Set `source` (alias `file`) to read chart data from an external `.csv`, `.tsv`, `.xlsx`, or `.json` file. Relative paths resolve from the document folder and must stay inside the allowed root folder. Under `--sandbox`, external chart data files are blocked.

````markdown
```chart
type: area
title: Latency trend
source: metrics/latency.csv
x: date
y: [p50, p95]
header: true
limit: 365
```
````

### Chart options

| Key | Aliases | Meaning |
| --- | --- | --- |
| `type` | `chart`, `kind` | Required. One of `bar`, `line`, `scatter`, or `area`. |
| `title` | | Optional chart title (up to 256 characters). |
| `x_label`, `y_label` | `x-label`, `xlabel`, `y-label`, `ylabel` | Optional axis labels. |
| `width`, `height` | | SVG dimensions in pixels. Width clamps to 240 to 2400 (default 640). Height clamps to 180 to 1600 (default 380). |
| `grid` | | Draw background grid lines (`true` by default). |
| `legend` | | Force the legend on (`true`) or off (`false`). |
| `x`, `y` | `x_column`, `x-column`, `y_columns`, `y-columns` | Column names or 1-based column numbers for tabular `data` or `source`. |
| `source` | `file` | External `.csv`, `.tsv`, `.xlsx`, or `.json` path (up to 4 MiB, 2,048 rows, and 32 series). |
| `format`, `sheet`, `range`, `header`, `limit` | | External source options, including Excel sheet name and A1 cell range (for example `A1:C25`). |

## File transclusion with `x_include`

The `x_include` extension inserts other documents, code slices, or data tables into a Markdown file before conversion. Enable it with `-f markdown+x_include`.

Weavon supports two directive forms.

1. A standalone paragraph containing `!include PATH [KEY=VALUE ...]` or `{{< include PATH [KEY=VALUE ...] >}}`.
2. A fenced div with the class `include` and the attribute `file`.

```markdown
!include chapters/intro.md shift-headings=1

!include src/lib.rs lines=10-25 code=rust dedent=true

::: {.include file="data/sales.csv" limit="20" caption="Q3 sales"}
:::
```

Run the conversion with `+x_include`.

```sh
weavon -f markdown+x_include book.md -o book.pdf
```

### Include attributes

| Attribute | Purpose |
| --- | --- |
| `lines` | 1-based inclusive line slice (`10-20`, `10-`, or `-20`). |
| `start`, `end` | Marker text. Includes lines after the first line matching `start` and before the next line matching `end`. |
| `dedent` | Removes common leading indentation when set to `true`. |
| `code` | Wraps the included text in a fenced code block with that language class. |
| `shift-headings` | Whole number added to every heading level in the included document. |
| `format` | Overrides the input reader name inferred from the file extension. |
| `header`, `limit`, `columns`, `caption`, `sheet`, `range`, `pointer` | Options for `.csv`, `.tsv`, `.xlsx`, and `.json` files turned into tables, including Excel A1 ranges and RFC 6901 JSON Pointers. |

### Include safety limits

Every relative include path starts from the folder of the file that holds the directive. By default, included files must stay inside the root document folder, and absolute paths, `..` escapes, or symlinks leaving the root fail with `E_INCLUDE_OUTSIDE_ROOT`. Pass `--include-root DIR` to set a wider project root or `--allow-include-outside` to disable root containment.

Include expansion stops at cycles (`E_INCLUDE_CYCLE`), nesting depth 16 (`E_INCLUDE_DEPTH`), 1,000 total expansions, and the configured input size budget (`E_INCLUDE_BUDGET`).

## CriticMarkup and Word tracked changes with `x_criticmarkup`

The `x_criticmarkup` extension parses and writes CriticMarkup annotations and round trips them with Word tracked changes and comments.

### Supported CriticMarkup syntax

| Syntax | Meaning |
| --- | --- |
| `{++insertion++}` | Inserted text. |
| `{--deletion--}` | Deleted text. |
| `{~~old~>new~~}` | Substitution (deletion followed by insertion). |
| `{==highlight==}` | Highlighted span. |
| `{>>comment<<}` | Standalone reviewer comment. |
| `{==target text==}{>>comment<<}` | Word comment anchored to the highlighted range. |

### Markdown and Word round trip

Enable `+x_criticmarkup` on the Markdown input and on the DOCX output so Word comments are written alongside `<w:ins>` and `<w:del>` tracked changes.

```sh
# Markdown with CriticMarkup to Word with tracked changes and comments
weavon -f markdown+x_criticmarkup draft.md -t docx+x_criticmarkup -o review.docx

# Word with tracked changes and comments back to CriticMarkup Markdown
weavon review.docx --track-changes=all -t markdown+x_criticmarkup -o draft-reviewed.md
```

To preserve citations and cross-references as updatable Word fields (`REF`, `SEQ`, and Zotero citation fields), enable `+x_crossref` alongside `--docx-live-fields` so `--citeproc` does not treat `@sec:intro` or `@fig:chart` as a citation.

```sh
weavon -f markdown+x_crossref paper.md --docx-live-fields --citeproc -o paper.docx
```

## Embedded PDF and CSS Paged Media

In native mode, writing a `.pdf` output file uses Weavon's built-in PDF 1.7 engine (`--pdf-engine=embedded`). Local rendering runs inside the `weavon` process with no TeX installation, no browser, and no external helper program, so it works under `--sandbox` and with an empty `PATH`. When network access is allowed, fetching remote `https://` images uses `curl`. Passing `--offline` disables all remote fetches; passing `--sandbox` blocks remote image and secondary resource fetches while still allowing command-line input URLs, as in Pandoc.

### Styling with `--css` and `-V pdf-css`

Style the embedded PDF with CSS Paged Media rules. You can pass a `.css` file or inline CSS with `-V pdf-css`, pass `--css` on the command line or in `weavon build` and `weavon merge`, put `pdf-css` in YAML front matter, or include a raw HTML `<style>` block. Under `--sandbox`, external `.css` file paths in `pdf-css` cannot be read and `weavon.yaml` is ignored. In an auto-discovered `weavon.yaml` without `--trust-config`, the `css` key is skipped in single-file conversions, and untrusted `css` or `pdf-css` settings in book mode cause `weavon build` to stop with an error until you pass `--trust-config`. Ordinary single-file conversions do not strip `metadata.pdf-css` or `variables.pdf-css` from an auto-discovered `weavon.yaml`, so pass `--sandbox` or `--no-config` when converting untrusted folders.

Create `print.css`.

```css
@page {
  size: A4;
  margin: 22mm 20mm;
  @top-right {
    content: string(chapter, first);
    font-size: 9pt;
    color: #555555;
  }
  @bottom-center {
    content: "Page " counter(page) " of " counter(pages);
    font-size: 9pt;
  }
}

@page :first {
  @top-right { content: ""; }
}

h1 {
  string-set: chapter content();
  break-before: page;
}

figure, pre, .card {
  break-inside: avoid;
}

a.ref::after {
  content: " (p. " target-counter(attr(href), page) ")";
}

.row {
  display: flex;
  gap: 12pt;
}

.card {
  flex: 1;
  padding: 10pt;
  border: 0.75pt solid #d0d5dd;
  border-radius: 4pt;
  background-color: #f8fafc;
}
```

Render the PDF using the stylesheet.

```sh
weavon report.md -V pdf-css=print.css -o report.pdf
weavon report.md --css print.css -o report.pdf
```

### Supported CSS Paged Media and layout subset

- Page rules (`@page`, `@page :first`, `@page :left`, `@page :right`) with `size` (`letter`, `a4`, `a3`, `a5`, `legal`, custom dimensions, `landscape`, `portrait`) and `margin` (`margin-top`, `margin-right`, `margin-bottom`, `margin-left`).
- Six margin boxes (`@top-left`, `@top-center`, `@top-right`, `@bottom-left`, `@bottom-center`, `@bottom-right`) supporting `content` with quoted strings, `counter(page)`, `counter(pages)`, `string(name, first|last|start)`, plus `font-size`, `color`, `font-weight`, `font-style`, `font-family`, `text-align`, `border-top`, and `border-bottom`.
- Running strings (`string-set`) and internal link page numbers (`target-counter(attr(href), page)`).
- Page break controls (`break-before`, `break-inside`, `break-after` and their `page-break-*` aliases).
- Typography and columns (`font-size`, `line-height`, `color`, `text-align`, `columns` set to `1` or `2`, `hyphens`, `hanging-punctuation`, `microtype`).
- Flexbox containers and boxes (`display: flex`, `display: none`, `flex-direction`, `flex-wrap`, `flex-flow`, `gap`, `row-gap`, `column-gap`, `justify-content`, `align-items`, `flex`, `flex-grow`, `flex-shrink`, `flex-basis`, `width`, `min-width`, `background`, `border`, `border-radius`, `padding`).

### Presets, fonts, and assembly

Select a layout preset with `--pdf-preset` (or `-V pdf-preset`).

| Preset | Aliases | Layout defaults |
| --- | --- | --- |
| `article` | | US Letter, 11 pt, justified text, hyphenation on, page numbers. |
| `report` | | US Letter, 11 pt, document title in header, page numbers. |
| `book` | | 6 by 9 inches, 10.5 pt, title and page number in header. |
| `letter` | | US Letter, 11 pt, no page numbers. |
| `resume` | `cv` | US Letter, narrow margins (40 pt), 10 pt, left aligned, no page numbers. |
| `slides` | `beamer` | 16 by 9 landscape (720 by 405 pt), 20 pt, page break before H1 and H2. |

Bundled Croscore Arimo and Cousine subsets cover Latin text with no extra setup. Install optional SHA-256 verified font packs or pass local `.ttf`, `.otf`, `.ttc`, `.otc` (with an optional `#N` face index), or CID-keyed CFF fonts.

```sh
# Install optional font packs into your Weavon user data folder
weavon setup --fonts cjk,arabic,math

# Select custom font files or a specific face inside a font collection
weavon notes.md -V mainfont=/fonts/Inter.ttf -V CJKmainfont=/fonts/PingFang.ttc#0 -o notes.pdf

# Prepend a cover, append an appendix, add a watermark, and add Bates numbers
weavon brief.md \
  --pdf-preset=report \
  --pdf-prepend=cover.pdf \
  --pdf-append=exhibit-a.pdf \
  --pdf-watermark="CONFIDENTIAL" \
  --pdf-bates="CASE-000001" \
  -o brief.pdf
```

### PDF standards and `--pdf-check`

By default, the embedded engine writes tagged PDF claiming both PDF/A-2u and PDF/UA-1. Change the target standard with `--pdf-standard` (`a-2u`, `a-2b`, `ua-1`, `a-2u,ua-1`, or `none`). PDF assembly (`--pdf-prepend` or `--pdf-append`) automatically drops the default PDF/UA-1 claim (keeping PDF/A-2u and emitting `W_PDF_ASSEMBLY_UNTAGGED`), and explicitly combining `ua-1` with `--pdf-prepend` or `--pdf-append` returns an error because imported PDF pages do not preserve full structure-tree remapping.

Run built-in structural compliance checks during generation or against an existing PDF file with `--pdf-check` (`pdfa-2u`, `pdfa-2b`, `pdfua-1`, `a-2u`, `a-2b`, `ua-1`, `all`, or comma-separated combinations such as `a-2b,ua-1`). The `pdfa-2b` and `a-2b` values run the built-in PDF/A-2b check set, and `a-2b,ua-1` runs PDF/A-2b plus PDF/UA-1 without requiring PDF/A-2u checks. During PDF generation, bare `--pdf-check` matches `--pdf-standard` when it selects specific standards (`a-2u`, `a-2b`, `ua-1`, `a-2b,ua-1`, or `a-2u,ua-1`), and otherwise checks `all`. When checking an existing PDF file, bare `--pdf-check` always checks `all` and ignores `--pdf-standard`.

```sh
# Generate a PDF and run built-in PDF/A-2u and PDF/UA-1 checks
weavon report.md --pdf-check -o report.pdf

# Check an existing PDF file with JSON output
weavon --pdf-check=all --diagnostics=json report.pdf
```

`--pdf-check` runs Weavon's built-in structural checks (verifying items such as PDF/A output intents, embedded fonts, Unicode maps, forbidden actions, PDF/UA structure trees, document language, and figure alt text). Use it for quick structural checks in CI, and keep external validators such as veraPDF when you need formal certification.

## Notion, Confluence, and Google Docs import

Use the dedicated native readers for Notion and Confluence exports, and `-f html` in native mode for Google Docs HTML.

### Notion exports with `-f notion`

`-f notion` reads Markdown and HTML pages from Notion ZIP exports (including nested `Export-*.zip` archives, importing CSV database entries as `<table class="notion-database">` tables) as well as single exported `.md` and `.html` files. It strips trailing 32-character Notion UUID suffixes from paths, internal links, media references, and filename-derived titles (an existing heading inside a page can retain its UUID). It also converts `<aside>` callouts and `<details><summary>` toggles, preserves task lists, and deduplicates embedded media.

```sh
weavon -f notion notion-export.zip -o handbook.docx
weavon -f notion "Project Spec 4a1b2c3d4e5f60718293a4b5c6d7e8f9.md" -o spec.html
```

### Confluence exports with `-f confluence`

`-f confluence` reads Confluence Storage Format XML (`<ac:structured-macro>`, `<ac:task-list>`, `<ac:link>`, `<ac:image>`), Confluence HTML page exports, and Confluence HTML or XML ZIP space exports. It strips navigation chrome (`#breadcrumb-section` and `#footer`), extracts `.page-metadata` into document metadata, converts information macros and expand panels, and maps attachments into the media bag.

```sh
weavon -f confluence space-export.zip -o wiki.pdf
weavon -f confluence storage-page.xml -t markdown -o page.md
```

### Google Docs HTML with `-f html`

In native mode, `-f html` automatically detects Google Docs HTML exports and Google Docs clipboard HTML (such as `.doc-content` and `docs-internal-guid-*` wrappers). It unwraps `google.com/url?q=` redirect links, converts inline CSS bold, italic, strikethrough, and monospace spans into semantic document markup, and rewrites generated heading anchors. Compatibility mode leaves the HTML untouched to match Pandoc 3.14.

```sh
weavon -f html google-doc-export.html -t markdown -o clean.md
```

## Project configuration with `weavon.yaml`

In native mode, Weavon searches for `weavon.yaml` and then `.weavon.yaml` starting in the input folder and walking up parent folders until it reaches `.git`, your home folder, or the filesystem root. Pass `--no-config` to ignore project files, `--config PATH` to load one explicit file, or `--print-config` to print each effective setting and where it came from.

Create a starter file with `weavon init`.

```yaml
from: markdown+x_crossref+x_diagrams
to: html
standalone: true
toc: true
number-sections: true
metadata:
  lang: en
profiles:
  web:
    to: html
    output-dir: site
    css:
      - assets/style.css
  pdf:
    to: pdf
    pdf-engine: embedded
    output-file: dist/guide.pdf
    variables:
      pdf-preset: report
  llm:
    to: llm-markdown
    clean: true
    main-content: true
    emit-llms-txt: true
```

Select a profile with `--profile NAME`. Profile keys override top-level keys, while `metadata` and `variables` merge entry by entry.

```sh
weavon build docs/ --profile web --trust-config
weavon --print-config --profile pdf
```

### Supported `weavon.yaml` keys

- Conversion settings (`from` or `reader`, `to` or `writer`, `standalone`, `output-file`, `output-dir`, `toc` or `table-of-contents`, `number-sections`, `citeproc`, `pdf-engine`, `columns`, `wrap`, `clean`, `main-content`, `base-url`, `diagnostics`, `filter-api`).
- Resources and filters (`template`, `css`, `include-in-header`, `csl`, `reference-doc`, `bibliography`, `filters`, `lua-filters`, `metadata`, `variables`).
- Batch and multi-target book builds (`title`, `author`, `chapters`, `targets`, `search`, `jobs`, `keep-going`, `emit-llms-txt`, `optimize-assets`, `max-image-width`). Each entry in `targets` accepts `output-file`, `preset` (`pdf-preset`), `standard` (`pdf-standard`), `css`, `search`, `template`, `reference-doc`, `toc`, and `number-sections`.
- Named profiles under `profiles`.

The `compat` key is rejected in `weavon.yaml` because Weavon chooses native or compatibility mode before reading configuration files. Use `--compat` or `WEAVON_COMPAT` instead.

### Trust boundary and `--trust-config`

Auto-discovered `weavon.yaml` files do not run programs or read and write external paths unless you pass `--trust-config` (or load the file explicitly with `--config PATH`). Without trust, Weavon skips these settings.

- Filters and engines (`filters`, `lua-filters`, and any `pdf-engine` other than `embedded`).
- File and output paths (`output-file`, `output-dir`, `reference-doc`, `csl`, `bibliography`, `template`, `css`, and `include-in-header`).
- Reader extensions and raw injection (`x_include` and `x_charts` in `from`, plus `variables.header-includes`, `variables.include-before`, and `variables.include-after`).
- Book and PDF limits (`pdf-css` in book builds, `variables.pdf-max-pages`, and `pdf-fallback` set to `fragment`).

In ordinary single-file conversions, `metadata.pdf-css` and `variables.pdf-css` are not stripped from an auto-discovered `weavon.yaml`, so pass `--sandbox` or `--no-config` when converting untrusted folders.

## Legacy JSON filter compatibility with `--filter-api`

In native mode, external JSON filters, WebAssembly filters, and `pandoc.utils.run_json_filter` receive `pandoc-api-version` 1.23.1.2 by default. To run legacy Pandoc 2 JSON filters that reject version 1.23 or `Figure` blocks, pass `--filter-api=1.22` on the command line or set `filter-api` to `"1.22"` in `weavon.yaml`.

```sh
weavon report.md --filter-api=1.22 --filter old-pandoc2-filter -o report.html
```

When `--filter-api=1.22` is active, Weavon writes `pandoc-api-version` 1.22.2.1 JSON, sets `PANDOC_API_VERSION=1.22.2.1` and `PANDOC_VERSION=2.19.2` for the filter process, and accepts both 1.22 and 1.23 filter output without emitting `I_FILTER_API`. Because Pandoc API 1.22 has no `Figure` block type, simple single-image `Figure` blocks downgrade losslessly into Pandoc 2 implicit figures and complex figures (multi-block figures, figure classes or extra attributes, separate figure and image identifiers, rich image descriptions, or short captions) downgrade one-way into `Div` containers with the `figure` class and caption blocks after the body, omitting short captions. Compatibility mode (`--compat=pandoc-3.14` or running as `pandoc`) rejects `--filter-api` as an unknown option to preserve Pandoc 3.14 parity.

## Native workflow subcommands

### `weavon merge`

`weavon merge` renders one document per row of a CSV, TSV, JSON, YAML, or XLSX dataset using a Mustache-style template, then converts every rendered document in parallel and writes files atomically into `--output-dir`.

Create `letter.md`.

```markdown
---
title: Invoice for {{customer}}
---

Hello {{customer}},

{{#if overdue}}
Your balance of ${{amount}} is overdue.
{{else}}
Thank you for keeping your account current.
{{/if}}

{{#each items}}
- {{name}} ({{qty}})
{{/each}}
```

Create `customers.json` with one object per recipient (including a nested `items` array for `{{#each items}}`).

```json
[
  {
    "customer": "Northwind Labs",
    "overdue": true,
    "amount": 420,
    "items": [
      { "name": "Annual plan", "qty": 1 },
      { "name": "Extra seats", "qty": 4 }
    ]
  }
]
```

Run the merge to generate one PDF per record.

```sh
weavon merge letter.md \
  --data customers.json \
  --output-dir out/ \
  --filename "{{customer | slug}}-{{@row}}.pdf" \
  --pdf-preset=letter
```

Supported template expressions cover four groups.

- Values and paths, including dot paths (`{{customer.name}}`), raw unescaped output (`{{{raw_html}}}`), parent hops (`{{../field}}`), and comments (`{{! note }}`).
- Loop helpers (`{{@index}}`, `{{@row}}`, `{{@first}}`, `{{@last}}`, `{{@count}}`, `{{@key}}`, and `{{slug}}`).
- Pipe filters (`slug`, `upper`, `lower`, and `trim`).
- Control flow with conditionals (`{{#if}}`, `{{#unless}}`, `{{else}}`) and repeating sections (`{{#each}}`).

Common CLI flags fall into three groups.

- Data selection (`--data-format`, `--sheet`, and `--range`).
- Conversion and PDF styling (`-f`, `-t`, `--pdf-engine`, `--pdf-preset`, `--pdf-standard`, `--template`, `--css`, and `-s`).
- Execution and reporting (`-j`, `--keep-going`, `--dry-run`, `--sandbox`, and `--json`).

### `weavon audit`

`weavon audit` reports elements that a target format drops, degrades, or flattens, with optional source locations (exact when the input reader records spans, approximate when inferred, or absent when no span is available). You can also emit the same report during a normal conversion with `--loss-report` (`human`, `json`, or `sarif`) and `--loss-report-file=PATH`.

```sh
# Print a human-readable loss report for converting Markdown to DOCX
weavon audit paper.md --to docx

# Fail CI in SARIF format if any content is dropped or degraded
weavon audit paper.md --to docx --format sarif --fail-on degraded > loss.sarif
```

Options are `-t` (`--to`, required), `-f` (`--from`), `--format` (`human`, `json`, `sarif`), `--fail-on` (`dropped`, `degraded`, `any`, `never`), `--track-changes` (`accept`, `reject`, `all`), and `--sandbox`.

### `weavon redact`

`weavon redact` removes personally identifiable information, API secrets, custom terms, regular expressions, document metadata, and embedded image metadata (EXIF, PNG text chunks, GIF comments).

```sh
# Scrub PII, secrets, and metadata, then re-check the emitted PDF for redacted tokens, profile matches, and metadata
weavon redact contract.docx \
  --profile all \
  --typed-placeholders \
  --verify \
  -o contract-redacted.pdf

# Preview redaction counts without writing an output file
weavon redact notes.md --profile pii --term "Project Falcon" --dry-run --report json
```

Options include `-f`, `-t`, `-o`, `--profile` (`pii`, `secrets`, `metadata`, `all`), `--scrub-metadata`, `--term`, `--terms-file`, `--pattern`, `--replacement`, `--ignore-case` (alias `--case-insensitive`), `--typed-placeholders`, `--report` (`text`, `json`), `--dry-run`, and `--verify`. `--verify` reads back the emitted output bytes and re-checks them for recognized redacted tokens, active profile detectors, and scrubbed metadata (including Word revisions and comments, PDF text and metadata surfaces, and image metadata chunks), so it cannot be combined with `--dry-run`.

### `weavon diff`

`weavon diff OLD NEW` compares two documents block by block and word by word across any supported input formats.

```sh
# Write Word tracked changes between two DOCX versions
weavon diff contract-v1.docx contract-v2.docx --author "Legal" --date 2026-12-06 -o redline.docx

# Write a PDF redline and print change counts to stderr
weavon diff old.md new.md --stats -o redline.pdf

# Write standalone HTML with <ins> and <del> tags
weavon diff old.md new.md -t html -s -o diff.html
```

Output formats (`-t` or inferred from `-o`) are `criticmarkup` (default), `html`, `markdown`, `docx`, `json`, and `pdf`. Additional options are `-f`, `--from-old`, `--from-new`, `--author`, `--date`, `--no-word-level`, `--stats`, `-s` (`--standalone`), and `-o`.

### `weavon fmt`

`weavon fmt` formats Markdown files into canonical form and compares the parsed document AST before and after formatting. If the formatted output would change the AST, `weavon fmt` refuses to write it.

```sh
# Check formatting in CI (exits 1 if any file would change)
weavon fmt --check docs/*.md

# Format files atomically in place with 100-column wrapping
weavon fmt --write --columns 100 --wrap auto docs/*.md
```

Options are `--check`, `-w` (`--write`, refuses symlinks), `--columns N`, and `--wrap` (`preserve`, `auto`, `none`).

### `weavon lint`

`weavon lint` checks accessibility and documentation quality rules on the document tree across all input formats, with exact source ranges for Markdown, CommonMark, LaTeX, HTML, and Typst. Nine rules (`W001` through `W008` and `W010`) run in the standalone CLI, and `W009` runs when known citation keys are supplied through the library API or `weavon lsp`.

| Rule | Check |
| --- | --- |
| `W001` | Skipped heading level (for example H1 followed by H3). |
| `W002` | Image missing alternative text. |
| `W003` | Link with empty link text. |
| `W004` | Duplicate element identifier. |
| `W005` | `#fragment` link with no matching target. |
| `W006` | Relative link or image pointing to a missing local file. |
| `W007` | Table with no header row. |
| `W008` | Unresolved cross-reference (`@fig:x`). |
| `W009` | Citation key missing from supplied bibliography keys (runs when known citations are supplied through the Rust API or `weavon lsp`, not the standalone CLI). |
| `W010` | Unquoted YAML front matter number such as `3.10` that YAML parses as `3.1`. |

```sh
# Lint docs and write SARIF 2.1.0 output for GitHub Code Scanning
weavon lint docs/*.md --diagnostics=sarif --disable W007 > lint.sarif
```

Options are `-f` (`--from`), `--diagnostics` (`human`, `json`, `sarif`), `--disable RULE[,RULE]`, `--no-check-files`, and `--fail-on` (`error`, `warning`, `never`, defaulting to `warning`).
