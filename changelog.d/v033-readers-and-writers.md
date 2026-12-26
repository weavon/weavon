### Fixed

- A PPTX output keeps the footnotes, images, code and nested tables of a table caption, and it keeps the alternative text of an image without a caption. `weavon audit -t pptx` no longer reports the footnote of a caption as lost.
- An RTF table cell keeps its footnotes, and an RST grid table keeps a table inside a cell.
- A chunked HTML output keeps the caption and the footer of a table that it splits.
- Read DOCX, ODT, PPTX and XLSX files whose XML parts use UTF-16 or ISO-8859-1.
- `--syntax-definition` accepts a file in UTF-16 or ISO-8859-1.
- Read block attributes on more than one line in Djot.
- Read a list marker alone between two HTML tags as text in Markdown.
- Read an emoji that a double-quoted YAML string writes as two `\u` escapes.
- `--bibliography`, `--csl` and `--citation-abbreviations` accept `file:` addresses and escaped paths.
- Read the locator words of a citation, such as `p.` or `ch.`, in the language of the document, as Pandoc 3.15 does.
- An EPUB 2 output with `--compat=pandoc` leaves out the attributes that EPUB 2 does not permit and stays well-formed.
- An EPUB 3 output has the property `svg` only on a page with an inline SVG image.
- A DOCX output with `dir: rtl` in compatibility mode writes right-to-left runs, also in footnotes.
- An ODT output with a subscript inside a superscript is valid, and formulas with tables and large brackets look correct.
