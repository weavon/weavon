### Added

- Record exact source spans in the readers for AsciiDoc, Djot, Pod, RTF, Jupyter notebooks, BibTeX, BibLaTeX, RIS, EndNote XML, DocBook, JATS, BITS and FB2. `weavon lint` and `weavon lsp` then give the line and the column of the headings, paragraphs, lists, code blocks, links and references of these formats.

### Fixed

- Write the same line breaks, attributes, notes, tables and definition lists as Pandoc in AsciiDoc, Djot, DocBook, JATS, TEI, FB2 and RTF.
- Read lists, code blocks, anchors, labels and table cells of AsciiDoc as Pandoc does.
- Read paragraphs, quotes, lists, attributes and automatic identifiers of Djot as Pandoc does.
- Read marks, headings, lists and code of RTF as Pandoc does.
- Read spaces, empty paragraphs and adjacent marks of DocBook, JATS and FB2 as Pandoc does.
- Use the record key of an EndNote XML reference as its identifier.
- Keep the time limit, the cancel request and the output limit in the readers and writers for AsciiDoc, Djot, RTF, Jupyter notebooks, BibTeX, DocBook, JATS, TEI and FB2, and the time limit in the reader for Pod.
