### Fixed

- `weavon.compat.convert_file` with no `format` picks the reader from the file extension with the table of the `weavon` command. For example, `page.1` is read as man, `a.lhs` as literate Haskell Markdown, and `a.ctx` as ConTeXt.
- `weavon.compat.convert_file` refuses a format with no reader, such as `pdf` or `doc`, with the message of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->, and does not try to decode the file first.
