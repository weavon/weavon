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
- A DocBook, JATS or FictionBook file with an end tag that does not match gives the position and the names of the two tags.

### Deprecated

- `weavon_core::Error::uncaught_io` returns the error as it is. Remove the call.
