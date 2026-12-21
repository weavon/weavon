### Fixed

- `weavon check --checks injection` limits the text and the glyph widths that the fonts of a PDF file keep. It reports an incomplete scan when a font passes a limit.
- `weavon extract`, the PDF compliance check, and the import of PDF pages apply the limits of font maps to the whole document.
