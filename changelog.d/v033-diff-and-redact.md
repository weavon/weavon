### Fixed

- `weavon diff` shows Word changes in headers, footers, footnotes and metadata, and it counts a change in a text box one time.
- A document comparison marks an inserted or deleted table row as a row change.
- `weavon redact` names each file of an archive that it did not check, and it reports Word comments and tracked changes separately.
- `weavon redact` finds a value that the document writes with a no-break space, a no-break hyphen, a soft hyphen, a dash or curly quotation marks. Examples are `Mr. Smith` in a Markdown file, `John&nbsp;Smith` in an HTML file and `123-45-6789` with the no-break hyphens of Word. `--verify` finds such a value too. Before, the value stayed in the output and `--verify` printed `PASS`.
- `weavon redact` and `--verify` recognize a value split at a hyphen and a line break even when invisible characters surround the break.
- `weavon redact --verify` ignores deleted Word text, comments and removed metadata with fewer than three visible characters. A single visible character still works with `--term`.
- `weavon redact` uses less memory on long lines with Unicode spaces or percent escapes.
- `weavon redact` refuses an empty `--term` and a `--terms-file` that has no terms. Before, it changed nothing and `--verify` printed `PASS`.
- Read a PDF with comments or default filter parameters in an object stream.
