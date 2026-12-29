### Changed

- `weavon --help` shows examples. Use `weavon help all` for the full list and `weavon help old` for older command names.
- `weavon --help --json` adds a `tree` of available commands and keeps the `commands` array.
- Shell completion asks the installed program for commands, options and values.
- `weavon check --json` includes the schema name and version, findings and audit results.
- `weavon build --json` and `weavon merge --json` stop on the first error unless `--keep-going` is passed, matching runs without `--json`.
- Converting or extracting a scanned PDF with no extractable text and no OCR pack exits with code 4 both with and without `--json`. Mixed PDFs with text pages still convert and emit `W_PDF_SCANNED_PAGE_NEEDS_OCR` in both text and `--json` modes.
