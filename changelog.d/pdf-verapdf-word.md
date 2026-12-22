### Added

- `--pdf-check` tests that the rows of each table span the same number of columns. A PDF that fails the test does not claim PDF/UA-1.
- The foot rows of a table repeat at the bottom of each page of the table, as the head rows repeat at the top.
- A PDF from a Word document shows the full headers and footers of each section, with their tables, pictures, text boxes and page numbers. It selects the header of the first page and of the even pages as the source tells.

### Fixed

- The rows of a tagged PDF table span the same number of columns, also when a source row is short, has empty cells, or is split across column bands.
- A table from a Word document shows only the borders and the fills of the source, and repeats only the rows that the source marks as header rows.
- The rows of a Word table keep the row heights and the empty paragraphs of the source. A row that does not fit on the page splits there, unless the source keeps the row together.
- Lists and indented paragraphs in a Word table cell keep their labels and indents.
- Word paragraphs with contextual spacing have no space between two paragraphs of the same style.
