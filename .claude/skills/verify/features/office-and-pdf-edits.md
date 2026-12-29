# Office and PDF edits

Weavon changes DOCX, XLSX, PPTX, and PDF files directly and keeps the parts that the edit does not name. Each edit writes a new file by default and leaves the input unchanged. An edit that fails writes no file.

## Sub-features

- `docx-replace` replaces text, and with `--track-changes` writes a tracked deletion and insertion with an author.
- `docx-comment` adds a Word comment to the matching text.
- `edit-in-place` replaces the input only with its current SHA-256 hash, and keeps an undo copy.
- `edit-batch` applies a list of operations, and writes no file when one operation fails.
- `xlsx-set-cell` changes one cell.
- `pptx-edit` replaces text on one slide and inserts a slide.
- `pdf-pages` merges, reorders, and rotates pages.
- `pdf-stamp` writes text on the pages.
- `pdf-redact` removes a term, and `verify-redaction` proves that the term is absent.
- `pdf-preflight` reports layout, font, and image defects of a PDF file and draws them on a page image.

## How to get to it (user POV)

- Run `weavon edit OPERATION FILE` with one of `replace-text`, `comment`, `set-cell`, or `insert-slide`, or run `weavon edit FILE --ops SPEC`.
- Run `weavon pdf OPERATION FILE` with one of `info`, `merge`, `reorder`, `rotate`, `stamp`, `redact`, or `verify-redaction`.
- Run `weavon check FILE.pdf` or `weavon check --preflight FILE.pdf --overlay DIR/`.

## Driving it with verify-weavon

Preconditions:

- `.claude/skills/verify/scripts/verify-weavon doctor` reports the path and version of the `weavon` program that you built.
- `doctor` reports a path for `pdftoppm`.

- **Run the Office suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive office-edit`. All 7 checks report `PASS`, and `<evidence-dir>/office-edit/` has `tracked-document.xml`, `comments.xml`, `in-place.txt`, and `deck.txt`.
- **Tracked replacement.** `weavon edit replace-text contract.docx --find '30 days' --replace '45 days' --track-changes --author QA -o tracked.docx` exits 0. Reading `tracked.docx` with `--track-changes=accept` gives the new text, and with `--track-changes=reject` gives the old text.
- **Edit in place.** The command exits 6 with `--in-place` and no `--expect-sha256`, and exits 4 with an old hash. With the current hash it exits 0 and writes `live.HASH.undo`, which equals the original file.
- **Batch.** `weavon edit contract.docx --ops - -o batch.docx` with one correct and one failing operation exits 4, names `Operation 2`, and writes no file.
- **Spreadsheet and slides.** `weavon read 'stock-new.xlsx#Stock/A2:B2'` prints the new cell value, and `weavon read 'deck-new.pptx#p2'` prints the inserted slide.
- **Run the PDF edit suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive pdf-edit`. All 6 checks report `PASS`, and `<evidence-dir>/pdf-edit/` has one PNG file for each rendered page.
- **Look at the rendered pages.** `rotated-1.png` is upright and `rotated-2.png` is turned 90 degrees clockwise. `stamped-1.png` shows `DRAFT` in the middle of the page. `redacted-1.png` shows a black box in place of `30 days`, and the text around the box is complete.
- **Redaction proof.** `weavon pdf verify-redaction redacted.pdf --term '30 days'` exits 0, and the same command on `contract.pdf` exits 4.

## Gotchas

- Repeating a PDF merge with identical output exits 0 and leaves the file untouched. A different result at the same path exits 4 and preserves the file.
- The operation comes before the file in `weavon edit replace-text FILE`. The other order exits 6.
- `weavon` does not write XLSX files from Markdown. The suite copies `conformance/fixtures/reader-baseline/xlsx-inline-cells.xlsx`.
- The overlay image of `--preflight` comes from Weavon. Use `pdftoppm` to judge a page, because Weavon can have the same fault when it writes and when it draws.
