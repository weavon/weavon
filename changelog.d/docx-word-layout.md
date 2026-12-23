### Fixed

- Break the line at a `w:br` outside a run when native mode reads a Word file. Weavon dropped the break and joined the two parts of the text.
- Read text and list labels in Symbol, Wingdings, Wingdings 2, Wingdings 3, and Webdings as the Unicode symbols that Word shows. A list label in a PDF takes the symbol from an installed font. When no font has it, the label takes the nearest symbol of the text font. A PDF of a Word file showed `?` for many of them.
- Match the symbols and the list bullets of Pandoc for these fonts in compat mode.
- Give the paragraphs of a table cell the spacing, the indents, and the text format of the table style when Weavon writes a PDF of a Word file.
- Put the text after a positional tab of a Word header or footer at the centre or the right of the PDF page.
- Keep the pictures, tables, text boxes, and group drawings of Word headers and footers in the layout model that the PDF writer reads.
- Give a table cell the fill, the lines, and the text format that its table style sets for the header row, the first and last rows and columns, and the bands, when Weavon writes a PDF of a Word file.
- Apply the table style to a Word table that has no `w:tblGrid` when Weavon writes a PDF.
- Keep the format of the paragraphs of a Word list or table cell that also has a paragraph with no text when Weavon writes a PDF. Each paragraph of such a list or cell lost its size, colour, spacing, and indents.
- Use the levels of `w:lvlOverride` for the labels and the indents of a Word list when Weavon writes a PDF.

### Deprecated

- `weavon_docx::word_fonts` is deprecated. The scene model holds the font of each run, and `weavon_docx::stored_page_count` gives the page count.
