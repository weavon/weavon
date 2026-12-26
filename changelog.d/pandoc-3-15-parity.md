### Changed

- Compat mode gives the output, the messages and the exit codes of Pandoc 3.15. It gave those of Pandoc 3.14 before.
- Each defaults file is read as YAML, also a file in JSON syntax. An error gives the file, the line and the column.
- A file error in compat mode prints one line with exit code 1. The prefix `pandoc:` and the call stack no longer appear.
- An output folder that exists stops chunked HTML with exit code 4. A `--syntax-definition` file that is not UTF-8 gives exit code 67 and the position of the first bad byte.
- `PANDOC_USER_DATA_DIR` names the user data folder. An empty value means that there is no user data folder.
- When `--title-prefix` occurs more than once, the last one applies. A `title-prefix` variable replaces it.
- The default CSL style, the Spanish locale and the default templates have the changes of Pandoc 3.15.

### Fixed

- `--sandbox` reads the file of `--epub-cover-image`, and it uses the date of the system or of `SOURCE_DATE_EPOCH`. In the sandbox, an EPUB stylesheet is read when `--epub-embed-font` names the same file.
- An input, an included file, a template or an image can be a `file:` URI with percent escapes.
- The LaTeX reader accepts more input, for example `\newcolumntype` and `tcolorbox` definitions in the body, `\newcommand` with a name in two braces, active characters, signs before a dimension, `\path`, `xltabular`, `\titleformat`, `\algnewcommand` and `cleveref` labels. `\rule` and `\centerline` inside a paragraph stay in the paragraph.
- The DOCX reader keeps the text direction of `w:dir` and `w:bdo` and reads `w:ruby`. It gives a warning when it skips content.
- The ODT reader keeps the spaces in inline code and in code blocks.
- PPTX output hides the slide of a heading with the class `hidden`, and the indents of ordered lists come from the reference document.
- The man and mdoc readers accept more input, for example a table with no `.TE`, `.ig` blocks and a `SYNOPSIS` section at the end of the file. Man and ms output changed for lists, table cells, table spans, header rows and notes.
- HTML, Markdown and LaTeX output keep a comment at the end of inline math and write math environments on their own lines.
- MediaWiki templates at the start of a table row, `include` directives of reStructuredText in nested folders, and implicit closing tags in `markdown_strict` give the document tree of Pandoc.
- A DocBook, JATS or FictionBook file with an end tag that does not match gives the position and the names of the two tags. An entity without a declaration gives its name and position. When the file has an external DTD, the entity gives no text.
- The metadata of reStructuredText, Org, Typst and txt2tags input has the order of Pandoc. Metadata options replace a value in its place. The DocBook reader keeps the copyright as text, and it reads the attributes of index terms.
- The XLSX reader shows numbers and dates in their number formats and reads charts as tables. The PPTX reader takes the bullets and the numbers of a list from the slide layout and the slide master.
- The DOCX reader finds the numbering that a list style defines and joins the paragraphs of a code block with a custom style. A paragraph whose numbering has no level continues the open list item.
- The RTF reader takes the list of a paragraph from its style and reads numbering groups that come before a paragraph.
- The mdoc reader keeps the words, the spaces and the punctuation of nested macros. The notebook reader removes the terminal colours of an error message.
- MediaWiki tables keep the text around a closing tag with no start tag, and an empty table has one empty row.
- MathML input keeps the `mathvariant` of letters and styles, and the letters of the mathematical alphabets.
- EPUB output keeps the sections of an EPUB or HTML input. OpenDocument output encodes the names of custom styles.
- Typst math puts the scripts of a relation above and below it. A symbol with an argument is an accent, a pair of delimiters or a function, as in Pandoc. The math spaces, the letters of the mathematical alphabets and the widths of `#h` have their TeX or Unicode forms. Parentheses can hold rows with alignment points, and an element with an empty body stays in the document.
- Text in the header row of a man or ms table is bold. With `--ascii`, man and ms output has a groff escape for each character outside ASCII.
- In a Markdown table caption, attributes directly after a span, a link or inline code belong to that element and not to the table.
- LaTeX output repeats the caption of a table with the class `repeat-caption` also when the caption is below the table.
- The server reads `metadata` as an object or as an array of pairs, and the first of two equal fields counts. It checks the type of each field that Pandoc checks, and the error text names the same field as Pandoc.

### Deprecated

- `weavon_core::Error::uncaught_io` returns the error as it is. Remove the call.
- Flat ODT output declares the MathML namespace before the attributes of a formula.
- In compat mode, a small column letter in a cell reference of an XLSX file gives the same column as in Pandoc.
- A `Div` and the heading that starts it become one section in linear time, also with many classes and attributes.
