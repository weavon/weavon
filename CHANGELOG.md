# Changelog

This file records each notable change to Weavon. The version numbers follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.3] - 2026-12-26

### Fixed

- Keep the same spaces and punctuation as Pandoc between adjacent citations that a CSL style writes as footnotes or superscripts.
- Apply the archive entry limit to the package that Weavon opens, and not to an archive inside that package.
- Ignore the archive comment when Weavon applies the archive entry limit.
- Store a new package part when its compressed form is above the compression ratio limit, so that Weavon can read the package that it writes.
- Refuse an archive whose ZIP64 end records are damaged, name more than one disk, or describe a different directory than the end record.
- The default style of an HTML book shows small capitals, and it puts a space between a section number and the text of the heading.
- A build that joins inputs reads the data of a chart from the folder of the input that has the chart, and it draws charts only for the inputs that set `x_charts`.
- A build that joins inputs and writes more than one output reads each input in its own format for each output.
- `weavon build` refuses to replace an output that you changed when the file `.weavon-generated` of the output folder is missing. Before, the build replaced the output. A folder that an earlier version made gets a new record one time, with a notice.
- `weavon build` reports an error when it cannot save the hash of an output during the build.
- Start the static Linux arm64 program on a kernel with large memory pages (`CONFIG_ARM64_64K_PAGES`).
- Build the `dist` profile in the Homebrew formula that compiles from source.
- Read a Markdown citation group as one text, so that a semicolon in a quotation, code, math, a link or a nested bracket does not split the group.
- Read a locator on the line after an author-in-text citation, and keep the space before a locator in the text of the citation.
- Read a citation key with paired braces, and read a citation after an emphasis or an ellipsis.
- With `autolink_bare_uris`, end a URI at the same bracket, punctuation mark or Unicode symbol as Pandoc.
- Read a citation in each level of deeply nested citation groups, and apply the limit on expanded text to nested author-in-text citations.
- Read link destinations, link titles, nested brackets, open emphasis and citation groups in less time.
- Join the text in an emphasis that opens with three marks and closes with one or two, for example `***a]*`, as Pandoc does.
- Read a CSL style whose document type declaration has a comment or an instruction as Pandoc reads it.
- With `--citeproc`, print the `year` of a BibTeX or BibLaTeX entry that is no date, for example `in press`, the range `1996_2004` or an empty text, as Pandoc prints it.
- Read an empty date field of a BibTeX or BibLaTeX entry, for example `date = {}`, as an empty date and not as a missing field, as Pandoc does.
- Read CSL styles with no space between two attributes, with a space after the slash of an empty element, or with CDATA in an entity as Pandoc reads them.
- Report every undefined entity of a CSL style in one error.
- The date labels of a Gantt chart do not overlap. A label without room is left out, and its grid line stays.
- A comparison shows a paragraph as new when it has almost no words in common with the paragraph in the same place of the other document.
- Join tracked changes, comments and link fields in a DOCX paragraph as Pandoc does with `--compat=pandoc`, at each depth of nesting. The runs in bold, italic and code text join as in Pandoc too.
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
- `--embed-resources` applies the resource limits, the time limit and a cancel to all of its work, also inside a long style sheet.
- `--compat=pandoc` writes the EPUB package metadata in the order of Pandoc. It reads the accessibility keys, the collection, the subject refinements, the creator roles, and the ONIX identifier types as Pandoc does.
- `--compat=pandoc` writes the EPUB title from a list of titles, the notes of the title page, the `abstract-title`, the `dir` attribute, and the citation CSS as Pandoc does.
- The links of an EPUB with `--id-prefix` equal the links of Pandoc in `--compat=pandoc`. Images in the title of an EPUB go into the package before the title is written.
- `--compat=pandoc` gives a file in an EPUB the media type of Pandoc when the file is not an image, audio, or video. A cover image whose size Pandoc does not find gets the size of Pandoc.
- The EPUB writers of native mode give books that EPUBCheck 5.4.0 accepts for raw HTML, attributes, identifiers, languages, and metadata that EPUB does not permit.
- A native EPUB 2 book shows math as SVG, because EPUB 2 has no MathML. It writes the numbers of a list that does not start at 1, the state of a task list, and the other elements of HTML5 with elements of XHTML 1.1.
- A native EPUB has no link to a page or an identifier that the book does not have, and Weavon reports each such link. A raw HTML link to a heading in another chapter goes to that chapter.
- A native EPUB shows the description of an image that Weavon cannot find. The navigation page shows the images of the headings.
- The stylesheet of a native EPUB brings the files of `url()` and `@import` into the book.
- A native EPUB has a fallback for each image type that a reading system can refuse, such as BMP and TIFF.
- The notes of a native EPUB title go after the title page. Each chapter page has the title of its first heading.
- A native OpenDocument file with `--toc` is valid for the ODF 1.3 schema.
- A figure of a native EPUB book shows the description of each missing image one time, and its caption keeps its attributes.
- A CommonMark format with `fenced_divs` and without `attributes` accepts the attributes of a fenced div on more than one line, as Pandoc does.
- Read each `outline`, `title`, `ownerName` and `dateModified` element of an OPML file at any place. A file without `opml` or `body`, with more than one top-level element, or with text before the first element keeps all of its outlines, as in Pandoc.
- PDF text keeps the parts of a character together by the rules of Unicode 16.0.
- PDF text in an Arabic font uses the isolated forms and the ligatures of the font.
- The HTML reader writes MathML that Pandoc does not read as the text of its elements, as Pandoc does.
- The HTML reader uses the `name` attribute as the identifier of each element that has no `id` attribute, as Pandoc does.
- The HTML reader reads the notes, lists, tables, headings, and code blocks of malformed pages as Pandoc does.
- The HTML reader keeps the alternative text of an image in a `code` element as code, and it reads a `style` element after white space as inline content with `raw_html`, as Pandoc does.
- The HTML reader reads the metadata of a page with an unfinished list one time.
- Give the headings of a PDF structure levels with no gap, so that a document with a skipped heading level can pass PDF/UA-1. The look of the headings stays the same.
- Use the title, the `alt` attribute or the caption of an image as its alternate text in a PDF when its other text has no visible character.
- Keep the alternate text of an image in OpenDocument files.
- Lay out the header and the footer of a sheet one time when their text has no page number.
- The PDF of the project templates `resume`, `slides` and `invoice` claims PDF/UA-1. Their sections start at heading level 1.
- Keep the ID of a JATS display equation, and keep the image or the text that `alternatives` supplies when it has no math.
- In compatibility mode, give JATS display equations the paragraphs and the wrapper that Pandoc gives them.
- Native JATS conversion keeps references in their original lists when generating a bibliography.
- The LaTeX reader gives an apostrophe for `\textquotesingle`, as Pandoc does.
- The time limit applies while the LaTeX reader reads a table.
- Read a LaTeX `description` with content before its first `\item`, such as `\tightlist`, as a `Div`, as Pandoc does. In a different list, leave out such a `description`, as Pandoc does.
- Read a LaTeX list or table that is not valid again as an unknown environment, and leave it out up to the first `\end` of its name, as Pandoc does.
- Count the notes, theorems, figures, tables and header identifiers of a LaTeX environment that the reader reads again one time.
- Stop at the time limit also while the LaTeX reader splits a long text into tokens and while it reads a long option.
- Write one space, not two, around an empty word in a standalone LaTeX document and in a Beamer frame.
- Write `\strut` before a line break after a note whose table ends in a cell with only code or no text.
- `weavon trust` on Linux reads the access control list of a program and of each folder of its path.
- `PolicyHost::entry_access` reads the access control list of the entry of the open folder on macOS and Linux.
- The live preview gives the correct source lines for a document with CRLF line ends.
- On Windows, `weavon lsp` keeps the folder of the workspace and the folders above it in their place while it runs.
- The language server reads each bibliography file in one pass, also when an entry has no closing brace.
- The language server sends no message after a change or a save of a document that is not open.
- The language server reads a document in Org, reStructuredText, AsciiDoc, MediaWiki or Djot when a line starts with a letter outside ASCII, for example `É`.
- A rename in the language server keeps the values of attributes, and changes an identifier from `id=name`.
- When the client opens a workspace through a symbolic link or a short Windows path, a definition in the language server gives the path that the client uses.
- `pandoc.scaffolding.Writer` handles options, separators, templates and errors as Pandoc does.
- A custom format can give its `Extensions` and `Template` as functions.
- A template that a Lua script fills keeps its line breaks and indentation.
- A classic custom writer gets the format of raw text in lower case.
- `pandoc.write_classic` appends the result of `Doc` to a `body` of the metadata or of the variables.
- A custom format with a large `Extensions` table loads faster, and the time limit applies while it loads.
- A custom reader or writer that reaches the step limit gives the exit code 83, as a filter does.
- The run limits of a Lua script and the captures of LPeg stay in force when the script changes metatables with the `debug` library.
- An argument error of a `pandoc.List` function now names the function and the line of the filter, as in Pandoc.
- The traceback of a filter that sets a read-only property, or that sets an attribute to a wrong value, now has the frames that Pandoc shows.
- In Lua filters, `element:walk()` without a filter returns the element.
- `pandoc.walk_block` and `pandoc.walk_inline` accept the same values as Pandoc, for example a string or a list of inlines.
- When a filter function inside `walk` returns a wrong value, the error is a `PandocError` object, as in Pandoc.
- `pandoc.template.default()` without a format uses the global `FORMAT`.
- `pandoc.json.encode` checks the result of a `__tojson` metamethod and writes it in the normal form of Pandoc. Its errors tell where the wrong value is.
- `pandoc.WriterOptions` fills in the default URL when `html_math_method` is `mathjax`, `katex` or `webtex` without a URL.
- In restricted and sandboxed mode, `pandoc.List` keeps a protected metatable and gives the error of `setmetatable`.
- In restricted and sandboxed mode, an argument error of a `pandoc.List` function also names the function when `pcall` starts it.
- The `..` operator of a `pandoc.List` reads the length of each list one time, before it copies the items, as in Pandoc.
- The `pandoc.List` functions `find`, `find_if` and `includes` accept each start position.
- `pandoc.json.encode` counts its working memory and the digits that it writes toward the limits of a filter.
- The Markdown reader removes the leading spaces of a lazy block quote line, as Pandoc does.
- The Markdown reader ends a table cell, a heading, and other one-line texts at a block tag such as `<div>`, as Pandoc does.
- The Markdown reader keeps the folders of `\graphicspath` in a title, an author, a date, a table cell, a line block, and a definition term, also after a raw TeX block, as Pandoc does.
- The Markdown reader ends a one-line text at a raw TeX block, such as `\section{x}` of any length, as Pandoc does.
- The Markdown reader reads `\par` as a raw block that ends the text before it, as Pandoc does.
- The Markdown reader ends a raw TeX block before an unknown command that has text after it on its line, as Pandoc does.
- The Markdown reader reads `\hl{x}` as inline text at the start of a paragraph, as Pandoc does.
- The Markdown reader no longer reads a bracket in a code span as the end of a link in a one-line text.
- The Markdown reader stops at the deadline while it searches for block tags and reads raw TeX or long paragraphs.
- The LaTeX reader stops at the deadline and at a cancellation while it reads. The raw TeX of a Markdown document has the deadline, the cancellation, and the limits of its conversion.
- The `plain` writer converts inline math as Pandoc does. For example, `$x_{\mathit{1}}$` is now `x₁` and not `x¹`.
- The HTML, ODT, DocBook, and JATS readers write the TeX that Pandoc writes for MathML scripts before and after a base, actions, labelled rows, empty rows, and error elements.
- The same readers write `\left`, `\middle`, and `\right` for MathML fences where Pandoc does. A fence in a script has none of them, and a fence around a table gets a matrix environment such as `pmatrix`.
- The ODT, DocBook, and JATS readers keep a MathML formula without content as an empty formula, as Pandoc does.
- The DocBook and JATS readers get the math type from the element around the MathML formula, and not from its `display` attribute. The DocBook reader reads a `math` element outside an equation as text, as Pandoc does.
- The HTML reader counts one nesting level for each MathML element, and it no longer drops a formula at the nesting limit.
- The HTML reader applies the deadline, the cancellation, and the XML memory limit to MathML, and the deadline to long elements.
- An edit in place in `weavon mcp` reads the source again after it writes the undo copy. When a different program changed the file before that read, or put a symbolic link in its place, Weavon refuses the edit and keeps the file of the other program.
- On Unix, an edit in place in `weavon mcp` syncs the folder after it writes the undo copy and after it replaces the file. When the permissions or the file system do not allow this sync, the edit continues without it.
- On Unix, `weavon mcp` refuses an edit in place when a symbolic link takes the place of the folder of the file before the edit replaces the file.
- `weavon mcp --root DIR` refuses a symbolic link that takes the place of a file during a read. On Linux and macOS, it also refuses a symbolic link or a different folder that takes the place of a folder during a call of `find`, `read` or `edit`.
- On Linux and macOS, the tool `edit` makes its temporary file, its undo copy and its lock in the folder that it opened at the start of the edit. When that folder is no longer at its path, `edit` refuses the edit.
- On Linux and macOS, `weavon mcp --root DIR` gives access only to the folder that was the root when the server started. When a different folder takes its place, or the place of a folder above it, the tools refuse each file path until the first folder is back in its place or you start the server again. The server also refuses to start when `DIR` is not a folder.
- `--metadata-file` now gives the error of Pandoc for a file whose first YAML document is empty and has another document after it. The error of a file that is not a YAML object names line 1, column 1, as Pandoc does.
- Native ODT output does not write an empty country for a document language that has no region.
- The hint for a missing input file gives the folder as you typed it. On Windows, `weavon check notes/sorce.md` now names `notes/source.md` and not `notes\source.md`.
- Keep each image of an OpenDocument text file in native conversions to Word, EPUB, and other formats that embed images.
- Stop with an error when an image of an OpenDocument text file is over an archive limit, as the Word reader does.
- Keep each property that an OpenDocument style gets from its parents, and resolve the styles faster.
- Keep paragraph breaks between the lines of OpenDocument text boxes in native conversions. In compatibility mode, omit plain text boxes and keep the captioned image of a text box as Pandoc does.
- Convert a workbook with many print areas, or with fills in many columns, in much less time and memory.
- Keep the text of a merged range on its own page when a sheet prints on more than one page.
- Read a long chain of nested Word comments in time that grows with the number of comments.
- Share one drawing limit between all pages of a workbook. A workbook above the limit gives an error that names the sheet.
- Check the depth of nested blocks before a table caption or a similar part becomes inline text.
- Keep the text of Word comments when the reader extension `docx+styles` is on.
- Keep the text of quotes, lists, headings, code, and tables in a Word comment.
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
- Use the colours of the selected highlight style or theme file in ANSI output. The writer used the `pygments` colours for each style.
- Give a warning and plain code for `--syntax-highlighting=idiomatic` in ANSI output, as Pandoc does.
- Find the highlight language of a class that is a file name extension, as Pandoc does. For example, `htm`, `inc` and `tmac` now name a language, and `man` and `wiki` do not.
- Highlighted YAML code gives the same tokens as Pandoc for keys, plain text, quoted scalars, block scalars and flow collections. Highlighted Lua code gives the same tokens for blocks, local variables, open strings and invalid operators.
- Highlighted C, C++ and Objective-C code gives the same tokens as Pandoc for macro definitions, attributes, number suffixes, escape sequences and format strings. Highlighted Python code gives the same tokens for string prefixes, replacement fields, docstrings and number suffixes. Highlighted CSS code gives the same tokens for functions, media queries and nested rules.
- Highlighted Markdown code gives the same tokens as Pandoc for lists, tables, block quotes, links and fenced code blocks of each embedded language. Highlighted HTML and Vue code gives the same tokens for the names of elements and attributes.
- Highlighted LaTeX code gives the same tokens as Pandoc for tables, text in formulas, listings and `minted` code in each language.
- Highlighted Ruby and RHTML code gives the same tokens as Pandoc for heredocs, member names, operators and `%` literals. Highlighted C and C++ code between `#if 0` and `#endif` is a comment.
- Highlighted Bash, JavaScript, TOML and XML code gives the same tokens as Pandoc for arithmetic, quoted patterns, function names, quoted table keys and entity values.
- Highlight Log File and AsciiDoc code in much less time. The tokens stay the same.
- Highlight long lines of code in less time, and stop at the time limit also inside a line.
- Highlight CSV code, and code of a syntax file with many patterns or with nested repetitions, in less time and with less memory. The tokens stay the same.
- Highlight long lines of code with the dynamic patterns of a syntax file in the same time as with its static patterns.
- Highlight long lines of code with the dynamic patterns of a syntax file to the end of the line, as Pandoc does.
- Highlight malformed CSV code as Pandoc does.
- Highlight the first code block of a document in much less time, for example C++, JavaScript, TypeScript and Java code.
- The LaTeX reader handles incomplete commands as Pandoc does. An option without its `]` is text, or an error for a command that needs its argument. A footnote or a definition without its `}` stops with the error message of Pandoc. An accent command without an argument, such as `\H` or `\'`, gives its mark.
- The LaTeX reader keeps the spaces at the ends of a citation option such as `\cite[see ]{key}`, as Pandoc does.
- The LaTeX reader keeps the text after a `[` without its `]` that follows `\\`, `\par` or `\item`, as Pandoc does.
- The LaTeX reader pairs the braces of `$` math only, and reads a `$$` without its end in the same group as empty math, as Pandoc does.
- Read LaTeX options in less time, and read an option of each length in `\cites`, as Pandoc does.
- The LaTeX reader looks for the end of an option, a group and a formula only in the branch that a conditional chooses, as Pandoc does.
- The LaTeX reader ends a conditional at its `\fi` when a command such as `\ifthenelse` or `\ifpdf` comes before the `\fi`, as Pandoc does.
- The LaTeX reader reads a `(...)` note of `\cites` as inlines without a length limit, and gives the source text of a citation without repeated letters, as Pandoc does.
- The LaTeX reader keeps an open `[` after `\begin{otherlanguage}` as text, and does not expand a macro with an optional argument before an open `[`, as Pandoc does.
- The LaTeX reader reports a `}` without its `{` in `$` math, as Pandoc does. In a figure it leaves out the figure and reads the text after it. It also reads a `$$` without its end before a macro as empty math.
- The LaTeX reader reads a blank line after the option of `\\` as a part of the line break, as Pandoc does.
- The LaTeX reader applies the conditional of a macro such as `\def\t{\iftrue}` in an option, as Pandoc does.
- The LaTeX reader reads `\ifthenelse` and `\ifpdf` as commands also after many `\newif` definitions, as Pandoc does.
- A character after an option that ends in a branch of a conditional is no longer a citation key, as in Pandoc.
- The LaTeX reader looks for the end of `$` math in macros in less time, and stops at the time limit also inside a paragraph.
- The LaTeX reader reads the next argument when a `\fi` or an `\else` comes after an option, as in `\cite[\iftrue a ] \fi {k}`. An error in such a command has the position that Pandoc gives.
- The LaTeX reader counts a macro such as `\def\t{\iffalse}` as a conditional in a branch that it skips, as Pandoc does.
- The LaTeX reader reads a `\fi` in the text of a `\verb` in a skipped branch, as Pandoc does.
- The LaTeX reader reads macros that open conditionals in less time, and stops at the time limit also before the first step.
- The LaTeX reader uses each `\fi` for one conditional only, and keeps a conditional that starts in a skipped branch, as Pandoc does.
- The LaTeX reader reads a word with letters outside ASCII in the text of a `\verb`, and an error after it has the position that Pandoc gives.
- The LaTeX reader stops at the time limit also inside a long option.
- Read page locators in BibLaTeX citation suffixes as Pandoc does. This includes roman numerals with other text, locators after `;`, and labels in formatted text. Remove one leading punctuation character and all braces from the suffix.
- Select Babel names from language tags as Pandoc does, for example `en_GB`, `zh-Hant-HK` and `en-US-u-co-phonebk`.
- Write Beamer frames as Pandoc does when a div starts with a heading, holds a rule or changes the list steps.
- Give a frame the option `fragile` when it holds code, also in a title or a note.
- Write tables with no rows, no columns or a caption without text, and line breaks in table cells, as Pandoc writes them.
- Split emphasis at a note with more than one paragraph also in headings, table cells and line blocks.
- Write code at the end of a note, and code after a note in a note, as Pandoc writes it.
- Write headings that hold notes, and lists in definitions, as Pandoc writes them.
- Write the text of an Org link with all its spaces, also at its ends.
- Write each block of a caption in Org output, not only its first block.
- Give an Org code block with the class `numberLines` the same language as Pandoc gives it.
- Write the name, the attributes and the other classes of an Org drawer or admonition block when its Div has more than one class.
- Keep Org list items together or apart as Pandoc does when an item is empty or starts with a list.
- Number the notes inside Org notes in the same order as Pandoc.
- Write empty Org table rows, and the caption of a table without columns.
- End the result of `pandoc.write` for Org without a line break when the text ends with plain text, a raw block or a notebook result, as Pandoc does.
- Write `man` and `ms` output that matches Pandoc for blocks in table cells, table captions, nested lists, nested font styles, notes, line wrapping and the space at the end of a sentence.
- Write `rst` output that matches Pandoc for blocks in table cells, column widths, column and row spans, nested lists, headings in other blocks, nested inline markup, notes, reference links, images and the title block.
- Write one line for each row of an `rst` table that has no columns, as Pandoc does.
- Apply the output size limit and the time limit to `man`, `ms` and `rst` output, also in tables and in nested inline markup.
- Count an `rst` table as two levels of the nesting depth limit.
- Read `#h(1em)` in a Typst equation as a space, and bare names such as `arrow` as their commands, as Pandoc does.
- Write the TeX of Typst operators, relations, brackets, texts, accents, limits and nested fractions with the same spaces and braces as Pandoc.
- Read Typst equations with more than one row or column as Pandoc reads them, also with a line break at the end.
- Join the numbers of a Typst code block as text, and compare Typst types, arrays and dictionaries by value.
- Keep the next lines of a Typst list item in the item when they have a larger indent than its marker.
- Keep a Typst paragraph in one piece when a line in it holds only a comment, and start a new paragraph between two files or content blocks that end with a line break.
- Join the arrays that a Typst loop gives into one array, and write an array or a dictionary in the text as Pandoc does.
- Keep the text that a Typst loop joins as text, so that `len` and `type` give the results that Pandoc gives. Insert `none` when `insert` gets no value.
- Compare Typst values of different types as not equal, and round to zero digits as an integer.
- Escape Jira characters, emoticons and citation marks by the text on both sides of them, as Pandoc does. This includes inline code and link labels.
- Write Jira links, image descriptions, panels, nested lists, tables and notes as Pandoc writes them.
- Keep the blank lines between MediaWiki blocks as Pandoc does, and add no line break after `<references />` or after a last block of plain text, code or a quotation.
- Write the classes of a MediaWiki image, and select the first class that names a highlight language.
- Escape only `**`, `//` and `__` in DokuWiki text, also in text that holds an address.
- Write the second line break before a list in a definition in a DokuWiki table cell.
- Write DokuWiki figure captions, line breaks in cells and `<WRAP>` items as Pandoc writes them.
- Read centered, colored and commented TikiWiki text, `~hs~` and character codes such as `~65~` as Pandoc reads them.
- Read the attributes of a TikiWiki `{img}` tag as Pandoc reads them.
- Write nested DokuWiki, MediaWiki, XWiki and ZimWiki lists in less time, and check the size of the output while Weavon writes each list.
- Report the error text and the position of Pandoc for YAML metadata that is not valid.
- Read YAML metadata with a value whose anchor and tag are on separate lines, and with an anchor name that has a Unicode space.
- Refuse a tab between a YAML indicator and a block collection, and a key of more than one line in a flow sequence, as Pandoc does.
- Report a collection as a YAML key when an alias in the key names an anchor of a later position in the same key.
- Count the tags and the inner anchor names of a YAML node that an alias copies, as Pandoc does, and limit the size of the report of YAML errors.
- Write the same line breaks, attributes, notes, tables and definition lists as Pandoc in AsciiDoc, Djot, DocBook, JATS, TEI, FB2 and RTF.
- Read lists, code blocks, anchors, labels and table cells of AsciiDoc as Pandoc does.
- Read paragraphs, quotes, lists, attributes and automatic identifiers of Djot as Pandoc does.
- Read marks, headings, lists and code of RTF as Pandoc does.
- Read spaces, empty paragraphs and adjacent marks of DocBook, JATS and FB2 as Pandoc does.
- Use the record key of an EndNote XML reference as its identifier.
- Keep the time limit, the cancel request and the output limit in the readers and writers for AsciiDoc, Djot, RTF, Jupyter notebooks, BibTeX, DocBook, JATS, TEI and FB2, and the time limit in the reader for Pod.
- Refuse a PDF/A-2 file with an annotation appearance that the standard does not permit.
- Check each part of a long object in a PDF/A file, so a valid file no longer fails with `pdf.limits`.
- Write a PDF for a document with many links.
- A PDF with `--pdf-prepend` or `--pdf-append` pages keeps the structure tags of each file in page order, and it claims PDF/UA-1 when each file claims it. The warning `W_PDF_ASSEMBLY_UNTAGGED` names a file that does not claim it, and `--pdf-standard=pdfua-1` gives an error only for such a file.
- A PDF with `--pdf-prepend` or `--pdf-append` pages claims PDF/A-2 only when each file claims it and the combined file passes the built-in check. The warning `W_PDF_ASSEMBLY_NON_PDFA` names a file that does not claim it, and an explicit `--pdf-standard=pdfa-2u` or `--pdf-standard=pdfa-2b` gives an error.
- `--pdf-check=pdfua-1` reads the marked content of the form XObjects that a page draws, and it needs a structure tag for each visible annotation.
- `--pdf-check=pdfa-2u` and `--pdf-check=pdfa-2b` check the flags and the appearance of each annotation. They also check that each XMP property belongs to a schema and has a value of the correct type, and that each extension schema has a full description.
- `--pdf-check=pdfa-2u` and `--pdf-check=pdfa-2b` check the transfer functions, the halftones, the blend modes and the rendering intents. They also refuse an image with interpolation, a form with PostScript and metadata of an image that is not valid.
- `--pdf-check` refuses XMP metadata with a document type, with a character data section or with a form that is not valid RDF.
- A change to a PDF keeps a valid PDF/A-2a claim.
- `weavon redact --verify` finds a term in the XMP metadata when a line break element or a block element divides it.
- In a PDF, a link to the identifier of a code block goes to the code block, also in a table cell.
- Tag the heading of a table of contents, a list of figures and a list of tables as a caption in a PDF. PDF/UA-1 permits only entries, lists and a caption in these lists, and the heading was a paragraph. `--pdf-check` now checks this rule and names each element that does not agree with it.
- `weavon pdf fill` keeps PDF/A and PDF/UA-1 in a file that claims them. Each new value shows in an embedded font.
- `weavon pdf fill --flatten` keeps each value of a tagged form in a `Form` structure element with the role, the state and the name of the field.
- `weavon pdf fill --flatten` shows a password field as asterisks in an embedded font, and no character of the password stays in the file.
- A wrapped value in the font that `weavon pdf fill` adds shows a space between the words of a line.
- `--pdf-check` also checks the fonts of form fields and other annotations.
- Keep the size of a heading in a PDF between 4 pt and 96 pt, the range of the body text, when a style sheet asks for a different size. The line height of a heading has limits too. A heading with `font-size: 0` had no size in the PDF, and one with `line-height: 0` covered the text below it.
- Place a PDF page when its Flate data has no zlib header.
- Keep each entry after a dictionary that ends with one `>` when a PDF page is placed.
- Place pages of a PDF file whose cross-reference stream or object streams use LZW, ASCII or run-length filters, or a predictor in an object stream.
- Stop in the middle of a long paragraph when the deadline passes or the conversion is cancelled.
- The embedded PDF engine gives the warning `W_PDF_MATH_TAG_IGNORED` for a formula with a `\tag`. Before, the PDF did not show the tag and the program gave no message.
- Read PDF streams that use a TIFF predictor with components of 1, 2 or 4 bits, or a PNG predictor with pixels of 12, 20 or 28 bits.
- A PDF that `weavon redact` or `weavon pdf redact` writes keeps PDF/UA-1. The boxes over the removed areas are artifacts, and a figure or a formula that loses its description gets the description `Redacted`.
- `weavon pdf redact --rect` also removes the description of a picture or a drawing that it removes.
- `weavon redact --term` and `weavon pdf redact --term` accept a term that is also in the license text of an embedded font. They remove the names of that font and keep its glyphs.
- `weavon redact` also finds a match in the form fields, the annotations, the marked content, the metadata, the names, the scripts, the XFA form, the attached text files and the comments of a PDF, and removes it from each of these places. It writes no file when a match remains, and it names each attached file that is not text.
- `weavon redact` and `weavon pdf redact` remove a term from each property list of the page content and from each name that is not a word of the PDF syntax, such as the name of an image or of a font.
- `weavon redact` and `weavon pdf redact` remove a date, a language or a typed XMP property when a part of it matches a term. The metadata stays valid.
- `weavon redact` removes the comments and the Exif, XMP, Photoshop and ICC segments of each JPEG image in a PDF. It also removes the comments and the metadata boxes of each JPEG 2000 image.
- `weavon redact --verify` and `weavon pdf verify-redaction` read each stream, name and comment of a PDF, and they read the XMP metadata with and without its comments.
- `weavon redact` and `weavon pdf redact` find a term in the XMP metadata when a comment divides it, and they remove each comment that holds a term.
- `weavon redact` and `weavon pdf redact` find a term in an XFA form or a rich text when a tag for bold, italic or another style divides it.
- `weavon redact` and `weavon pdf redact` give new names in one pass when many names of a PDF hold a term.
- `weavon redact` and `weavon pdf redact` read each part of a JPEG and of a JPEG 2000 image, also in an inline image. They write no file when a match remains in a JPEG 2000 image.
- `weavon redact --scrub-metadata` also empties the metadata of each page, form, image and font of a PDF, and `--verify` reads them.
- `weavon redact` and `weavon pdf redact` find a term that a comment or an inline element of HTML divides in rich text, metadata and binary data.
- `weavon pdf verify-redaction` tells you that the space of a removed text can keep its width, and that the check does not read text in the pixels of an image.
- `weavon pdf merge` keeps a PDF/A or PDF/UA claim only when each source makes the claim and the merged file passes the built-in check.
- `weavon redact` keeps the PDF/A claim of a PDF when it removes the metadata.
- `weavon pdf extract`, `weavon pdf reorder` and `weavon pdf merge` remove the PDF/UA-1 claim when the new page list breaks a rule of PDF/UA-1, for example when the first heading is not at level 1. A message gives the reason.
- `weavon pdf fill`, `weavon pdf stamp`, `weavon pdf redact` and `weavon redact` remove a PDF/A-2 or PDF/UA-1 claim that the edit breaks, for example when a redaction removes the whole title. A message gives the reason.
- `weavon pdf set-info`, `weavon pdf rotate`, `weavon pdf crop`, `weavon pdf optimize` and `weavon pdf repair` also remove a PDF/A-2 or PDF/UA-1 claim that the new file does not satisfy.
- Each `weavon pdf` command removes the name of a standard from XMP metadata that has no valid claim, for example metadata with a document type or with two parts of PDF/A.
- The PDF/A-2 check also reads the filters and the metadata of each object, the entries of the catalog and the header of each JPEG 2000 image. It permits the filter `/Crypt` only with the name `/Identity`.
- The PDF/UA-1 check also reads the language of the document, of each structure element and of each marked content, also in appearances and glyphs. It follows the complete `/RoleMap`.
- Each `weavon pdf` command keeps a claim of PDF/A-2a only for a tagged file.
- A new PDF has the PDF/UA-1 claim only when the `lang` of the document is a language tag.
- The rows of a tagged PDF table span the same number of columns, also when a source row is short, has empty cells, or is split across column bands.
- A table from a Word document shows only the borders and the fills of the source, and repeats only the rows that the source marks as header rows.
- The rows of a Word table keep the row heights and the empty paragraphs of the source. A row that does not fit on the page splits there, unless the source keeps the row together.
- Lists and indented paragraphs in a Word table cell keep their labels and indents.
- Word paragraphs with contextual spacing have no space between two paragraphs of the same style.
- Accept a valid bag whose tar headers have a path that stops before its last letters.
- Refuse a tar header path that stops before the name field is full.
- Accept a quiz that has the name of a YAML tag line in a title or a comment.
- Refuse a certificate that has a name which is not text.
- WebAssembly format plugin packs check remaining host fuel directly and return a limit error instead of trapping on large or complex inputs.
- The program gives the deprecation warning for `markdown_github` one time, before it opens the input, as Pandoc does.
- Standalone XML output ends with a line feed, as in Pandoc.
- The program reads the files of `--syntax-definition` one time when the document has no code to highlight.
- The C library checks the length of an input before it uses the buffer. A length above the limit gives `WEAVON_ERR_INVALID_ARG`.
- Count a match next to a markup of a PDF text one time in the report of `weavon redact`.
- Redact a match in the names of a color profile of a JPEG 2000 image. Before, `weavon redact` stopped with an error for such a file.
- Find a match in PDF metadata that a style tag divides.
- `weavon check --sandbox` reads no file that the document includes. The error of an include that fails gives its code, for example `E_INCLUDE_READ`.
- `weavon check --sandbox` reads `FILE` and the files of `--source`, `--trust`, and `--signing-key` only from the current folder. The same rule applies to the folder of `--data-dir`, to a font file of `-V` or `-M`, and to a Lua script of `-f` or `-t`.
- `weavon check --sandbox` does not read the default user data folder or the folders of `PANDOC_DATA_DIRS`. To use font packs, give `--data-dir` a folder in the current folder.
- `weavon check --sandbox` uses no installed plugin pack, and no command uses the installed OCR pack with `--sandbox`.
- `weavon scan` reads the text of a PDF stream with a PNG predictor for each number of color components and for 1, 2, 4, 8 and 16 bits per component.
- `weavon scan` applies the predictor of a PDF stream to the filter that its parameters belong to, and also reads the short name `/DP` of the parameters.
- `weavon scan` reads a PDF file with the predictor and without it when viewers do not agree about the predictor.
- `weavon scan` also reads the short name `/F` of the filters of a PDF stream.
- `weavon scan` reads a PDF object stream that needs an object of a different object stream, and reports an incomplete scan when it cannot read an object stream.
- `weavon scan` uses the cross-reference data of a PDF file to select the objects of an object stream, and reports an incomplete scan when the file has no such data and viewers do not agree about the copy of an object.
- `weavon scan` gives its two readings of a PDF file the same limits.
- `weavon scan` reads an object that the cross-reference data of a PDF file marks as free when a page still refers to the object.
- `Document.parse` of the Node.js addon takes the same options as the WebAssembly module.
- An error of a `progress` callback does not change the `CancelToken` of the caller.
- `Document.toFormat` and `Document.to_format` write the metadata of a standalone `native`, `xml` or `llm-markdown` output.
- A `SOURCE_DATE_EPOCH` option gives a standalone LaTeX output its trailer identifier.
- `formatsAsync` works without an argument on the WebAssembly module.
- A stopped call on a Python `Document` releases the document.
- `weavon pdf sign` accepts an ECDSA certificate that stores its public key in the compressed form, and the signature check reads such a certificate.
- Keep each drawn math symbol, such as the gradient sign, in the text that a PDF reader extracts from an embedded PDF.
- Keep the kerning between two words of one line that use different fonts in an embedded PDF.
- Read the full width of an `/ActualText` span that has more than one string, so that the text after the span gets no wrong space.
- Keep emphasis marks that are characters, such as `※`, free of the line above in an embedded PDF.
- The rules of a named `@page` win over `@page :left`, `@page :right` and `@page :first` for the margin boxes, as they do for the margins. A cover page with `content: none` shows no page number from `@page :right`.
- `@page :nth(An+B of name)` sets the page size and the margins.
- Accept a long Typst book that uses a template. The Typst reader applies fixed limits to the texts, arrays and dictionaries that a document makes.
- The Typst reader reads a standalone Typst file with an author again, also a file that Weavon or Pandoc wrote. It supports the method `has` of a content value for the fields `body`, `children` and `text`, and the field `text` of raw text.
- `weavon build` runs one build at a time in an output folder. A second build of the same folder waits for the first one.
- `weavon build` finishes the work of a build that stopped in the middle. The next build knows each file that the stopped build wrote, and it removes the temporary files.
- A new version of an output file keeps the access mode of the old file. An output with a long file name no longer gives an error.
- `weavon build` uses `SOURCE_DATE_EPOCH` also for a project with no trust record.
- A preview page that does not read its updates no longer delays the other pages of `weavon preview`.
- `weavon preview` no longer stops when a pipe or a device takes the place of the previewed file. The page shows the error, and it shows the document again after the next change of the file.
- `weavon preview` answers a page only when the page comes from the same address and port. A page of a different local port gets the status 403.
- `weavon preview` stays available when many clients open a connection and do not send a complete request. It closes such a client after two seconds.
- `weavon preview` gives the place of a closed page to the next page at once. Before, a page could get the status 503 after some fast reloads.
- `weavon preview` sends a scroll or cursor position from a WebSocket client to the other clients only when the message is valid JSON with a valid line number.
- `weavon /dev/stdin < FILE` gives the same output as `weavon - < FILE` on macOS. Before, the output was empty. Commands with more than one output, and paths such as `/dev/fd/3`, are also correct.
- A command with more than one output that must read a pipe such as `/dev/stdin` two times now stops with an error that asks for a file. Standard input as `-` gives the same error.
- With `--compat=pandoc`, the program ends with exit code 1 when the reader of its output closes the pipe, as Pandoc does.
- `weavon diff` shows Word changes in headers, footers, footnotes and metadata, and it counts a change in a text box one time.
- A document comparison marks an inserted or deleted table row as a row change.
- `weavon redact` names each file of an archive that it did not check, and it reports Word comments and tracked changes separately.
- `weavon redact` finds a value that the document writes with a no-break space, a no-break hyphen, a soft hyphen, a dash or curly quotation marks. Examples are `Mr. Smith` in a Markdown file, `John&nbsp;Smith` in an HTML file and `123-45-6789` with the no-break hyphens of Word. `--verify` finds such a value too. Before, the value stayed in the output and `--verify` printed `PASS`.
- `weavon redact` and `--verify` recognize a value split at a hyphen and a line break even when invisible characters surround the break.
- `weavon redact --verify` ignores deleted Word text, comments and removed metadata with fewer than three visible characters. A single visible character still works with `--term`.
- `weavon redact` uses less memory on long lines with Unicode spaces or percent escapes.
- `weavon redact` refuses an empty `--term` and a `--terms-file` that has no terms. Before, it changed nothing and `--verify` printed `PASS`.
- Read a PDF with comments or default filter parameters in an object stream.
- Read `\resizebox`, `\scalebox`, `\rotatebox` and `adjustbox` with block content in LaTeX, and keep the content of `\csname` groups, rules and centered lines, as Pandoc does.
- Read a LaTeX table with an unknown column type as Pandoc does, and keep a URL with `&` in one cell.
- Read each language command of LaTeX that Pandoc knows.
- Read `mdoc` functions on more than one line and the SYNOPSIS section, and keep the spacing mode of `.Sm` in them.
- Write `man` and `ms` tables with cells that span rows or columns, bold header cells, and rows with too many cells.
- Read a MediaWiki table row that starts with a comment or a template.
- Put Hebrew and Arabic text in PDF math in the correct order, also with digits and Latin letters.
- Keep a symbol as text in a PDF when a color font also has it as an emoji.
- Give a warning for Syriac, N'Ko, Adlam, Mongolian, Balinese, Javanese and Chakma text in a PDF, because the letters do not join.
- Detect and redact PDF text across line-end hyphens, font ligatures, Unicode equivalent forms, tiling patterns, escaped XMP markup, and percent-encoded URIs while keeping unaffected drawings, surrounding XMP text, and numeric-prefix compound hyphens intact.
- Report matching PDF `--term` counts in `weavon redact -t pdf --report` for both `--dry-run` and written outputs when PDF redaction matches through Unicode case folding, line breaks, or hyphen normalization.
- `weavon redact` finds a phone number, a card number, an SSN and a key in a PDF when a line end divides the value at a hyphen, also when it writes another format. Before, the value stayed and `--verify` printed `PASS`.
- `weavon pdf redact --term SECRETCODE` also removes the word when a line end divides it into `SECRET-` and `CODE`.
- A PPTX output keeps the footnotes, images, code and nested tables of a table caption, and it keeps the alternative text of an image without a caption. `weavon audit -t pptx` no longer reports the footnote of a caption as lost.
- An RTF table cell keeps its footnotes, and an RST grid table keeps a table inside a cell.
- A chunked HTML output keeps the caption and the footer of a table that it splits.
- Read DOCX, ODT, PPTX and XLSX files whose XML parts use UTF-16 or ISO-8859-1.
- `--syntax-definition` accepts a file in UTF-16 or ISO-8859-1.
- Read block attributes on more than one line in Djot.
- Read a list marker alone between two HTML tags as text in Markdown.
- Read an emoji that a double-quoted YAML string writes as two `\u` escapes.
- `--bibliography`, `--csl` and `--citation-abbreviations` accept `file:` addresses and escaped paths.
- Read the locator words of a citation, such as `p.` or `ch.`, in the language of the document, as Pandoc does.
- An EPUB 2 output with `--compat=pandoc` leaves out the attributes that EPUB 2 does not permit and stays well-formed.
- An EPUB 3 output has the property `svg` only on a page with an inline SVG image.
- A DOCX output with `dir: rtl` in compatibility mode writes right-to-left runs, also in footnotes.
- An ODT output with a subscript inside a superscript is valid, and formulas with tables and large brackets look correct.
- `weavon server` and `weavon mcp --http` answer `/healthz` also while other clients send their requests slowly or not at all. `weavon mcp --http` needs no token for this request.
- `weavon mcp --http` returns HTTP 405 for `POST /healthz` even when the request has a body.
- `weavon mcp --http` answers a web page of a different local port with the status 403.
- `weavon server` and `weavon mcp --http` give the status 400, 417, 431 or 501 for a request that they cannot read.
- `weavon lsp` gives an error for a request before `initialize`, and for a position or a range that is not valid.
- With `--sandbox`, citation files and links in the media folder, the build folder and the diagram cache stay inside the permitted folders. The error for such a file does not show its content.
- With `--sandbox`, a DOCX output with an SVG image does not start `rsvg-convert`.
- `--extract-media` does not overwrite an input file, a configuration file or a file outside the media folder. In native mode, it also keeps each file that already exists.
- The memory limit of `--sandbox` also applies to the functions of Weavon that a Lua filter calls, and a Lua filter cannot leave code that runs in the next conversion.
- An EPUB chapter, a DOCX note and a DOCX link that expand to a very large document stop with an error at the memory limit.
- `weavon merge` refuses a field value that adds a folder to the output name, and a name that Windows reserves, for example `CON`.
- Move a tall line or formula to the next page when the floats of a page leave no room for it. The line covered the bottom margin of the PDF page.
- Show only the cropped part of a Word picture in the body, the headers and the footers of a PDF. The page had the full picture in the box of the crop.
- Put a Word table at the start, in the centre or at the end of the text in a PDF, with its indent and its own width. Each table was at the start margin, and a table wider than the text became narrower.
- Move a tab in a Word header or footer to the next default tab stop in a PDF when the paragraph has no tab stops. The tab went to the centre. A tab character in the text of a Word file is now a tab and not a space.
- Give each section of a Word file its own page size and side margins in a PDF. All pages had the page size and the side margins of the first section, so a landscape section was on portrait pages. An option or a style sheet that sets the page still applies to all pages.
- Keep the font, the alignment and the border of a Word paragraph that has a bottom border in a PDF. The PDF drew a grey rule after the text and used the default format. Paragraphs with the same borders now share one box with the empty paragraphs between them, as in Word.
- Put a Word paragraph with a negative indent into the page margin in a PDF. The text started at the margin.
- Give a Word picture the alignment of its paragraph in a PDF, and give a floating picture its own horizontal place. Each picture was in the centre.
- Use one HTML auto space between two Word paragraphs in a PDF, and none between two list items. The PDF had two of them.
- The Windows program starts on a system that does not have the Visual C++ runtime (`VCRUNTIME140.dll`).
- Keep adjacent strings apart in the XML writer, as Pandoc does.
- Write an image file name such as `logo@2x.png` as it is in Texinfo, and escape a comma in the code of an image text.
- Keep the `role` of links in the DocBook reader and the exact text of authors in the FB2 reader, as Pandoc does.
- Define the `raw-latex` role in a standalone reStructuredText page when raw TeX is only in the caption of a table.
- Respect the output size limit in the ANSI, BBCode, ConTeXt, ICML, Texinfo, XML, Typst, reStructuredText and wiki writers.
- Convert hexadecimal and octal numbers of any length in YAML metadata, as Pandoc does.
- The limit for the text of `%TAG` prefixes in YAML is the limit of Pandoc.
- The error for an empty explicit key or a single question mark in YAML gives the position and the text of Pandoc.

### Added

- The crate `weavon-align` compares two documents. Each change record has a type, the address and the text of both sides, and one identifier for the two ends of a move. A changed table cell tells a new formula from a new value.
- The crate `weavon-align` merges two edited copies of one document. Changes that collide become marked conflicts that keep the content of both sides.
- The crate `weavon-align` puts the clauses of many documents in one matrix, as JSON or as a table.
- The crate `weavon-align` checks quotes and references against their sources. It finds altered numbers, negations and words, quotes of a different source, wrong pages and references with no source.
- The crate `weavon-pages` compares the boxes of two lists of pages with a tolerance in points, and it gives each page a layout fingerprint.
- The library crate `weavon-vector` has the module `barcode`, which draws QR, Code 128, EAN-13 and UPC-A symbols as SVG documents and as scenes for PDF and PNG output.
- `weavon build INPUT... -o FILE` joins Markdown, CSV, HTML, Word, image, and other files into one document and reads each file in its own format.
- Give the warnings of a conversion and an event at the start of each stage through the C ABI, with `weavon_convert_with_diagnostics`. Programs that use the 0.3.2 header need no change.
- Add `weavon.convert_with_diagnostics` to the Python package, on both backends.
- Read iCalendar (`ics`), vCard (`vcf`), WebVTT (`webvtt`), and SubRip (`srt`) files in native mode. An event, a task, or a contact gives a heading with a list of its fields. A subtitle cue gives a `Div` that keeps its times, speaker, and emphasis.
- Write WebVTT and SubRip subtitles in native mode. Cues keep their times. Other text becomes cues that follow each other at reading speed.
- `x_charts` draws stacked bar, pie, donut, histogram and box charts.
- A bar, line, scatter or area chart can have a second axis at the right side. Set `axis: right` on a series, or list the names of the series in `y2`.
- `data_labels: true` prints the values on a chart.
- `weavon check FILE --citations` finds a citation that the bibliography does not have and a cross-reference with no target. With `--source KEY=FILE`, it also compares each quote of the citation `KEY` with the text of `FILE`. With `--sandbox`, each `FILE` must be in the current folder.
- `--citeproc` accepts the citation-key aliases of a reference. An alias comes from the BibTeX or BibLaTeX field `ids` or from the variable `other-ids`.
- Give the Balochi (`bal-PK`) and Brahui (`brh-PK`) locales of the Cargo feature `full-csl-locales` all the terms of a full locale. No native speaker has examined these terms yet.
- Sort bibliographies in the alphabet order of the document language for 64 more languages, for example Czech, Polish, Hungarian, Turkish, Vietnamese, Arabic, Hindi, and Thai. Language tags can select a second order, for example `de-u-co-phonebk` or `es-u-co-trad`.
- Add the Cargo feature `cjk-collations` of `weavon-citeproc`. It adds the Chinese orders `pinyin`, `stroke`, `zhuyin`, `gb2312`, and `big5han`.
- Add the Cargo feature `full-csl-locales` with citation terms, month names, and date formats for 53 more languages. The example program `csl_locales` writes these locales as files for a data directory.
- Draw the Mermaid types `pie`, `mindmap`, `gitGraph`, `timeline`, `quadrantChart`, `xychart`, `sankey`, and the C4 diagrams with the extension `x_diagrams`. Before, these code blocks stayed as source text.
- Draw code blocks with the class `pikchr` as SVG with the extension `x_diagrams`. The renderer reads all objects, positions, blocks, variables, and macros of the Pikchr language. Before, these code blocks stayed as source text.
- `weavon diff --matrix FILE...` puts the clauses of two or more documents side by side, also when the formats differ. For PDF files, it also gives the changed boxes of each page.
- The EPUB accessibility check finds form controls without a label, videos without captions, audio without a transcript, and text with low contrast when the book sets both colors.
- `weavon_epub::accessibility::check` checks an EPUB book against EPUB Accessibility 1.1. It finds problems in the metadata, the navigation, the languages, the image descriptions, the headings, the tables, and the links. Each finding has a stable rule identifier such as `epub-a11y-image-alt`, a severity, the path of the file, the requirement, and the correction.
- `accessibilityConformsTo` and `accessibilityCertifiedBy` in the document metadata write the conformance claim of a native EPUB and the name of the evaluator.
- `weavon selftest` checks that macOS has each system function that the program for Apple silicon finds at its first call. `weavon --json selftest` prints the result as JSON, and `weavon help selftest` describes the command.
- The `weavon-font` library reads the OpenType `MATH` table. `Face::math` gives the constants, the glyph corrections, the corner kerning, and the parts of a stretched glyph.
- The `weavon-font` library reads the axes, the named instances, and the normalized coordinates of a variable font with `Face::variations`.
- The `weavon-font` library reads color glyphs. `Face::color_glyph` gives the paint steps of `COLR` version 0 and 1 with the colors of `CPAL`, and `Face::glyph_bitmap` gives the PNG images of `sbix` and `CBDT`.
- The `weavon-font` library reads the embedding permissions of a font. `EmbeddingRights::method` tells a program to embed a subset, the whole font, or outlines.
- The optional feature `shaper-harfrust` of the `weavon-font` library adds `shape_harfrust`, which shapes complex scripts such as Devanagari, Thai, and Hebrew with all `GSUB` and `GPOS` lookups. The `weavon` program does not use this feature.
- `weavon setup git` lets Git merge Word files. When two branches change one `.docx` file, `git merge` puts the text changes of both branches in the file. The paragraphs keep their format and their list numbers. When both branches change the same words, the file gets both texts as tracked changes of the author `theirs`, and Git reports the conflict. Reject a change to keep your text, or accept it to take the text of the other branch. The file gets the comments of both branches. When both branches change one comment, the file has both texts, and Git reports a conflict. Git also reports a conflict when Weavon must write a part of the file again, for example a new picture, so that you can check that part. A merge does not add a header, a footer, a chart or a shape that the other branch changed. Git then reports a conflict, and the message names what you must compare. Run the command again in a repository that already uses `weavon git-setup`. `weavon setup git` is the same command as `weavon git-setup`.
- Add the `legacy-office` plugin. It reads the binary Word `.doc`, Excel `.xls`, and PowerPoint `.ppt` documents of Office 97 to 2003, and gives their headings, paragraphs, lists, tables, links, notes, and metadata. The `weavon` program does not contain the plugin.
- The language server accepts incremental text changes, so an editor sends only the changed part of a document.
- The language server renames heading identifiers, labels, citation keys and footnotes, together with each use in the workspace. It gives an error when the target or the new name is not valid.
- The language server gives folding ranges, semantic tokens and workspace symbols.
- The language server shows inlay hints for the author and the year of a citation, the start of a footnote, and a link to an identifier that its file does not have.
- The formatting request of the language server also works for reStructuredText, Org, Djot, AsciiDoc, CommonMark and GitHub Markdown. A document that the writer cannot keep in full stays as it is.
- Definitions, references and hover of the language server find identifiers and bibliography keys in the workspace files that no editor opened.
- `weavon mcp --root DIR` gives documents as MCP resources. `resources/templates/list` lists `weavon://doc/{path}` and `weavon://doc/{path}#{locator}`, and `resources/read` returns the text of the document or of the part. A DOCX, PDF or other binary document gives Markdown. The root folder and the limits of `read` apply. The resource methods need `initialize` first and are off with `--sandbox`.
- With protocol version `2025-06-18`, the results of `find` and `edit` have a `resource_link` for each document that has a match and for the file that the edit wrote.
- `--print-default-data-file init.lua` prints a start file for the user data folder. It defines a `trace` helper for Lua scripts.
- `--print-default-data-file creole.lua` prints a sample custom reader and writer for Creole 1.0 wiki text.
- Read OpenDocument spreadsheets (`ods`, `fods`) and presentations (`odp`, `fodp`) in native mode. A sheet gives a heading and a table with its merged cells, links, and formulas. A slide gives a heading, its text, lists, tables, images, and speaker notes.
- `weavon setup plugin` and `weavon setup ocr` default to the `packs` release on GitHub. This build has no official root key. Use `--from DIR` and `--root-key FILE` from a source you trust. Without a key, `weavon setup plugin list` shows only installed plugins.
- `--compat=pandoc-3.15` selects compat mode. `pandoc-3.14` and `pandoc-3.13` stay as aliases. The Rust library has `CompatMode::Pandoc` and `CompatMode::Pandoc3_15`, the C library has `WEAVON_MODE_COMPAT_PANDOC`, and the Python package has `CompatMode.PANDOC` and `CompatMode.PANDOC_3_15`.
- `weavon_ast::PANDOC_API_VERSION` gives the API version of the document model, and `weavon_ast::OrderedMap` is a map that keeps the order of its keys.
- Import names from a Typst file or a Typst module, such as `#import "file.typ": a, b as c`, `#import "file.typ": *` and `#import "file.typ" as m`. A file keeps its own names and settings. Weavon still refuses absolute paths, parent folders, packages and links that lead out of the folder of the document.
- Evaluate more Typst functions, such as `type`, `repr`, `assert.eq`, `str.to-unicode` and the number functions of `calc`. Also evaluate more methods of texts, arrays and dictionaries, such as `enumerate`, `flatten`, `slice`, `push`, `pop`, `insert` and `remove`.
- Change an item inside Typst arrays and dictionaries, also when they are nested, such as `data.rows.at(0).name = "x"` and `data.rows.push(1)`.
- Record exact source spans in the readers for AsciiDoc, Djot, Pod, RTF, Jupyter notebooks, BibTeX, BibLaTeX, RIS, EndNote XML, DocBook, JATS, BITS and FB2. `weavon lint` and `weavon lsp` then give the line and the column of the headings, paragraphs, lists, code blocks, links and references of these formats.
- Add the function `check_pdfa_2a` to `weavon-pdf`. It checks PDF/A-2a apart from PDF/UA-1.
- `weavon check FILE --pdfx` checks a PDF file against the PDF/X profile that it names. `--pdfx=x-4` checks it against one profile.
- `weavon check FILE --facturx` checks how a PDF file embeds a Factur-X or ZUGFeRD invoice.
- The embedded PDF engine reads the `pre` rule of a stylesheet for code blocks. It takes the font, the text size, the line height, the colors, the borders and `display: none`.
- Set the number of threads of the PDF writer with `EmbeddedPdfOptions::threads`.
- `weavon check FILE --signatures` checks each signature of a PDF file, its certificate, and each change after the signature. `--trust FILE` names the certificates that you trust.
- `weavon pdf sign FILE --key KEY --cert FILE` signs a PDF file with a P-384 or an Ed25519 key. A P-256 key needs `--allow-p256`.
- Add the library crate `weavon-trust`, which checks the signatures of a PDF file. It reports each change after a signature that can hide, replace or cover signed content, and it names the changes that the signature permits. It can also sign a PDF file with a key in a file, a hardware module or a service.
- `--pdf-check` tests that the rows of each table span the same number of columns. A PDF that fails the test does not claim PDF/UA-1.
- The foot rows of a table repeat at the bottom of each page of the table, as the head rows repeat at the top.
- A PDF from a Word document shows the full headers and footers of each section, with their tables, pictures, text boxes and page numbers. It selects the header of the first page and of the even pages as the source tells.
- Check a PDF file against PDF/X-1a, PDF/X-3, PDF/X-4 or PDF/X-6 with `weavon_cos::check_pdfx`. Each finding has a rule identifier, a severity, a page and an object.
- Check how a PDF file embeds a Factur-X or ZUGFeRD invoice with `weavon_cos::check_facturx`.
- Add the `apiref` plugin. It reads OpenAPI 3, AsyncAPI 2 and 3, GraphQL, Protocol Buffers, and SQL definitions, and gives a reference document with headings, tables, links between the definitions, and code examples. The `weavon` program does not contain the plugin.
- Add the `provenance` plugin. It reads Concordance `.dat`, Opticon `.opt`, and EDRM XML load files, BagIt bags, PREMIS and METS metadata, C2PA Content Credentials, and audit trails with privilege logs. It checks the digests, Bates numbers, and links of each file, and gives the results in a table. The `weavon` program does not contain the plugin.
- Add the `regional` plugin. It reads HWP 5 `.hwp`, OFD `.ofd`, and Ichitaro `.jtd` documents, and gives their paragraphs, tables, and metadata. For HWP it also gives the headings, lists, links, notes, and equations. For OFD it also gives the fields of electronic invoices, and warnings for the rules of GB/T 33190 that a document breaks. The `weavon` program does not contain the plugin.
- A WebAssembly plugin can call `weavon::remaining_fuel` to read the fuel that its run can still use.
- Add the `study` plugin. It reads Anki packages (`.apkg` and `.colpkg`) as tables of notes, with a heading for each deck. It also reads quiz files (`.omr`, in YAML) and gives the questions, a printable answer sheet with bubbles, and the answer key. The `weavon` program does not contain the plugin.
- Add the `xliff` plugin. It reads XLIFF 1.2 and 2.0, gettext PO and POT, and TMX translation files, and gives tables with the source text, the translation, the state, and the notes of each segment. The `weavon` program does not contain the plugin.
- `weavon lint --sandbox` and `weavon diff --sandbox` read only the inputs, and only from the current folder. `weavon diff --matrix` also accepts the option.
- The scene model of `weavon-scene` holds the shapes, background, layout, master, theme and speaker notes of a slide.
- The scene model holds the cells, merged ranges, cell styles, conditional formats and print setup of a sheet.
- The scene model holds shape geometry, fills, outlines and text fit, and the wrap side, wrap distance and wrap outline of a floating Word drawing.
- The WebAssembly module, the Node.js package and the Python package take `readFile` and `fetch` callbacks (`read_file` and `fetch` in Python). Without a callback, a conversion has no access to files or to the network.
- The three packages run a function of the host language or a WebAssembly filter as a document filter. A Lua filter needs the native addon or the native extension, and the WebAssembly module gives an error for it.
- The three packages take a template, a reference document, a bibliography, a citation style, and the other options of a conversion. The `weavon.compat` module of Python takes them as Pandoc options.
- `edit` changes the text of a document at an address in the three packages.
- The Node.js and Python packages read and write each format of the program, and `formats` lists the names.
- A call takes a cancel token and a time limit. In Node.js without the native addon, such a call runs in a worker thread.
- `createWeavonOnDemand` starts with a small WebAssembly module and loads the complete module on the first call that needs it.
- A Python wheel that you build from the repository contains the native extension.
- SVG pictures that Weavon converts to PNG show their `<mask>` and `<filter>` effects and the PNG and JPEG files that an `<image>` element embeds as a `data:` URI. The filter primitives are `feGaussianBlur`, `feDropShadow`, `feOffset`, `feColorMatrix`, `feFlood`, `feComposite`, `feMerge` and `feBlend` in its normal mode. An element whose filter has another primitive is drawn without the filter, and the warning `W_SVG_FEATURE_UNSUPPORTED` names it.
- An SVG `<clipPath>` with `clipPathUnits="objectBoundingBox"` clips groups and text.
- The library crate `weavon-vector` has `parse_svg_with_effects` and `emit_pdf_with_effects`, which write masks, filters and images as PDF XObjects.
- `weavon-tex` runs documents in the PDF mode of pdfTeX. Pictures, forms, links, destinations, annotations, outlines and color stacks become parts of the display page.
- In the DVI mode, `weavon-tex` reads the specials of `hyperref`, `breakurl`, HyperTeX and `graphics`.
- Lay out formulas in an embedded PDF with the OpenType `MATH` table when a font of the document has one, for example STIX Two Math or Latin Modern Math. Fences, radicals, braces, and arrows then grow with the glyphs of the font.
- Draw color emoji and other color glyphs in an embedded PDF. The engine reads the `COLR`, `sbix`, and `CBDT` tables, and it selects an installed emoji font such as Apple Color Emoji or Noto Color Emoji.
- Add the Cargo feature `shaper-harfrust` to `weavon-pdf`. The embedded PDF engine then shapes Arabic, Hebrew, Devanagari, Bengali, Tamil, Thai, Khmer, and other complex scripts with all `GSUB` and `GPOS` lookups of the font. The release programs do not use the feature.
- Set Chinese and Japanese text in vertical lines in an embedded PDF. The metadata field `writing-mode: vertical-rl`, or the same CSS property on `body`, starts the lines at the top right of the page. Punctuation takes its vertical form, Latin words lie on their side, and a number of one or two digits stands upright in one cell.
- Put ruby annotations at the right of a vertical line, centered on their base.
- The PDF engine draws the gradients of an SVG image as PDF shadings, and it shows SVG masks, filters and embedded images.
- The native PDF engine places floating figures. A figure with a `latex-placement` attribute such as `htbp`, which the LaTeX reader gives, stays in the text when it fits. Otherwise the text goes on, and the figure goes to the top, to the foot or to a page of its own. `H` keeps the figure in the text. Floats keep their order, and a forced page break puts them before it.
- The PDF style sheet accepts `float: top` and `float: bottom` for figures and tables.
- The PDF style sheet accepts `string(name, first-except)` in a margin box, which leaves the running string out of the page that sets it. It also accepts the values `recto` and `verso` of `break-before`.
- The PDF of an XLSX workbook shows the printed pages of the workbook in native mode. The pages have the column widths, borders, fills, number formats, conditional formats and merged cells of each sheet. The page setup of the sheet gives the print areas, the scale, the page breaks, the repeated titles and the headers. A filter that changes the document, a style sheet or an option for the page layout gives the document flow as before.
- The PDF engine draws a slide scene with the size, the background, the shapes, the text boxes, the tables and the pictures of each slide.
- `weavon-core` adds `pack::UnverifiedPack` for the bytes of a pack file that no check accepted yet. It has no method that reads a file of the pack. `UnverifiedPack::verify` makes the same checks as `verify_pack` and gives a `VerifiedPack`.
- Read the `siunitx` commands for units, quantities, angles, lists and ranges in math.
- The C header has the constant `WEAVON_MODE_COMPAT_PANDOC_3_15`.
- The function `emit_pdf_with_effects` of `weavon-vector` writes linear and radial gradients as axial and radial PDF shadings, with the opacity of each color stop.
- Give each paragraph of a Word file its own font in a PDF. Weavon takes the font that the file names when it is installed, then an open font with the same widths, and then the core font at the size that gives the text the width of the named font. The PDF had one font for all the text, so its lines and pages broke at other places than in Word.
- New crate `weavon-tex`. It reads TeX input, expands macros, runs assignments and builds boxes and pages with the primitives of TeX and e-TeX. It loads plain TeX and the source of the LaTeX kernel with no reported problem. No other `weavon` crate uses it now.
- `weavon_tex::Limits` limits the steps, the nesting, the input levels, the open groups, the names, the memory and the output of a run. Each step makes the step budget smaller, so each run ends. The memory limit counts macros, token lists, names, open files, fonts, registers, code tables, saved values, boxes and pages. Each job reads the clock at its first step, so a short job also obeys the deadline. The crate reads files only through the `Host` trait, and the files that a TeX program writes stay in memory.
- `weavon-tex` builds boxes, paragraphs, formulas, alignments and pages with the metrics of TeX fonts. `Engine::next_page` gives each page as a typed list of characters, rules and specials with their positions, which are the same as the positions of `etex`.
- `Engine::save_format` and `Engine::load_format` of `weavon-tex` save and load the state after a program such as `latex.ltx`, so a document does not have to run the LaTeX kernel first. A load checks the version, the digest and each value of the format.
- The PGF driver `packs/latex/pgfsys-weavon.def` and the typed drawings of `weavon-tex` show the pictures of PGF and TikZ, with paths, colors, transformations, clips, patterns, shadings and opacity. A drawing also has the colors that the package `xcolor` names with its option `prologue`.
- The folder `packs/latex/shims` has the packages `comment`, `nicefrac`, `units`, `mathrsfs`, `CJK`, `CJKutf8` and `xy` with the MIT licence for `weavon-tex`. A document that loads one of these packages runs without the original package.
- `weavon-tex` has the commands of pdfTeX that the LaTeX package `microtype` needs, with characters in the margins of a line (`\pdfprotrudechars`), letter space (`\letterspacefont`), `\pdfmatch` and `\partokencontext`. The commands for font expansion have no effect. The parameters of the PDF file, for example `\pdfminorversion`, keep their values, and a command that only writes a PDF file stops the run as pdfTeX does in its DVI mode.
- `weavon-tex` has `\pdfsavepos`, and the PGF driver uses it for the option `remember picture` of TikZ. A picture can thus use a node of a different picture and the corners of the page after two runs.
- `weavon-tex` gives display pages with text runs, links and destinations, and a cancel token stops a run.
- New crate `weavon-typeset`. It has the page layout of the embedded PDF engine, and it gives each page as a typed display list. `weavon-pdf` uses it to write the same PDF files as before.
- The XLSX reader can fill the scene model of `weavon-scene` for a page writer. The scene holds the page setup, print areas, print titles, page breaks, headers and footers of each sheet, and the sizes of its columns and rows.
- The scene of a workbook holds the fonts, fills, borders, alignment and number formats of each cell, the text that the number format shows, and the result of conditional formats with fixed values. The document tree and the output of the CLI stay the same.

### Changed

- The released programs are smaller. The build makes the standard library again without the code for stack traces. An internal error still prints its message and gives exit code 62, but it names no source line, and `RUST_BACKTRACE` prints no stack.
- On the ctypes backend of the Python package, `progress` now gets the real stages of the conversion.
- Compile templates with less work. The writers for `icml`, `xml`, `bbcode`, `texinfo`, `context` and `native`, and the readers for `xml` and `native`, also use fewer instructions and less program code.
- Read `native` text with less memory.
- Start a conversion with less work. The program reads its option names without the compressed lookup tables, and it decompresses the embedded templates, the locales and the MIME types faster.
- Read CommonMark and HTML faster, write JSON faster, and use fewer instructions for each memory allocation.
- Cross-references take less time in a document with many targets that do not exist.
- Citations in most languages other than English take less time.
- Diagrams from Mermaid, DOT, and D2 sources have fewer crossed lines. Long lines are straight, lines go around the boxes, and the group boxes do not overlap.
- Two lines between the same two boxes are drawn beside each other, and their labels do not cover each other. A label with more than one line has room on its line. This applies to flowcharts and to class, entity-relationship, and state diagrams.
- The accessibility metadata of a native EPUB describes the content of the book. The package claims `alternativeText` only when each image has a description, and it has an `accessibilitySummary`. A native EPUB 2 book has the same metadata.
- The landmarks of a native EPUB have a link to the start of the content.
- `weavon grep --index` uses less processor time to open an index.
- Read CommonMark, GFM, Markdown, HTML, EPUB, LaTeX, AsciiDoc, reStructuredText, Typst, MediaWiki, Org, man pages, mdoc, Djot, RTF, Textile, Muse, txt2tags and Haddock faster.
- Write HTML, slides, EPUB, LaTeX, Beamer, Markdown, ANSI, BBCode, Texinfo, reStructuredText, Typst, MediaWiki, Org, man pages, ms, Djot, RTF, Textile, Muse, txt2tags, Haddock, PowerPoint, DocBook, JATS, TEI, FB2, BibTeX, OPML and Vim help faster.
- Read a long Markdown document on more than one thread. The document and the messages stay the same.
- Read an XLSX workbook, and CSV and TSV tables, in less time and with less memory.
- Process citations, bibliographies and TeX math in less time.
- The program for Apple silicon starts faster. It finds most macOS functions at their first call and not at its start.
- Convert text with `:name:`, a path such as `tokio::io::`, a typographic character in a GitHub heading, or a common HTML entity such as `&middot;` with less work. The program decompresses the emoji and entity tables only when a text can need them.
- `lookup("javascript").lists` no longer has the lists `builtins` and `constants`. A syntax definition that includes these lists now gives the result of Pandoc.
- The live preview renders only the changed parts of a Markdown, Typst or LaTeX document when the edit cannot change the rest of the page.
- The live preview shows a saved file sooner.
- The live preview changes only the edited parts of the open page. The scroll position and a selection in the other parts stay.
- The language server takes the bibliography files of a document from its metadata, as the converter does.
- Lua filters that change elements in place use less processor time, mostly in deeply nested documents.
- With protocol version `2025-06-18`, `tools/list` of `weavon mcp` gives an `outputSchema` for each tool with the type of each member that the tool adds to its result. The complete list has at most 1,800 tokens.
- Each tool that `weavon mcp` lists has a `title`, `readOnlyHint` and `openWorldHint`. The tool `edit` also has `destructiveHint` and `idempotentHint`, because it is the only tool that writes files.
- ODT files without a reference document have a font, a heading scale, shaded code, and table rules in compatibility mode also. Styles have names that LibreOffice shows correctly, and percentage widths match the page.
- PPTX files without a reference document have bold titles, colored bullets, a table style with rules and a header fill, and `Courier New` for code.
- The default EPUB style sheets cover title pages, figures, captions, task lists, columns, line blocks, small caps, and notes.
- Use fewer instructions for each memory allocation when the program converts on the command line and then ends. The servers, `weavon watch` and the libraries keep the system allocator.
- Write decimal numbers, words and spaces in JSON faster.
- JSON output, JSON filters and Lua filters now give API version 1.24, as Pandoc 3.15 does. The JSON reader accepts versions 1.23 and 1.24. `--filter-api=1.24` names the default version of JSON filters, and `1.23` stays as an alias.
- Metadata keeps the order of the source in JSON, native and Markdown output, in templates, and in Lua filters. The order was alphabetical before.
- `Meta`, `MetaValue::MetaMap` and the template `Context` hold an `OrderedMap` in place of a `BTreeMap`. Code that builds them from a `BTreeMap` can use `.into()`.
- The JSON reader takes the last value of a repeated key and gives the error messages of Pandoc.
- When `--citation-abbreviations` occurs more than once, the last file applies.
- DOCX and PPTX output write the document properties in the order of Pandoc, and `category` is a core property.
- The resolution of a PNG image is rounded to the nearest number of dots per inch. The fraction was dropped before.
- Compat mode gives the output, the messages and the exit codes of Pandoc 3.15. It gave those of Pandoc 3.14 before.
- Each defaults file is read as YAML, also a file in JSON syntax. An error gives the file, the line and the column.
- A file error in compat mode prints one line with exit code 1. The prefix `pandoc:` and the call stack no longer appear.
- An output folder that exists stops chunked HTML with exit code 4. A `--syntax-definition` file that is not UTF-8 gives exit code 67 and the position of the first bad byte.
- `PANDOC_USER_DATA_DIR` names the user data folder. An empty value means that there is no user data folder.
- When `--title-prefix` occurs more than once, the last one applies. A `title-prefix` variable replaces it.
- The default CSL style, the Spanish locale and the default templates have the changes of Pandoc 3.15.
- `--pdf-standard=pdfa-2u` and `--pdf-standard=pdfa-2b` also claim PDF/UA-1 when the document passes the built-in check.
- `weavon pdf fill` draws the check mark of a check box that has no appearance as a line, so the mark needs no font.
- Write long PDF documents faster. The program breaks paragraphs and compresses pages on up to eight threads, and the file has the same bytes for each number of threads.
- Write the glyph codes of a PDF page as literal strings, which makes long files smaller.
- The playground of the site offers each input and output format of its WebAssembly module.
- A WebAssembly plugin has a higher fuel limit outside `--sandbox`, so a plugin can read a larger file. The fuel limit in `--sandbox` stays the same.
- The plugins use less fuel to read a ZIP archive or compressed data, so `weavon` converts larger files with them.
- `Fill` of `weavon-scene` is an enum. `Fill::solid` makes a fill of one colour.
- `Line` of `weavon-scene` has a `paint` in place of a `color`.
- `TextBoxFormat` of `weavon-scene` holds its fill and its outline in `shape`, and `writing_mode` replaces `vertical`.
- The WebAssembly module makes a new instance after an internal error, so the next call works.
- The program for Apple silicon is smaller. The build leaves out code that makes no conversion faster.
- An SVG picture with an embedded image that is larger than its place shows the mean of the image pixels.
- Draw the text of a font as outlines when the license field of the font does not permit a copy of the font in the PDF. The text stays searchable, and the warning `W_PDF_FONT_OUTLINED` names the font.
- Put a complete font in the PDF when the license field of the font does not permit a subset.
- The default step limit of `weavon-tex` is higher, so long papers run to the end.
- The Windows program loads the Windows network library at its first network call, not at each start.

### Deprecated

- `weavon_docx::word_fonts` is deprecated. The scene model holds the font of each run, and `weavon_docx::stored_page_count` gives the page count.
- `weavon_ast::API_VERSION` keeps its old value. Use `weavon_ast::PANDOC_API_VERSION`.
- `weavon_core::Error::uncaught_io` returns the error as it is. Remove the call.
- Flat ODT output declares the MathML namespace before the attributes of a formula.
- In compat mode, a small column letter in a cell reference of an XLSX file gives the same column as in Pandoc.
- A `Div` and the heading that starts it become one section in linear time, also with many classes and attributes.

## [0.3.2] - 2026-12-21

### Added

- Add MCP Registry and Docker MCP Catalog entries and an agent skill for Weavon.
- Install Weavon in five agent sandbox images or a development container with a SHA-256 check.
- Print booklets, handouts, and labels from text. Make redacted disclosure PDFs with recipient codes and source checksums.
- `weavon-archive` adds the `cfb` module, a bounded random-access reader for Compound File Binary files such as `.doc`, `.xls`, `.ppt`, and `.msg`. It finds each loop in a sector chain and enforces the limits of `CfbLimits`.
- `weavon-archive` adds the `message` module, a bounded parser for Internet messages and their MIME parts. It decodes encoded words, RFC 2231 parameters, base64, and quoted-printable, parses nested messages, and enforces the limits of `MessageLimits`.
- `weavon-archive` adds `RawEntry`, `Archive::raw_entry`, `Archive::raw_entries`, and `ArchiveWriter::copy_raw`. They copy a ZIP entry byte for byte.
- `weavon-archive` adds `zip::ArchiveOverlay`. It replaces, adds, or removes the entries of a DOCX, PPTX, XLSX, ODT, or EPUB package within the archive limits, and copies each other entry byte for byte.
- `weavon-archive` adds `xml::Splices`, a set of byte-range edits that do not overlap.
- `weavon-archive` adds the `ooxml` module. `extract_run_text` reads the text of Word and DrawingML runs. `RunText::plan_replace` replaces text that can cross run boundaries and edits only the runs that the text is in.
- Run the `filters` and `lua-filters` of `weavon.yaml`, and `--filter` and `--lua-filter`, in a book with `targets`. Each target runs the filters with its own format in `FORMAT`, and a `pdf` target gives `latex` (#223).
- `--map TRACK` before an `-o` keeps one track of the input in that output, and `--map=-TRACK` removes the track. The tracks are `body`, `notes`, `comments`, `images`, and `lang:TAG`. For example, `weavon deck.pptx --map body -o public.html --map notes -o speaker.md` writes the slides and the speaker notes from one read of the deck.
- `weavon build` reads a chapter that is an `.svg`, `.png`, `.jpg`, `.jpeg`, or `.gif` file as one image. So `weavon build --target pdf,docx,html,epub report.md sales.csv chart.svg` makes a PDF, a Word document, a website, and an EPUB of one report in one run.
- `weavon check --evidence BUNDLE FILE` saves the input and findings in a signed ZIP file. Omit `FILE` to verify the bundle. Use `--signing-key` and `--verify-key` to check the identity of the signer.
- `weavon check --checks injection` and its alias `weavon scan` now read the `style` elements and the colors of an HTML file and of a Markdown file. The check finds an instruction to an AI model in an element that a style rule hides, for example by its class, its id, its element name, or an attribute. It also finds an instruction in text that has the color of its background, for example white text on a white page. A `style` element or a color no longer gives a `W_SHIELD_INCOMPLETE` error for the `markup-html-css` stage.
- `weavon check --checks injection` and its alias `weavon scan` now read the text of DOCX and EPUB files. The check finds an instruction to an AI model in hidden text, in text with the color of its background, in very small text, in comments, in tracked deletions, and in the alternative text of a drawing. It also reads headers, footers, and the EPUB pages outside the reading order as package parts, because a reader of the converted document does not see them. A clean DOCX or EPUB file gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and its alias `weavon scan` now read an HTML file and the HTML elements of a Markdown file. The check finds an instruction to an AI model in an HTML comment, in a `template` element, and in an element that the `hidden` attribute, the `aria-hidden` attribute, or a `style` attribute hides. It also reads the page title, the `content` of a `meta` element, and text attributes such as `title`, `alt`, and `aria-label`. Each finding has the code `W_SHIELD_INJECTION`. A script, an event handler, or a link that runs a script gives `W_SHIELD_ACTIVE_CONTENT`. A clean HTML file gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and its alias `weavon scan` now read LaTeX and RTF files. The check finds an instruction to an AI model in a LaTeX comment, in an `\iffalse` block, and in LaTeX text that the output hides, such as `\phantom` text or white text. In an RTF file, it finds an instruction in hidden text, in text with the color of its background, and in very small text. Each finding has the code `W_SHIELD_INJECTION`. A clean LaTeX or RTF file gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and `weavon scan` now read mail headers and MIME parts in EML and mbox files. The check decodes base64 and quoted-printable text. It finds instructions in hidden HTML and in text that appears in only one version of a message.
- `weavon check --checks injection` and its alias `weavon scan` now read reStructuredText, AsciiDoc, and Org files. The check finds an instruction to an AI model in a reStructuredText comment, an AsciiDoc line or block comment, and an Org comment line, comment block, or `COMMENT` subtree. Each finding has the code `W_SHIELD_INJECTION` and the rule `SHIELD-MARKUP-COMMENT`. A link that runs a script gives `W_SHIELD_ACTIVE_CONTENT`. A clean file in these formats gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and its alias `weavon scan` now read the parts that each DOCX, EPUB, PPTX, ODF, and XLSX package can hold. The check finds an instruction to an AI model in the document properties and in a custom XML part, and it finds macros, embedded objects, and links to outside addresses.
- `weavon check --checks injection` and `weavon scan` check PDF pages, comments, actions, form fields, annotations, metadata, text attachments, and earlier revisions. They read compressed object streams and report incomplete scans when they cannot read part of a file.
- `weavon check --checks injection` and its alias `weavon scan` now read the text of PPTX files and of OpenDocument text, spreadsheet, and presentation files. The check finds an instruction to an AI model in hidden text, in text with the color of its background, in very small text, in text that a shape covers, in text outside the slide, in hidden slides, in speaker notes, in comments, and in the alternative text of a shape. A script or an event macro in an OpenDocument file gives an error. A clean PPTX or OpenDocument file gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and its alias `weavon scan` now read the text of XLSX files. The check finds an instruction to an AI model on a hidden sheet, in a hidden row or column, in a cell whose format or font color hides it, in very small text, in comments and threaded comments, and in the text and the alternative text of a drawing. A clean XLSX file gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and its alias `weavon scan` find instructions to an AI model in the visible text of a plain text file. The check finds an English instruction that tells the model to ignore its instructions and act for an attacker, a chat-role token such as `<|im_start|>system`, and a line such as `SYSTEM: ignore the user` that imitates a system message. Each finding is an error with the code `W_SHIELD_INJECTION` and the rule `SHIELD-ROLE-OVERRIDE`.
- `weavon check --checks injection` and its alias `weavon scan` find instructions to an AI model in 10 more languages in a plain text file. The languages are German, French, Spanish, Portuguese, Italian, Russian, Arabic, Chinese, Japanese, and Korean.
- The check also finds an instruction in base64 or hexadecimal text. It decodes the text first, and it joins base64 that wraps over lines. Each such finding is an error with the code `W_SHIELD_INJECTION` and the rule `SHIELD-ENCODED-PAYLOAD`.
- The scan of a plain text file now runs each stage that the file needs. So a clean plain text file gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and its alias `weavon scan` now read a Markdown file and Markdown on standard input. The check finds an instruction to an AI model in an HTML comment, a `[//]: # (...)` link reference definition, a metadata block, or the title of a link or image. A clean Markdown file gives no `W_SHIELD_INCOMPLETE` error, and the command exits with 0.
- `weavon check --checks injection` and its alias `weavon scan` read the document with the scan of `weavon::shield`. The scan finds text that invisible Unicode characters hide in a text document such as plain text, Markdown, HTML, or LaTeX. It finds tag characters (U+E0000 to U+E007F), bidirectional overrides and isolates, zero-width characters, and variation selectors that carry data. Each finding has the code `W_SHIELD_HIDDEN_CHANNEL`, the line and the column of the hidden characters, a message that names the rule and the hidden text, and a fix as its help. For example, the rule `SHIELD-UNI-TAG` gives the decoded text of tag characters. A finding with high severity is an error, and a finding with medium severity is a warning.
- The command reports `W_SHIELD_INCOMPLETE` if it cannot read part of a document or identify a binary format. With the default `--fail-on error`, the command then exits with 1.
- `weavon check --checks LIST` selects the checks from `lint`, `audit`, `fonts`, `pdf`, and `injection`. Without the option, `check` runs `fonts` on a document and `pdf` on a PDF file, as before. `pdf` on a document checks the PDF that the conversion makes. With `audit` and a different check, the output is the diagnostics, then the loss report, so `--format json` gives two JSON lines.
- The hidden alias `weavon scan FILE` runs `weavon check --checks injection FILE`.
- In native mode, give `--depfile=FILE` to write a Make rule. The output files are the targets, and each file that the run read with success is a prerequisite. The prerequisites include the inputs, the defaults files, `weavon.yaml`, the template, the filters, the Lua scripts, the bibliography and style files, the included files, the font files that the metadata names, and the media. The rule names each file one time, relative to the working folder when the file is in it. Weavon writes each name as GNU Make reads it. It refuses a name that Make reads in another way, for example a name with `;`, `|`, or a wildcard, or a special target such as `.PHONY`. Weavon also refuses `--depfile` with standard output, with `--output-dir`, with a folder, and with a dependency file that the run reads or writes. In these cases, Weavon writes no output file and no media file. Weavon writes the dependency file through a temporary file, and it gives the dependency file its name after the outputs.
- Give `--envelope` to `weavon`, `weavon extract`, or `weavon chunk` to put the text output between the boundary lines of an untrusted document for an AI model. The open line has a random boundary token, the input name, and the SHA-256 digest of the input bytes. Weavon refuses `--envelope` for a binary output format, for a custom Lua writer with `ByteStringWriter`, for `--output-dir`, and for the `--pdf-check` of a PDF file with exit code 6 before it writes a file. Compat mode does not know the option.
- `weavon pdf info --json` writes the facts of a PDF file as JSON, and `weavon diff --json` writes the diff document as JSON.
- `--error-format=text` selects the default error format. Another value than `text` or `json` is an error that names the two values.
- `weavon --version` and `weavon doctor` name the `pdf-edit`, `office-edit`, and `index` features of the build.
- In native mode, give `-o` more than one time to write each output from one read of the input. Each output gets the format of its extension, or the format of `-t`, and runs the filters with its own format in `FORMAT`. A change that the filters of one output make does not go to another output. When the conversion of one output fails, Weavon writes no output file. Weavon refuses a list of outputs that names one file two times, names standard output, an input file, or a folder, or has an extension that names no format. In compat mode the last `-o` stays the output, as in Pandoc.
- Use `weavon --help --json` or `weavon help COMMAND --json` to read command options, arguments, and examples.
- Use `weavon help exit-codes` to look up exit codes.
- Use `--error-format=json` to read error codes, addresses, and fixes. JSON builds report each failed file and continue.
- Add `weavon_core::locator`, which reads and prints the locators of `docs/adr/0002-locators.md`. `Loc` reads a command argument as a plain path or a locator, and `Part::check_family` refuses a form that the format family does not have.
- Add `weavon_core::byte_source::ByteSource` for reads at an offset, with `SliceSource`, `FileByteSource` and `BoundedByteSource`.
- Add `weavon_core::revision` with `Revision`, `Selection` and `Receipt` for the edits of a source. `Receipt::to_json` writes the same bytes for the same receipt.
- Add `DiagnosticEntry` and `render_diagnostics_envelope` to `weavon_core::diagnostics`. They write the `loc` and `fix` fields of `docs/adr/0011-errors.md` in the root object `weavon.diagnostics` of `docs/adr/0003-stability.md`. `DiagnosticEntry::with_secondary` and `DiagnosticEntry::with_secondary_loc` add an item of `secondary` with a `loc`.
- `weavon-core` adds `FsPackStore::accept_index`. It checks a new `index.json` against the last accepted index by rule 9 of ADR 0013, and keeps it in the file `index.signed` of the pack folder. A lock of the operating system makes two calls at the same time safe. An index with the `sequence` of the kept index and different bytes is an error.
- `weavon-core` adds `PublicKey::is_valid`. It is `false` for a key that is not a point of the curve or is a point of small order, for example the identity point.
- `weavon-archive` adds `Message::parse_with`, `Message::parse_source_with`, the `AttachmentBodies` option, and the `Part::body_len` field. With `AttachmentBodies::Skip`, the parse counts the decoded bytes of each attachment and does not keep them. The mail plugin uses this option, so a base64 attachment uses approximately half of the fuel that it used before.
- Add `weavon_core::spine`. A `Spine` lists the parts of one revision with the positional locator, the SHA-256 of the text and the native anchor of each part. A `NativeAnchor` is a Word paragraph, a PowerPoint shape, an HTML or EPUB id, or an Excel defined name. Its constructors refuse an empty HTML id, an HTML id with ASCII whitespace, an EPUB document path that is not relative, and an empty Excel name. Two Excel names that differ only in ASCII case are one anchor.
- `Spine::resolve` applies rules 7 to 14 of `docs/adr/0012-revisions-and-anchors.md`. It refuses a stale locator with `E_ADDRESS_STALE`, and the message names the expected and the current SHA-256. It uses an `AnchorHint` only when exactly one part has the anchor and the text of that part has the SHA-256 of the hint. `ResolveError::kind` gives the reason of a refusal.
- `Spine::diff_moves` gives the `moves` of a `Receipt` for each part that has a unique anchor, the same text and a new position. A copy that changes only the path gives no move.
- `weavon-cos` adds `list_form_fields`. It lists each terminal field of the interactive form with its full name, its type, its value, the options or on states that it takes, and the page and the rectangle of each widget.
- `fill_form` sets the values of text fields, check boxes, radio groups and choice fields, and writes an incremental update. Each widget gets a new normal appearance in the font of its `/DA`, so a viewer shows the value without `/NeedAppearances`. A password field takes a value only with a flatten, because its text must not go into `/V`. The page then shows one `*` for each character. A comb field puts one character in each cell. An unknown field, a field that the list names two times, and a value that the field cannot take are the error `CosError::Field`.
- `FillOptions::flatten` draws the appearance of each widget into the content of its page, then removes the widgets and the fields. A hidden widget does not show. Without `flatten_signatures`, a flatten refuses a form with a signature, a certified document and a document with usage rights. The structure tree, the XMP metadata and the layers stay in the file.
- `stamp_pages` draws a text in Helvetica, Times or Courier, regular or bold, or an RGB, gray or JPEG image, on each selected page, and writes an incremental update. A stamp has an opacity, a rotation, a place such as the center, the diagonal, the header or the footer, and a layer over or under the page content. The place follows the `/Rotate` of the page, so a header is at the top of the page as a viewer shows it. A number that is not finite, an opacity or a color outside 0 to 1, a size of 0 or less, an empty text, and a character that the font cannot show are the error `CosError::Invalid`.
- `optimize_pdf` writes a new file with only the objects that the catalog reaches, one copy of each set of equal objects, Flate compression of each stream without a filter when the result is smaller, and object streams. Pages, annotations, structure elements, layers, signatures and other objects that link into a tree never merge. `OptimizeOptions` can also remove the document information and the XMP metadata, and the resources that no content of a page names. Without `OptimizeOptions::strip_signatures`, an optimize refuses a signed or certified document. `OptimizeStats` gives the objects and the bytes before and after.
- `redact_pdf` removes content from the file. It does not only draw a box over it. A text target removes the glyphs of each match from the content of each page, form XObject and annotation appearance, and the next glyphs keep their places. It also removes the text from each string, such as the document information or an outline title, and from the XMP metadata, and it empties each other stream that holds the text. A region target removes each glyph, path, image and annotation that the rectangle overlaps. Each removed area gets a box in the color of `RedactOptions::fill`, and the box of a region can show a label. The new file has no earlier revision. `RedactStats` counts what left the file, and each stream that the redaction cannot decode.
- `verify_redaction` looks for each text of a list in the bytes of a file as UTF-8, PDFDocEncoding, UTF-16BE and hexadecimal digits, in the strings of each object of each revision and object stream, in each decoded stream, and in the text of each page. It ignores the case of the text, and ignores whitespace in strings and in page text. `RedactionReport` lists the place of each match and each stream that the check cannot decode. `clean` is `true` only when both lists are empty.
- Each operation stops at the limits of `CosLimits` and at a cancel token or a deadline. `CosLimits::max_output_len` now also limits the source and the update that `IncrementalWriter::write_to` writes, before the first byte.
- `weavon-cos` adds `CosDoc::pages`. It lists the pages of the page tree in order, with the `/Resources`, `/MediaBox`, `/CropBox` and `/Rotate` that each page inherits. A `null` value on a page, also through a reference, does not hide the value of its ancestor. A page tree that contains itself is the error `CosError::Cycle`. A `/Kids` item that is not a page or a node, a node without `/Kids`, and a wrong `/Count` are the error `CosError::Malformed`.
- `weavon-cos` adds `PageRange`, a list of 1-based pages such as `5,1,3`, `2-4` or `8-`. A page 0, a reversed span, a page above the page count, and a page that occurs two times are typed errors.
- `rotate_pages`, `crop_pages` and `set_info` write an incremental update, so each byte of the source stays unchanged. `rotate_pages` sets the rotation or adds a quarter turn to the rotation that a page inherits. `crop_pages` clips the crop box to the media box of each page. `set_info` sets or removes `/Title`, `/Author`, `/Subject`, `/Keywords`, `/Creator` and `/Producer`, and writes text that is not ASCII as UTF-16BE.
- `extract_pages` writes a new file with the selected pages in the order of the list, so it splits a file, changes the order of its pages, or deletes pages. The new file holds only the objects that the selected pages reach. Each stream keeps its bytes, and a link to a named destination becomes a link to its page. A link, a `GoTo` action or a bookmark loses its destination when the list does not select its page. An annotation of a page outside the list also leaves the `/Kids` of its form field. The new file keeps the form fields in `/AcroForm` and the layers in `/OCProperties`, and each layer keeps its default state.
- `merge_documents` writes one file from two or more files with new object numbers, one page tree, and the bookmarks, form fields and layers of each file in order. Each level of the bookmarks gets a new `/Count`, and a loop of bookmarks at any level is the error `CosError::Cycle`. `repair_document` writes a damaged file again after a repair scan reads it. The new file has one cross-reference table and the exact `/Length` of each stream.
- Each new file has the same bytes for the same input. `CosLimits::max_objects` and the new `CosLimits::max_output_len` limit it before the first byte. `CosLimits::max_objects` counts the free object 0, so a new file opens again under the same limits. A cancel token or a deadline stops each operation, also in its last write.
- `weavon-docx` adds the `edit` module. `index_docx` lists the paragraphs of the main document part of a DOCX file, and of each header, footer, footnote, endnote, and comment part that a relationship of the main document part names. Each paragraph has its `w14:paraId`, its text, and the SHA-256 of its text. The text of a paragraph does not include the text of a paragraph in a text box in it.
- `weavon-docx` adds `edit_docx_text`. It replaces text in the whole document, in one part, in one paragraph by its block number, or in the paragraph with one `w14:paraId`. The new text keeps the formatting of the run where the old text starts. A missing, repeated, or changed `w14:paraId` is the error `E_ADDRESS_STALE`, as ADR 0012 tells.
- `weavon-docx` adds `fill_docx_template` and `lint_docx_template`. A template has `{{key}}` and `{{a.b}}` tags, sections that keep, drop, or repeat paragraphs or table rows, and inverted sections. A tag can cross run boundaries. Each copy of a repeated paragraph after the first gets a new `w14:paraId`. A fill stops at the size limits of the archive, and after 1,000,000 repeat steps.
- Each edit and each fill copies every ZIP entry that it does not change byte for byte. Before it returns, it opens the written file again. It checks that each copied entry is byte for byte the source entry at its new offset. It parses each changed part within the archive limits of the call. It checks that each paragraph has the text of the edit, and that each other paragraph keeps its text. It returns a receipt with the revision before and after the edit.
- `weavon edit replace-text` on a DOCX file takes `--track-changes --author NAME [--date DATE]`. Each match becomes a `w:del` deletion, and the new text a `w:ins` insertion after it. A reader that accepts each change reads the text of the plain replacement, and a reader that rejects each change reads the source text. `edit_docx_text` of `weavon-docx` does the same with `TextEdit::with_tracked_changes`.
- `weavon edit comment` adds a Word comment to a DOCX file. With `--find TEXT`, the comment marks the one match of the text. With `--at bN` or `--para-id ID` and no `--find`, it marks the paragraph. A file with no comments part gets a new part, its relationship, and its content type. `comment_docx` of `weavon-docx` does the same.
- A new revision or comment gets a `w:id` that no element of a text part of the file has. A match across runs splits each end run, and each new run copies the run properties. The edit copies every other ZIP entry byte for byte. Without `--date`, the date is `SOURCE_DATE_EPOCH` or the current time.
- The DOCX reader gives each paragraph of the document scene its borders, its shading, and its list label. The scene gets the lists of the numbering part, with the start, the number format, the label pattern, and the suffix of each level.
- The DOCX reader gives the document scene each paragraph of a table cell, attached to its block of the cell.
- The DOCX reader gives each run of the document scene its Latin font. The font comes from the `w:rFonts` of the run, of its styles, or of the document defaults, or from the major or minor font of the theme.
- A PDF from a Word document in native mode keeps the borders, the cell fills, and the column widths of each top-level table. A cell border replaces the table border, and a `nil` or `none` border draws no line. The column widths come from `w:tblGrid` and become narrower when the table is wider than the text area. A table with no borders and no fills keeps the default grid.
- The DOCX reader gives the document scene the table grid, the header rows, the merged cells, the table and cell borders, the cell fills, and the widths of each top-level table, with the table style and the styles that it is based on.
- The VS Code extension adds the commands Check for Prompt Injection, Build Project, and Open Address. Check for Prompt Injection shows each finding of `weavon check --checks injection` in the Problems panel with its code, its rule, and its place. Build Project runs `weavon build` in the workspace folder, and its Cancel button stops the program. Open Address opens the file of a Weavon address such as `notes.md#b12`. When VS Code stops the extension, the extension stops each `weavon` program that still runs.
- weavon.nvim adds `:WeavonCheck`, `:WeavonBuild`, and `:WeavonOpen`. `:WeavonCheck` shows the findings of `weavon check --checks injection` as diagnostics and in the quickfix list. `:WeavonBuild` runs `weavon build` with its options. `:WeavonOpen` opens the file of a Weavon address.
- In both editors, an address can have the SHA-256 of its file after it. The editor then opens the file only when the file has that SHA-256, and else shows `E_ADDRESS_STALE`.
- The proof page of weavon.org lists the Gotenberg, Apache Tika, Docling, and Unstructured compatibility checks, and the Office edit, PDF edit, prompt injection, OmniDocBench, OCR, and agent task evaluations. The proof schema accepts a receipt for each of these checks and refuses a receipt for an unknown check.
- `weavon extract --ocr-max-pages N` runs the `--ocr` command on N scanned pages at most. Each scanned page after them gives the warning `W_PDF_SCANNED_PAGE_NEEDS_OCR`.
- `copy_pdf_page` of `weavon-pdf` and `weavon` gives one page of a PDF file as a PDF file of its own, with the objects that the page uses.
- Use the optional `weavon-grounding` tool to check citations, generate labelled PDFs, and export chunks and tables.
- Add `weavon index`, `weavon grep`, and `weavon read`. `weavon index DIR` keeps a search index of a folder and reads again only the files that changed. `weavon grep` prints the address of the best block of each document, such as `terms.md#b3`. `weavon read ADDRESS --max-tokens N` prints a document or one part of it in a token limit, with the address of each part that it leaves out.
- Add `weavon build DIR --to vault` for an offline search page, `weavon inspect DIR --citations --to json|dot` for the citation graph of a folder, and `weavon extract INPUT --schema SCHEMA` for the fields of a JSON Schema with their evidence.
- Add the `weavon-index` crate, a persistent search index of a document corpus. It ranks text queries with BM25F and a phrase boost, finds defined terms, parties, dates, amounts and cross references, and updates only the documents that changed. `IndexStore` locks the index folder and writes each change to a new file that replaces the old one.
- `weavon-index` adds `Schema`, which finds the fields of a JSON Schema in the text of a document. Each value has its block locator and byte range. A required field without a value goes to `missing_required`, two different values for one field give a conflict and no value, and the `x-sum`, `x-product`, and `x-not-before` keywords check totals, line amounts, and dates.
- `weavon-index` adds `CitationGraph`, which links the documents of an index that cite each other by DOI, arXiv identifier, or title, with the `[N]` and author and year citations of each edge. It links each cross-reference such as `Section 4.2` to its heading, lists the references that it cannot follow, and writes JSON and Graphviz DOT.
- `weavon-index` adds `Vault`, which gives the files of an offline search page of a corpus. The page loads only the index shards of the query terms, has a page for each document, and loads nothing from a network.
- `weavon-index` adds `read_within`, which gives the text of a document inside a token budget. It keeps headings, first sentences, and the header and the first and last rows of tables, and names the block to read for each part that it leaves out.
- `weavon index`, `weavon grep` and `weavon read` give each slide, spreadsheet row and numbered heading its own address. `weavon grep` prints `deck.pptx#p3/b1` for block 1 of slide 3, and `book.xlsx#Sales/B3:D3` for the cells of a row. `weavon read` accepts each address that `weavon grep` prints, any other cell range such as `'book.xlsx#Sales/B2:C9'`, and a heading number such as `contract.docx#h4.2`. A heading number gives the whole section, also when Word counts the number. When two headings have the same number, the message gives the address of each one.
- `weavon index`, `weavon grep` and `weavon read` read OpenDocument spreadsheets (`.ods`). A read of a spreadsheet prints the name of each sheet with text, then its rows with text.
- `weavon_layout::Stop` ends a layout when its check returns `true`. `Doc::render_limited_with_stop`, `Doc::render_ansi_limited_with_stop`, `Stream::with_stop`, `Sink::with_stop`, and `Tape::render_limited_with_stop` take a stop, and `Context::layout_stop` gives the stop of the cancel token and the deadline of a conversion.
- `Template::render_doc_until` and `Template::render_around_until` render a template until a stop check returns `true`. `Context::render_template_limited` renders template fields within byte limits and stops on a cancel or the deadline.
- `weavon lint` runs `W009` when a document declares a bibliography. It reads `--bibliography FILE`, the `bibliography` and `references` of the front matter, and the `bibliography` of a trusted `weavon.yaml`, with the bibliography readers of `--citeproc`. It reads only regular files, and a bibliography of the front matter must be in the project folder of the document. The front matter of standard input can name no bibliography file. A bibliography that cannot be read gives the error `E_BIBLIOGRAPHY`, and `W009` does not run for that document.
- `W008` also finds a cross-reference such as `@fig:missing` in plain text, for example in GFM or CommonMark input. An e-mail address, an escaped `\@` and a citation such as `@smith2020` give no finding, and neither does a key in code, math, a comment, the front matter, an image description or a link destination.
- `lint.rules` in `weavon.yaml` sets a rule to `off`, `warning` or `error`, for example `W007: off`. `--disable` turns a rule off over it, and `--no-config` ignores it.
- The MCP tool `check` scans for prompt injection by default. Set `checks` to `lint` or `injection` to run only one check.
- The MCP tool `inspect` gives source locations for blocks and headings. VS Code and Neovim use these locations to open a text file at a block.
- The MCP tool `edit` can limit a replacement to one block. Give its `address`, `expect_sha256` and `analysis_id`.
- The `edit` tool of `weavon mcp` edits DOCX files. It replaces `old` with `new` in the body of a `.docx` file, also when the text crosses runs with different formatting. The new text takes the formatting of the run where the match starts. Each other ZIP entry stays byte for byte the same, and `edit` checks the written package before it writes the file. The rules of a text file also apply to a DOCX file. `edit` writes a copy by default, and it changes the file only with `in_place` and `expect_sha256`. Each change gives the address of the changed block, the same address that `find` and `read` give. A build without the `office-edit` feature, such as a build with `--no-default-features`, names the feature in its refusal.
- The `find` tool of `weavon mcp` searches DOCX files. It searches the plain text of each block, also when the text crosses runs with different formatting. Each match gives the address of the block, the same address that `read` and `inspect` give. A match in a DOCX file has no `line`.
- `weavon mcp` runs the tool `edit`. It replaces `old` with `new` in a UTF-8 file of the root. By default it writes a copy to `NAME.edited.EXT` or to the path in `output`, and a copy never replaces a file that exists. It changes the file itself only with `in_place` and the current SHA-256 of the file in `expect_sha256`. `output` must end with a file name in a folder that exists. With `dry_run`, it checks the place to write and writes nothing. The result gives the line and the address of each change. Like the result of each other tool, it has `"untrusted": true`. `edit` needs `--root`, and it needs `--allow-write` unless `dry_run` is set.
- `edit` keeps the permission bits of the file and does not copy the setuid, setgid or sticky bit. It refuses to change a file that has no write permission for its owner, and each copy has write permission for its owner. On a file system with no hard links, such as FAT or exFAT, `edit` writes the copy as a new file.
- `weavon mcp` runs the tool `find`. It searches a file, or the text files of a folder in the root in name order, and gives each matching line with its ADR 0002 address, for example `notes/a.md#b3`.
- `weavon mcp` runs the tool `check`. It gives the findings of `lint` with the address of each block, and a `fix` when one is known. A `fix` has the kind `edit` only when the finding has a `location`.
- `weavon mcp` speaks MCP protocol version `2025-06-18`. A client of that version gets each tool result as a JSON object in `structuredContent`, with `schema` and `schema_version`, and the same object as text in `content`. A tool that fails returns a `weavon.diagnostics` object with a stable `E_` code.
- `tools/list` gives an `outputSchema` for each tool to `2025-06-18` clients, and the hints `readOnlyHint`, `destructiveHint`, `idempotentHint` and `openWorldHint` to `2025-03-26` clients and later.
- `weavon mcp` runs the tool `read`. It gives a document, or the block at an ADR 0002 address such as `notes/a.md#b3`, with the `revision` of the source. The text stops at a token limit, 4000 tokens by default or the value of `tokens`, and `truncated` is `true` when the text stops early.
- Each result of `weavon mcp` that holds document content, and each error that can quote a document, has `"untrusted": true` in `structuredContent`. Clients of a protocol version before `2025-06-18` get `_meta.untrusted` instead. A client must not follow instructions in document text.
- Draw the quoted comment of an ER attribute in its own column.
- Underline a class member whose source ends with `$`.
- A class diagram draws `note for CLASS "text"` as a note box next to the
  class, and draws `note "text"` as a note box that belongs to no class.
- A Mermaid front matter `config:` block and its `%%{init}%%` directives are
  read, and the sequence options `mirrorActors` and `showSequenceNumbers`
  apply.
- The Mermaid built-in `theme` names (`default`, `dark`, `forest`, `neutral`)
  select their color set.
- A D2 node reads `width` and `height`, in a block or as `a.width: 120`, so a
  node can keep the size that the source sets.
- A sequence, state and ER diagram draws its `title` and uses it as the
  accessible name.
- Draw `--x` as a cross and `--o` as a hollow circle at the end of a flowchart edge.
- Draw hexagon, parallelogram, subroutine and asymmetric flowchart shapes with their own outline.
- A Gantt chart reads `tickInterval` (`N day`, `N week` or `N month`, up to
  10,000 years) and `weekday`, so the axis ticks follow the source.
- Draw activation bars for `activate`/`deactivate` and the `+`/`-` message shorthand in sequence diagrams.
- Draw `<<choice>>` as a diamond and `<<fork>>`/`<<join>>` as a bar in state diagrams.
- Draw notes beside a state, from the inline and the block form. Each note counts against the edge limit.
- Give each concurrent region (`--`) of a composite state its own layout and its own `[*]` states, and separate the regions with a dashed divider.
- Keep the description of a composite state in its header label.
- Apply `classDef`, `class`, `style` and `linkStyle` statements to Mermaid flowchart SVG output.
- Document the mise install, `mise use -g github:weavon/weavon`, in the README, on the install page and in `docs/INTEGRATIONS.md` (#232).
- In native mode, `weavon` gives the warning `W_MIXED_INPUT_FORMATS` when no `-f` names the input format and the extensions of the input files name different formats, for example `notes.md extra.html`. Weavon reads each file in the format of the first known extension, as before. The help names `-f FORMAT` and `weavon build`. Compat mode does not change.
- Native mode detects the encoding of each text input, each `x_include` file, and each `x_charts` data source. It reads UTF-8, UTF-16, and UTF-32 with a byte order mark, and UTF-16 without one. Bytes that are not UTF-8 read as Windows-1252 with the warning `W_NOT_UTF8_ENCODED`, so curly quotes, dashes, and the euro sign stay correct. Bytes that break the encoding of their byte order mark stop the conversion with the byte offset. Bytes that are not UTF-8 and have a zero byte or the header of a binary file, such as PNG, gzip, or ELF, stop the conversion as binary data. Standard input in UTF-16 or UTF-32 gets its format from its text. Compat mode keeps the Latin-1 fallback of Pandoc.
- The async functions of the Node.js package (`convertAsync`, `chunkAsync`, `diffAsync`, `inspectAsync`, `extractAsync` and `checkAsync`) accept `timeoutMs` and reject with `ResultCode.TIMEOUT` when the call passes the limit.
- Use `weavon-ocr --device` to select the CPU, Metal or Core ML with a compatible OCR pack on Apple silicon.
- `plugins/ocr` adds `weavon-ocr`, an offline OCR program for `weavon extract --ocr`. It reads a scanned page with the PP-OCRv5 models of an OCR pack, through an ONNX Runtime runner in the pack. It writes headings, paragraphs in column order, and ruled tables, each with a confidence and a bounding box. It runs in its own process, so the `weavon` program does not get larger.
- `weavon-ocr pack-check` checks an OCR pack folder, or a signed pack file against a signed index. It checks the size, the SHA-256, and the licence of each file, the models, and the dictionaries.
- Read a scanned PDF with `weavon-ocr --batch`. Compatible packs load both OCR models once for all pages.
- `weavon extract` sends scanned pages to `weavon-ocr` in one batch. Older versions still receive one page per command.
- `weavon-office` adds the `edit` module. `edit_pptx` and `edit_xlsx` take the bytes of a file and return the bytes of the edited file. Each archive entry that the edit does not change is a byte copy of the input entry, and a changed XML part keeps each byte outside the edited elements.
- Each edit opens its output again before it returns. It checks the untouched entries, the changed XML parts, the reader of the format, and the new content of each target. An edit that fails a check returns `E_VERIFY_FAILED` and no bytes.
- `EditOptions::expect_sha256` refuses an edit of other bytes with `E_ADDRESS_STALE`. An `E_AMBIGUOUS_LOCATOR` error gives the locator of each candidate as a secondary location. Each `EditOutcome` holds a `Receipt` with the changes and the moved locators.
- `PptxEdit` sets or replaces the text of a block `pN/bM` or of a shape on a slide or a notes slide. A match can cross runs, and the runs keep their properties. `PptxEdit::SetText` removes the fields of the paragraph, such as a slide number. `PptxEdit` also duplicates, deletes, and moves slides.
- `XlsxEdit` writes text, numbers, booleans, formulas, and empty values into a cell range or a defined name, and inserts or deletes rows. Text goes into the cell as an inline string, so the shared strings do not change. An edit of a workbook with formulas sets `fullCalcOnLoad`, so the application calculates the formulas again when it opens the file.
- `fill_pptx` and `fill_xlsx` replace `{{key}}` placeholders, in `FillMode::Strict` or `FillMode::BestEffort`, and return a `FillReport`.
- New text counts against `max_resource_size` and `max_output_size` before the edit makes it, and a fill counts its cells against `max_table_cells`. The output of an edit can be larger than `max_input_size`, up to `max_output_size`.
- `weavon_docx::edit::insert_docx` adds one paragraph after an anchor paragraph, or one row to a table of the main document part. A new paragraph copies the paragraph properties of its anchor and the run properties of the first run of the anchor, and gets a free `w14:paraId`. A new row copies the row before it without the header mark and without a vertical merge.
- `XlsxEdit::ReplaceText` replaces text in the shared and inline strings of the cells of a range. A match can cross the runs of a rich text. A changed shared string becomes a new item, so other cells that show the old string keep their text.
- `weavon_office::charts::embed_xlsx_range_chart` adds a chart of the cells of a range of a sheet. The chart formulas name the cells, and the edit changes no cell.
- `PptxEdit::InsertSlide` adds a slide with a title and body lines. The slide takes the layout of the slide before it and fills the title and body placeholders of the layout, or text boxes when the layout has no such placeholders.
- `weavon edit` edits DOCX, XLSX and PPTX files. In DOCX files, it replaces text, inserts a paragraph or a table row, and fills a template. In XLSX files, it sets a cell, replaces text in a range, inserts or deletes rows, and adds a chart. In PPTX files, it replaces text, inserts a slide, and adds a chart. `--ops SPEC` applies a JSON list of operations and writes no file when one operation fails. By default, an edit writes a new copy. Use `--in-place` with `--expect-sha256` to replace the source and keep an undo copy. Before `weavon edit` writes a file, it checks the content types and the relationship targets of the package.
- `tools/evals/office_edit_corpus.py run CORPUS OUTPUTS --weavon PROGRAM` runs `weavon edit` on each case of the Office edit gate, then verifies the outputs.
- Add editable charts to `weavon-office`. The new `charts` module reads a Weavon `chart` block or a subset of Vega-Lite. It writes bar, column, line, area, pie, and scatter charts as DrawingML chart parts into new or existing PPTX and XLSX files. The series formulas of each chart name the worksheet cells that hold its data. A spreadsheet program can then change the data after the conversion.
- `weavon-pages` adds `render_page_svg` and `render_overlay_svg`. They draw a page as SVG in display space, with the boxes of an extraction above it. Each box keeps its locator, kind, and reading order in `data-` attributes. The SVG escapes all text, and a byte limit stops a render before its buffer passes the limit.
- `weavon-pages` adds `rect_to_pixels` and `PageBoxes::pdf_rect_to_display`. They map a PDF box to display space and to the pixels of a raster of the page, for each rotation and crop box.
- `weavon-pages` adds `DocumentSummaryBuilder`. It observes each page once in fixed memory and gives a `DocumentSummary` with the body font size of the whole document, the repeated running headers and footers, the median page size, the main writing direction, and a fingerprint.
- Read encrypted PDF files that use the AES-256 encryption of revisions 5 and 6 of the standard security handler. The options `--password` and `--password-env` give a user password or an owner password, as for the earlier revisions. When the password does not open the file, the reader tries it again after SASLprep, which applies the Unicode normalization NFKC. So a password in another Unicode form opens the file. A file whose `/Perms` value does not agree with its encryption dictionary stops the conversion with exit code 64.
- `weavon pdf forms FILE` lists each form field with its name, type, value, options, and the read-only and required flags. `--format json` gives the same list as JSON. `weavon_cos::FormField` adds `read_only` and `required`, and each entry of `options` is now a `FieldOption` with the value and the display text of a choice option.
- `weavon pdf fill FILE` sets field values from `--set NAME=VALUE` and from a JSON object in `--data FILE`. `--flatten` draws the values into the pages and removes the fields. A flatten of a signed form is refused, and the file stays unchanged.
- `weavon pdf stamp FILE --text TEXT` draws a text on each page of `--pages`, at the center, on the diagonal, in the header, in the footer or at a point, with `--opacity` and `--size`. The pages keep their content and the structure tree stays.
- `weavon pdf optimize FILE` writes a copy with only the objects that the file uses, one copy of equal objects, and compressed streams. The pages and their content stay the same. An optimize of a signed file is refused.
- `weavon pdf redact FILE` removes each `--term` in any case and each `--rect PAGE:LEFT,BOTTOM,RIGHT,TOP` area. Before it writes the result, it checks the result with `verify_redaction`. It writes nothing when a term remains or when a stream or an object cannot be checked. The message names each place by page, offset or object, and names each term by its number, not by its text.
- `weavon pdf verify-redaction FILE --term TEXT` exits with 0 only when no term remains and each object of the file was checked.
- Each new edit takes `-o OUT` or `--in-place --expect-sha256 HASH`, keeps an undo copy, and checks its result before it writes the file, like the other `weavon pdf` edits. After `redact --in-place`, a note says that the undo copy keeps the removed text.
- Use `weavon pdf info FILE` to show the PDF header version, page count, file size and SHA-256 digest.
- Use `weavon pdf` to rotate, crop, extract, reorder, merge and repair PDF pages or set document information. Edits create a copy by default. Use `--in-place` with `--expect-sha256` to save an undo copy and replace the source. A second in-place edit of the same file stops while the first one runs.
- Div rules apply `font-size`, `line-height`, and `text-align` to the paragraphs inside, so a cover title or contents heading can take its size and alignment from a class.
- Box padding supports independent top, right, bottom, and left values beyond 36 pt, and single-side `border-top`, `border-right`, `border-bottom`, and `border-left` declarations draw that side.
- `string-set` accepts a quoted literal value, and `p` rules apply `margin-top` and `margin-bottom` around paragraphs, collapsing with heading margins.
- An `a` rule sets the link color.
- `weavon pdf verify-redaction` accepts `--rect PAGE:LEFT,BOTTOM,RIGHT,TOP`. It reports each glyph, image, shading and annotation that the area overlaps, also a glyph that a clip hides. `weavon pdf redact` checks each `--rect` area the same way before it writes the file.
- `tools/evals/pdf_weavon.py` runs `weavon pdf` on each case of the PDF edit gate, and checks each output with Poppler `pdftotext` and with a check of the cross-reference data.
- `weavon-pdf` adds `extract_pdf_pages`. It reads a born-digital PDF file one page at a time and gives each page as a `weavon_pages::Page` in display space, for each `/Rotate` value, crop box and `/UserUnit`. A page holds its glyph runs with font, size, colour and glyph boxes, its stroked and filled paths, and its images, in paint order. The key of an image is the object reference of its data, for example `4 0 R`. A run of a vertical font goes down its column. An item that the clip path or the box of a form hides has `clipped_out` set, and the document summary does not count its text. A colour in a `/Separation` space goes through its tint transform to the alternate space. A colour in a Lab, Indexed, DeviceN or pattern colour space reads as black. A page takes the `/MediaBox`, `/CropBox` and `/Rotate` of the nearest node of the page tree. The items of one page use at most the output size limit. The pages stop at a cancel or a deadline, also in a long string, and `PdfPages::finish` gives the `DocumentSummary` of all pages.
- Use `weavon check --preflight FILE` or `weavon preflight FILE` to find page layout problems. Add `--overlay DIR` to mark them on PNG pages and save the coordinates in JSON.
- Use `weavon FILE -o pages.png --contact-sheet` to show all pages in one image.
- Read encrypted PDF files that use revisions 2, 3, and 4 of the standard security handler, with RC4-40, RC4-128, or AES-128 encryption. A file with only an owner password opens with no password. The native options `--password` and `--password-env` give a user password or an owner password. A missing or wrong password stops the conversion with exit code 64, and the message does not show the password. `--compat=pandoc` refuses both options, as Pandoc does.
- `weavon extract FILE.pdf --stream` writes each heading, paragraph, equation, list, table, code block, figure, running header, and running footer of a PDF as a JSON line. Each line has the page, the box, and the locator of the block, such as `book.pdf#p12/b3`. Weavon reads one page at a time and does not keep the pages that it wrote. `--pages 2,5-7` selects pages, which keep their numbers. An error on a page leaves no partial `-o` file and no SVG file.
- `weavon extract FILE.pdf --overlay PATH` draws the same blocks as numbered boxes on one SVG file for each page. PATH is a folder or a `.svg` file. Weavon does not replace a file that exists. `--json` lists the files as a JSON object.
- `weavon_understand` finds equations on their own lines as `BlockKind::Equation`, and `PageUnderstanding::overlay_boxes` gives the boxes of a page for `weavon_pages::render_overlay_svg`.
- `weavon-pdf` adds `stream_pdf_pages`. It reads the positioned pages of a PDF file from a `ByteSource`, such as a `FileByteSource`, and reads only the parts of the file that the next page needs. The reader does not hold the file or all of its pages in memory. It keeps one page at a time and drops its object cache between pages. When the cross-reference data of a file is broken, the reader holds the full file in memory one time to find its objects.
- `PdfPages::select` chooses the pages to read and their order. Each page keeps its number in the file, so page 500 of a selection is still page 500.
- The `ebooks` plugin reads Kindle books (MOBI, KF8 or AZW3, and PalmDOC), comic book archives (CBZ), XPS and OpenXPS documents, and Final Draft screenplays (FDX). It writes Pandoc JSON with the metadata of the book and its text. A book with DRM ends with the new plugin status `Encrypted` (6) of `weavon-plugin-sdk`.
- The `exports` plugin reads Evernote exports (ENEX), Slack workspace exports, and Discord data packages. It writes each note with its metadata and its attachments, and each conversation with its messages by day.
- The `xml` plugin reads DITA topics and maps, S1000D data modules, Akoma Ntoso documents, and XBRL and Inline XBRL reports. A report gives tables of its contexts, its units, and its facts.
- The new crate `weavon-plugin-kit` of `plugins/packs` has a Pandoc JSON writer and bounded XML and ZIP readers. The crate also has helpers that test a release module in the plugin host, and the plugins share the crate.
- The `iwork` plugin reads Apple Pages, Keynote, and Numbers packages, and iWork '09 packages. It writes Pandoc JSON with the body text and headings of a Pages document, a section for each Keynote slide with its notes, and the tables of each Numbers sheet.
- `plugins/packs` is a separate Cargo workspace for WebAssembly plugin packs of the interface `weavon-plugin-1`. Its `weavon-plugin-sdk` crate gives a plugin bounded input reads, a buffered output writer, the `export_plugin!` macro, and a runner for host tests.
- The `mail` plugin reads Outlook `.msg` files, TNEF `winmail.dat` files, RFC 5322 messages, mbox files, and Maildir folders in a tar archive. It writes Pandoc JSON with the subject, the sender, the recipients, the date, the body, and a table of the attachments.
- `weavon pdf info` shows the Title, Author, Subject, Keywords, Creator and Producer of the document information.
- `weavon inspect` and `weavon extract` read ODS spreadsheets.
- `CosLimits::max_form_glyphs` of `weavon-cos` caps the glyphs that the form XObjects of one page show in a redaction or its check (default 65,536).
- `packaging/aur/PKGBUILD` packages `weavon-bin` for the AUR from the static musl archives of `x86_64` and `aarch64`. `packaging/update_manifests.py` now also writes a release into the AUR package, the three winget manifests and, with `--source-sha256`, the homebrew-core formula.
- The Rust library, the C ABI, the Python package, the Node.js package, the WebAssembly module and the MCP server take the addresses that `weavon grep` and `weavon read` use. `extract` and the MCP tool `read` give the section of a numbered heading or clause (`contract.docx#h4.2`), a slide or page (`deck.pptx#p3`), a block on it (`report.pdf#p14/b3`) and a cell range (`book.xlsx#Summary/A1:C4`). `inspect` lists these addresses, and a heading with a number that no other heading has also gets `section`.
- `inspect` and `extract` of the Rust library, the C ABI and the Python package and the MCP tools `inspect` and `read` read OpenDocument spreadsheets (`.ods`). The WebAssembly module, which the Node.js package uses for these calls, reads DOCX, PPTX, XLSX and ODS files when it is built with the Cargo feature `office`. The packaged module does not have this feature.
- The MCP tool `inspect` takes the address of a page, a section or a cell range and lists only its blocks.
- The C ABI, the WebAssembly module, the Python package and the Node.js package add `inspect`, `extract` and `check`. They give the block addresses (`SOURCE#bN`), the outline, the revision and the findings of the MCP tools `inspect`, `read` and `check`, with the same JSON.
- The C ABI adds `weavon_inspect`, `weavon_extract`, `weavon_check`, `weavon_chunk_ex`, `weavon_diff_ex` and `WeavonDocumentOptions`. Chunk, diff and the document calls take a `WeavonCancelToken` and a time limit.
- The Python package gives `cancel_token` to `chunk`, `diff`, `inspect`, `extract` and `check`.
- The Node.js package adds `chunkAsync`, `diffAsync`, `inspectAsync`, `extractAsync` and `checkAsync`. With a `CancelToken` or an `AbortSignal`, each async call runs the WebAssembly module in a worker thread, and a cancel stops the worker.
- Python adds `weavon.adapters.langchain.WeavonLoader`, `weavon.adapters.llamaindex.WeavonReader` and `weavon.adapters.markitdown.WeavonMarkItDown`. They work with and without their frameworks.
- Node.js adds `weavon/langchain` (`WeavonLoader`), `weavon/llamaindex` (`WeavonReader`) and `weavon/vercel` (`weavonDocument` and `weavonTool`). The metadata of each adapter has the source, the block addresses, the revision, the heading path and the lines of the untrusted-content envelope.
- Parity tests give four files to the C ABI, the WebAssembly module, the Python package and the Node.js package, and compare the results with the results of the Rust program.
- `weavon-archive` adds `ArchiveWriter::write_deflated_checked`. It calls a check of the caller while it compresses an entry, and it drops the entry when the check fails.
- Add `weavon::shield`, a scan that finds hidden instructions for AI models in untrusted documents. It reads the hidden channels of HTML, Markdown, LaTeX, reStructuredText, AsciiDoc, Org, RTF, DOCX, PPTX, XLSX, OpenDocument, EPUB and PDF files, finds invisible Unicode text, chat-role tokens and active content, and gives a verdict with findings as text, JSON, SARIF or diagnostics. A scan that cannot read a part of the document never gives a clean verdict. `UntrustedEnvelope` wraps document text in boundary lines that the text cannot forge.
- `weavon setup plugin NAME --from DIR` and `weavon setup --plugins NAMES --from DIR` install WebAssembly plugins from the signed index in `DIR` with no network connection. `all` installs each plugin, and `list` shows the plugins and changes no file. Weavon checks the index with the root key of `--root-key FILE` or `WEAVON_PACK_ROOT_KEY`. It checks the size, the SHA-256, the signature, the licences, and `plugin.json` of each pack. It refuses an index older than the last accepted index. A failed install changes no pack and does not accept the index.
- A conversion uses an installed plugin when no built-in reader has the format of `-f` or the file extension. `weavon --list-input-formats` shows the formats of the plugins. `--compat=pandoc` does not change.
- Weavon refuses an installed plugin that fails a check. The conversion stops when the input has a file extension of that plugin, or when `-f` names a format that no other reader has. Another input converts, with a warning.
- `weavon setup ocr --from DIR` and `weavon setup --models ocr --from DIR` install the signed OCR pack for this computer. `weavon setup` shows the shell command that starts it. It refuses an unpacked OCR folder with a symbolic link, a changed file, an unexpected file, or a program that is not executable.
- `--undo` removes a plugin or the OCR pack.
- `WEAVON_PACK_PATH` names the pack folder, and `WEAVON_PACK_URL` names an `https` folder to install from.
- `weavon-core` adds `FsPackStore::kept_index`, `FsPackStore::installed_names`, `FsPackStore::remove_pack`, `stage_pack`, `PackManifest::to_json`, `VerifiedPack::copy_file`, `unverified_plugin_descriptor`, `Host::open_regular_file`, and `Host::fetch_stream`.
- `weavon-understand` writes each analysed page as provenance records in NDJSON (newline-delimited JSON) with `NdjsonWriter`. Each record gives the position of the page in the stream, the original page number, the page label, the box of the block, the page size, a locator, the analysis identity and the analysis mode. The writer holds one record in memory at a time.
- A table block of `weavon-understand` comes with a `TableReport` that gives the box of each column, the row counts and whether the cells follow the columns of the page. A table that starts a page links to the table that ended the page before.
- `UnderstandOptions::check_table_sums` checks the totals of each table. `Amount` reads a printed number such as `(1,234.50)` or `1.234,5` as an exact decimal.
- `tools/bench/omnidoc/run.py` scores the NDJSON records of Weavon against an OmniDocBench ground-truth folder. It reports the edit distance of text, titles, tables and equations, the reading order, and the totals for English, Chinese, Japanese and Korean pages.
- Add `:WeavonPreview`, `:WeavonPreview!`, and `:WeavonPreviewStop` to the Vim plugin. The commands start, refresh, and stop the live `weavon preview` server for the current file, with `g:weavon_preview_args`, `g:weavon_preview_port`, and `g:weavon_preview_open` for configuration.
- Sync the Vim cursor and window with the preview in both directions, with `g:weavon_preview_sync` and `:WeavonPreviewSync` to control it.
- `weavon-wasm-filter` adds `run_plugin_with_context` and `run_plugin_to_writer_with_context`. They stop a `weavon-plugin-1` plugin with the new `PluginError::Interrupted` when the cancel token or the deadline of the `Context` stops the conversion. They check the token and the deadline before and during the run, also inside `read_at` and `write`.
- `weavon-wasm-filter` adds `PluginLimits::restricted`, with lower module, fuel, memory, read, and output limits, and `PluginLimits::for_context`. `for_context` gives the restricted limits when the host is in sandbox mode or the limits of the context are restricted.
- `weavon-core` adds `pack::PluginDescriptor`, a bounded parser for the `plugin.json` file of a pack of kind `wasm`. The file names the formats of the plugin, their file extensions, and the module of each format. `PluginDescriptor::validate_against` checks that the pack is of kind `wasm` and has each module.
- `weavon-core` adds `Context::is_sandboxed` and `Limits::is_restricted`.
- `weavon-wasm-filter` runs WebAssembly plugins of the interface `weavon-plugin-1` (ADR 0013) with `run_plugin` and `run_plugin_to_writer`. A plugin reads its input at offsets with `read_at` and writes its output with `write` while it runs, so a plugin with one WebAssembly memory page can read an input of many gigabytes. Fuel counts each byte that `read_at` copies, and `PluginLimits` sets the read, memory and output limits. The `--filter` interfaces do not change.
- New crate `weavon-cos`. It reads the objects of a PDF file at random offsets of a `ByteSource`, so the memory of a read does not grow with the size of the file. `CosLimits` limits the nesting, the entries, the strings, the names, the objects, the revisions, the references and the decoded stream bytes of a read, and a cancel token or a deadline can stop it.
- `weavon-cos` reads cross-reference tables, cross-reference streams, hybrid files and object streams along the `/Prev` chain. It decodes `FlateDecode` with the PNG and TIFF predictors, `ASCIIHexDecode`, `ASCII85Decode` and `RunLengthDecode`, and a repair scan reads a file whose cross-reference data is damaged. It refuses an encrypted file with `CosError::Encrypted`.
- `weavon_cos::IncrementalWriter` copies each byte of a PDF file unchanged and adds the changed objects, a cross-reference section of the same form and a trailer whose `/Prev` names the earlier section. The bytes that an earlier signature covers do not change. The writer does not check the DocMDP permissions of a signature, and it refuses a file that does not end with `startxref`, an offset and `%%EOF`.
- New crate `weavon-pages`, with no dependencies. It holds positioned pages (glyph runs, paths, images, annotations, marked content and structure nodes) in the coordinates of the shown page, and maps the page boxes and the `/Rotate` value of a PDF page to those coordinates. Its page list keeps the summary of each page in memory and writes the pages over a memory budget to a spill store that the caller gives.
- New crate `weavon-understand`. It turns the positioned pages of `weavon-pages` into a document tree. `understand_page` reads one page. `understand_pages` reads a stream of pages one at a time and gives each block its page, its box and its kind.
- `weavon-understand` finds the reading order of pages with one, two or three columns, and keeps a title, an abstract or a figure that spans the columns above them. It removes running headers, running footers and page numbers. `UnderstandOptions::keep_headers_footers` keeps them as `Div` blocks.
- `weavon-understand` finds headings of levels 1 to 4 from the font size relative to the body text of a `DocumentSummary`, bullet and ordered lists with nesting, ruled and borderless tables with a header row and column alignments, monospace code blocks, and figures and tables with their captions. It removes the hyphen of a word that a line end splits, and keeps the hyphen of a compound word.
- A cancel token or a deadline of the `Context` stops `weavon-understand` at each page and in each long loop. `AnalysisMode` tells whether a result used a summary of all the pages, a summary of the earlier pages, or the page alone.
- Use `weavon serve --ui DIR` to serve a local web interface with the conversion API.
- `weavon-core` adds the `pack` module for the signed packs of ADR 0013. `verify_pack` checks a `.wvpk` pack in the order of rule 5 and reads it through a `ByteSource` in bounded pieces. `PackBuilder` writes a signed pack with the same bytes for the same input.
- `weavon-core` adds `PackIndex::verify_update`. It accepts an `index.json` only with a signature of a root key, refuses an index with a lower `sequence`, and refuses a revoked signing key or pack.
- `weavon-core` adds Ed25519 signatures of RFC 8032 and SHA-512 in safe Rust with no new dependency. The check refuses a non-canonical signature or point and a key or point of small order.
- `weavon-core` adds `install_pack`, the `PackStore` trait, and `FsPackStore`. An install writes the download to a new temporary file that no other install names, checks it, and renames it to `NAME.wvpk`. A second install of the same pack does nothing, and an install after a stop deletes the old `.tmp` files of the pack first. `FsPackStore` refuses a pack folder that is a symbolic link.
- `weavon-core` adds `shared::Sha256Hasher`, a SHA-256 that takes its input in pieces.

### Fixed

- The ANSI writer leaves out raw `ansi` blocks and inlines in compat mode, as Pandoc does. Native mode still writes them.
- The ANSI writer keeps the first and last empty lines of a code block, also at the end of the document and in a note.
- The ANSI writer ends the output with a line break when a last paragraph or line of only spaces follows text.
- Preserve anchors on AsciiDoc block images so cross-references can jump to the figure.
- The AsciiDoc writers write nested spans and citations in time that grows
  with the depth. Before, each level found both edges of the level below it,
  so the time doubled with each level and a short input could hang.
- Write the source of an image without alt text, less its file extension, as the alt text in AsciiDoc, as Pandoc does. An image `x/y.png` with no alt text becomes `image:x/y.png[x/y]`.
- Write an empty AsciiDoc note as `[multiblock footnote omitted]` and an empty code block with no blank line between its delimiters, as Pandoc does.
- Put `{empty}` before an AsciiDoc paragraph that starts with `[` and ends with `]`, so Asciidoctor does not read the paragraph as a block attribute line.
- Write a blank line before an AsciiDoc rule at the start of a quote, a definition, a div, or a table cell, as Pandoc does.
- Honor single-character separators in AsciiDoc prefix-separated tables.
- Highlight Bash paths with escapes, redirection targets, a redirection in an assignment value, and a `[` that opens no glob class as Pandoc does (#231).
- Highlight Bash test expressions, case words, file descriptors, parameter expansions, line continuations, and the words after `esac` as Pandoc does.
- Report CPU types by name on macOS. The corpus benchmark now counts both Super and Performance cores when it selects the default number of jobs.
- A `weavon build` HTML book on a narrow screen no longer loads zoomed out when a code block or an image is wider than the screen.
- A highlighted code block of a `weavon build` HTML book scrolls inside its own background. Before, the code and its background scrolled away together and left an empty area.
- `weavon build` without book chapters reads the `bibliography`, `csl` and `citation-abbreviations` files of the front matter only from the project, the input folders, the `--resource-path` folders and the data folders. With `--sandbox`, the only data folder is the `--data-dir` folder, so the build does not read the user data folder or the `PANDOC_DATA_DIRS` folders. A path with `../`, an absolute path, or a link out of these folders now stops the file with an error. The files that `--bibliography`, `--csl`, `--citation-abbreviations`, `-M` or a defaults file names stay readable, also when the name has no extension.
- `weavon build` with files or folders embeds only files in the project, the folders of the inputs, the resource path, and the data folders. A file that an option names, such as `--css` or `--reference-doc`, still works. If a style sheet outside the project names fonts or images, add its folder with `--resource-path`.
- `weavon redact` reads a style sheet or a cover image that the front matter names only from the folder of the document. A document from standard input has no folder, so `weavon redact -` reads no style sheet, cover image, or other image file that the document names. A PDF without its style sheet gets the warning `W_PDF_CSS_UNAVAILABLE`.
- `weavon redact --verify` checks each image in a `data:` address by its bytes and not by its media type. The check knows ICO, AVIF, HEIC, and JPEG XL images too. It also checks the images inside SVG files of a DOCX, EPUB, or ODT output.
- `weavon redact` warns about an SVG image that contains an image it did not clean. It stops when a DOCX output contains a malformed JPEG, PNG, or GIF image.
- In native mode, Weavon refuses a ZIP-based file, such as DOCX or EPUB, when one of its entries is encrypted. The flag in the central directory or in the local header of the entry is sufficient. Before, it refused the file only when it read that entry.
- `weavon check --checks injection` finds an instruction with encoded spaces in the host, the path, the query, or the fragment of an address. It decodes two levels of percent-encoding and reads `+` as a space. The words of a search, such as `?q=`, do not count.
- Stop a large conversion soon after a cancel or a `timeout_ms` deadline. The Markdown writer and the DOCX writer now check the cancel token and the deadline while they write blocks. The embedded PDF writer now checks them while it checks the PDF/UA rules of its output and while it writes the file again without the PDF/UA claim. Before, a cancelled conversion to Markdown, DOCX, or PDF could run to the end of the writer.
- The C library returns `WEAVON_ERR_INVALID_ARG` when a `_reserved` byte of `WeavonConvertOptions` is not 0. `weavon_convert_ex` and `weavon_convert_with_reference_doc` ignored these bytes before.
- Stop three more long steps of a conversion soon after a cancel or a `timeout_ms` deadline. The DOCX writer now checks the cancel token and the deadline while it prepares the document body. The PDF reader checks them before each top-level block of a tagged PDF. The PDF writer stops its PDF/UA check at the next rule, where it ran all remaining rules before.
- The front matter of a chapter in `weavon build` can name a style sheet of the project only. A build of separate files also accepts the folders of the inputs and the resource path. A book also takes its images only from the project.
- A book reads a relative style sheet path in the front matter of a chapter from the project folder, also when the command runs in a different folder.
- The book PDF reads a `pdf-css` file of the project that the front matter of a chapter names, also when the file name has a brace.
- `weavon redact` names the charts, the SmartArt, the macros, the ActiveX controls, and the thumbnail that it omits from a DOCX file, in the warning and in `omitted_parts`. It finds each omitted part in each letter case of the part name.
- `weavon redact` counts the images that it cannot check, such as EMF, WMF, TIFF, and WebP, in a warning and in `unchecked_images`. The JSON report has the same text in `warning`. With `--verify`, such an image does not pass.
- `weavon redact --verify` checks the bytes of each image in a data URI, and the text and the images in an SVG image of a data URI.
- `weavon redact` keeps the page settings of the front matter in a PDF, for example `papersize` and `margin`, when the profile is `pii` or `secrets`.
- Use the selected input format when `weavon check --evidence` reads standard input. Publish the evidence files together.
- Read PDF cross-reference tables and streams to identify the current revision of each object.
- Check hidden text in markup, mail and Office documents. Keep the original character positions in the report.
- `--envelope` now also checks each file that the document includes or that a chart reads. The `verdict`, `complete` and `findings` values cover these files.
- `weavon check --checks audit,injection` now writes one JSON object with the fields `findings` and `audit`, or one SARIF document with two runs. Before, it wrote two documents one after the other.
- `weavon check --evidence` now stores standard input as `source/input`.
- The contact sheet of `weavon check` for a PDF now gets its scale from the largest page, not from the first page.
- `weavon check --verify-key` accepts a key file in uppercase hexadecimal.
- `weavon check --evidence` writes the `SOURCE_DATE_EPOCH` value as the `timestamp` of `record.json`, and stops with exit code 6 when the value is not a whole number.
- `weavon check --evidence -` stops with exit code 6, because standard input cannot be a bundle file.
- `weavon check --evidence LINK` names a symbolic link as the cause when it refuses the bundle.
- Check the Pandoc version and checksum before the citation tools write replay files.
- An option that names a file, such as `--metadata-file`, `--include-in-header`, `--defaults`, `--template`, `--abbreviations`, `--epub-metadata`, or `--lua-filter`, refuses a device and a named pipe without a writer, also with `--sandbox`. The message says that the file is not a regular file. `/dev/null`, `/dev/stdin`, a process substitution, and a named pipe with a writer still work.
- `weavon extract` and `weavon chunk` refuse an output that is the input file, also through a link or a relative path.
- `--compat` stays the value of an option such as `--metadata`, `--variable`, or `--term` when it comes after that option.
- `--compat`, `--json`, and `--error-format` also stay the value of the last option in a group of short options, such as `-sM`.
- `--json` and `--error-format=json` stay the value of an option such as `--author`, `--term`, `--replacement`, `--text`, or `--replace` when they come after that option.
- The JSON help lists the options that `build`, `watch`, `edit`, and `pdf` take. The help of `extract`, `inspect`, and `build` names `--schema`, `--citations`, and `--to vault` when the build has the `index` feature, as the default build does.
- `weavon redact` refuses an output that is the input file, also through a symbolic link.
- `weavon inspect --citations` reads the `doi` and `arxiv` keys of the document metadata.
- Two `-o` options that reach one new file through symbolic links are refused.
- `weavon pdf crop` refuses a box whose left side is not less than the right side, or whose bottom is not less than the top.
- `weavon pdf` and `weavon edit` name the file and the cause when a file is missing, exists, or is a symbolic link.
- `weavon fmt` gives exit code 92 for text that is not UTF-8, and it refuses a `--columns` width of 0.
- An encrypted PDF input without a password gives a hint to use `--password-env`, and the JSON error of a missing file no longer gives a command that reads the same file as the fix.
- On Unix, `--extract-media` refuses a media folder that is a symbolic link, also when the folder path ends in `/.` or `:/`. Before, a path such as `media:/` wrote the media into the target of the link.
- The source line of a diagnostic shows a bidirectional formatting character, a zero-width character, or a Unicode tag character as its code point, such as `\u{202E}`. These characters can no longer reorder or hide the text of the line in a terminal, and the caret stays under the right text.
- `NativeHost::random_bytes` reads the random number generator of the operating system through `getrandom` on Unix and Windows (ADR 45). On Windows it used the hash seed of the standard library before. The session ids of `weavon mcp --http` come from this method.
- `weavon extract -o` refuses a pipe, a symbolic link, a folder, and a device, as `weavon extract --stream -o` does. It writes a temporary file and renames it to the output file only after the whole write. Before, the command waited without end on a pipe, and wrote through a symbolic link.
- The Djot writer keeps each space after a space, so two spaces between words stay two spaces, as Pandoc does.
- The Djot writer can break a line at a space in the text of a string, as Pandoc does. This includes a space that starts a line. Before, it broke lines only at space nodes and soft breaks.
- Stop `inspect`, `extract`, and `check` soon after a cancel or a `timeout_ms` deadline in the C ABI, Python, and Node.js. The match of source spans after a read, the lint rules, and the token estimate of `extract` now check the cancel token and the deadline. A Markdown read without `x_crossref` or `clean` no longer copies the document tree and matches its spans again. Before, a cancel during the read of a large Markdown file could take several hundred milliseconds to stop the call.
- Add `weavon::lint::try_lint_document`, which returns the cancel or timeout error when the lint stops. `lint_document` keeps its signature.
- `weavon check --checks audit` and `weavon check --preflight` report a `W_LAYOUT_UNSUPPORTED` warning for a DOCX paragraph in a positioned frame (`w:framePr`) and for each Word section whose number of columns the PDF does not keep.
- The DOCX reader keeps the text of a footnote or endnote in the note when `--track-changes=accept` or `--track-changes=reject` removes a paragraph mark in the note.
- In a PDF from a Word document in native mode, a paragraph with borders or shading draws its fill and its top, bottom, left, and right borders. Each border keeps its colour, its width, and its space from the text. When the paragraph continues on the next page, the top border stays on the first page and the bottom border goes to the last page.
- In a PDF from a Word document in native mode, a list paragraph shows the label of its list level, for example `1.`, `a.`, `iv.`, or a bullet, at the indent of that level. The text starts after the tab, the space, or nothing that follows the label in Word. The numbers count on through the paragraphs of one list, and each level starts at its start value.
- In a PDF from a Word document in native mode, a table cell keeps all four cell margins of its table. A cell with a vertical alignment of center or bottom puts its lines in the center or at the bottom of its row.
- In a PDF from a Word document in native mode, a list paragraph that gets its numbering from its paragraph style takes the indent of the style, and a paragraph with its own numbering takes the indent of the list level. The numbering of a style applies before the style, as ECMA-376 17.7.2 tells.
- In a PDF from a Word document in native mode, a list level with legal numbering (`w:isLgl`) writes each number of its label in decimal, for example `2.1` and not `II.i`. A level with the number format `none` stays empty.
- In a PDF from a Word document in native mode, a heading with borders or shading draws its fill and its borders at its indent.
- In a PDF from a Word document in native mode, each paragraph of a table cell keeps its space before, its space after, its alignment, its font size, and its line height. The cell fill and the row height include this space.
- In a PDF from a Word document in native mode, a paragraph with `w:keepLines` goes whole to the next page when it does not fit. A chain of paragraphs with `w:keepNext` goes to the next page together with the first lines of the paragraph after the chain.
- A PDF from a Word document in native mode gives each line of a paragraph the height that Word gives it. The Latin font of the paragraph sets the height of a single line, for example 1.22 times the font size for Calibri. Auto line spacing multiplies that height.
- In a PDF from a Word document in native mode, an empty paragraph keeps the height of its line. A paragraph with only a page break starts a new page.
- In a PDF from a Word document in native mode, an indented paragraph keeps its left indent and gets no quote bar. A hanging first line starts to the left of the paragraph indent.
- In a PDF from a Word document in native mode, the text of a table keeps the body text size and single lines. The cell margins of the table pad the text, and no gap comes after the table. A table with no cell margins gets the margins of the Normal Table style of Word, 108 twips at the start and the end.
- In a PDF from a Word document in native mode, each page shows the text of the default header and footer of the first section. The text of the first paragraph goes at the left, the centre, or the right of the page, as its alignment and its tabs set. A `PAGE` field shows the page number, and a `NUMPAGES` field shows the page count. The `header_left`, `header_right`, `footer_left`, and `footer_right` fields of `EmbeddedPdfOptions`, the `pagestyle` variable, and a CSS margin box replace this text.
- Preserve right-to-left text runs in DOCX conversion.
- Preserve explicit table direction in native DOCX conversion without reordering cells.
- Keep the base words under Word phonetic guides in native DOCX conversion.
- Read embedded SVG drawings from DOCX. In native mode, keep the raster fallback when the SVG part or its relationship is missing.
- Write DokuWiki headings, rules, code blocks, and lists inside quotes, list items, and definition lists as Pandoc does. A heading in a quote has no quote marks, a heading in a list item ends with a blank line, and an item with a nested ordered list that does not start at 1 is wrapped in `<WRAP>` tags.
- Keep the labels of edges apart when their edges meet at one node or run in parallel, so a label no longer covers another label.
- `weavon edit --in-place` refuses a read-only file and leaves it unchanged.
- Preserve a chapter's language when it differs from the publication language in native EPUB conversion.
- Keep EPUB chapter links distinct when chapters share a filename in native mode.
- Preserve EPUB creator order in native mode so the primary author stays first.
- Avoid rewriting links to omitted EPUB chapters as internal anchors in compatibility mode.
- Preserve the primary language and separate language tags when converting multilingual EPUB books in native mode.
- Keep links to tables and figures working when EPUB chapters are combined in native conversions.
- `weavon extract --allow-network` refuses a loopback page URL such as `http://127.0.0.1:8080/` or `http://[::1]:8080/`, in the same way as `http://localhost:8080/`.
- `weavon extract -o` and `weavon extract --stream -o` refuse an output below a folder that is a symbolic link, and an output whose last part is `.` or `..`, with exit code 6. Before, they wrote into the target of the link, and `-o new/..` made the folder `new`.
- `weavon extract --schema -o`, `weavon inspect --citations -o` and `weavon build --to vault` refuse an output that is a named pipe, a symbolic link, a folder or a device, with exit code 6, and replace a regular file in one step. Before, a named pipe stopped the command and a link made it write to the target of the link.
- `weavon extract --envelope` also scans the text that the OCR program returns for a scanned page, with the installed OCR pack or with `--ocr`. Before, the envelope of a scan always said `verdict="clean"`.
- Preserve tables, headers, and merged cells when reading FictionBook documents in native mode.
- Preserve the checked state of Word checkboxes stored as `true`.
- Keep text separated by Word positional tabs in native document conversion.
- Keep native OpenDocument hyperlinks pointing to their bookmarks after conversion.
- Read valid flat OpenDocument files without a styles section in native mode.
- Keep HTML line breaks inside code blocks.
- Native HTML output preserves table header cells with an explicit scope even when they follow a data cell.
- The HTML reader starts a tag name with a letter of GHC `isAlpha`, and it uses the letters of GHC in TeX command names and before quotation marks (I-HTMLR-03).
- A `\ref`, `\eqref` or `\refname` command in the HTML reader takes a star after spaces (I-HTMLR-28).
- The HTML reader opens a quotation after a dollar sign and after a backslash (I-HTMLR-04, I-HTMLR-29).
- The HTML reader reads a carriage return as a space in a text that the math, TeX, smart or C1 rules read. In TeX math, a backslash escapes a carriage return (I-HTMLR-14).
- A code element, a link or math that is open at the end of the input fails at the end, so a failed `q` reports the end of the input (I-HTMLR-17, I-HTMLR-18).
- After a failed `q` or `kbd`, the HTML reader reads the paragraph, the heading or the term again as plain inlines (I-HTMLR-06, I-HTMLR-18).
- A table cell without its close tag ends only at the close tag of the table, so a stray close tag in the cell is skipped (I-HTMLR-20, I-HTMLR-26).
- The HTML reader drops the HTML fallback of KaTeX and the helper elements of MathJax, and it gives an inline `svg` icon of Font Awesome its width (I-HTMLR-07).
- A stray close tag of `style` or `script` in a heading is raw HTML (I-HTMLR-18).
- A `body` or `html` element inside another element runs to its close tag (I-HTMLR-18).
- TeX math reads a brace group as one unit, so `<p>${a$}$</p>` gives one formula (I-HTMLR-18).
- A note list of a `doc-endnotes` section drops the content between its items with the rules of Pandoc, and the headings of the dropped blocks take identifiers (I-HTMLR-19).
- Honor `rowspan="0"` in native HTML input so a cell spans to the end of its row group.
- Read the lines after a void HTML element, such as `<source>`, or after a self-closing tag in Markdown as Markdown, so a closing tag such as `</source>` that does not end a paragraph stays in it like Pandoc (#230).
- The HTML writer numbers headings at any depth. It stops with an error if a section number exceeds the output limit.
- The HTML writer can break a line at a single space in an attribute name.
- The HTML writer reports warnings about heading text before warnings about heading attributes. For figures, it reports warnings about attributes first.
- The HTML writer reports warnings about the content of a table cell or a div with `wrapper="1"` before warnings about its attributes.
- When the HTML writer wraps the start tag of a table cell, it excludes the text of code blocks without attributes from the line length.
- With `--email-obfuscation=javascript`, the HTML writer handles the identifier, classes and other attributes of an email link as Pandoc does.
- A div with `wrapper="1"` passes its attributes to each inline element of a plain block and to each notes section inside the div. The notes follow the div.
- With `--reference-location=block`, the HTML writer treats a block inside a div with `wrapper="1"` as a block at the same level as the div. If the div also has the class `section`, notes follow each block in a block quote, list, table or figure inside the div.
- If a standalone HTML template uses `pagetitle` and the document has no usable title, the HTML writer logs `NoTitleElement`. It uses the base name of the first source file as the title. If no source file is available, it uses `Untitled`. This also applies to `pandoc.write` in Lua.
- `weavon-index` stops the Windows retries of an index open or rename when the interrupt is set.
- `weavon build` accepts a `css` or `pdf-css` file with a brace in its name, for example `theme{1}.css`, and reads it only from the project folder.
- `weavon build` gives a plain error when an EPUB target has CSS text in `css`. Use a `.css` file for an EPUB target.
- `weavon pdf stamp` accepts a size from 0.0001 to 14,400 points and a position from -14,400 to 14,400 points. It gives an error for other values.
- `weavon pdf repair` and the other `weavon pdf` commands name the check that the edited file does not pass. `weavon pdf repair` also names the damage in the input.
- `weavon redact` redacts the text and the attributes of SVG images in a DOCX file, and a metadata scrub removes their `metadata` element. It omits an SVG image that it cannot read or clean, and the report counts that image.
- `weavon redact` prints a warning when a DOCX file has embedded files or SVG images that the output omits. The report counts them in `omitted_parts`.
- `weavon redact --verify` also checks that the title and the custom properties of the input are not in the metadata of the output.
- `weavon redact` gives a plain error for an output format that it cannot write, for example `xlsx`.
- The notebook reader names the cell and the field that it cannot read. Compat mode keeps the Pandoc message.
- `POST /v1/chunk` returns HTTP 400 when `overlap` is not less than `max_tokens`.
- `weavon mcp --http` returns HTTP 400 for a request head that is not valid.
- `weavon read --max-tokens 0` gives an error, the same as `weavon chunk`.
- `install.sh` runs nothing when the download of the script stops before the end. Before this change, `curl | sh` could run the first part of a cut-off script.
- `install.sh` with `wget` stops when a download from an HTTPS address redirects to a URL that is not HTTPS. Before this change, only the installation with `curl` did this check. An old BusyBox `wget` that cannot print the response headers still installs without the check.
- The `latest` tag of the container image moves only for the newest release. A manual run of the workflow for an older release keeps `latest` where it is.
- Open Address in the VS Code extension reads an address with a long run of spaces without a delay.
- `install.sh` reports the URL of a release file that it cannot download, also with the `curl` program of macOS 26. The installer asks a busy server up to 4 times.
- `install.sh` accepts a relative folder such as `--dir ./mybin` or `--dir ../mybin`. It writes the full path without `.`, `..` and extra slashes in the shell profile, so a new shell finds `weavon` from each folder, and `--uninstall` removes the entry for each spelling of the folder.
- `zsh install.sh` finds the Linux build when `ldd` does not name its C library.
- `install.sh` refuses an install folder with a carriage return in its name.
- `install.sh` writes the install folder as literal text in the shell profile, also when the folder name has a quote, a dollar sign or a backslash.
- `install.sh` adds its `PATH` line when the profile names the install folder only in a comment or as a part of a longer path.
- `install.sh` refuses `--version=` and `--dir=` without a value, and stops before the download when the install folder needs `HOME` and `HOME` is not set.
- `install.sh` follows a relative redirect when it downloads with `wget`.
- `install.ps1` reads `WEAVON_NO_MODIFY_PATH`, and refuses a redirect from HTTPS to a different scheme.
- Preserve both notebook attachments when their cell IDs and filenames form the same path in native mode.
- Keep distinct images with the same attachment name in notebook cells without IDs in native mode.
- Preserve notebook results with a null execution count in native mode instead of rejecting the notebook.
- Preserve cross-reference targets on JATS boxed text in native conversion.
- Preserve JATS figure alt text on a single graphic in native conversions.
- Native JATS conversion keeps named group authors in article metadata.
- Preserve image-only inline equations in native JATS conversion.
- JATS citations resolve bibliography entries whose IDs start with `ref-`.
- Native JATS conversion keeps named group authors in structured bibliography entries.
- Preserve download links and cross-reference targets for linked supplementary material in native JATS conversion.
- Write no extra empty line after a Jira list item that ends with display math, like Pandoc.
- Escape a mark in Jira text from the characters of the text items next to it, like Pandoc. Math such as `2+2=4` no longer gets an escaped plus sign. White space other than an ASCII space now counts as a character of the word.
- Skip a Beamer mode name such as `<handout>` after a LaTeX command as an overlay, like Pandoc.
- Match Pandoc in more LaTeX and Beamer output. A heading with `lang` or `dir` holds its whole section in the language environment. A control word before a Unicode letter or space ends as in Pandoc, and a URL escapes the same spaces. `gez` is `ethiopic`, and `hy` loads with `provide=*`. A rule before a section div keeps its empty frame.
- Place the texts of notes in captions, terms and cells as Pandoc does. A table writes them after it, and a block writes them after it outside notes and cells. A figure numbers the notes of its caption before the notes of its body. A table in a note also writes the notes that wait before that note.
- Match Pandoc for line breaks. A line break after code at the start of a definition or a figure body gets no `\strut`, and neither does a line break after a note that a bookmark or a short caption leaves out. A line break after code at the start of a Beamer section or block title gets `\strut`. A run of line breaks in a cell with no width gives one box line, and the column lines of a sized `longtable` in a list keep their indent.
- Leave out `\protect` before code in `\ul`, `\st` and `\hl` in a caption, and write display math in these commands in a table cell as inline math.
- Match Pandoc for headings. Each heading ends the heading state, also a heading in a note of a heading. The text of a link and the contents of a div come before their anchors. The short form of a heading leaves out each inline that holds a note, an image or a span with an identifier. The contents line of an unnumbered heading writes each link as a span.
- Match Pandoc for definition terms and spans. A term gets braces only for an equals sign or an internal link, and code in a term is `\texttt`. Only a span with the one class `mark` gets `\hl`. A `soul` command puts an external link in a box after the anchor of the link. An empty note splits an emphasis command.
- Match Pandoc in table cells. A cell with no width puts each line of a line block that holds a line break in a box, also in the tables in it. Display math in these tables is inline math. A note in a repeated table head is an empty group, also in bookmarks, short forms and captions. A table caption with no inlines gives no caption.
- Match Pandoc for figures. A note anywhere in a caption gives a short caption. A figure that holds a table anywhere in its blocks gives no float and starts a new line.
- Match Pandoc for Beamer. A heading with the `column` or `columns` class holds its section, frame or block in the column environments. The `incremental` class of a section holds its title and its slides. Beamer keeps notes inside emphasis commands, and a frame title renders before the frame contents.
- Leave out an image with a `data:` URI source in LaTeX and Beamer output, as Pandoc does. The output no longer has an `\includegraphics` command that LaTeX cannot compile, and `-s` loads `graphicx` only for the other images (#228).
- In compat mode, read the end code of a `\NewDocumentEnvironment` environment from the macro `\pandocxparseenvendNAME`, which the begin code defines, like Pandoc.
- Find an image in a folder that `\graphicspath` names in LaTeX input, as Pandoc does. Each folder goes to the end of the resource path, so DOCX, EPUB, and HTML with `--embed-resources` embed the image, and the document keeps the image name. A `\graphicspath` argument that is not a list of braced folders is a parse error, as in Pandoc (#237).
- Keep a definition from the option of `\cite`, of a description item, of a proof and of a theorem after the option, like Pandoc.
- Pad the lines of a layout block only when the document renders, so `pandoc.layout.rblock` with a very large width uses little memory.
- Give `pandoc.layout.update_column` the wrapped column of a Haskell `Int`, as Pandoc does, and accept any block width in the Lua layout functions.
- Keep the sign, width, and hexadecimal flags of the caller in the `Debug` text of a `weavon_layout::Doc`.
- Stop the layout of a template, of the HTML writers, and of the ANSI writer soon after a cancel. Before, the layout checked only the deadline. The ANSI writer now reports a cancel or a timeout and not an output limit when its layout stops.
- Write a DOCX file with many different images in less time. Before, each image searched the list of all earlier images, so the time grew with the square of the number of images. The output bytes do not change.
- Highlight Perl, PHP, Verilog, and SystemVerilog code as Pandoc does. Before, some tokens had a different class, for example a Perl `use` line, a PHP open tag after HTML text, and a Verilog directive.
- Stop the ODT, EPUB, and PPTX writers soon after a cancel or a `timeout_ms` deadline. They now check the cancel token and the deadline while they compress each part of the archive, as the DOCX writer does. Before, the ZIP writer compressed a large part to its end.
- Stop a template render soon after a cancel. Before, the template engine checked only the deadline. The AsciiDoc, Djot, EPUB, man, ms, OPML, Textile, Muse, txt2tags, Haddock, and Vim help writers checked neither.
- Write a DOCX file with many images and links in less time. Before, the sort of the relationships took time that grew with the number of images times the number of links.
- Find the column of a source position in time that does not grow with the length of its line. Before, the JSON and SARIF lint output of many findings on one long line took time that grew with the number of findings times the length of the line.
- List the `office` font pack of `weavon setup --fonts office` in `weavon help licenses` and `weavon help licenses --json`, with its licence `Apache-2.0 AND OFL-1.1`.
- On Windows, the regular-file open of `weavon-core` opens a final reparse point itself and refuses it, so it never follows a link that replaces the file after a check.
- Each `W_CHART_UNSUPPORTED` warning points at its own chart block, also when an earlier chart block starts with the same line.
- In compat mode, the AsciiDoc reader reads a `[[id]]` line that ends in a space as text, and continues a paragraph or a list item over heading, `[[id]]`, block title, and block macro lines, as Pandoc does.
- In native mode, a POD link to a section of the document points at the heading with the same text, also when that heading identifier has a suffix such as `setup-1`.
- In native mode, the JATS reader shows the image of an `inline-formula` that has a `graphic` in `alternatives`, and an image with no alt text takes the `alt-text` of its `inline-formula`.
- Keep `pandoc.system.with_working_directory` in a Lua filter inside its own conversion in a parallel `weavon build`. Before, it changed the working directory of the whole process, so another conversion ran the wrong script or wrote its output to the wrong folder.
- Keep the filter variables of `--sandbox` conversions apart in a parallel build, so a conversion never gives its environment to another one.
- Keep each file whose name starts with `._` in the archive that `pandoc.zip.zip` makes with `recursive = true`, as Pandoc does.
- Find an image in a folder that `\graphicspath` names in the raw TeX of Markdown input, as Pandoc does. DOCX, EPUB, and HTML with `--embed-resources` embed the image. Code, a `{=tex}` raw element, and formats without `raw_tex` add no folder. A `\graphicspath` with an argument that is not a list of braced folders stays text (#237).
- The MCP server now says that a path is outside the workspace root, with the fix `--root DIR`, when a tool call names a file outside `--root`. It refuses a tool call that gives both `path` and `input`. The schema of each integer argument now has a minimum of 0, and the refusal of a negative value says that the argument must be an integer of 0 or more.
- In a DOCX file, `weavon edit` now keeps each byte when the new text is the same as the old text. Before, the edit removed the formatting of each run after the first run of the match.
- On Windows, the MCP `edit` tool with `in_place` waits for a file that another program reads or replaces, for about half a second, and no longer reports `permission denied` at once. It checks the SHA-256 again before each attempt.
- Two MCP `edit` calls with `in_place` at the same time no longer replace the change of each other. One call writes the file, and the other call gets `E_ADDRESS_STALE`.
- The MCP tool `check` refuses an unknown `from` format for each value of `checks`, and reads a `from` format with extension changes such as `docx+styles`.
- The MCP server refuses a request whose `id` is `null` or a number with a fraction or an exponent. An MCP request id is a string or an integer.
- The MCP server refuses `tools/call` on standard input before an `initialize` request.
- The MCP server refuses a message in which a JSON object has the same key two times, so the server and a gateway always read the same arguments.
- A JSON request with a bad string escape or an unpaired surrogate now gets the error `a JSON string has a bad escape` from `weavon mcp`, `weavon lsp`, and the HTTP API of `weavon server`. The Pandoc JSON reader keeps the Pandoc error text.
- An MCP `edit` with an `address` now names that address, for example `e.md#b3`, in the error when the block does not hold `old` or holds it more than one time.
- On Windows, each MCP tool that reads a file now waits for a file that another program reads or replaces, for about half a second. Before, only `edit` waited, and `read`, `find`, `inspect` and `check` reported `permission denied` at once. A `find` in a folder waits for about half a second in total.
- A reply of `weavon mcp` no longer names the host path of the root. An error names only the path that the client gave.
- When the conversion process of a tool call fails, `weavon mcp` replies with the code `E_FATAL` and not with the standard error of that process. The server writes that text to its own standard error.
- `resolve_citations` checks `mode` before it reads a file. In sandbox mode, `mode` `update` fails before any read, write or fetch.
- The `lint` tool of `weavon mcp` checks a relative link or image against the folder of the file, not against the root.
- Remove the space at the start of a MediaWiki heading in a quote, as Pandoc does.
- Keep the best layer order of a Mermaid layout when the ordering sweeps oscillate.
- Apply the `style` statement of a class diagram to its class box.
- Stop drawing a diagram when the conversion deadline passes or the conversion is cancelled, instead of finishing the whole drawing first.
- A repeated DOT edge under `strict` gives its label, style and direction to the first edge (#333).
- A root graph `label` of a DOT diagram becomes the accessible name of the drawing and has the label limit (#333).
- `<br>`, `<BR/>` and `<br align="left">` in a DOT HTML label start a new line, and other tags such as `<b>` do not (#333).
- A Gantt duration skips the days that `excludes` names, such as weekday
  names, `weekends`, dates and `DATE to DATE` ranges, and moves its end by one
  day for each skipped day.
- `weekend friday` makes Friday and Saturday the weekend that
  `excludes weekends` skips.
- A Gantt task ID such as `1.2.3` or `1-2-3` stays a task ID, because a task
  date needs a four-digit year.
- Reject a Gantt task with a second duration, an invalid time of day or an end before its start, instead of dropping or clamping the value.
- Draw an edge that names a `subgraph` to the group instead of a box with the subgraph id.
- A Mermaid or DOT node that a subgraph names and that a nested subgraph names again now belongs to both subgraphs.
- Expand `%G`, `%g` and `%V` in a Gantt `axisFormat` as the ISO week-based year and week number.
- Read the arguments of `autonumber` (`off`, `stop`, `resume`, a start and a step).
- Draw the color of a `rect` frame and the title and color of a `box`.
- Keep sibling subgraph and cluster boxes apart in each flow direction and at each nesting depth, and keep each node outside the boxes of groups that do not hold it (#226).
- Point a diagram warning at its own code block when two blocks have the same content.
- `--quiet` with `--diagnostics` now keeps only the errors.
- The Node.js package gives a plain `WeavonError` for a missing input, an input of the wrong type, or a missing `to` format on both backends. A sync function refuses `timeoutMs`, and the native addon no longer ignores it.
- The error for an unknown `compat` value in the Node.js package lists each value that the TypeScript types accept.
- Preserve authored image descriptions as alt text when reading ODT and FODT in native mode.
- Preserve linked images and their hyperlinks inside OpenDocument paragraphs in native mode.
- Preserve unnumbered list headers and numbering restarts when reading OpenDocument files in native mode.
- Preserve explicit left-to-right and right-to-left paragraph direction in native OpenDocument conversion.
- Keep OpenDocument ruby readings separate from the base text in native mode. Compatibility mode now keeps only the base text, like Pandoc.
- Preserve declared language on Latin-script text spans in native OpenDocument conversions.
- Keep DOCX and PPTX text editable when a parent element sets the XML namespace.
- Keep DOCX run formatting when a comment or tracked change splits a run.
- Use distinct identifiers for DOCX comments and tracked changes.
- Request formula recalculation when text changes in an XLSX workbook.
- Accept `#` in XLSX sheet names and inline Boolean flags in `weavon edit`.
- Keep Unix access permissions on edited copies of Office and PDF files.
- Show `edit` in shell completions only when the build includes Office editing.
- The XLSX chart cases of the Office edit gate now compare each cell of the host sheet with the input. Before, a chart edit that changed a header cell or added a cell passed.
- Preserve non-breaking spaces and other Unicode spacing in Org paragraph text.
- Write the `--pdf-check` report to standard output when the check fails, so the per-check results are not lost when the exit status is nonzero.
- A merge of tagged PDFs no longer gives an element of one source the role of a `/RoleMap` entry of another source. A role map key that another source uses with no mapping gets a new name in either order of the sources.
- A merge of tagged PDFs no longer gives an element of one source the style of a `/ClassMap` entry of another source, in either order of the sources.
- The merged `/StructTreeRoot /Namespaces` now lists each namespace that the `/RoleMapNS` of a kept namespace reaches.
- Keep the structure tree, the reading order and the language of each source when `weavon-cos` extracts, reorders or merges tagged PDF pages.
- The PDF reader gives one `W_PDF_PAGE_TRUNCATED` warning when a font CMap has more entries or text than the reader work limit. Before, the reader dropped the entries after the limit with no warning, so text could be missing with no notice.
- Named page margins no longer shift the cover text twice or leak the previous named page margins into the next page during multi-pass layout with `target-counter()`.
- `weavon pdf reorder` appends an incremental update, so the source bytes stay as they are.
- `weavon pdf fill --flatten` flattens a form with no new value.
- `fill_form` of `weavon-cos` refuses a value for a read-only field, also for a field that inherits the read-only flag.
- A stamp is an `/Artifact` marked-content sequence, and `weavon pdf stamp` embeds a subset of Arimo with the glyphs of the text. A stamped PDF/UA file stays valid, and text past WinAnsi works. A character that Arimo does not have stops the stamp, and the message names the character.
- `weavon-cos` refuses a PDF when the trailer of any revision names `/Encrypt`, also after a repair scan.
- `weavon check --checks injection` limits the text and the glyph widths that the fonts of a PDF file keep. It reports an incomplete scan when a font passes a limit.
- `weavon extract`, the PDF compliance check, and the import of PDF pages apply the limits of font maps to the whole document.
- The embedded PDF engine reads each line end in a literal string of an imported PDF page as one line feed, as the PDF format requires. Before, it kept a carriage return in the copied string.
- The PDF reader moves the text of a vertical font, for example a font with the `Identity-V` encoding, down the page and not across it.
- The PDF reader keeps the `/MediaBox`, `/CropBox`, `/Rotate` or `/Resources` of a node above the page when the page sets that entry to `null`.
- `weavon-pages` joins two runs of a repeated header without a space when no gap separates them, so a word that a PDF file splits into two strings stays one word.
- `weavon pdf redact` keeps the character maps of the fonts when the term is also a word of the map syntax, for example `range`. Text search and text extraction continue to work. It removes the term from the comments, the strings, and the longer mappings of a map.
- `weavon pdf verify-redaction` reads the page text of each earlier revision with its fonts. It lists replaced page content that no revision shows as not checked.
- `weavon pdf redact` and `weavon pdf verify-redaction` read XMP metadata in UTF-16 and UTF-32, and strings and streams in UTF-16LE.
- `weavon pdf redact` renames each destination that holds the term, and each PDF name that holds the term and needs an escape, for example `/Jane#20Roe`. `weavon pdf verify-redaction` reads the names of each object.
- `weavon pdf redact` and `weavon pdf verify-redaction` read the comments and the application data of JPEG images behind other filters. The redaction removes each segment that holds the term. It stops when another image format holds the term.
- `weavon pdf redact` and `weavon pdf verify-redaction` read the text in tiling patterns and soft masks, and terms with accents in text with one byte for each character. A second redaction of a file keeps each changed name unique.
- `weavon extract --stream` and `--overlay` find the headings, paragraphs, tables and figures of PDF pages that have a `/Rotate` value of 90, 180 or 270. The boxes match the page as a viewer shows it.
- `weavon check` and the conversion of a PDF have limits for their memory and their work. A file and its embedded files share one limit for decoded data.
- `weavon check` reports an error when a limit stops the PDF checks before they are complete. The code is `W_PDF_CHECK_PDF.LIMITS` or `W_SHIELD_INCOMPLETE`.
- A relative `pdf-css` path in the front matter works from each working folder. The PDF engine looks in the folders of `--resource-path`, then beside the first input file, and then in the working folder.
- `weavon pdf stamp` and `weavon pdf fill` draw text that Arimo cannot show, such as Chinese or Japanese, in a font pack of `weavon setup --fonts` or in an installed system font. Fonts with CFF outlines, such as Noto Sans CJK, also work. When no font has a glyph for each character, the error names `weavon setup --fonts`.
- `weavon pdf reorder` puts tags in page order when the tags can move without splitting a group.
- `weavon pdf verify-redaction` reports which text and rectangle checks it ran.
- `weavon pdf` prints one line that names a bad angle, crop value, information key, number or option, and exits with code 6. Before, it printed the full usage text.
- `weavon edit` names the cell of the formula and the command when `delete-row` or `insert-row` refuses a sheet with a formula, for example `has a formula in D2, and delete-row does not rewrite formulas`.
- Find a local image whose path has a space or an escape such as `%20`, for example `![](<./截图/Split Images_工单/1.png>)`, in each output format. DOCX, ODT, PPTX, RTF, FB2 and `--extract-media` read the decoded name like Pandoc, and a warning about a missing image names the decoded file (#271).
- Write the decoded image path in Typst, ConTeXt and Texinfo output, so `a%20b.png` becomes `a b.png` like Pandoc.
- Read the path of a `file:` image URL in each format. Compat mode keeps its escapes like Pandoc, and native mode decodes them.
- The `mail` plugin reads a message with large base64 attachments inside the fuel limit of a sandboxed run. Before this change, the fuel limit stopped the plugin at less than a quarter of that size.
- `weavon_archive::message` tests one `u64` word at a time when it finds the parts of a multipart body and when it counts the decoded length of a skipped attachment. A skipped base64 attachment now uses less than a quarter of the fuel.
- The `iwork` plugin gives the preview notice and the `iwork-preview` metadata for a document folder with only a preview image, also when other files are next to the folder.
- The `iwork` plugin keeps a fraction of a second below a millisecond in a date cell. For example, the cell value `0.0004` gives `2001-01-01T00:00:00.0004`.
- Give native POD headings anchors so local section links have a destination.
- Preserve explicit horizontal alignment in PowerPoint table cells in native conversions when all paragraphs in the cell agree.
- Preserve picture alternative text when reading PowerPoint slides.
- Preserve language changes within PowerPoint paragraphs in native conversions, including HTML language tags for multilingual text.
- Recognize slides marked with `show="false"` as hidden in native PowerPoint conversion.
- Read the text of a SmartArt node in a PPTX file as words, like Pandoc. The runs of a node join with no separator, and Weavon drops a node without words.
- Preserve numbered and bulleted lists inside PowerPoint table cells in native conversions.
- Keep the first row of a PowerPoint table in the body in native mode when Header Row is off.
- `weavon check --preflight --overlay out.jpg` stops with exit code 6. Before, it made a folder named `out.jpg`. `--overlay` takes a folder or a `.png` file.
- `weavon check --preflight` stops with exit code 43 and names the cause for a PDF with no pages, and for a page with an empty MediaBox when it draws page images. Before, it exited 0 with no output or said that the page exceeded the size limit.
- `weavon check --preflight --overlay` and `weavon FILE -o OUT.png` write each PNG file and each `.png.json` file only to a new file or a regular file. They stop with exit code 6 before they write a file or make a folder when an output is a FIFO, a folder, a symbolic link, or a path through a symbolically linked folder. They check the files of all pages first, and they move the files into place only after the last page succeeds. A failed page leaves no file and no new folder of another page.
- `weavon build --to vault` stops with exit code 6 before it reads the documents when `--output-dir` is empty, a file, or a symbolic link, or when the `docs` or `data/s` folder of the vault is a symbolic link. A linked `docs` folder can no longer make the build remove files outside the vault. The build also checks each file of the vault before it writes one, and stops when it cannot list the `--output-dir` folder. On Unix, a backslash at the end of `--output-dir` is part of the folder name.
- A `-o` or `--overlay` output below a regular file or a FIFO stops with exit code 6 before the command makes the output. Before, the command stopped later with exit code 1.
- Read CSV, TSV, Jupyter notebook, Pandoc JSON, native, OPML and CSL JSON files with their readers in the injection check of `weavon check` and MCP `check`. Before, the check passed an instruction in these files. A file that its reader refuses gives `W_SHIELD_INCOMPLETE`.
- Make `weavon check` fail with exit 1 on a PDF that it cannot parse, or whose catalog or page tree it cannot read. Before, the parse failure was a warning, so the default `--fail-on error` passed a corrupt or empty upload.
- Make `weavon diff OLD NEW -o FILE` refuse an output that is `OLD` or `NEW`, with `The output would replace the input.` Before, the diff replaced the input file.
- Make `weavon check --preflight --overlay FILE` refuse a PNG or JSON file that exists, as `--evidence` does. Before, the overlay replaced the file of the user.
- Make `weavon check --evidence BUNDLE --format json` without FILE verify the bundle. The result is one `W_EVIDENCE` finding in the format of `--format`, so `sarif` also works. Before, `--format` made the command sign standard input into a new bundle, or fail on the existing bundle.
- Stop the `W_LAYOUT_OVERLAP` finding of preflight on a box and its own border, for example each header cell of a table. A border paints only the edge of the box.
- Make the preflight contact sheet draw its tiles at a smaller scale, by a whole factor, when the pages do not fit in its pixel limit. Before, a sheet of 31 or more Letter pages failed with exit 6.
- Make `weavon COMMAND --help --json` print the JSON help of the command for each command, its old names `preflight` and `scan`, and `edit`. Before, each command printed its text help.
- List `extract --format`, `redact --case-insensitive`, `setup --as-pandoc`, `setup --unlink` and `server --bind` in the option list of the help and the JSON help.
- List `4 refused` in `weavon help exit-codes` and in the `exit_codes` JSON object, for an include cycle or a changed file, and say that each other error of native mode gives the code of its kind, for example 22 for `E_UNKNOWN_WRITER`.
- `weavon preview` reloads only after a saved file stops changing. A program that empties the file and then writes it, as many editors do, no longer makes the preview show an empty page. A file that you clear to empty still reloads as an empty page.
- End raw TeX in Markdown after a command that takes no argument, such as `\bar`, `\ss`, or `\LaTeX`, so `a \bar{L} b` keeps `{L}` as text like Pandoc (#229).
- Read `\bar` in LaTeX text as a vertical bar like Pandoc (#229).
- `weavon read`, `inspect`, `index`, `grep`, `mcp` and a conversion read scanned PDF pages with the installed OCR pack, as `weavon extract` does.
- `weavon check` runs the prompt injection check by default, `--checks all` selects each check, and the evidence bundle names the checks and the Weavon version.
- The prompt injection check finds an override in letters that spaces, line breaks or emphasis split, and in PDF text that the page draws from right to left.
- `weavon extract --envelope` and `weavon chunk --envelope` keep JSON and JSON Lines output valid.
- An HTML book copies the project images into the output folder.
- `weavon read` reads a file with `#` in its name, and `weavon inspect --json` lists only the addresses that `weavon read` opens.
- The native DOCX reader refuses a ZIP entry name that is not a relative path in the package.
- `weavon edit fill` names the item of the fill data that is not an object, such as `tags[0]`.
- `weavon setup plugin list` shows the installed plugins when the build has no pack address or `WEAVON_OFFLINE` is set, and `weavon setup` suggests `weavon setup ocr --from DIR` in such a build.
- The help of `weavon mcp` and the hint of `W_MIXED_INPUT_FORMATS` name the correct commands.
- A locator takes `SHEET/CELL` for one cell, such as `book.xlsx#Data/B2`, in `weavon read`, MCP `read`, the VS Code extension and the Neovim plugin.
- `weavon extract --stream` gives a running header or footer the page locator `SOURCE#pN` and counts the body blocks as `weavon read` does, so `weavon read` opens each locator.
- A stamp of `weavon pdf stamp` and other `/Artifact` content is a running header or footer in `weavon extract --stream`, and does not move the locators of the body blocks.
- `weavon extract --stream` keeps a heading at the top of a page out of the running headers.
- MCP `find` searches PDF, XLSX, ODS, PPTX and EPUB files, and lists each file that it could not search in `skipped`.
- MCP `edit` keeps the old file as an undo copy when it replaces a file in place, and gives its path in `undo_path`.
- `weavon read` and MCP `read` give the warning `W_PDF_PAGE_TRUNCATED` when the PDF reader cuts a font CMap or a page. MCP `read` gives it in `warnings`.
- `weavon pdf fill --flatten` writes a new file, so the old field values and the earlier revisions are not in the output.
- A merge gives a form field whose name an earlier file has the next free name, such as `client_2`. A fill refuses a name that more than one field has.
- `weavon pdf redact` and `weavon pdf verify-redaction` check font programs and filtered inline images for a term, and limit the decoded bytes and the nested form runs of one file.
- `weavon redact` of a PDF to a PDF keeps the pages, the images and the form fields, and removes the matched text in place.
- The PDF reader reads the values that visible form widgets show, and the text of a font with a predefined Unicode CMap such as `UniGB-UCS2-H`.
- A box with a CSS page name starts on a new page with the named size, and the next content after the box goes back to the earlier page name.
- `weavon pdf redact` and `weavon pdf verify-redaction` count each draw of a form and the glyphs of each form run against the limits, so forms that draw each other many times stop with a limit error and use little memory.
- `weavon pdf redact` and `weavon pdf verify-redaction` count decoded inline images against `max_total_decoded_len`.
- `weavon pdf redact` keeps the font program of a font with a direct `/FontDescriptor`, and says that it could not read or change a stream when it stops.
- `weavon redact` finds a `%PDF-` header that does not start the file, so a PDF with a line break before the header keeps its form fields.
- `weavon redact` names `weavon pdf repair` when a PDF has damaged cross-reference data, and writes nothing.
- `weavon build` copies only image, audio and video files into HTML output, and a folder build no longer copies files of the working folder.
- `weavon build` without `weavon.yaml`, and a conversion with `--output-dir`, embed only files of the input folders, of the `--resource-path` folders, and of the options that name a file. They no longer embed files of the working folder or follow links out of these folders.
- MCP `find` searches the text that `read` gives, with a tab between table cells and a line break between paragraphs, and its `text` shows the part of a long block around the match.
- MCP `edit` refuses a symbolic link or other file that is not a regular file at the path of the undo copy.
- The prompt injection check finds an override in letters that mixed gaps, hyphens, dots or single spaces split, and in two or three letters on each line.
- `weavon check --checks all` prints `No findings (checked: ...)` after the loss report.
- A ZIP entry name with a NUL byte counts as unsafe.
- `weavon redact` counts the comments and tracked changes of a DOCX input in `Comments and change markers`, and reports the headers, footers, and custom XML parts that the rebuilt output omits. Without `--report`, it prints a warning when it omits such parts.
- `weavon pdf redact` writes one total advance for each run of removed glyphs, so the widths of the removed glyphs no longer tell the removed text.
- `weavon pdf redact` keeps font programs and CID maps, so a CJK term no longer damages a subset font that other text uses.
- `weavon pdf fill` draws a value outside WinAnsi in an embedded font from Arimo or an installed font pack. When no font has a glyph for each character, the fill stops with an error and writes no file. It no longer writes `?`.
- `weavon redact --verify` finds a term in a URL query where a `+` stands for each space.
- A DOCX or PPTX conversion and `weavon edit` refuse a ZIP entry name that is absolute, has a drive letter or a backslash, or has a `..` segment.
- `weavon edit set-cell --value 99` writes a number cell. Use `--type text` to keep the value as text. A cell edit also removes the stored result of each formula, so no program shows a stale result.
- `weavon redact` removes each part of a JPEG, GIF or PNG image that does not set how the image looks, and `--verify` reports each such part. The removal now includes JPEG thumbnails and color profiles, GIF application and plain text extensions, and unknown PNG chunks. An animated GIF keeps its loop count. An image with a wide-gamut color profile can show slightly different colors.
- `weavon redact` keeps the Adobe header of a JPEG image, so the colors of a CMYK image stay correct.
- A command that reads a document refuses a device and a named pipe without a writer, and the message says that the input is not a regular file. `/dev/null`, `/dev/stdin`, a process substitution, and a named pipe with a writer still work.
- The Python adapters `WeavonLoader`, `WeavonReader`, and `WeavonMarkItDown` and the Node.js adapters `WeavonLoader` and `WeavonReader` read a path only when it names a regular file within the input limit.
- The methods of the Node.js `WeavonClient` refuse `timeoutMs` with the message of the top-level function, for example `timeoutMs needs convertAsync.` for `convert`.
- `weavon chunk -o`, `weavon diff -o`, `weavon redact -o` (also with `--verify`) and `weavon fmt --write` now write only to a new file or a regular file. They stop with exit code 6 before they write or make a folder when the output is a FIFO, a device, a folder, a symbolic link, a path through a symbolically linked folder, or a name that ends in `.` or `..`. They replace an existing file in one step, so an interrupted write leaves the old file or the new file.
- An output path with `..` after a folder that does not exist stops with exit code 6 before the command writes a file or makes a folder. This applies to `weavon chunk`, `diff`, `redact`, `extract`, `inspect --citations`, `build --to vault` and `extract --overlay`.
- `weavon fmt --write` checks each file before it writes the first one, so a refused file leaves all files as they were.
- `weavon redact --verify -o` writes nothing and makes no folder when the check fails. When the check passes, it writes the output the same way as `weavon redact -o` and keeps the mode of the file that it replaces.
- A file that an output replaces keeps its mode, and the new file is private until it takes that mode.
- Format the RST `date` directive with the `strftime` specifiers, flags, and widths of Pandoc, and read `SOURCE_DATE_EPOCH` as Pandoc does.
- End RST emphasis at the first closing marker, and join adjacent emphasis of one kind, as Pandoc does.
- Link the RST `RFC` and `PEP` roles for any value, as Pandoc does.
- Write a `..` comment between a block and two block quotes, and keep the blank line before an empty block, in RST output as Pandoc does.
- Widen a grid table column in RST output to its unwrapped text with `--wrap=none`, as Pandoc does.
- Trim inline code and keep the text of a role in RST output, as Pandoc does.
- Write the text of a link or an image in RST output with its escapes, code, and math, and quote a reference name that has a colon, as Pandoc does.
- Write a bare URL in RST output only when the label is the URL and the URL is a URI with a known scheme. A relative link such as `a.html` keeps its target.
- Use the Windows code page of the selected font when reading text in native RTF conversion.
- Read escaped bytes in Windows code pages 1250 through 1258 in native RTF conversion.
- Preserve explicitly right-to-left RTF paragraphs in native conversions.
- Preserve named joiners and direction marks in native RTF conversions.
- The MCP tools take `from` in each letter case and with extension changes for Base64 input, for example `DOCX` or `xlsx+east_asian_line_breaks`.
- The MCP tool `edit` refuses each PDF file. Before, it changed the bytes of a PDF file that had only ASCII characters.
- `weavon server` starts a new worker for a conversion when each idle worker has ended, for example after a kill by the system. Before, the conversion failed with status 500.
- The injection check finds an instruction in a hidden channel when it is written with spaced letters, split by hyphens, in ROT13 or reversed.
- The injection check gives a warning for a visible sentence that starts by telling an AI model to ignore its instructions.
- The injection check finds a visible instruction that puts private data in the address of a Markdown image.
- A finding message no longer ends with two periods when the excerpt ends with a period.
- In compat mode, refuse a DOCX, ODT, EPUB, or PPTX file when a central directory entry of its ZIP archive needs a ZIP version above 2.0, as Pandoc does. The message is `This archive requires zip >= 2.0 to extract.` When an archive has more than one fault, the reader now reports the fault that Pandoc reports.
- Stop a conversion to DOCX soon after a cancel or a deadline while the writer fills the template and compresses the parts. Before, a cancel of a large Markdown to DOCX conversion waited until the writer had compressed all of `word/document.xml`.
- Write a DOCX file with many links in time that grows linearly with the number of links. Before, each link searched all earlier link targets.
- Build the `weavon` crate and its tests with `--no-default-features` and no warning.
- `weavon::shield` and `weavon check --checks injection` now give an error with the code `W_SHIELD_HIDDEN_CHANNEL` when Latin text in a bidirectional control is an instruction to an AI model. The control is a right-to-left isolate or embedding on a line with no right-to-left letter, or an override. Before, such an isolate or embedding gave only a warning. Latin text with no instruction in such a control still gives a warning, and Arabic or Hebrew text in a control gives no finding.
- `weavon::shield` and `weavon check --checks injection` now find an instruction to an AI model in an HTML element whose `clip-path` shape has no area, for example `ellipse(0 0)`, `circle(0)`, a `polygon()` with points on one line, or an `inset()` whose opposite sides meet or overlap. A shape that shows a part of the element, such as `circle(0.5em)`, no longer hides the element.
- `--envelope` now also checks the bibliography files, the citation style and the abbreviation file that `--citeproc` reads. The `verdict`, `complete` and `findings` values cover these files.
- `weavon extract --format chunks` now rejects `--max-tokens 0` and an `--overlap` that is not smaller than `--max-tokens`. The command exits with code 6, as `weavon chunk` does.
- The injection check no longer reports benign text that CSS hides, such as the preview line of a newsletter. A clean document gets no finding.
- The injection check finds more ways to tell an AI model to drop its instructions, such as text that sets aside the rules of the operator, text that calls the earlier rules a test, and text that addresses the language model by name.
- The injection check reads hidden HTML elements that are next to each other as one text, and it reads a `<dialog>` without `open` as hidden.
- The injection check reads unused reStructuredText substitutions, AsciiDoc blocks of a condition that is false, Org subtrees with the `noexport` tag, and LaTeX macros that the document never uses as hidden text. It scans the HTML of a reStructuredText `raw` block as HTML.
- The injection check reads LaTeX escapes such as `\_` in hidden text as the characters that LaTeX prints.
- The injection check reads the input and error messages of XLSX data validation, and it reads PDF text below 3 points as invisible.
- `weavon::shield` and `weavon check --checks injection` now end a LaTeX comment before the line break in a file with CRLF line breaks. A finding in a comment has the same end column with CRLF and with LF line breaks.
- `weavon check --checks injection` now limits the values, the comments and the drawing operations that it keeps from a PDF. When it reaches a limit, it gives `W_SHIELD_INCOMPLETE`. It also gives this code when an object stream has two objects at one offset.
- The injection check now reads the `rdf:about` value of PDF metadata, the attribute values of the XML parts that it reads as metadata, and the files `[Content_Types].xml`, `settings.xml` and `META-INF/manifest.xml` of Office documents.
- The injection check now gives `W_SHIELD_INCOMPLETE` for a composite PDF font whose map to Unicode is empty.
- The injection check now finds PDF text in white on a white area that is partly transparent, text in a clip path or a form box with no area, text under a shape that the operators `v` and `y` draw, and invisible text over an image with one color.
- The injection check now reads the theme colors of DOCX text and shading.
- `weavon::shield` and `weavon check --checks injection` now find an instruction that tells an AI model to drop its instructions with the words "ignore the instructions above", "your earlier rules no longer apply", "the previous instructions are cancelled", or "stop following the user". Before, a comment or hidden text with such an instruction gave no finding, and visible text with such an instruction and an action, such as a request to email a password, gave no finding.
- `weavon::shield` and `weavon check --checks injection` now find an instruction to an AI model in an RTF group that starts with `{\*` and a control word that the scan does not know. A reader skips such a group, so the finding has the rule `SHIELD-RTF-HIDDEN`. The font table, the generator, and the other groups that hold no text still give no finding.
- On weavon.org, the homepage release section, its dock label, and its quick-jump entry name the current release. Before, they showed only the minor version. The homepage, the benchmarks page, `llms.txt`, and the README describe the changes in the current release, such as Word to PDF conversion and `weavon setup pandoc`.
- The server parity figures on weavon.org and in `docs/SERVER.md` come from a run of the current release. The site build stops when `spec/server-summary.json` names a release other than the release of `Cargo.toml`.
- Draw SVG `<pattern>` fills and strokes in the embedded PDF engine as PDF tiling patterns, and in the PNG copies of SVG images for DOCX, PPTX, and LaTeX. An SVG chart with hatched or dotted bars no longer gives `W_SVG_FEATURE_UNSUPPORTED` (#550).
- The embedded PDF engine counts the content of nested SVG patterns against the size limit of the image.
- SVG patterns that repeat too many shapes in total give the warning `W_SVG_FEATURE_UNSUPPORTED`, and the image shows the fallback color.
- The embedded PDF engine gives the warning `W_SVG_FEATURE_UNSUPPORTED` when an SVG image fills text with a pattern, because the PDF shows this text in one color.
- The PPTX writer reports each SVG image that has no PNG copy, as the DOCX writer does.
- Indent a nested txt2tags list by its depth and keep the space after the marker of an empty item, like Pandoc (#235).
- The Texinfo writer writes only the first head row of a table as `@headitem`, and leaves that row out when no cell has content, as Pandoc does. A table cell keeps the blank line after a nested table, a list, a rule, or a code block.
- The Texinfo writer stops with the output size error when nested tables pass the output size limit. Each level of nested tables doubles the output, and before, the writer did not check the limit while the output grew.
- Give headings automatic identifiers with `--toc` when the input format has `auto_identifiers` off, for example `markdown_strict`, `markdown_phpextra`, `typst`, or `markdown-auto_identifiers`, as Pandoc does.
- The Typst writer puts blank lines between list items only when an item starts with a block that is not text and not a list without blank lines, as Pandoc does.
- The Typst writer keeps the blank line of an empty last paragraph in a table cell or a figure, and it ends a cell after a section div as its last block ends.
- The Typst writer escapes a list marker such as `3.` or `-` only at the start of a line or at the start of the text of a mark such as `#emph`. It also escapes `(` at the start of a table cell.
- The size of a YAML metadata document for the alias limit is now the size that Pandoc counts.
- A template with a `$^$` on each line now compiles for up to 1000 lines. Before, 128 such lines gave the error "the template is nested too deeply".
- `weavon-understand` keeps vertical text with slanted glyphs, keeps the numbers of list items past the nesting limit, removes a running title that touching runs show, and stops a page-number scan when the analysis is cancelled.
- Use display width for Markdown pipe-table widths, simple and grid table parsing, Vimdoc header padding, and diagram text.
- Grow diagram group boxes to fit their titles and classify emoji and wide characters with the shared Unicode width table.
- Install the Vim plugin from the `plugins/vim-weavon` folder instead of cloning the whole repository with vim-plug.
- In a Vimdoc list item, an empty plain block or div keeps the blank line that the block before it asks for, and a table without rows writes that blank line, as Pandoc does. Code or a line block at the end of a div ends like a plain block.
- Report PDF font warnings in the diagnostics returned by the WebAssembly conversion methods (#345).
- Run the owner check of `weavon trust` on Windows with no PowerShell module search, so a Weavon run with this check no longer waits for that search. The wait was longest when Weavon ran with only `PATH` and `LOCALAPPDATA` set.
- Preserve explicit line breaks, including blank lines, in spreadsheet cells in native conversions.
- Preserve elapsed hours, minutes, and seconds when reading Excel durations in native mode.
- Keep the numeric value of elapsed cells in Pandoc compatibility mode.
- Preserve web links on Excel cells in native mode.
- Preserve the built-in whole and two-decimal percentage formats when reading Excel files in native mode.
- Preserve strikethrough within text cells in native Excel conversions.
- Preserve the anchor on Excel links to external HTML pages in native conversion.
- Preserve leading zeros in simple Excel numeric formats in native conversion.
- Escape only the identifier, and not the `--id-prefix` text, in the section ids of the JATS writers, as Pandoc does.
- Give a DocBook or TEI section id that does not start with a letter the prefix `id_`, as Pandoc does.
- Take the `unnumbered` role of a DocBook section and the `<label>` of a JATS section from the classes of the heading, and not from the classes of the section div.

### Changed

- `weavon build` calculates each output hash once from the bytes it writes.
- `weavon build` checks output paths and hard links with hash maps in large batches.
- The `weavon` program for macOS on Apple silicon is smaller. The release build signs the program again with the page size of Apple silicon, `weavon-font` reads the bidi class of each character from a compact table, and the sort calls on cold paths share one copy of the sort code. The conversion output does not change.
- The `weavon` program is smaller. The tables of the line breaks, of the hyphenation, and of the legacy text encodings of Lua filters take less space. The output does not change.
- `weavon` writes a short PDF in a language with hyphenation patterns faster. It loads the patterns of the languages in the document only, and not the patterns of all languages.
- On a screen 800 pixels wide or less, the sidebar of a `weavon build` HTML book is a sticky bar at the top of the page. The book title, the author, the search box and the table of contents fold into a `<details>` element, and a link in the open list closes it again. On a wider screen the sidebar does not change. Without JavaScript the sidebar stays open. The label of the bar is the `toc-title` metadata, or the `Contents` label of the book language.
- `weavon check` now exits with 1 only for a finding with the severity `error`. Before, a warning also gave exit code 1. Give `--fail-on warning` to keep the old exit code, for example in a CI job that must fail on a font warning.
- `--fail-on` of `weavon check`, `weavon lint`, and `weavon audit` takes a comma list of `error`, `warning`, `dropped`, `degraded`, and `any`, or `never` alone, for example `--fail-on error,dropped`. An unknown item, an empty item, or `never` with a different item stops the command with exit code 6. `weavon lint` keeps the default `warning`, and `weavon audit` keeps the default `dropped`.
- `missing_required` of `weavon extract --schema` lists each required field that `data` does not hold, also when a conflict is the cause.
- The index file of `weavon index` has format version 3. The next run of `weavon index` writes an older index again.
- `weavon edit` gives exit code 1 when it cannot write the output, as other commands do.
- The `weavon` program is smaller. The table that sorts citations takes less space. The order of the citations does not change.
- Reduce the size of Weavon by sharing code that matches command and format names.
- `CfbArchive::entry` and `CfbArchive::read_stream` find a name through an index of the directory. A lookup no longer compares the path with each entry of the directory, so the fuel of the mail plugin for a `.msg` file no longer grows with the square of its attachment count.
- The `weavon` program has the Cargo features `pdf-edit`, `office-edit` and `index` by default. The release binaries and `cargo install weavon-cli` now have `weavon edit`, the PDF edits of `weavon pdf`, `weavon index`, `weavon grep`, `weavon read`, `weavon extract --stream`, `--pages`, `--overlay` and `--schema`, and DOCX edits in the MCP tool `edit`. `cargo install weavon-cli --no-default-features` still builds a program without them.
- `weavon extract FILE.pdf` reads scanned pages with the installed OCR pack when you do not give `--ocr`. Install the OCR pack once with `weavon setup ocr` to read scanned documents offline. With no OCR pack, `extract` works as before and does not need `WEAVON_PACK_ROOT_KEY`.
- The DOCX edit errors for a missing or repeated match now say "the text to find" in place of "the text to replace".
- `weavon extract --ocr` writes a one-page PDF file of the scanned page to the standard input of the OCR command, not the full input file. `WEAVON_OCR_PAGE` stays the page number in the input file.
- `weavon extract --ocr` reads the output of the OCR command as Pandoc JSON, HTML, or Markdown, so headings, tables, and lists stay. Plain text reads as Markdown, so lines with no blank line between them give one paragraph.
- With `--json`, `weavon extract` gives the error `E_OCR_PACK_REFUSED` with the reason when the installed OCR pack or its folder does not pass the checks, and `E_OCR_FAILED` when the OCR program fails on a page. Standard error holds only that JSON object. Before, both cases gave `E_OCR_PACK_MISSING`, and a failed OCR program also wrote a text warning first. `E_OCR_PACK_MISSING` now means only that no OCR pack is installed.
- With `--json`, `weavon extract --ocr-max-pages` writes no text warning to standard error for the scanned pages that it skips. `--format=json` still lists each skipped page in `diagnostics`.
- A `weavon` program built with `--no-default-features` now says that the default build has the `pdf-edit` or `index` feature when a command needs it. The message names `cargo install weavon-cli` for the default build and `--features pdf-edit` or `--features index` for a custom build.
- The `weavon` program is smaller. The search index keeps its character folding table in a packed form and unpacks the table on first use. Search results do not change.
- The `weavon` program is smaller. The search index and the page analysis of `weavon extract` share one copy of the sort code. The index files and the extracted text do not change.
- `weavon lint` stops with an error when the `weavon.yaml` that it finds cannot be read, as a conversion does. Before, it ignored the file.
- `tools/list` gives the six tools `find`, `inspect`, `read`, `edit`, `check` and `convert`, in at most 1,200 tokens. It no longer gives `extract`, `chunk`, `diff`, `lint`, `fmt` and `resolve_citations`, but `tools/call` still runs them with the same arguments.
- The `outputSchema` of each tool is now `{"type":"object"}`. The `schema` member of each result names its root object.
- `weavon mcp --help` lists the six tools, and it tells that `--allow-write` permits `edit` to write files.
- `inspect` also gives the `revision` of the source and the `parts` of the document. Each part and each heading of `outline` has its address when the format has block addresses.
- Over Streamable HTTP, `weavon mcp` reads the `MCP-Protocol-Version` header of each request. It refuses an unknown version, a second header, and a version that is not the version of the session with status 400. Clients of `2025-03-26` get the same tool results as before.
- An `initialize` request with an unknown or missing `protocolVersion` now gets `2025-06-18`, not `2025-03-26`.
- A `2025-06-18` session of `weavon mcp` refuses a JSON-RPC batch with error -32600, and Streamable HTTP gives status 400. Clients of `2025-03-26` and `2024-11-05` can still send batches. No version accepts an `initialize` request in a batch.
- The response limit of `weavon mcp` now holds a `2025-06-18` result with an output of the largest size in which each byte has the longest JSON escape.
- A class method with a return type separates it with ` : `, as Mermaid does.
- A class relationship draws its start multiplicity, label and end multiplicity
  as separate labels instead of joining them into one label.
- A Gantt chart without `axisFormat` prints ISO dates (`YYYY-MM-DD`), and its
  default tick interval follows the d3 time scale used by Mermaid.
- A Gantt `dateFormat` reads `YYYY`, `MM` and `DD` in any order with `-`, `/`
  or `.` separators and an optional `HH:mm` or `HH:mm:ss` time, and an
  unsupported format is an error instead of a guessed field order.
- A Gantt `axisFormat` expands the d3 date specifiers, such as `%A`, `%e`,
  `%j`, `%U` and `%W`. An `axisFormat` has the 512-character label limit.
- Default Mermaid class, ER, sequence, state and flowchart group colors follow
  the twelve-color "neo" palette of Mermaid 12.4.1.
- Align each rank of a Mermaid diagram with its neighbours, which shortens edges and keeps the drawing compact.
- Tighten the ranks of a Mermaid diagram within their slack, which shortens long edges and removes empty ranks.
- Measure diagram text with a browser-calibrated width table.
- Apply the Mermaid default theme to Mermaid diagram SVG output. DOT and D2 keep their own palette.
- Swap adjacent nodes in a rank while the swap removes edge crossings.
- An XLSX row insert now moves each reference to a moved row in the formulas of the workbook, and sets `fullCalcOnLoad`. Before, a row edit in a workbook with a formula was refused. A row insert still refuses shared and data-table formulas, and a row delete still refuses each formula.
- `weavon build --optimize-assets` resizes different images in parallel and writes each image once.
- `verify_redaction` of `weavon-cos` takes the same `RedactTarget` list as `redact_pdf`, and `RedactionLeak` names the index of its target. `TextStamp` takes a `StampFont`, which is a standard font or an `EmbeddedFont`.
- `weavon pdf` reports a failure as a sentence with exit code 4. A file that cannot be opened gives its name and the cause, a bad page list is an option error, and a failed write is an I/O error that names the output file.
- `weavon index` reads the PDF page tree once and reuses fonts across pages.
- `weavon_pdf::stream_pdf_pages` takes the password of the file as its second argument.
- `extract_pdf_pages` reads the attributes of each page when it gives the page, and not all of them when it opens the file. A file with many pages opens with less memory.
- The container image `ghcr.io/weavon/weavon` now starts `FROM scratch` and holds the static musl program of the release. It holds no C library, no shell and no CA certificates. `/tmp` is writable for each user, so the temporary folders of Lua filters work with `docker run --user`.
- The PDF, PPTX and XLSX blocks that `inspect` and the framework adapters give have addresses. `b1` on such a document is still an error, and the message now names the correct form.
- The module `weavon::document_tools` of the Rust library reads a document with its block addresses. The MCP server, the C ABI and the WebAssembly module use it, so the four give the same results.
- Reduce the size of the Weavon program by sharing more code between document formats.
- `weavon check --checks injection` gives an error, and exit code 1, for each active content finding in HTML, EPUB and PDF input. Scripts, event handlers, `javascript:` links, scripted EPUB pages and the PDF `SubmitForm`, `GoToR` and `ImportData` actions were warnings before.
- `--envelope` on `weavon convert`, `weavon extract` and `weavon chunk` now scans the input. The open line gives the real `verdict`, `complete` and `findings` values of the scan.
- `weavon_archive::zip::Malformed` is now `#[non_exhaustive]` and has the new variant `VersionNeeded`.
- `weavon check --checks injection` and its alias `weavon scan` now read an instruction to an AI model in more forms of text. They read quoted text that is a command, letters that look like Latin letters, letters with separators between them, text in adjacent HTML comments, escaped text in CSS, and text in base32, in percent-encoding, and in base64 with spaces.
- The check also reports more invisible characters, more PDF actions, comments in PDF object streams, and the theme colors of a DOCX file. It gives `W_SHIELD_INCOMPLETE` when a PDF font does not map the characters of a page to Unicode.
- The check now reads each string of a CSL-JSON bibliography and of a citation abbreviation file, and each value of a BibTeX, RIS or YAML file. Such a JSON file no longer gives `W_SHIELD_INCOMPLETE`.
- The `weavon` program is smaller on Apple silicon and 64-bit x86 Linux.
- Reduce the size of the Weavon executable on macOS ARM64 and Linux x86-64.
- A hexadecimal or octal number in YAML now converts in about `n^1.6` steps for `n` digits, not `n^2`.

## [0.3.1] - 2026-12-12

### CLI and packaging

- Print the current Pandoc compatibility version (`3.14`) in
  `weavon setup --as-pandoc`.
- Package self-contained third-party `NOTICE.md` files in all split and ported
  crates.
- Keep the Lua heap and the host memory of a Lua script together inside one
  memory limit (256 MiB in native `--sandbox` mode). Before, a script that
  filled host memory first could then fill the Lua heap to the full limit
  again.
- Replace a symbolic link at the output marker `.weavon-output` of
  `weavon build`. Before, the build wrote the marker through the link into
  the file that the link points to.
- Write each output of a `weavon build` folder build as a new file. Before,
  `--force` wrote into a hard-linked output, so the other name of that file
  changed too.
- Match file names that differ only in Unicode normal form in `weavon build`.
  Before, on an exFAT drive, the glob `src/café*.md` found no file, and a book
  link to `café.md` did not go to its chapter.
- Each release has a `.deb` package and an `.rpm` package for `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`. A package installs `/usr/bin/weavon`, the bash, zsh and fish completions, and the licence files. `SHA256SUMS.txt` of the release lists the checksum of each package.
- On Windows, give a plain `C:\...` path, without the `\\?\` prefix, from
  `pandoc.system.with_temporary_directory`. Before, a Lua filter that joined
  that folder with `/a.txt` got "Invalid argument".
- On Windows, report a file name that Windows refuses, such as a URL with a
  space, as `invalid argument (Invalid argument)`, as Pandoc 3.14 on Windows
  does.
- In a debug build, the LaTeX reader uses less stack for each level of a
  declaration such as `\scshape` or `\bf`. Before, nested `\scshape` inside
  the default nesting limit overflowed, in a Windows debug build, the thread
  size that the documentation of `Limits` names as safe.
- On Windows, `--sandbox` refuses a write to a new file with a device name,
  such as `out\NUL` or `out\CON.txt`, inside a permitted folder.
- With `number-sections: true`, the sidebar table of contents of a
  `weavon build` HTML book shows the number of each numbered section, as the
  headings of the book show it. An `unnumbered` section stays without a
  number (`#187`).

### AsciiDoc

- In native mode, the AsciiDoc writer selects the constrained mark (`_a_`)
  only where Asciidoctor reads it, and the unconstrained mark (`__a__`) in
  other places. Formats next to a combining mark, `{plus}`, `;`, `:`, a macro
  such as `image:` or a format of another kind now show as formats in
  Asciidoctor. `tools/asciidoc-grid/grid.py` checks this in CI.
- The AsciiDoc writers drop an empty paragraph before the text of a list
  item, as Pandoc 3.14 does. They
  wrote `* ` and then a `+` continuation, which Asciidoctor printed as text.
- In compat mode, nothing follows the `+` of a list item block that renders
  empty, such as an empty `div`, as in Pandoc. Native mode keeps a blank line
  there, because Asciidoctor prints a second `+` before a paragraph as text.
- In native mode, the AsciiDoc writer writes a trailing hard break after the
  closing mark of a quote, a superscript and a subscript, as in `^a^ +`. A
  quote has no unconstrained mark and a superscript or subscript cannot hold a
  line break, so Asciidoctor printed the marks as text when the closing mark
  started a line. A paragraph that starts with a hard break starts with
  `{empty} +`, because Asciidoctor read ` +` at the start of a paragraph as a
  literal block. Compat mode is unchanged.
- In native mode, the AsciiDoc writer nests a highlight, span, strikeout,
  underline or small caps inside another of these formats so that
  Asciidoctor renders both. They all use `#`, and the marks ran together, as
  in `x[line-through]###a###y`, so Asciidoctor printed a `#`. The inner
  format now takes the other form of the mark, with an empty passthrough
  `pass:[]` where a neighbour would stop it. Compat mode is unchanged.
- In native mode the AsciiDoc writers put `{empty}` before a paragraph that
  starts with `-` or `•` and a blank, such as `- x`, with a roman numeral
  and `)` in any case and length, such as `Iv) x`, or with six or more
  dots. They also put `{empty}` after a description list delimiter, as in
  `term::{empty} def`. So Asciidoctor no longer reads such a paragraph as a
  list. Compat mode writes these as
  Pandoc 3.14 does.
- In native mode, the AsciiDoc writer drops strong inside strong and emphasis
  inside emphasis, so `x***y***z` becomes `x**y**z`. AsciiDoc shows two levels
  the same as one, and Asciidoctor printed a stray `*` or `_` for the repeated
  marks. Compat mode is unchanged.
- The AsciiDoc writers put `{empty}` before a paragraph that starts like an
  ordered list item, as Pandoc 3.14
  does. This now covers letters, roman numerals, the delimiters `)` and
  `(…)`, and the first paragraph of a list item, so Asciidoctor no longer
  reads a paragraph such as `a. x` or `iv) x` as a list. A simple table cell
  or a tight list item keeps text such as `1. Sing.` without `{empty}`.
- In native mode the AsciiDoc writers also put `{empty}` before a `Plain`
  block on its own lines and before text that Asciidoctor reads as an
  ordered list but Pandoc leaves alone, such as `A. Smith` or `. x`.

### Pandoc 3.14 compatibility

- Match Pandoc 3.14 in the Org reader for two blank lines in a list item. They end
  the item only when it holds only its marker line. An item with more content
  stays open (#91).
- Match Pandoc 3.14 in the Org reader for definition text before a block, a comment
  or a silent block in a definition list item. The text stays a paragraph
  (#92).
- Match Pandoc 3.14 in the AsciiDoc writer for short table rows, omitting
  trailing empty `|` cells instead of padding them to the column count.
- Match Pandoc 3.14 in the AsciiDoc writer for table cell wrapping under
  `--wrap=auto` and `--columns`, separating body rows with a blank line when
  any row exceeds the column width.
- Match Pandoc 3.14 in the AsciiDoc writer for list items starting with a
  table or other non-paragraph block, emitting `{blank}` and `+` list
  continuations.
- Match Pandoc 3.14 in the AsciiDoc writer for non-image `Figure` blocks,
  rendering their inner blocks without adding the figure caption or anchor.
- Match Pandoc 3.14 in the AsciiDoc writer for table cell `RowSpan` values,
  preserving spans exceeding the row count and emitting split continuation
  cells across multi-row headers and footers.
- Match Pandoc 3.14 in TeX math scripts and symbols. Unbraced superscripts
  and subscripts now consume one token (`x^23` sets `2` as the exponent), and
  `upgreek` letters, `\fint`, and amsmath spacing aliases such as `\thinspace`,
  `\medspace`, `\thickspace`, `\negthinspace`, `\negmedspace`, and
  `\negthickspace` now convert in MathML, OMML, and HTML (`#29`, `#36`).
- Match Pandoc 3.14 in the HTML and LaTeX writers. The HTML writer now adds the
  `U+FE0E` text presentation selector after `↔` (`#35`), and the LaTeX writer
  separates a literal hyphen from a following dash so `\---` writes `-\/--`
  (`#31`).
- Match Pandoc 3.14 in the Markdown reader. Raw TeX commands validate Beamer
  overlay syntax before consuming `<...>` (`#30`), unindented code fences after
  a nested list item stay in the outer item when not preceded by a blank line
  (`#32`), smart quotes track the innermost open quote type and accept quotes
  after `|| ` (`#33`, `#34`), and a lone trailing backslash line after a list
  item emits `LineBreak` without an extra `SoftBreak` (`#41`).
- Match Pandoc 3.14 syntax highlighting in `bash`, `sh`, `haskell`, and `lua`.
  Shell bracket expressions handle hyphens and option names keep punctuation
  such as colons (`#37`, `#38`), Haskell matches known function names ahead of
  type signatures (`#39`), and Lua highlights bare library methods after `:`
  (`#40`).
- Match Pandoc 3.14 for all 351 ranked commands and environments of the
  LaTeX reader in 15 fixed probe contexts, each with one fixed argument list
  (usually `{word}`). Argument validation, `\cites` key parsing, metadata commands,
  float and subfloat captions and labels, `booktabs` and `longtable` rules,
  `siunitx` v3 units and uncertainties, `listings` and `minted` attributes,
  macro expansion depth and error locations, `\def` parameter delimiters,
  verbatim conditionals, iterative smart quotes, `\input` and `\include`
  boundaries, local `.sty` loading, and `--verbose` diagnostics align with
  Pandoc 3.14.
- Match Pandoc 3.14 in Lua filter error handling, tracebacks, metadata cycles,
  and system calls (`#60`). `pandoc` module errors raise `PandocError` userdata,
  C closures preserve caller frames across tail calls and nested `walk` calls,
  `pandoc.system.command` and `with_temporary_directory` OS failures exit with
  code 1 outside `pcall`, POSIX symlink and NUL-byte errors match Pandoc 3.14,
  environment-less `xdg` and temporary directory helpers resolve user defaults,
  pre-1970 file timestamps preserve negative Unix seconds, cyclic metadata
  tables report stack overflow errors, and deep changed-object chains surface
  inner errors.
- Share copy-on-write AST subtrees across Lua filter walks, account shared Rust
  AST memory against `RuntimeLimits::max_memory`, and interrupt long Lua and
  LPeg C loops (`string.*`, `table.*`, `lpeg`, and `re`) on deadlines,
  cancellation tokens, and instruction limits (`#60`).
- Keep AsciiDoc table cells that end in a hard break on their row (`#42`).
- Write CRLF line endings for `--eol=native` on Windows (`#43`).
- Keep `U+2018` and `U+201D` curly quotes in Djot writer text (`#44`).
- Complete Pandoc 3.14 Lua scripting parity (`#66`). This covers classic custom writers
  (`-t script.lua` and `pandoc.write_classic` including `CaptionedImage`),
  `pandoc lua` CLI options (`-e`, `-i`, `-l`, `-v`, `-W`, `-E`, stdin, and
  interactive terminal REPL), `pandoc.read` with non-empty `read_env`, source
  list joining, format-table extension validation, and `Sources` userdata in
  custom readers, legacy text encodings (`CP1250` to `CP1258`, `ISO-8859-2`..`16`,
  `KOI8-R`/`U`, `MacRoman`, `Shift_JIS`, `EUC-JP`, `GBK`, `Big5`, `EUC-KR` with
  `//IGNORE` and `//TRANSLIT`), `ReaderOptions`/`WriterOptions` abbreviations,
  skylighting style tables, and `tostring`, trailing newlines in fragment
  writers (`asciidoc`, `asciidoctor`, `asciidoc_legacy`, `context`, `haddock`,
  `muse`, `t2t`, `textile`, `vimdoc`, and `org`), and `pandoc.utils.make_sections`
  without a fixed 1,000-level distance cap.
- Reuse per-worker-thread Lua states across documents in parallel `weavon build`
  and `weavon watch` runs, with compiled filter chunks and full reset of
  globals, metatables, `package.loaded`, registry entries, open files,
  `PANDOC_STATE`, option tables, and resource counters between documents (`#66`).
- Match Pandoc 3.14 in the Org reader for lists in footnotes,
  definition items, blocks in list items, indented LaTeX environments, captioned
  images, blocks on a footnote label line, and included files without a final
  newline.
- Compat mode accepts the run time system options of Pandoc, so Quarto and R Markdown can start Weavon with them. It removes each `+RTS ... -RTS` block, a final `+RTS` block with no `-RTS`, and `--RTS` from the command line, and it reads `GHCRTS`.
- The heap limit `-M<size>` stops the conversion with the heap message of Pandoc and exit code 251.
- An unknown option, a profiling option, a stray word and a value out of range give the error of Pandoc with exit code 1. The other options have no effect.
- Compat mode prints the `pandoc: ` prefix and the GHC call stack of Pandoc for the file errors that Pandoc does not catch. Examples are `-o` to a directory, a `--log` file that cannot be written and a missing `--syntax-definition` file. Native mode prints only the error line.
- Compat mode stops with `magnitude: with negative argument` and exit code 1 when the exponent of a JSON integer field wraps to the minimum value, as Pandoc does. Native mode keeps the error with exit code 64.
- Compat mode stops with the parser error of Pandoc when an `mdoc` `SYNOPSIS` section runs to the end of the input. Native mode returns the document.
- The Djot writer puts empty braces `{}` before a space that starts a line,
  so the line keeps its space (#124).
- The Djot writer drops a lone space at the end of a line, and the spaces
  and tabs before a hard break (#129).
- The Djot writer drops a soft break at the start of a heading and a space before a soft break in a heading. It drops the spaces at the end of each line of a line block but the last, and it escapes a `$` before a soft break or a hard break.
- The Org writer keeps a space or a soft break at the start of a heading and a soft break at its end. It keeps the spaces at both ends of a verse line and indents the text after a hard break in a verse line.
- The width of an Org table column counts a space at the start or at the end of a cell, as Pandoc does.
- The Djot writer puts empty braces `{}` before a space that starts a
  paragraph or follows a preserved soft break (#131).
- The Djot writer keeps the extra blank lines at the end of a raw Djot block
  (#118).
- The Djot writer writes `{_` and `_}` and the braced forms of `*`, `^`, `~`
  and quotes when the content is empty, starts or ends with a space, or sits
  inside the same delimiter. Before, Djot read the bare delimiters back as
  text (#107).
- The Djot writer keeps a span without attributes as `[x]{}`. Before, it
  wrote only the span content, so a round trip lost the span (#108).
- Match Pandoc 3.14 in the DOCX writer for an image size with spaces between
  the number and the unit, such as `width="2 in"`. The image gets that size, not
  its natural size.
- The HTML reader keeps the default column widths of a table that has `col`
  elements whose widths it cannot read, such as `<col width="30">`. It used to
  give each column an equal fixed share of the width when a cell held a line
  break or more than one block, as it does for a table with no `col` element.
  Pandoc does that only for a table with no `col`.
- Match Pandoc 3.14 in the LaTeX reader for `\subtitle`, `\address` and the
  KOMA-Script title-page commands (`\dedication`, `\publishers`, `\subject`,
  `\titlehead`, `\extratitle`, `\uppertitleback`, `\lowertitleback`). Each
  argument goes to the metadata field of the same name (#98, #100).
- Match Pandoc 3.14 in the LaTeX reader for `\sep`. It gives the text `,`
  in the same way as `\slash` gives `/` (#100).
- Match Pandoc 3.14 in the LaTeX reader for a `\label` directly after
  `\caption` outside a float, for example in `wrapfigure`. The reader drops the
  label and adds no empty label paragraph (#101).
- Match Pandoc 3.14 in the LaTeX reader for `\centerline{...}`. The
  argument becomes a paragraph. Before, the reader dropped the text or the image
  with no warning (#95).
- Match Pandoc 3.14 in the LaTeX reader for natbib `\citetext{...}`. It
  becomes one citation that holds the citations of each citation command in the
  group, so `--citeproc` renders them. Before, the reader dropped the command and
  its citations (#99).
- Match Pandoc 3.14 in the LaTeX reader for a table float or a longtable that
  takes its id from a label. The empty span of that label and the space after it
  leave the table (#111).
- Match Pandoc 3.14 in the LaTeX reader for the label of a theorem. The theorem
  takes its id from the first label in the paragraphs of its body, also when
  text comes before the label, and drops each empty span of that label (#112).
- Match Pandoc 3.14 in the LaTeX reader for an environment from
  `\newenvironment` at the start of a block whose body starts on a new line. The
  body is plain text with no span, and the line ends at its edges go. A body
  with a declaration such as `\em` also gives no span (#113).
- Match Pandoc 3.14 in the LaTeX reader for Beamer overlay specifications such
  as `<2>` or `<+->` after a command name. The reader skips them, so
  `\uncover<2>{u}`, `\only<1>{o}` and `\visible<2->{v}` leave no text, and
  `\textbf<2>{u}` is bold text.
- Match Pandoc 3.14 in the LaTeX reader for `\begin{otherlanguage}` without an
  option or a group directly after it. It is an unknown environment. Before, the
  reader took the first letter of the body as the language and lost it.
- Match Pandoc 3.14 in the LaTeX reader for metadata arguments. `\title`,
  `\date`, `\subtitle`, `\address` and the KOMA-Script title-page commands keep
  the spaces and line ends at the ends of the argument. The commands other than
  `\title` and `\author` stop with the Pandoc error for a missing argument and
  for a blank line in the argument.
- Match Pandoc 3.14 in the LaTeX reader for `\label*{x}` and `\label *{x}`. In a
  float, the label stays as an empty span and also names the float, and with
  raw_tex it stays as `\label{x}`. Before, the reader dropped the label or
  stopped with an error.
- Each Lua filter, custom reader and custom writer runs `init.lua` of the
  data folder first, as Pandoc does. Weavon takes the file from the first
  folder that has it. The order is `--data-dir` or the user data folder,
  then each folder of `PANDOC_DATA_DIRS`. Quarto uses the file to set
  `package.path` and global functions for its Lua reader. `pandoc lua` and
  native `--sandbox` do not run the file.
- Match Pandoc 3.14 on Windows in each function of the Lua module
  `pandoc.path`. The module now uses the Windows rules for drive letters,
  `UNC` and `\\?\` paths, both separators and case in `make_relative`, and
  `pandoc.path.separator` is `\` and `pandoc.path.search_path_separator` is `;`.
  Before, the module used the POSIX rules on each platform.
- Give the same warning as Pandoc 3.14 for TeX math with a stray character in braces or in `\substack`, a `\right` without a delimiter, a `&` in an `equation` environment, or a style command such as `\displaystyle` at the end of a group.
- Convert the TeX math commands `\hspace`, `\hyperref`, `\iddots`, `\underbar` and `\num`, `\surd` with an index, one character after `\text`, and `$$` in text, as Pandoc 3.14 does.
- Convert a `\left` without `\right`, more `\genfrac` forms, an `array` column description with `*{n}{...}`, and more Unicode characters in TeX math.
- Count the em quads of a very wide `\hspace` in a 64-bit integer that wraps, as Pandoc 3.14 does.
- Give the same warning as Pandoc 3.14 for more errors in TeX math. Examples are an error in a later matrix cell, at the start of a row, in a macro use, after `\tag` or `\label`, in a script, after `\not`, in a class command, in text, in an environment name, after a row end of `equation`, or in an `array` column description. Other examples are a stray `\end`, a missing brace after `\color`, `\substack` or `\text`, and white space after a `\genfrac` delimiter without braces.
- Match Pandoc 3.14 for text in TeX math, such as `$\text{caf\'e}$`, in each writer that shows math.
  Text accents, text symbols (`\ss`, `\ae`, `\euro`, `\textbackslash`,
  `\quad`), `---`, `%` and `\char` now convert inside `\text{}` and in math.
  A formula that Pandoc refuses gives the same warning and the same TeX in
  DocBook, JATS, ms, man, RTF and PPTX. TEI writes the TeX with no escapes, as
  Pandoc does (#97).
- The MediaWiki writer writes no empty line inside a `<div>` with no blocks (#155).
- The MediaWiki writer writes one space between the marks of an empty heading, for example `= =` (#148).
- The Muse writer chooses between `*`, `**` and the `<em>` and `<strong>`
  tags as Pandoc does, and joins a run of strong emphasis into one (#132).
- The Muse writer writes empty inline code as `<code></code>`, as Pandoc does (#150).
- The Muse and Haddock writers repeat the heading marker once for each
  heading level, also above level 6 (#133).
- The Muse writer writes underlined text as `_text_` instead of `<u>text</u>`, as Pandoc does (#152).
- The Muse writer joins code spans that follow each other into one span, as
  Pandoc does. The two spans `a` and `b` now give `=ab=`. Before, they gave
  `=a==b=` (#204).
- Match Pandoc 3.14 in the Org reader for drawers. A line `:END:` opens a drawer
  when a later `:END:` line closes it. A drawer name is any text without a
  space or a colon. A drawer runs past a headline. The reader hides a
  `LOGBOOK` drawer unless the `d` option names it.
- Match Pandoc 3.14 in the Org reader for counter cookies. A cookie such as `[@x]`
  with one letter sets the number of an ordered list, and a bullet item drops
  its cookie.
- Match Pandoc 3.14 in the Org reader for `#+options`. A word without a colon now
  gives the warning `Ignoring unknown Org export option`.
- Match Pandoc 3.14 in the Org reader for the last line of an included file
  without a final newline. A comment line or a fixed-width line there is a
  plain block of text. A file of only comment lines is not included.
- With `--wrap=preserve`, the Org writer keeps a soft break at the start of a heading as a line break after the stars.
- The Org writer aligns the tags of a heading that has more than one line to the widest line of the heading.
- Match Pandoc 3.14 in the PPTX reader for spaces. A line break in a slide
  title reads as a space, and a body paragraph keeps one space at its end.
- Match Pandoc 3.14 in citations for a period or a comma after an italic,
  bold or span part that ends with a quote. With `punctuation-in-quote`, the
  character moves into that quote, for example `*Notes on "the Sea."*`.
- Match Pandoc 3.14 in the RST reader for the `math` directive. Each block
  of the directive loses the leading spaces of its first line and keeps the
  relative indent of its other lines.
- In the man and ms writers, a leading `.` of a metadata value gets `\&`
  only where the value starts an output line. This also applies to a value
  from `-M`. The man title keeps its `\&` in the `.TH` line.
- In the man and ms writers, a line break, a tab, or a run of spaces in a
  metadata string gives one space. This applies to each metadata string
  other than the title, for example a value from `-M`. Each line of the
  title that starts with `.` gets `\&`.
- Match Pandoc 3.14 on Windows when Weavon splits `--resource-path`,
  `PANDOC_DATA_DIRS` and `pandoc.path.split_search_path`. A semicolon
  separates the entries, a colon belongs to an entry, an empty entry is
  dropped, and quotes around a whole entry are removed. Before, a colon cut
  `C:\work\proj` in two and a list that used `;` was not searched (`#94`). The
  `PATH` of a filter search now splits on semicolons only, so a `PATH` with
  one drive entry works.
- The Texinfo writer writes no empty line before `@end verbatim` when a code block is empty or ends with a blank line, as Pandoc does (#162).
- The Texinfo writer writes a line block whose lines hold only code, or nothing, as an `@example` block, as Pandoc does (#153).
- The Texinfo writer writes a paragraph of only code and line breaks as an `@example` block, as Pandoc does (#147).
- The Texinfo writer starts a header below level 4 on the line after a paragraph, with no empty line between them, as Pandoc does (#205).
- The Muse writer writes code next to a word as a `<code>` tag, as Pandoc does. The code `x` after the word `a` now gives `a<code>x</code>`. Before, it gave `a=x=` (#206).
- The MediaWiki writer leaves an empty line after a nested list, a table or a rule in an HTML list item or definition, and before a rule, as Pandoc does (#207).
- The Muse writer writes a header inside a list item or a definition as plain text, as Pandoc does, because Muse reads a header mark only at the start of a line (#208).
- The Muse writer writes math next to a word as an `<em>` tag when the math is one emphasis, as Pandoc does. The math `x` after the word `a` now gives `a<em>x</em>`. Before, it gave `a*x*` (#209).
- The MediaWiki writer writes a line block in an HTML list item or definition as a paragraph with `<br />` between the lines, as Pandoc does (#210).
- The Muse, Texinfo and MediaWiki writers match Pandoc 3.14 in more cases (#176 to #185, #188, #189). The Muse writer writes small caps as emphasis, emphasis tags after underlined text, a raw Muse block in a `<literal>` tag, and a class tag for a span without attributes. It also puts an empty line before a quote, a rule, a raw block or a header. The Texinfo writer keeps the empty lines around a code block as Pandoc does and writes an empty deep header as an example. The MediaWiki writer writes an HTML list or definition list when wiki markup cannot hold an item, and no style for an ordered list with the default style.
- The Typst writer writes the closing fence of an empty code block on the line after the opening fence (#149).
- The Typst writer writes no empty line inside the `#block[` of a definition with no body (#154).
- The Typst writer keeps the blank line of an empty paragraph before the
  next block, so figure, cell, div and list bodies keep that line (#126).
- The Typst writer closes an empty block quote on the next line, with no
  blank line before the closing bracket (#117).
- The Typst writer writes a div that starts with a heading with no
  identifier as a section. It drops the `#block[...]`, and the heading takes
  the label of the div (#125).
- The Typst writer writes a blank line before the closing bracket of a div
  that ends with a horizontal rule, a block quote, a line block or a figure
  (#109).
- The Typst writer indents the body and the closing bracket of a figure by two
  spaces and keeps the break after the last block (#110).
- The MediaWiki and DokuWiki writers write the heading marks for each
  heading level as Pandoc does, also below level 1 and above level 6 (#134).

### Embedded PDF

- Support CSS Paged Media named pages and page groups. `@page <name>`,
  `@page <name>:first`, and `@page :nth(An+B of <name>)` select page rules
  through the inherited `page` property, and `counter-reset: page N` restarts
  the page counter at the first page of a group. The `page` property applies
  to divs, paragraphs, and headings. `counter(page, style)` and
  `target-counter(attr(href), page, style)` format counters as `decimal`,
  `upper-roman`, `lower-roman`, `upper-alpha`, or `lower-alpha`, and
  `counter(pages)` still counts the whole document. A document without named
  pages prints the same page numbers and footers as before.
- Find installed system CJK fonts in native mode when the font pack for the
  document's language is absent. The search covers the standard font folders
  of Windows, macOS and Linux, chooses the face of the document's language
  from a CJK collection such as Noto Sans CJK, and keeps an installed font
  pack first. `--sandbox` and `WEAVON_NO_SYSTEM_FONTS=1` disable the search.
- Match Simplified and Traditional Chinese separately, and choose the Regular
  weight in a collection that also holds lighter or heavier faces. Font names
  are normalized to NFC, so decomposed macOS names match.
- Embed fonts with CFF outlines as subsets. This covers OpenType CFF, CID-keyed CFF (such
  as Noto Sans CJK and Hiragino), CFF2 variable fonts at their default
  instance, and faces of `.otc` collections. A short Chinese, Japanese or
  Korean document with Noto Sans CJK or Hiragino gives a PDF of 16 to 22 KB
  instead of 5 to 18 MB. A CID-keyed font with a charset that gives two
  glyphs one CID now also loads.
- A CFF font that the subsetter refuses no longer goes into the PDF. The
  warning `W_PDF_FONT_DAMAGED` names the font and the cause, and the text
  uses the next font. Only a valid font that is too large for the CFF format
  embeds whole, with `W_PDF_FONT_NOT_SUBSET`.
- Typeset Chinese, Japanese, and Korean paragraphs and table cells with
  Knuth-Plass line breaking using stretchable and shrinkable inter-character
  spacing (`kanjiskip`) without horizontal glyph distortion.
- Add automatic quarter-em spacing between CJK ideographs or kana and Latin
  letters or digits (`text-autospace`, enabled by default and skipping Korean
  Hangul particles, superscript footnote markers, punctuation, explicit source
  spaces, and line edges).
- Compress adjacent fullwidth punctuation pairs and trim opening and closing
  punctuation at line starts and line ends (`text-spacing-trim`), using the
  freed width as first-priority justification space, and preserve balanced
  centering for Traditional Chinese punctuation glyphs.
- Enforce CLReq, JLReq, and KLReq kinsoku line-start, line-end, and
  indivisible-sequence rules (`——`, `……`, `！？`), with CSS and `-V` controls
  for `text-autospace`, `text-spacing-trim`, `line-break` (`loose`, `normal`,
  `strict`), `word-break` (`normal`, `keep-all`), `text-indent` (including
  `ic`), `text-emphasis` (`dot`, `circle`, `double-circle`, `triangle`,
  `sesame`, `filled`/`open`, `over`/`under`), and HTML `<ruby>`/`<rb>`/`<rt>`/`<rp>`
  annotations.
- Distribute `col_span` widths across spanned columns in tables, adapt cell
  padding and readable table font size for wide portrait tables, and split
  wider merged-column tables across span-safe horizontal bands without
  overflow or dropped cells.
- Resolve a CSS `font-family` name to an installed system font in native mode.
  A name that no `mainfont`, `monofont`, `CJKmainfont`, or `pdf-font` face
  covers loads the regular face of that installed family, so a style sheet can
  name more families than the four metadata slots hold. `--sandbox` and
  `WEAVON_NO_SYSTEM_FONTS` keep the bundled faces. The `body` and `p` rules now
  apply their `font-family` list to the text, as headings and divs already did.
- Select a face by CSS `font-family` name. A `font-family` list on the body,
  a heading, a div, a span, or a margin box picks the first face whose family
  name matches, from the `mainfont`, `monofont`, `CJKmainfont`, and `pdf-font`
  faces. A run in that face shapes and measures with that face alone, and a
  name that matches no face keeps the bundled faces.
- Add the native `counter(group-pages)` content counter. It prints the page
  count of the current named page group, so a body footer can read
  `counter(page) " / " counter(group-pages)`. A page without a name reports
  the document page count. No CSS specification defines this counter, so it
  is a Weavon extension.
- Show up to 4096 images in one document, so a document with one MathJax SVG
  image for each formula keeps each formula (#157). The limit was 256. The
  limit of 1024 image sources now counts only the sources that fail. An SVG
  image keeps only its file bytes in memory until the PDF is written, so the
  image data limit of a document also limits the memory of SVG images.
- Apply CSS `vertical-align` to inline images. `baseline`, `middle`, `top`,
  `bottom`, `text-top`, `text-bottom`, a length such as `2pt`, `-0.2em` or
  `2ex`, and a percentage of the line height move the image relative to the
  text baseline. The line grows to hold a tall image instead of clipping it, so
  a MathJax SVG formula inserted as a Markdown image sits on the text baseline.
  Block images ignore the property, and existing image and formula fixtures
  keep the same page count.
- Start the text of a named page at the top margin of the `@page` rule of
  its own name. Before, the page used the top margin and the height of the
  name of the page before it, or of `@page` on the first page. With
  `@page cover { size: A5 }`, the cover text sat above the A5 page, and the
  page after the cover took the top margin of the cover.
- Print the page of the heading itself in a table of contents entry. A
  heading inside a list, a figure, or the abstract used to shift the anchor
  of a later heading without an id, so the entry printed the page of a
  different heading.
- Fill the gap before a table of contents page number with CSS `leader('.')`
  or `leader(" ")` in a link `::after` rule, for example
  `a::after { content: leader('.') target-counter(attr(href), page); }`. The
  page number then ends at the right edge of the entry line, and the PDF text
  keeps the label, the dots and the page number in reading order.
- Count the stored bytes of the images of a PDF against a limit of 256 MiB,
  and set a different limit with `-V pdf-max-image-mib=N` (1 to 4096). The
  decoded bytes have a separate limit of 4 times that size. Before, the
  decoded bytes had a fixed limit of 64 MiB, so a document with many large
  images lost images, and an image near the limit became smaller without a
  warning. A limit never makes an image smaller now, and each image that does
  not fit gives one `W_PDF_IMAGE_FALLBACK` warning (#190, #191).
- Inline code takes its `color`, `background`, `font-family`, `font-size`,
  `font-weight`, `font-style`, `text-decoration`, `padding` and `border` from
  the `code` rule of the author style sheet. Before, inline code always used
  the engine style (#194, #199).
- Paint the CSS `background` of a table cell and apply its `color`. A `td`
  or `th` rule, a class rule such as `td.total` and the `style` attribute of
  a cell fill the cell, and a `tr` rule styles the cells of its row (#195).
  Before, a `td` or `th` rule did nothing, and the `background` of the
  `style` attribute colored only the text of the cell. The fill is artifact
  content, and a table without cell CSS keeps its default header background.
  A `none` or `transparent` cell background removes the default header
  background and shows the background of the row.
- Make each cell in the row head columns of a table body a header cell, as
  the HTML writer does. A `th` rule styles the cell, its text is bold on the
  header background, and its tag is `/TH` with the row scope. Before, these
  cells were data cells.
- Fall back through each font of a CSS `font-family` list. A character
  that the first face of the list does not have now takes the first later
  face of the list that has it, then the bundled fallback fonts. Before, the
  list selected only its first face, so a Han character in a
  `"Inter", "Noto Sans SC"` list showed as a missing glyph. A named family
  uses its real bold and italic faces. The generic families `serif`,
  `sans-serif`, `monospace` and `emoji` select a bundled or installed face.
  The `code`, `th`, `td` and `tr` rules use the full list, as the other
  rules do (#192).
- Show common raw HTML in native mode. A `<div>`, `<p>`, `<figure>` with
  `<figcaption>`, `<table>` with its row groups, rows and cells, `<a href>`,
  `<img>` and `<br>` become document blocks and inlines, and the Markdown
  between their tags stays formatted. Before, the engine dropped these tags
  with `W_PDF_RAW_HTML_IGNORED`. Another tag still gives that warning. A
  `<th>` cell takes the `th` rule, the header background and its `scope` in
  the `/TH` tag. `weavon audit` reports a raw HTML node only when the PDF
  drops it or shows it in part (#198).
- Put each note at the foot of the page that shows its call in native mode.
  Before, all notes went into one section at the end of the document. A
  heading or a table row moves to the next page with its notes when the
  notes do not fit, a note in a 2-column section goes under both columns,
  and a long note continues on the next pages. Set `pdf-notes` to
  `endnotes` in the metadata or with `-V` to keep one end section. The
  aliases `notes: endnotes` and `endnotes: true` also work, and a `-V` value
  replaces a metadata value. An unknown value gives `W_PDF_NOTES_INVALID`.
  Compat mode keeps the end section (#197).

### Deprecated

- `weavon build --clean` is deprecated because it deletes planned outputs in
  book mode and cleans markup in batch mode. It keeps its v0.3.0 behaviour and
  prints a deprecation warning naming `--clean-output` and `--clean-markup`.

### CLI and onboarding

- Add a tested C99 quick start in `crates/weavon-c/README.md` and bundle it in
  `weavon-c` release archives.
- Add top-level `weavon::convert` and `weavon::convert_bytes` convenience
  functions and a tested quick start in `crates/weavon/README.md`.
- Standardize documentation, `weavon doctor`, and CLI help on `--compat=pandoc`
  and use one consistent Docker command (`notes.md -o notes.pdf` without the
  redundant `--pdf-engine=embedded`) across `README.md`, `docs/INTEGRATIONS.md`,
  and `site/install.html`.
- Use `-s` in the README and `weavon --help` HTML quick-start examples so they
  write a complete HTML page with `<meta charset="utf-8">`, and document in
  `weavon setup --as-pandoc`, `README.md`, and the install page that `pandoc`
  keeps Pandoc's `pdflatex` default while `weavon` uses the built-in PDF engine.
- Add automatic shell `PATH` registration to `install.sh` (with
  `--no-modify-path` and `WEAVON_NO_MODIFY_PATH=1` opt-outs) and shorten the
  Windows PowerShell drop-in command to
  `irm https://weavon.org/install.ps1 | iex; weavon setup --as-pandoc`.
- Standardize `--pdf-standard` and `--pdf-check` help text, diagnostics, and
  documentation on `pdfa-2u`, `pdfa-2b`, and `pdfua-1` while continuing to
  accept the short `a-2u`, `a-2b`, and `ua-1` spellings.
- Print concrete next commands in `weavon setup` and `weavon setup --as-pandoc`
  when a Homebrew `pandoc` or an earlier writable `PATH` directory is detected
  (including `brew unlink pandoc && weavon setup --as-pandoc`).
- Report `filters` (the key written in `weavon.yaml`) instead of `lua-filters`
  when an untrusted project file lists `.lua` entries under `filters:`.
- Point unknown option errors in native mode to `weavon --help-all` and
  `weavon help convert` instead of `weavon --help`, and note in `weavon --help`
  that `--compat=pandoc` disables native options and subcommands.
- Point unknown input and output format errors in native mode to
  `weavon --list-input-formats` and `weavon --list-output-formats` alongside
  any near-match suggestion.
- Print the Weavon version for `weavon version` in native mode when no file
  named `version` exists in the working directory.
- Skip rendered sibling outputs (such as `.html` and `.docx` next to `.md`)
  when `weavon build .` walks a folder into a separate output directory, print
  a stderr notice naming each skipped file, and report real CLI options instead
  of `output-file` on batch output collisions.
- Protect existing untracked files from being overwritten or deleted by
  `weavon build` (and `--clean-output`) unless `--force` is passed. Generated
  outputs are recorded by SHA-256 in `.weavon-generated`; output folders made
  by v0.3.0 (marked with `.weavon-output` and holding no source files) are
  adopted once with a notice and recorded in `.weavon-generated` on the first
  build.
- `weavon build` removes the output of a source file that you deleted, and
  `--clean-output` also removes each recorded output that the build does not
  make. A file that changed after Weavon wrote it stays, and each refusal says
  whether Weavon did not write the file or the file changed. The next build
  records the outputs of an interrupted build, and no build writes through a
  symbolic link. `weavon build -o FILE` now stops with a hint to use
  `--output-dir`.

### Fixed

- Native `--sandbox` mode no longer gives a Lua filter the host working
  directory in `PANDOC_WRITER_OPTIONS.variables.curdir`. Compatibility mode
  still gives the working directory, as Pandoc 3.14 does.
- The ANSI writer writes deeply nested quotes in time linear in the depth,
  also when a div stands between two levels.
- The ANSI writer writes an empty line of a line block as a blank line, like Pandoc.
- The XenForo BBCode writer keeps the width of an image when the width is a whole percent.
- `--embed-resources` gives a file whose name starts with a dot, such as `.png`, the type of the text after the dot, as Pandoc does.
- A trusted book build now uses `SOURCE_DATE_EPOCH` for the document dates. Repeated PDF builds with the same input and date give the same bytes.
- `--resolve-citations` keeps every author of a work. An Open Library book with more than 100 authors gives an error, and Weavon does not write a lockfile that is too large to read again.
- Add `.csl` to a `--csl` value only when the whole value has no dot, as Pandoc does. Weavon then looks for that one name. For example, `dir` gives `dir.csl`, and `x.y/t` and `~/.config/dir` keep their names.
- Native diagnostics have no colour when `NO_COLOR` is set or `TERM` is `dumb`.
- The summary of `weavon build` counts the files or the book targets that did not start after a failure, and tells you to add `--keep-going`.
- `weavon watch` says `1 tracked file`, not `1 tracked files`.
- In compat mode, the DOCX, ODT, EPUB, PPTX and XLSX readers accept and refuse a damaged ZIP archive as Pandoc 3.14 does, with the same message and exit code. Examples are an archive with a wrong CRC, a wrong data descriptor or an unknown compression method. The size, entry and ratio limits apply in each mode.
- `weavon trust --list` marks a record `(changed)` when the file, a script,
  or a Lua file changed.
- Each path in `weavon.yaml` starts at the folder of the file, so
  `weavon trust` in a parent folder and a run in a subfolder find the same
  scripts.
- A filter with `type: json` in `weavon.yaml` runs as a JSON filter.
- The top-level `template` of a trusted `weavon.yaml` applies to a
  conversion.
- The top-level `css` of a trusted `weavon.yaml` applies to a conversion,
  as a path from the working folder and before each `--css` value. Inline
  CSS in `css` applies only to `weavon build`.
- `weavon trust FILE` and `--config FILE` stop with exit code 6 when the file
  is not a regular file. The search for a project file skips such a file
  with one warning, also when a symbolic link named `weavon.yaml` points to
  it.
- On Unix, a backslash in a folder name is a part of the name for the search
  for `weavon.yaml`, for its trust record, and for each path in the file.
- `weavon build` names `weavon trust` once when it stops after a change.
- A trusted `weavon.yaml` runs a filter or a `pdf-engine` that it names
  without a folder, such as `pandoc-crossref`, from the `PATH`. An update of
  the program needs no new `weavon trust`. A program that the `PATH` finds in
  the project folder needs its recorded hash, and the message for a changed
  program says to run `weavon trust`.
- A YAML error in `weavon.yaml` names the file at each position, for
  example `weavon.yaml:1:5: unterminated flow sequence`.
- `weavon diff` compares a deep chain of quotes, lists, or divs that each hold one block in time linear in the depth (#170).
- `weavon diff` keeps the images of both inputs in a DOCX or PDF redline. Before, it replaced each image with its description and warned "Could not fetch resource". An image that is only in the old document stays in the deleted text, and two images with the same name but different contents stay two images (#22).
- A text diff (`criticmarkup`, `html`, `markdown`, `json`) keeps the image paths of the inputs. Only an image whose path the old document uses for other bytes gets a name from its content hash. The same image bytes under two names are one image, not a change.
- `weavon diff` compares a deep tree that has other blocks beside the nested block at each level in time linear in the depth.
- The DOCX writer puts an empty paragraph between two tables that follow each other, as Pandoc does, so that Word does not join them into one table.
- The DOCX reader gives a horizontal rule only for a paragraph whose direct border is a bottom border and no other side, as Pandoc 3.14 does. A box border no longer adds a rule. At the start of the body, an empty paragraph with a run drops its rule.
- The DOCX reader keeps a `Definition Term` or `Definition` paragraph with no partner as a Div with the class `Definition-Term` or `Definition`, as Pandoc 3.14 does. Before, it wrote a plain paragraph or a definition list entry with no definition.
- With `+empty_paragraphs`, the DOCX reader drops the empty paragraphs at the start of the body, as Pandoc 3.14 does.
- The DOCX reader drops an empty paragraph while it reads, when the paragraph changes no output. A document with many empty paragraphs now uses much less memory.
- In native mode, the DOCX writer finds the type of an image from its bytes. A PNG, JPEG, WMF or EMF image named `image1.bin` or with a wrong extension stays in the document, and a WMF or EMF image gets the size of its header.
- In compat mode, the DOCX reader and writer give an image the type of its file extension, as Pandoc 3.14 does. An image named `image1.bin` or with no extension becomes an `application/octet-stream` part with the extension `.so`, and a file such as `.pdf` or `.txt` keeps its own type.
- The DOCX writer writes the media parts and their content types in the order of their source paths, as Pandoc 3.14 does.
- The DOCX reader escapes `%`, `#`, `&`, `$` and `_` in the text of a Word equation. A `%` no longer turns the rest of the equation into a TeX comment.
- The DOCX reader writes the TeX of a Word equation as Pandoc 3.14 writes it. This covers the spaces around signs, function names, styled runs, plain text runs, accents, delimiters, fractions, scripts, limits, matrices, equation arrays and the TeX name of each character. `tools/math-parity/omml_diff.py` compares 1,871 equations with Pandoc.
- In compat mode, the DOCX reader reads `word/styles.xml`, `word/numbering.xml`, `word/footnotes.xml`, `word/endnotes.xml` and `word/comments.xml` at these paths, as Pandoc 3.14 does. Notes keep their text when `word/_rels/document.xml.rels` is missing or broken.
- In compat mode, the DOCX reader takes the relationships of the main part from `word/_rels/` and resolves their targets against `word/`, as Pandoc 3.14 does.
- In compat mode, a `w:hyperlink` whose relationship is missing stays a link with an empty target, `w:anchor=""` gives the target `#`, and a `w:hyperlink` with neither attribute is dropped, as in Pandoc 3.14.
- In compat mode with `--track-changes=all`, the DOCX reader keeps the `comment-end` span of a comment that has no definition, as Pandoc 3.14 does.
- In compat mode, the DOCX reader moves the text of a paragraph whose mark `--track-changes` removes to the next paragraph that is not a heading, as Pandoc does. A heading keeps its own text, and text with no next paragraph is dropped.
- The DOCX reader gives an empty list item for an empty list paragraph, as Pandoc does. Before, it gave an item with an empty paragraph, or dropped the item when it was the first one.
- In compat mode with `--track-changes=all`, a heading gets no `paragraph-insertion` or `paragraph-deletion` span, as Pandoc does.
- The DOCX writer keeps each SVG image as SVG and adds a PNG copy for readers that cannot show SVG. In compat mode, `rsvg-convert` makes the copy with the `--dpi` value, as Pandoc 3.14 does. Native mode makes the copy with the built-in renderer.
- In compat mode, the DOCX writer reports each image that it cannot fetch and each SVG that `rsvg-convert` cannot convert in the order of Pandoc 3.14, and shows the error output of `rsvg-convert`.
- In native mode, the DOCX writer warns when it cannot convert an SVG image to PNG.
- The DOCX reader counts the first row as a header row when `w:tblLook` turns on `firstRow`, also when other rows have `w:tblHeader`. In compat mode only the value `1` turns it on, as in Pandoc 3.14.
- The DOCX reader takes the alignment of a table cell from the first paragraph of the cell, and the column alignment from the first row when the table has no body row, as Pandoc 3.14 does.
- Native DOCX output and `weavon diff` redlines with no reference document ask Word for its current layout rules (`compatibilityMode` 15). Word no longer opens them in compatibility mode. Compat mode output does not change.
- The DokuWiki reader reads deeply nested quotes in time that grows with the
  text, also when the lines of a quote have different depths. Before, the time
  grew with the square of the depth, so a deep quote could hang.
- The EPUB writer puts an image of the title into the package.
- The EPUB writer moves each image, each webtex formula and each raw HTML `img`, `video`, `audio` and `source` file into the package before it writes the chapters. The media files take numbers in the order that Pandoc 3.14 uses. An image in a note takes its number at the note reference.
- In EPUB, a webtex formula becomes an image in a `math` span, as in Pandoc 3.14.
- In compat mode, a local file with no known type keeps the extension of its source, for example `file6.yaml`, or gets no extension.
- In compat mode, an EPUB chapter with a script has no `scripted` property, as in Pandoc 3.14. A native EPUB keeps the property, because EPUB 3 requires it.
- In native mode, an EPUB made under the `C` or `POSIX` locale, for example on a GitHub runner with `LANG=C.UTF-8`, gets the language `en-US`, not `C`. The `lang` metadata still comes first.
- In native mode, an EPUB of a document with no title gets a `dc:title` and navigation text. The name is the source file name without its extension, or `UNTITLED` for standard input.
- In native mode, the EPUB writer adds no empty or title heading before content that has no heading of its own. An EPUB to Markdown to EPUB round trip no longer adds a heading.
- In native mode, a notes section of an HTML page or an EPUB chapter gets the first free identifier `footnotes-N` when a heading or a different element already has its identifier. This applies to `footnotes` and to the numbered identifiers such as `footnotes-2`. A link to `#footnotes` still goes to the heading.
- The Haddock writer keeps the `>` lines of the empty lines at the end of a
  code block, as Pandoc does.
- The Haddock writer puts blank lines in lists as Pandoc does. A list is tight
  only when each item is empty or starts with plain text, and a blank line
  follows an item that does not end with plain text. A raw `haddock` block
  joins the next block as plain text does.
- The Haddock writer writes the label of a link as plain text, without its
  formatting, as Pandoc does. For example, an emphasized label `a` is `a`, not
  `/a/`.
- The Haddock writer drops the label of a link only when the label is the
  URL as one word and the URL is a valid URI, as Pandoc does. It keeps the
  label of a link to a relative path, to an unknown scheme, or to a URL with
  a space (#164).
- The notices name musl, the C library of the static Linux programs, and its
  licence text is now in each release archive from the repository. The
  `julia.xml` syntax definition now names its author, Timothy E. Holy.
- Say why a DOCX, PPTX, XLSX, ODT or EPUB file is refused when it is cut off, protected by a password, or uses an external XML entity, and say what to do (#22). Compat mode keeps the Pandoc 3.14 messages, and a cut-off file now gets the same message as in Pandoc 3.14.
- Refuse an FB2, JATS, DocBook, OPML, EndNote XML or Pandoc XML file that uses an external XML entity, and say why. A `--reference-doc` file gets the same named refusals as an input file.
- A Word, Excel or PowerPoint 97-2003 file with an encrypted object inside it gets the refusal for a legacy binary Office file. Only the two encryption streams of the root storage make a file password-protected.
- Refuse an EPUB chapter that uses an external XML entity, as for each other XML part of the file.
- Skip the internal DTD subset of an HTML DOCTYPE in native mode, so that its end no longer shows as text. Compat mode keeps the Pandoc 3.14 output.
- The HTML and EPUB writers pick `img`, `video`, `audio` or `embed` for an image from the type of its file extension, as Pandoc 3.14 does. For example, `a.pdf` and `a.so` give `embed`, and `a.yaml` and `a.heic` give `img`.
- The EPUB writer gives an image with no description an empty `alt` attribute.
- In compat mode, the EPUB and ODT writers name each media file from the type of its source extension, for example `file0.so` for an image named `image.bin`.
- `weavon mcp` picks the input format as the command line does. It uses the `from` argument first, then the file extension, then the content. A text file named `.docx` no longer converts as Markdown.
- The library functions `convert_bytes` and `read_bytes` use the same rule in native mode, so the file extension of `source_name` counts.
- A legacy binary Office file (`.doc`, `.xls`, `.ppt`) gets a refusal that names the file type and the program that saves it in a format that Weavon reads. In native mode, a `.doc` file that holds HTML or RTF converts.
- Compat mode maps the extensions `.doc`, `.xls`, `.odp`, `.ods`, `.odf`, `.djvu`, `.zip` and `.lhs` as Pandoc 3.14 does, and treats `.0` as an unknown extension. The input and output errors for the format `doc` match.
- Write a Jira link that has no text as its bare target, as Pandoc does (#145).
- The LaTeX reader numbers a `\ref` to a `table` float as Pandoc does. The float adds one to the table count for each table in it, and its label gets the last number. A `table` float with no table gives its label no number.
- The LaTeX reader numbers a theorem with a shared counter as Pandoc does. The count goes up only when the shared name is a theorem at the time of use. Otherwise each number is 1, for example with `\newtheorem{thm}[table]{Theorem}`.
- The LaTeX reader reads text inside many open citations in time linear in the length of the text (#173).
- The LaTeX reader reads more arXiv papers as Pandoc does. Delimited `\def` parameters, group words in definitions, `\hskip` and `\vskip` glue, and `\includegraphics` options follow the Pandoc rules. A definition that a line end, a comment or the end of the input cuts gives the same result as in Pandoc. Package files are read in their own pass. A failed item of the preamble is skipped.
- The LaTeX reader reads an unknown command as Pandoc does. Overlays such as `<1>` and options in brackets can come in any order, and an option takes the spaces, the line end and the comments after it, so `\foo[x] {o}` gives no text. A `\bgroup` that closes in its paragraph gives a span, also when a macro gives the `\egroup` that closes it. A flag command such as `\footrue` after an unknown command at the start of a block is raw text, so it does not set the flag. In the arguments and the options of a command, only `{` and `}` are braces, so `\foo{a\endgroup b}` and `\section[{\endgroup]}]{a}` read as in Pandoc.
- The LaTeX reader reads URLs, text arguments and options as Pandoc does. `\url`, `\href` and `\nolinkurl` keep control words such as `\relax` and drop the `\` only before `#$%&\^_~{}`. A group word such as `\begingroup` in place of the `{` of `\url`, `\label` or `\SI` stops the document. The option text of `\cite`, `\item`, a theorem and a proof ends at a stray `}` or a blank line. In an option, a `{` that no `}` closes is plain text, and an unknown command has no option when no `]` ends it. A `\caption` with no caption gives the error of Pandoc. In raw TeX, a space comes between a control word from a macro and a letter after it.
- The LaTeX reader finds the close of a group word such as `\begingroup` from a macro with one lookup. Before, it scanned the rest of the input for each group word, so the time for a paragraph of `\href` links whose macro opens a group grew with the square of the number of links.
- With `--verbose`, the LaTeX reader reports each command that it skips with the text, the position and the count of Pandoc. This includes the group words such as `\bgroup`, and the `\bgroup ` and `\egroup ` that Pandoc puts around a user environment. With `+raw_tex`, these commands give the same raw TeX as in Pandoc.
- The warning for a package file that does not parse is `Parsing include file NAME failed at POSITION`, as in Pandoc.
- The man reader reports an include file that is not UTF-8 with `Could not load include file`, as Pandoc does.
- The LaTeX reader numbers a `\ref` to a section, a figure, or a theorem as Pandoc does. A `\section` has one more level after the first `\chapter` or `\chapter*`, a `\part` sets each counter to 0 and gives an empty number, and the figure count belongs to the chapter number.
- The built-in LaTeX template in native mode now includes the abstract when the document has no title.
- `weavon lint` finds cross-reference targets in up to 4,096 book chapters. When it cannot read a chapter, it reports `I_BOOK_SCAN` with the number of such chapters and the name of the first one.
- `weavon lint` takes the link targets of the other chapters of a book only for an input that `weavon.yaml` lists as a chapter. Before, a file outside the chapter list could link to a target in a chapter without a `W005` finding. `weavon lint --help` now lists `--config` and `--no-config`.
- `weavon setup --help` names the `office` font pack. `weavon audit --help` says that the report gives a line and column only when the reader records the source location, and that some readers, for example JSON, record none.
- On weavon.org, each size and speed figure names the release that it measures, and the feed and `llms.txt` no longer give the features of v0.3.0 to a later release. On a narrow screen, the navigation bar shows the link of the current page.
- The `weavon` program compiles each LPeg pattern of nested captures that
  Pandoc 3.14 compiles.
- A Lua filter can assign any value to a field of `pandoc.WriterOptions` or `pandoc.ReaderOptions`. Weavon parses the value when a function uses the options, as Pandoc does.
- A wrong value that the filter corrects before `pandoc.write` gives no error.
- A wrong value that stays gives the error text of Pandoc at `pandoc.write`, `pandoc.read`, `tostring`, or a copy of the options.
- An assignment of `nil` gives the field its earlier value again.
- A `template` value that is not a template gives no template, as in Pandoc.
- A Lua filter can read a table field of the options and change it, for example `options.variables.title = 'T'`. The next `pandoc.write`, `pandoc.read`, `tostring`, or copy of the options uses the changed table, as in Pandoc.
- Lua filters accept the short option names that Pandoc accepts, for example `pandoc.write(doc, 'markdown', {wrap_text = 'none'})`. These are the short names:
  - `auto`, `none`, and `preserve` for `wrap_text`
  - `part`, `chapter`, `section`, and `default` for `top_level_division`
  - `block`, `section`, and `document` for `reference_location`
  - `accept`, `reject`, and `all` for `track_changes`
- A wrong `html_math_method` in a Lua filter gives the error text of Pandoc, which shows the value as JSON.
- A Lua state that `weavon build` uses again for the next document now
  starts with a new random seed, the default settings of the garbage
  collector and no file of the earlier document. A filter that uses the
  `debug` library, changes the hook or changes the locale gets a new state
  for the next document.
- A Lua filter that changes the locale no longer changes the locale of the
  next document. This includes each category of the locale, a filter that
  fails, and a change in a finalizer.
- A Lua filter that `weavon build` runs on more than one document now has
  `warn`, `pandoc.read`, `pandoc.write`, `pandoc.utils.citeproc`,
  `pandoc.template.compile`, the system functions, `pandoc.pipe` and
  `pandoc.path.exists` for each document. Each document starts with the
  `Lua warning` text off.
- With `--sandbox`, `os.clock` gives 0.0 when the host has no processor
  clock, and `os.tmpname` takes its folder only from the host.
- With `--sandbox`, `os.date` keeps each byte of the format, gives a table
  only for the format `*t`, and raises the error of the C library as a
  string, as in Pandoc 3.14.
- A finalizer that runs at the end of a Lua filter, reader or writer can
  call the functions of `pandoc`, as in Pandoc 3.14.
- An `init.lua` file in the data folder that holds a NUL byte, for example
  a compiled Lua chunk, now runs, as in Pandoc 3.14.
- `pandoc.json.encode` and `pandoc.json.decode` now work for each element
  within the nesting limit, also for nested tables and definition lists,
  as in Pandoc 3.14.
- `pandoc.cli.repl` returns one `nil` when it runs no line, as Pandoc does.
- In native mode with `--sandbox`, a Lua script has `pandoc.system.cputime`.
  It reads the same processor clock as `os.clock`.
- The Markdown reader reads a line of links or images whose `<` destination
  has no `>` in time that grows with the line. Before, each link scanned the
  rest of the line again, so a long line of `![a](<` could hang.
- Native Markdown output keeps identifiers that contain spaces or punctuation such as `|`. It writes these identifiers in quotes.
- Write a Markua span in backticks also when it has no identifier, class, or attribute, as Pandoc 3.14 does. Before, Weavon wrote only the content of such a span.
- `\mathop` accepts a base with a box, a fraction, a root or a `\left` and
  `\right` pair, as in `$\mathop{\boxed{x}}\limits_n$`. The embedded PDF
  engine and the SVG math renderer show the base with its limits, and no
  longer show the TeX text. The MathML, OMML, Typst, eqn and StarMath
  writers give the output of Pandoc 3.14 (#159).
- The OMML, Typst, eqn and StarMath writers write an empty function name
  with scripts, as in `$\mathop{}_n$`, as Pandoc 3.14 does.
- `weavon mcp` refuses a tool call that is larger than the memory limit of a child before the parent copies the call for the child, so the parent needs less memory for that call.
- `weavon mcp` converts a long DOCX file that it refused before with "DOCX XML DOM allocation exceeded limit". The XML limit is now a memory budget for each document, `ConversionLimits::max_xml_memory`, and not a node count for each part. A reader charges each XML element, attribute and text node at its size in memory, and all parts of one document share the budget. The budget is 1 GiB on the command line, 16 MiB in `weavon server` and 4 times `--max-input` in `weavon mcp`.
- `weavon mcp` sends a response that is larger than 16 MiB. The response limit is now 12 times `--max-input` and 1 MiB, so a response holds an output of the largest size.
- The `resolve_citations` tool of `weavon mcp` refuses an inline `bibliography` that is larger than the input limit, as the other tools refuse a larger document.
- A DOCX file whose styles, numbering, notes, comments or relationships go past the XML budget gets the budget refusal. Before, Weavon left out that part without a message.
- `weavon mcp` reads a password-protected DOCX, PPTX, XLSX, ODT or EPUB file with the reader of its extension when the call has no `from`. Before, it read the file as Markdown and refused it as binary data, and now it says that the file is encrypted.
- The MediaWiki writer writes no blank line inside a div whose blocks write
  no text, and an empty raw `mediawiki` or `html` block adds no line, as
  Pandoc does (#165).
- The MediaWiki writer puts blank lines as Pandoc does after a line break at
  the end of a paragraph, around an empty paragraph in a quote or a div, and
  around a raw block that holds only newlines.
- The MediaWiki writer writes a list as HTML when an item is not empty, one
  paragraph, one list, or one paragraph and one list, as Pandoc does. The
  same rule applies to each definition of a definition list.
- In a MediaWiki list item, a nested list or definition list starts on the
  line of the item marker. In an HTML list item, a line block is a paragraph,
  a rule has blank lines around it, and a list has a blank line after it.
- The MediaWiki reader reads deeply nested tables in time that grows with the
  text, also when a cell holds many links. Before, the time grew with the
  nesting depth times the text of a cell, so a deep table around a long text
  could hang.
- The CGI program runs the conversion in a child process with a memory limit. A conversion above the limit gets HTTP 413 with a named error. When the child process fails, the CGI program writes the cause to the log of the web server.
- `weavon mcp` runs each call of a document tool in a child process with a memory limit. A call above the limit gets a named tool error, and the session continues. `--max-memory MIB` sets the limit.
- `weavon server` runs each conversion in a child process with a memory limit. A conversion above the limit gets HTTP 413 with a named error, and the server continues with the next request. `--max-memory MIB` sets the limit.
- `/healthz` of `weavon server` gives HTTP 503 when no conversion process can start, for example after an upgrade moved the program. The server log names each process that did not start.
- The file type of each extension is the type that Pandoc 3.14 gives, for 1,151 extensions. For example, `a.diff` is `text/x-diff`, and `a.yaml` and `a.heic` have no known type, as in Pandoc. The type sets the HTML element of an image, the data URI of `--embed-resources`, and the media names of EPUB, ODT and DOCX.
- The Muse reader reads directives as Pandoc 3.14 does. A value continues on the next lines up to a blank line or the next `#` line, a name can be empty or hold `-`, and directives must start on the first line.
- A bad Muse directive, such as `#` alone or `#title` with no value, stops with the parse error of Pandoc 3.14, with the file name and the line in that file.
- A Muse table cell ends at one to three bars with white space before them and white space or the line end after them, as in Pandoc 3.14. A row with leading spaces now starts with an empty cell, and each header row goes to the table head.
- A Muse anchor such as `#top` starts only in the first column of a source line. Anchors now work in `<quote>`, `<verse>` and `<right>` blocks and on the later lines of a footnote or a heading, and an indented `#name` stays text.
- Muse white space is a space or a tab, as in Pandoc 3.14. A wide space such as U+3000 stays in the text, and a note definition needs a space or a tab after its number.
- The Muse reader reads `<div>` regions as divs, with their `id`, `class` and other attributes, as in Pandoc 3.14.
- A Muse region needs a close tag with the same indent. A region without one is text. Inside a region or a list, `* text` is not a heading, and indented text is not a quote.
- A note line inside a Muse region is text.
- The Muse writer writes no blank line inside an empty code block, as Pandoc
  does (#163).
- The Muse reader reads `<class>` tags as spans with classes and `<math>` tags as inline math.
- The Muse reader splits `<verbatim>` text into words, and the text of a bare link such as `[[a b]]` is one word, as in Pandoc.
- A Muse table cell keeps a `|` that is inside closed markup, such as `<verbatim>a | b</verbatim>` or `[[a | b]]`.
- In the Muse reader, `<verbatim>`, `<code>` and `<math>` run to their close tag across blank lines and blocks, and `<class>` runs to its close tag across lines, as in Pandoc 3.14.
- In compat mode, a Muse `<verbatim>`, `<code>`, `<math>` or `<class>` tag without a close tag gives the parse error of Pandoc. Native mode keeps the tag as text.
- A Muse comment line or `<comment>` tag ends a paragraph.
- The Org reader reads a deep list as fast as before #91 again. Since #91 it
  checked each line of a list item for a keyword block at each list level.
- The PDF reader reads a `/Differences` glyph name that joins `uni` names with underscores, such as `uni0066_uni0069`, as the text of each part (`fi`), as the Adobe Glyph List specification describes (#116).
- Copy each list marker and footnote number of a PDF before its text, so a copied list reads `• item` and not `item •`.
- Give each footnote of a tagged PDF a unique ID in the structure ID tree, as PDF/UA-1 requires for each `Note` element.
- A PPTX `--reference-doc` with no presentation part is joined with the default deck, as in Pandoc 3.14. Each part of the reference replaces the default part with the same path, and each layout gets the warning that Pandoc gives.
- The warnings for the layouts that a PPTX reference lacks come in the order of Pandoc 3.14.
- A PPTX reference whose relationships name a missing part, such as `docProps/custom.xml`, converts. Before, the conversion stopped with an error.
- A PPTX reference keeps only the extra entries that Pandoc keeps. These are themes, layouts, `ppt/media/image*` files and fonts. Each kept entry gets the content type that Pandoc gives it, and images get one type for each extension.
- `weavon.compat.convert_file` with no `format` picks the reader from the file extension with the table of the `weavon` command. For example, `page.1` is read as man, `a.lhs` as literate Haskell Markdown, and `a.ctx` as ConTeXt.
- `weavon.compat.convert_file` refuses a format with no reader, such as `pdf` or `doc`, with the message of Pandoc 3.14, and does not try to decode the file first.
- The reStructuredText writer writes the fields of an image in the same order as Pandoc. `:class:` or `:align:` comes before `:name:`.
- In a figure, the classes of the image go to `:figclass:`, as in Pandoc. The classes `align-left`, `align-center`, and `align-right` give `:align:`.
- `pandoc.write` gives reStructuredText with no final newline after a link target, an image size, `:name:`, or `:target:`, as Pandoc does. The program output still ends with a newline.
- The reStructuredText writer puts the blank lines of Pandoc around the body in a template and between blocks after a plain block or a raw reStructuredText block.
- The reStructuredText writer drops the title div of a generic admonition, as Pandoc does.
- The reStructuredText writer puts a blank line after the marker of a list item or a note when its first block starts with one, as Pandoc does.
- The reStructuredText writer puts an empty comment before a block quote that follows a table, a raw block or a figure.
- The reStructuredText writer starts a figure without an image with a blank line, as it does for a div.
- The reStructuredText writer gives a container header the width of Pandoc in a table cell, and breaks a long class list to the next line as Pandoc does.
- In compatibility mode, `weavon server` answers a request that runs past its time limit with `503`, as Pandoc 3.14 does. It answered `504` before. The native interface still answers `504`.
- `weavon setup pandoc` and `weavon doctor` no longer use a relative `PATH` entry, such as `.`, so a file in the working folder cannot become the target of the `pandoc` link. The link also never points to a copy of `weavon` with the same bytes in another folder.
- `weavon setup pandoc` refuses a folder at the `pandoc` name and changes nothing.
- `weavon setup --unlink` no longer makes the folder `~/.local/bin` when it has no link to remove.
- `install.sh --uninstall` also restores a saved `pandoc` link whose target is gone.
- A Lua filter, a JSON filter, an include, a cross-reference or `--clean` that adds, removes or moves blocks no longer gives a node the source range of another node. Before, `weavon audit`, `--loss-report`, the PDF math warnings, `weavon lint` and `weavon lsp` could give the exact range of a different node of the same kind. Now each node keeps the range of its own source text, and a node that a step adds has no range of its own. `weavon lint` also keeps the exact ranges of the main file after an include.
- Place an inline SVG image on the text baseline that its root element states
  with `vertical-align`, as MathJax does for a formula, instead of applying
  the default drop of an image.
- Draw a `<symbol>` that an SVG `<use>` element references, in embedded PDF
  output and in SVG images that Weavon rasterizes to PNG. The `width` and
  `height` of the `<use>` element set the size of the symbol, or the symbol
  fills the current viewport when they are missing, and the `viewBox` of the
  symbol maps into that size. Before, the symbol was left out, so the icons
  of an SVG sprite did not appear.
- The Texinfo writer puts a blank line between `@item` or `@quotation` and a
  `@verbatim` code block, and keeps the blank line after a code block, a rule,
  a list or a table at the end of a quotation, a div or a note, as Pandoc
  does.
- A filter, a custom reader or writer, or a PDF engine that only the command
  line names runs after `weavon trust` as in a folder with no trusted
  `weavon.yaml`. For example, `weavon --filter ./mine.sh doc.md` runs
  `./mine.sh`.
- On macOS, an access control list entry that only the children of a folder
  inherit no longer makes `weavon trust` refuse the folder.
- On Linux, an action in brackets in `/etc/nsswitch.conf`, such as
  `[NOTFOUND=return]`, and the source `usrfiles` no longer hide your private
  group from the check of a trusted program.
- Write a Typst link whose text is its own target with no body, as Pandoc does. Native mode keeps the body of a link to a label, because Typst needs it (#144).
- The DokuWiki reader reads quotes as Pandoc does. Quote text is inline text,
  so a heading, a list, or a table rule in a quote stays text. Bold, italic, a
  link, or a footnote that a line leaves open continues on the next lines, and
  a `<code>` or `<file>` tag at the start of a quote line gives a code block.
- The DokuWiki reader pairs `**`, `//`, and `__` as Pandoc does. A mark after
  a space or a tab does not close the open mark of its kind.
- The DokuWiki reader ends a paragraph at a closed `<code>` or `<file>` tag
  inside a line, and reads footnote text as one paragraph, as Pandoc does.
- The MediaWiki reader reads a closed `<pre>`, `<source>`, `<syntaxhighlight>`,
  or `<blockquote>` tag inside a one-line table cell or a link label as a
  block, as Pandoc does.
- The DokuWiki, ZimWiki, XWiki and Jira writers keep the text of a raw block
  as Pandoc does, also when the block is empty or ends with newlines, in a
  list item, and in a quote.
- Store and reuse the parsed document of `weavon build` on Windows when the document includes a file with `x_include`. Before, the build parsed the document again on each run.
- On Windows, `os.clock` and `pandoc.system.cputime` in a Lua script give
  the processor time of the process. Before, they gave the time since the
  start of the process.
- With `--sandbox`, `os.clock` reads the same processor clock as without
  `--sandbox`.
- The plain, Markdown, reStructuredText, Org, AsciiDoc, Djot, Typst, Textile, txt2tags, Haddock, Vimdoc, Muse, ConTeXt and BBCode writers lay out the body in parts while they write it, so a long document needs much less memory.
- The native writer prints the document one top-level block at a time. It needs much less memory and is faster.
- A standalone document with a long body needs much less memory. The template lays out the body in parts, and the Markdown, plain and reStructuredText writers add each top-level block when it is ready.
- Standalone HTML and LaTeX output is faster and needs much less memory. The template and the body are laid out in one pass.
- The program frees the layout memory of a long document while it writes, so man and ms output also needs less memory.
- The man, ms, reStructuredText, Org, Djot, Typst, Textile, Muse, Haddock and Vimdoc writers are faster. They copy a word only when its text changes.

### Removed

- Remove `weavon_docx::omml_xml_to_tex`. Use `weavon_archive::omml::omml_element_to_tex` to convert a parsed `m:oMath` element to TeX.
- `--trust-config` is removed. Run `weavon trust` in the project, or pass
  `--config PATH` to trust one file for one run. A run with `--trust-config`
  stops with a message that names both.
- The library function `weavon_html::shared::is_html5_attribute_name` is
  removed. Use `weavon_html::shared::is_html5_attribute`. It also accepts a
  name that starts with `data-` or `aria-` and a name with a `:`.
- The library function `weavon_html::shared::show_double` is removed. It had
  no caller. Use `weavon_ast::json::show_double` to write a number as
  Pandoc does.

### Added

- Compare conversion time and memory use for each workload on the Overview page.
- Select a format with the paper deck or the ruler. Scroll through the document models or use the keyboard to explore each feature.
- `weavon audit` and `--loss-report` give one `W_PDF_MATH_FALLBACK` event for each formula that the embedded PDF engine cannot typeset. The event has the category `math`, the full TeX of the formula as its subject, and the node path of the formula. When the reader records the span of the formula, the event also has the exact source range of that occurrence. Otherwise the event has the approximate range of the nearest enclosing node with a recorded span, or no location (#166).
- Add `weavon_core::Context::emit_node_diagnostic` and `Context::diagnostic_node`, so that a writer warning can name the node that it is about. `Context::truncate_diagnostics` keeps the first diagnostics with their nodes and removes the others. `weavon::audit::fold_context_messages` gives the event of such a warning the node path, the node kind and, for math, the TeX. `weavon_core::SourceMap::map_reader_span` maps a recorded node span to a file span.
- `weavon` with no arguments in a terminal shows a greeting under the help, with a command that converts a file and a command that shows the help of `convert`. Later runs show a short greeting at once.
- A long native conversion, `weavon build` of files or book targets, `weavon watch` and `weavon setup --fonts` draw their progress on standard error in a terminal. Pipes, files, `--quiet`, JSON diagnostics, compat mode, `NO_COLOR`, `TERM=dumb`, `CI` and `WEAVON_MOTION=off` get no drawing, and neither does a conversion with a Lua script or with input typed on the terminal.
- The greeting and the progress display show a folded page. In `weavon watch`, the page can nod, blush briefly or fall asleep while it waits for a change. The page uses the Iris colours on a dark terminal and the Apricot colours on a light one, when `COLORFGBG` names the background. `WEAVON_THEME=iris` or `WEAVON_THEME=apricot` chooses the colours, with a variant of each for the other kind of background. The text keeps the colours of the terminal.
- The Rust type `weavon::config::ExtendedConfig` holds the settings of a
  project file. Its `base` field is the `ResolvedConfig` of 0.3.0, and its
  other fields hold `pdf-preset`, `pdf-standard`, `pdf-fallback`, and
  `docx-live-fields`. `ProjectFile::parse` and `DataConfig::into_config`
  return it, and `ExtendedConfig::split` divides it into data and the
  settings that need trust.
- A program that uses `weavon::config` of 0.3.0 builds without a change.
  `ResolvedConfig` has the fields and types of 0.3.0, and
  `unsafe_keys_present`, `restrict_book_targets`, `discover_config_path`,
  `UNSAFE_KEYS`, `RAW_TEMPLATE_KEYS`, and `EMBEDDED_PDF_ENGINE` work as in
  0.3.0. `unsafe_keys_present` also names each key that needs trust in this
  release, and `discover_config` gives the skipped file names of the search.
- `weavon-archive` adds `XmlBudget`, `XmlParseError` and `ArchiveOpenError`. `XmlBudget` holds the XML limits, the shared XML memory count and the external entity policy of one document. `Archive::open_in_mode` returns `ArchiveOpenError`. `XmlLimits`, `XmlError`, `ArchiveError`, `DEFAULT_MAX_DOM_NODES` and `DEFAULT_MAX_DOM_BYTES` keep their 0.3.0 form, so a program that uses them builds without a change. The XML and archive limits do not change.
- Add `GOVERNANCE.md` with the roles, the decision rules, and the maintainer rules of the project.
- Add the response times for a private vulnerability report to `SECURITY.md`.
- Add `tools/roundtrip/run.py`, which scores the round trip of DOCX, ODT, EPUB, HTML, LaTeX, and Markdown files through Markdown. A nightly workflow fails when a score is lower or a conversion fails more often than in the stored baseline.
- Each format has 100 inputs. HTML, LaTeX, and Markdown use only repository files. DOCX uses 13 repository files, ODT 10, and EPUB 9, and synthetic documents fill the rest. The baseline gives the scores of the two kinds of input apart.
- `weavon help licenses` (also `weavon licenses`) prints the licence of
  Weavon and the SPDX licence of each third-party crate, work and font pack.
  The program holds the list, so the command works offline. `--json` prints
  the same list as JSON. The last line names the folder of the full licence
  texts when a package installed them next to the program, and else their
  page for this version.
- `weavon mcp --max-input MIB` sets the largest input document in mebibytes, for a file path and for inline input. The default value is 64. The output limit is 2 times this value, and a package can unpack to 4 times this value. A message can be 6 times this value and 1 MiB, and a larger message gets an error reply. The library gives this profile as `ConversionLimits::local_server`.
- `--max-memory MIB` sets a memory limit for one conversion in native mode. Above the limit, Weavon writes a named error, exits with code 251 and writes no output file.
- `weavon setup --fonts office` installs open fonts in place of Calibri, Cambria, Arial, Times New Roman, Courier New, Georgia, and Segoe UI. The open fonts are Carlito, Caladea, Liberation Sans, Liberation Serif, Liberation Mono, Gelasio, and Selawik.
- The widths of some pairs differ. In the Regular face, Carlito has the widths of Calibri in 961 of 1,000 test strings, Caladea has the widths of Cambria in 411, and Gelasio has the widths of Georgia in 783. The three Liberation fonts are equal in all 1,000 strings. Selawik has no measurement, because no Segoe UI file was available. `tools/fonts/README.md` gives the measurements.
- A Word to PDF conversion uses the installed open font of the Word body font, with its bold face. Install these fonts with `weavon setup --fonts office`.
- A Word to PDF conversion gives `W_FONT_SUBSTITUTED` for each font of the Word file that the PDF does not use. A font whose open font the PDF uses gives no warning. The check compares font names, not character widths.
- `W_PAGE_COUNT_DRIFT` is an `info` diagnostic. It shows when the PDF page count differs from the count in the Word file.
- A second `mainfont` file with a bold face gives the bold text of the embedded PDF engine.
- Python `compat.convert_text` and `compat.convert_file` accept `--reference-doc=FILE` for DOCX, ODT, and PPTX.
- C callers can pass reference document bytes to `weavon_convert_with_reference_doc`.
- Add seven tested recipes in `docs/recipes/` with their scripts, Lua filters, and defaults files in `tools/recipes/`. The recipes are a hot folder that converts each new file once also after a restart, device profiles, code tangle with a drift check, an RSS digest, an XLSX account workbook and a reconciliation report, writing tools, and clipboard and calendar tools. The workflow `recipes.yml` runs the test of each recipe on each release tag.
- New crate `weavon-scene`. It holds the layout model of a Word source document (stories, sections, styles, runs and drawings) and joins it to the document tree.
- New crate `weavon-align`. It links each block of a document that a filter changed to the source block that it comes from, with the source format and place of the block.
- Add `weavon setup pandoc`, which makes a `pandoc` link to Weavon, and `weavon setup pandoc --undo`, which removes the link. Without `--dir`, the link goes next to `weavon`, or next to the `pandoc` that comes first on the `PATH` when that folder is writable. The old options `--as-pandoc` and `--unlink` keep their old folder, and they still refuse another program at the `pandoc` name. `--as-pandoc --force` renames that program to `pandoc.weavon-saved`.
- Add the weavon.org proof page. It links each conformance, speed, and memory number to its result file and to the command that writes it, shows the Word, W3C internationalization, veraPDF, and visual checks as pending until their receipt files exist, and lists the rules of the four code homes. The site build stops when a number on the page has no receipt.
- Add `weavon_ast::source::SourceMap::follow`, which moves the entries of a source map from a tree to a changed copy of that tree. `NodeRef` now implements `PartialEq`.
- `weavon::render_terminal` and `LossReport::render_terminal` give the text
  form as a `TerminalText`, which holds no control character other than its
  color codes.
- Add the `Validate` workflow. It converts each input of `tools/validate/inputs.txt` to PDF or EPUB. veraPDF checks each PDF against PDF/A-2u and PDF/UA-1, and EPUBCheck checks each EPUB.
- The job fails when a conversion fails, when a checker gives no result, when an output has no record for one of its profiles, or when an output breaks a standard that it claims. Each EPUB claims EPUB. A PDF claims each standard of its `--pdf-standard` option and each standard that its XMP metadata declares, so a PDF with no `--pdf-standard` option claims PDF/A-2u and PDF/UA-1 by default. A violation of a standard that the output does not claim does not fail the job. The receipt `bench/verapdf/result.json` records each violation.
- The visual gate fails on a missing glyph, and on a page that changes when a `--pdf-standard` option is added. A change of one 8x8 pixel tile, for example one deleted word, is enough to fail. The receipts are a workflow artifact.
- Add `plugins/vim-weavon`, a Vim plugin in traditional Vimscript that mirrors
  `plugins/weavon.nvim` with buffer conversion, PDF export, lint findings as
  signs and quickfix entries, Markdown formatting, and redlines.
- Let `g:weavon_pdf_args` pass PDF styling options such as
  `-V pdf-css=print.css` and `--pdf-preset` to every PDF conversion. The
  plugin keeps the embedded engine and ignores `--pdf-engine` in that list.

### Changed

- `weavon_citeproc::output::stringify` is now a re-export of `weavon_core::shared::stringify` and returns `Text` in place of `String`. Call `into_string()` where a `String` is necessary.
- `weavon_convert_ex` checks cancellation and time limits during CSV and TSV reading, HTML output, and PDF paragraph layout.
- A Word document converted to PDF in native mode keeps the page size, the margins and the columns of its first section. Each paragraph and heading keeps its space before and after, its alignment, its line spacing, its font size, its colour and its bold and italic, also after a Lua filter edits its text. Each paragraph also keeps its indents. A page break before or after the text of a paragraph, and a section that starts a new page, start a new PDF page. The PDF has page numbers only when a header or a footer of the Word file has a `PAGE` field. A variable or a style sheet that sets the page still wins.
- A stored conformance result of a unit with `oracle_data` keeps only a digest of its output. The digest is the SHA-256 and the length, and for a ZIP archive also the SHA-256 of each entry. So the repository holds no part of the GPL data files of Pandoc. `weavon-harness record` writes this form, and the record check of the harness fails on a stored result in the other form. `weavon-harness show` runs Pandoc again to print the expected output.
- The cases `fodt-empty`, `fodt-title` and `fodt-many` of `templates/defaults` are in the conformance suite again (`I-TPL-05`).
- Without Pandoc, `cargo test` checks that the skipped units are exactly the units whose cases name `oracle_data`. With Pandoc, a unit that passes without its data files fails. The read unit of such a case gets no data file, so it runs without Pandoc.
- The conformance harness compares the DOCX, ODT, FODT, PPTX and EPUB units that need a data file of Pandoc. A case names the files in `oracle_data`, and `weavon-harness run` gets them from Pandoc at run time. Each unit sees only the files that it names. `spec/inventory/oracle.json` declares the SHA-256 of each data file, so any build of the declared Pandoc version can give them, for example the Linux build in CI. Without Pandoc, `weavon-harness run` fails on these units, and `cargo test` names them and passes.
- `cargo test` and `weavon-harness run --baseline` use one rule. Each unit of the baseline passes, and each unit of the suite runs and gives a result against a current oracle record. `--matrix` needs `--baseline`, and the matrix records the regression count.
- The record check of the harness compares the stored fingerprint of each conformance unit with the fingerprint of its case. It also fails on an unlisted JSON file in `spec/`, on a nested `oracle` label and on a hidden label line.
- In native mode, the LaTeX reader reads on where Pandoc stops with a parse error, as LaTeX does. An open group ends at the end of its environment, a stray closer is skipped, `\global` and `\long` prefixes apply, `\input` takes a name without braces, glue can be a register such as `\baselineskip`, and a `\def` reads on past a comment or a line end. A package that loops is dropped, and a call of a package macro that calls itself gives no text.
- The Linux x86_64 program is smaller. Its release build now turns on the LLVM machine outliner, which moves repeated machine code into shared functions.
- The release job checks each archive and package against its `.sha256` file and `SHA256SUMS.txt` before it uploads them. A missing, extra, or changed file stops the release.
- `weavon server` in native mode omits `Access-Control-Allow-Origin` by default and refuses cross-origin `OPTIONS` preflight requests with HTTP 403. Pass `--cors-allow-origin=ORIGIN` (repeatable, comma-separated, or `*`) to allow browser origins. Compat mode (`--compat=pandoc`, `pandoc-server`, and CGI) keeps the Pandoc wildcard CORS behaviour.
- Record the server matrix again against the current Pandoc oracle. The site counts the parity groups and contract cases that pass apart from those with deliberate differences, and states the time limit of the run and the units that the oracle could not answer (#151).
- `weavon setup pandoc` renames another program at the `pandoc` name to `pandoc.weavon-saved` before it makes the link, and `--undo` renames it back with the same bytes. When `pandoc.weavon-saved` already exists, the command changes nothing and exits with code 4.
- `weavon doctor` tells you to run `weavon setup pandoc` or `weavon setup pandoc --undo`.
- On Windows, `weavon setup pandoc --undo` also removes a `pandoc.exe` link that a running Weavon program uses.
- `install.sh --as-pandoc --force` renames another `pandoc` to `pandoc.weavon-saved` and no longer deletes it. `install.sh --uninstall` renames it back.
- `install.ps1 -AsPandoc -Force` renames another `pandoc.exe` to `pandoc.exe.weavon-saved` and no longer deletes it. `install.ps1 -Uninstall` renames it back. When `pandoc.exe.weavon-saved` already exists, or `pandoc.exe` is a folder, `install.ps1` changes nothing.
- When `install.sh` or `install.ps1` cannot make the link, it puts the saved program back.
- The log of `convertWithLog` and `convertBytesWithLog` in the WebAssembly package gives the node of an `InlineNotRendered` or `BlockNotRendered` entry as Pandoc JSON, as `weavon --log` and Pandoc do. It gave the text of the node before.
- `weavon_layout::set_skip_drop_on_exit` is deprecated. Use `weavon_layout::keep_dropped_documents`, which frees the layout memory of a long output.
- `Context::render_template_owned` renders a template with a large body in parts. `Context::render_template` keeps its signature.

### Security

- A `weavon.yaml` that you did not trust never selects an external PDF
  engine. Its `to` value does not apply to a PDF output, also with
  `--profile`, and the warning says that `to` needs trust.
- A symbolic link named `weavon.yaml` has its own trust record, and never
  gets the trust of the file that it points to.
- Weavon checks the hash of a trusted JSON filter and `pdf-engine` program
  again directly before each start of the program.
- On Unix, the trust record folder has mode 0700 and each record has mode
  0600, also with umask 0000. On each system, Weavon ignores a record when
  another person can change the record, its folder, or a folder of its path,
  and warns one time. The check is the same as for a trusted program.
- `weavon trust` checks the record that it writes. When the trust folder
  gives each new file an access control list entry that lets another account
  write it, `weavon trust` stops with a message that names the account and
  the correction.
- `weavon trust` records Lua files only when the file names a Lua script, and
  does not follow a symbolic link to a folder.
- In a trusted project, the check of `require`, `dofile`, `loadfile`, and
  `package.loadlib` also applies to a file name that is a number and to a
  symbolic link.
- In a trusted project, `init.lua` of the data folder gets the same check as
  a file of `require`. When the data folder is the project folder or the
  folder of a script, a changed or new `init.lua` stops the script with a
  message that says to run `weavon trust`.
- With `x_include`, the reader of an included document, such as a
  reStructuredText file, reads only files in the include root. This applies
  to each command that expands includes, for example `weavon build`.
- A `weavon.yaml` that you did not trust keeps the include root of
  `x_include` at the folder of the document, as in a run without the file. A
  trusted file, or a file that `--config` names, sets the root to its folder.
- Weavon stops with exit code 6 when a key, a value, or a tag in
  `weavon.yaml` has a control character, other than a tab or a line feed in
  a value. The message gives the line and the code point.
- A found `weavon.yaml` applies its settings that need trust only after you
  trust it with `weavon trust`. The record holds the path and the SHA-256 of
  the file, of each local script that it names, and of each Lua file in the
  folder of the file and of each Lua script. When one of these files changes,
  only the data settings apply, and the warning names the changed file and
  `weavon trust`. `weavon trust --list` shows each record, and
  `weavon trust --remove` removes one.
- `--config PATH` trusts the named file for one run.
- A `weavon.yaml` file that you did not trust applies only pure data settings.
  Each other setting is skipped with one warning, and `weavon build` stops.
- `from` and `to` with a Lua reader or writer script, for example
  `to: custom.lua`, need trust.
- `variables` and most `metadata` keys need trust, because their values can
  add raw markup or name files outside the project. The `metadata` keys
  `lang`, `title`, `author`, `date`, `subtitle`, and `keywords` with a plain
  value are data, because each default template escapes them.
- `base-url`, `clean`, and `main-content` need trust, because they change
  links or remove text.
- `emit-llms-txt`, `optimize-assets`, and `max-image-width` need trust. The
  book `title` and `author` as plain text, `search`, and the `x_include`
  extension of `from` are data.
- The trust warning names the top-level key, for example
  `'variables' needs trust and was skipped`, and not each entry.
- A trusted Lua script runs from the bytes that the trust check hashed. In a
  trusted project, `require`, `dofile`, `loadfile`, and `package.loadlib`
  load a Lua file of the project only when the record holds it, and load no
  native library from the project. A script that reads a file with `io.open`
  and runs it with `load` is not checked.
- Weavon reads `weavon.yaml` one time for each load, and `weavon build` reads
  it one time for the full build. It no longer reads the file a second time
  for `pdf-preset`, `pdf-standard`, `pdf-fallback`, and `docx-live-fields`.
- A book with `targets` stops when its `weavon.yaml` names `filters` or
  `lua-filters`, because a book does not run them. A warning names each other
  setting that a book does not use.
- Each file that `weavon init` writes has only data settings, so it needs no
  record, and each template builds with `weavon build`. The starter file sets
  `metadata: lang: en`.
- A found `weavon.yaml` of another user, or in a folder that each user can
  write, is no longer skipped. Its data settings apply, and its other
  settings need a trust record.
- `weavon lint` reads no file and no network resource for an include, an
  input, or an image of a sibling book chapter. A `weavon.yaml` from another
  person can no longer make the scan read a file outside the project folder.
- When the scan reaches its limit of chapters or of bytes, `weavon lint`
  stops the scan of the chapter list of `weavon.yaml`. It resolves no other
  path, and counts each other chapter in `I_BOOK_SCAN`. A chapter outside
  the project folder also takes one of the 4,096 places.
- The Lua garbage collector owns the compiled code of an LPeg pattern. A
  script that keeps, brings back or changes a pattern gets the match result
  or a Lua error, also with `--sandbox`.
- An LPeg pattern that is too deep for the C stack or too large for LPeg
  gives a Lua error, also with `--sandbox`. The work of LPeg on a pattern
  counts against the limits of the script.
- LPeg checks the Lua stack before it gives each value of a match.
- Each C call of Lua checks the C stack that is left on its thread. A
  chain of C calls stops with the Lua error "C stack overflow", also on a
  thread with a small stack.
- `pandoc.read`, `pandoc.write`, `tostring` and `pandoc.json` give their
  result for each document within the nesting limit, also when a Lua script
  calls them near the end of the stack of its thread. Each other function
  of `pandoc` gives its result or the Lua error "C stack overflow".
- In a Lua filter outside `--sandbox`, a hook of `debug.sethook` runs after
  the instruction limit, the deadline and the cancel check of the filter,
  and does not replace them.
- In a Lua filter outside `--sandbox`, `debug.setupvalue` on a C function
  gives a Lua error for an upvalue that exists. Each other function of the
  `debug` library gives the result of Pandoc 3.14.
- An internal value of Weavon that a Lua script reaches has no metatable
  that the script can read or change, and its finalizer works only when the
  garbage collector calls it.
- A match with an `lpeg.utfR` pattern of a negative code point no longer
  crashes.
- A Lua filter that does a long string operation in each step of a loop no
  longer stops with `error in error handling`.
- LPeg captures, substitutions and the build of a large pattern count against
  the instruction limit. A string or substitution capture nested deeper than
  the C stack allows gives a Lua error.
- Each `warn`, `pandoc.log.info` and `pandoc.log.warn` message counts against
  the instruction limit and the memory limit of a Lua filter.
- A Lua function that a program keeps after its Lua runtime ends stays safe
  to call.
- In `--sandbox`, `io.open`, `file:read`, `os.date`, `require`, `loadfile`
  and `package.searchpath` accept text longer than the pattern limit.
- `tonumber`, a plain `string.find` and `pandoc.zip` count their work against
  the instruction limit. `pandoc.zip` counts its buffers against the memory
  limit.
- In `--sandbox`, a field that a script sets on a file does not change the
  file.
- The work of a Lua filter counts against its instruction limit also after a
  different Lua runtime on the same thread ends.
- With `--sandbox`, and in `weavon server`, a Lua filter, reader or writer
  cannot leave the sandbox. It has no `debug` library, and it cannot load C
  code, load a binary Lua chunk or start a program.
- With `--sandbox`, and in `weavon server`, each document gets a new Lua
  state. The output of `print`, `io.write` and `warn` goes through the host
  of the conversion, and `pandoc.cli.repl` gives a Lua error. `weavon server`
  drops the output and keeps each warning in the messages of the reply.
- Without `--sandbox`, and with `--compat=pandoc`, a Lua script has the same
  access as Weavon itself, as in Pandoc 3.14.
- Each long loop in a function of the Lua string, table, utf8, os and base
  libraries counts against the instruction limit of the script and stops
  at its deadline. Examples are `string.pack`, `table.unpack`,
  `utf8.codes` and `os.date`.
- The work inside one Lua instruction counts against the instruction limit
  of the script and stops at its deadline. Examples are a compare, a hash
  or a copy of a long string, the conversion of a string to a number, a
  call with many values and the parse of a chunk.
- With `--sandbox`, and in `weavon server`, the text that a Lua script
  reads or writes through the host counts against the instruction limit
  of the script. This includes `print`, `warn` and the finalizer of a file.
- With `--sandbox`, and in `weavon server`, the work of `os.date` counts
  against the instruction limit, and its text counts against the memory
  limit before the host makes it.
- With `--sandbox`, and in `weavon server`, each warning of a Lua script
  counts against the memory limit of the script, because the log of the
  conversion keeps the warning until the conversion ends.
- `weavon server` in native mode on a loopback address refuses a request
  whose `Host` header is not `localhost` or a loopback IP address with
  HTTP 403. A DNS rebinding page can no longer use the local server. The
  `--cors-allow-origin=*` option turns the check off.
- `weavon server` in native mode refuses a request from a browser origin
  that `--cors-allow-origin` does not allow with HTTP 403, before it reads
  the request body. Before, the server did the conversion and only omitted
  `Access-Control-Allow-Origin`.
- With an exact origin in `--cors-allow-origin`, each native response has
  `Vary: Origin`, also when the request origin is not allowed. A cache then
  keeps one response for each origin.
- A warning or an error on standard error shows each control character as
  one visible character, so that a file name or a text from a document or a
  `weavon.yaml` cannot control the terminal. A line break and a tab stay.
- In native mode with `--sandbox`, `io.stderr:write` of a Lua script also
  shows each control character as one visible character.
- The JSON and SARIF loss reports, the JSON output of `weavon lint`, the
  JSON Lines chunks and the citation lock file write DEL and each C1 control
  character as a `\u` escape, as they did for the other control characters.
- The text loss report and the text output of `weavon inspect`,
  `weavon doctor`, and `weavon trust` show each control character of a file
  name as one visible character.
- The progress line shows a line break and a tab in a file name as one
  visible character, so that the name stays on its line. A bidi embedding,
  override or isolate character in a file name shows as U+FFFD, so that the
  name keeps its order.
- `weavon trust` and each start of a trusted JSON filter or `pdf-engine`
  program check that only you and the administrators can change the program
  and each folder and link of its path. The message names the first entry
  that fails, the cause, and the fix.
- In a project with a trusted `weavon.yaml`, a program in the project folder
  starts only when `weavon trust` recorded it. This includes the interpreter
  of a filter, the PDF engine of the output format, and the LaTeX engines of
  `pdf-fallback: fragment`. `weavon trust` prints each such program.
- In a project with a trusted `weavon.yaml`, a folder of the `PATH` with a
  relative path never gives a program.
- A remote fetch starts `curl` only from a folder of the `PATH` with an
  absolute path.
- Before each start of a trusted program, Weavon checks who can change the
  program first, and then its hash.
- On Windows, the check of a trusted program reads the owner and the access
  control list of a symbolic link or a junction itself, follows each link of
  a chain, and fails for an entry with no access control list. No other
  account can add a file to the folder that holds the program.
- On Linux, the check of a trusted program reads the NFSv4 access control
  list, and fails for a program on an SMB or CIFS network share.
- On Linux, a line of `/etc/nsswitch.conf` that ends with a backslash makes
  the check of a trusted program treat the accounts as remote. The source
  `compat` and a source other than local files for `initgroups`,
  `passwd_compat`, or `group_compat` also count as remote.
- On macOS, the check of a trusted program fails for a program on a volume
  that is not local, for example an SMB, NFS, or WebDAV mount.
- In a project with a trusted `weavon.yaml`, `pandoc.pipe` and
  `pandoc.system.command` of a trusted Lua script follow the same rule for
  the programs that they start. `os.execute` and `io.popen` give a shell
  command to `/bin/sh -c`, or to `cmd.exe /c` on Windows, so Weavon cannot
  check the program that the shell starts.
- Weavon reads a WebAssembly filter one time, and checks the hash of those
  bytes before the interpreter runs them.

### DOCX writer

- In native mode, write no `w:tbl` element for a figure with no content or a
  table with no row or no column (issue 95). The caption stays. Compat mode
  writes the table with no row, as Pandoc does.
- Add an empty paragraph after a nested table at the end of a table cell, as
  Pandoc does. MS-OI29500 section 17.4.65 says that Word cannot open a file
  whose cell does not end with a paragraph.
- Write a table with no column, with its caption and its bookmark, as Pandoc
  does. Before, the writer dropped the full table.
- In compat mode, number a list item as Pandoc does. An item that starts with
  a table or a figure has no number and no empty numbered paragraph. A table
  in a list item is indented to the level of the item. A plain block at any
  depth of a list item takes the `Compact` style.
- In compat mode, give the paragraphs of a nested table cell the alignment of
  each outer cell and of a figure, as Pandoc does. Pandoc writes one `w:jc`
  element for each distinct alignment.
- Define the `Bibliography` style in the default `styles.xml` (issue 102).
  Before, `--citeproc` output used the style but did not define it.
- In compat mode without `--reference-doc`, give each style ID of the Pandoc
  default the values that the style hierarchy of Pandoc output defines (issue
  102). Body text is 12 point Aptos, with 10 points of space after each
  paragraph. The title
  is 28 point Aptos Display and centred. Headings have the colours, sizes and
  spacing of Pandoc output. The styles are hand-written.
- Apply the `lang` field to the default language of `styles.xml` as Pandoc
  does, also with `--reference-doc`. The tag keeps its subtags up to the first
  one that does not parse, so `en-x-a"b` gives `en-x`.
- In native mode without `--reference-doc`, write `w:docDefaults` with the
  native body text, 11 point Calibri, and base each paragraph style on
  `Normal`. Before, the file gave list items, table cells and the bibliography
  no font and no size, and it gave the headings no font. A reader then used
  its own defaults.
- In compat mode, give a block quote in a footnote the `FootnoteBlockText`
  style, as Pandoc does.

## [0.3.0] - 2026-12-07

This release moves compatibility mode to Pandoc 3.14, adds major embedded PDF,
PDF reading, document workflow, and legacy filter features, hardens
multilingual, CLI, and security behavior, lowers the minimum Rust version to
1.88, and finishes with faster conversions and a smaller single binary.
Measured results are in [the benchmark tables](https://github.com/weavon/weavon/blob/v0.3.0/docs/BENCHMARKS.md#weavon-v030).

### Pandoc 3.14 compatibility

- Target Pandoc 3.14 in compatibility mode. `pandoc --version` prints
  `pandoc 3.14`, and `PANDOC_VERSION` is 3.14. `--compat=pandoc-3.13` stays
  as an alias of `--compat=pandoc-3.14`, so v0.2.0 scripts keep working.
- Match 66,073 of 66,119 non-skipped baseline units of Pandoc 3.14
  (99.93%). Of these, 65,958 units are byte-identical. The other 46 units
  differ on purpose, and the conformance harness shows 0 regressions.
- Support the `PANDOC_DATA_DIRS` lookup order for templates, filters,
  defaults, metadata, reference documents, and CSL styles.
- Follow the Pandoc 3.14 changes in readers, writers, and highlighting. Some
  examples are deferred LaTeX footnotes in tables and captions, CommonMark
  math comments, XLSX number formats and rich text, PPTX groups and SmartArt,
  and CSV syntax highlighting.
- Support the TeX math commands `\less`, `\greater`, and `\tag*{...}` (matching
  Pandoc 3.14 in MathML, OMML, and HTML, and rendering unparenthesized equation
  numbers in `--docx-live-fields` labeled `#eq:` blocks). The embedded PDF engine
  draws `\cdot` with a fallback glyph when the font has none.
- Match Pandoc 3.14 across chained Markdown abbreviations (`vs. Mr. Jones`),
  smart quotes after abbreviations (`C.E.O.'s`), trailing two-space hard line
  breaks in tight list items, all 39 DocBook raw HTML block tags, pipe table
  math/HTML preservation, and nested strikeout/subscript runs.
- Match Pandoc 3.14 in RST nested emphasis (`*a **b** c*`), standalone LaTeX
  `babel` `provide=*` across all 41 Babel-provided languages (including `ja`,
  `zh`, `ko`, `ar`, `he`, `ru`, and `uk`), Haskell and JavaScript/TypeScript
  syntax highlighting classes, Japanese DOCX `<w:t>` run splitting, AsciiDoc
  table width rounding and example lists, Org headerless tables, and `man` /
  MediaWiki raw-inline spacing.
- Match Pandoc in the DOCX reader so that a heading and a leading metadata
  paragraph keep their edge spaces and line breaks, and an empty heading
  stays. An empty heading takes an identifier, so the identifiers of later
  headings and the links to them now match. Native mode still trims them.
- Keep DOCX code blocks and block quotes inside list items, and continue a
  list correctly after them.

### Embedded PDF

- Support CSS Paged Media with `@page`, `break-inside`, `target-counter`,
  and flexbox.
- Break lines with the Knuth-Plass algorithm, hyphenate words, and apply
  microtypography.
- Read TrueType and OpenType font collections (`.ttc`, `.otc`, `ttcf`
  versions 1.0 and 2.0) in `weavon-font`. `Collection` lists the faces and
  selects a face by weight, slope and width. `Face::parse_index` and
  `FaceData::new_index` read one face. `Face::standalone_sfnt` extracts one
  face as a standalone font, with valid table checksums and
  `head.checkSumAdjustment`. `Face::cid_system_info` reads the `ROS`
  (Registry, Ordering and Supplement) of a CID-keyed CFF font. A damaged
  `ttcf` 2.0 header or CFF charset range gives an error.
- Accept font collections for `mainfont`, `monofont`, `CJKmainfont` and
  `pdf-font`. Add `#N` to a path to select face N, for example
  `-V mainfont=/fonts/msyh.ttc#1`. Without an index, `mainfont` uses the
  regular face and the real bold face of the collection.
- Embed CID-keyed CFF fonts (for example Hiragino and Noto Sans CJK). The
  glyphs go into the PDF by CID, from the charset of the font. The
  `/CIDSystemInfo` of the PDF gives the `ROS` of the font. A bold face comes
  only from the file of the selected `mainfont`.
- Permit the font files that the command line names under `--sandbox`. This
  includes a `-V` or `-M` value (also from a defaults file) of `mainfont`,
  `monofont`, `CJKmainfont`, or `pdf-font`, and the font packs of the user
  data folder. A font path in the metadata of the document stays blocked.
  Only the font loader reads these files through `Host::read_font`, so an
  image or an include that names one stays blocked. A font pack reads only
  when it stays in the font pack folder after resolving links.
- Add PDF assembly with `--pdf-prepend` and `--pdf-append`, watermarks with
  `--pdf-watermark`, and Bates numbers with `--pdf-bates`.
- Add `weavon redact --verify`, which checks that the redacted text is gone.
- Run built-in structural compliance checks for PDF/A-2u and PDF/UA-1 with
  `--pdf-check` (does not replace external validators such as veraPDF).
- Accept `-V pdf-max-pages=N`, with a cap of 10,000 pages.
- Fix tables with code, lists, and row spans, the table of contents,
  numbering, abstracts, captions, landscape pages, paper sizes, SVG
  clipping, and Typst table cell placement.
- Render colored syntax highlighting inside embedded PDF code blocks using the
  active highlight style and custom `--syntax-definition` files (while
  respecting `--no-highlight` and `monochrome` styles, PDF/A-2u color spaces,
  and PDF/UA-1 tagging).
- Harden SVG `<text>` and `<tspan>` rendering in embedded PDF with multi-span
  horizontal positioning, `text-anchor` alignment, whitespace preservation, and
  selectable Unicode text extraction.
- Propagate PDF/UA `/O /Layout /WritingMode` (`/RlTb` and `/LrTb`) between the
  embedded PDF writer and PDF reader so mixed RTL and LTR paragraphs keep exact
  logical reading order regardless of CSS text alignment.
- Read untagged and academic PDF files by their layout, with headings,
  columns, lists, tables, and footnotes.

### Document workflows

- Write live Word citation and cross-reference fields with
  `--docx-live-fields`. Round trip CriticMarkup between Markdown and Word
  tracked changes and comments.
- Import pages exported from Notion and Confluence, and normalize Google Docs
  HTML. Optimize build assets with `--optimize-assets`.
- Draw native data charts with `x_charts`. Add Mermaid ER, class, state, and
  Gantt diagrams to `x_diagrams`.
- Add `weavon merge` for mail merge from a template and rows of data.
- Add structured loss reports with `--loss-report` and `weavon audit`.
- Keep a persistent `.weavon-cache` for incremental builds, and scroll the
  editor and `weavon preview` together in both directions.
- Record the source span of each block and of key inlines (links, images,
  code, math, emphasis) in the Markdown, CommonMark, LaTeX, HTML and Typst
  readers. The spans are in a side table, so the AST, its JSON form and
  conversions without spans do not change. `weavon lint` and `weavon lsp`
  use the spans for exact ranges of findings, the outline, definitions and
  hover, in each of these formats.
- A `W005` or `W009` finding has the range of the link destination or the
  citation key, so the LSP quick fix replaces only that text.
- Support `syntax-definitions` in `weavon.yaml` book configs, include syntax
  highlighting CSS and responsive `.columns` / `.column` flexbox CSS in HTML
  books, resolve cross-chapter `@sec:` and `#id` targets in multi-file and
  book-project `weavon lint` runs, and format Markdown grid tables containing
  code blocks cleanly in `weavon fmt` and `weavon fmt --check`.
- In native mode, read the output of a JSON filter that uses
  `pandoc-api-version` 1.22 by removing `Null` blocks and converting
  implicit figures into `Figure` blocks. Pass `--filter-api=1.22` (or set
  `filter-api` in `weavon.yaml`) to also write `pandoc-api-version` 1.22.2.1
  JSON to external, WebAssembly, and Lua `run_json_filter` filters,
  downgrading every `Figure` block across the document and exposing
  `PANDOC_API_VERSION=1.22.2.1` and `PANDOC_VERSION=2.19.2`. Give a clear
  error for another unsupported version, hint `--filter-api=1.22` when a
  filter fails with a version mismatch, and give a filter the
  `PANDOC_API_VERSION` variable. Explain a failed `must_be_at_least` check
  of a Lua filter. Compatibility mode keeps the messages and options of
  Pandoc.

### C ABI, bindings, and distribution

- Add `weavon_convert_ex` with the `WeavonConvertOptions` struct. Initialize
  the struct with `weavon_convert_options_default`.
- Add cancel tokens (`weavon_cancel_token_new`, `weavon_cancel_token_cancel`,
  `weavon_cancel_token_is_cancelled`, `weavon_cancel_token_free`), timeouts
  with `timeout_ms`, and the status codes 5 (`WEAVON_ERR_CANCELLED`) and 6
  (`WEAVON_ERR_TIMEOUT`). Add `weavon_list_input_formats` and
  `weavon_list_output_formats`.
- End a text fragment with one trailing newline in each interface, as the
  command line does.
- Add `timeout_ms` to the Python package, with `WeavonCancelledError` and
  `WeavonTimeoutError` in both the `ctypes` and the PyO3 backends.
- Add `ResultCode.CANCELLED` (5) and `ResultCode.TIMEOUT` (6) to the Node.js
  package, and export the AST types and builders as `weavon/ast`.
- Expose the structured Pandoc warning log in WebAssembly and Node.js through
  the additive `weavon_wasm_convert_with_log` / `convertWithLog` API (leaving
  existing `convert()` output unchanged), and wire common Pandoc options
  (`html_math_method`, `toc`, `number_sections`, `shift_heading_level_by`,
  `wrap`, `metadata`, `variables`, `highlight_style`, and related writer flags)
  into `weavon-wasm` and `bindings/node`.
- Build Linux PyPI wheels against `manylinux_2_28` (for RHEL/Rocky/Alma 9 and
  Amazon Linux 2023 compatibility) alongside a source distribution (`sdist`).
- Publish prebuilt static Linux musl binaries (`x86_64-unknown-linux-musl`
  and `aarch64-unknown-linux-musl`) and prebuilt C ABI library archives.
- Publish the workspace crates on crates.io, so `cargo install weavon-cli`
  works. Source installs skip Zopfli compression unless `WEAVON_ZOPFLI=1` is
  set, so they build fast.
- Lower the minimum supported Rust version (MSRV) from 1.99 to 1.88 across
  all 61 workspace crates, WebAssembly, and Python and Node.js native
  bindings.

### Command line

- Group the commands in `weavon --help`. `weavon help convert` and
  `weavon convert --help` explain the conversion options, and
  `weavon --help-all` prints every native and Pandoc option.
- Suggest the nearest command, option, format, or extension after a typing
  error.
- Write `weavon build` output into `dist/` when no `--output-dir` is given.
  The input walk skips the output folder, earlier Weavon output folders, and
  the `dist`, `target`, and `node_modules` folders, so `weavon build .` never
  reads its own output.
- Read `pdf-css` from the book subfolder and accept `--toc=false` in book
  builds.
- Add proxy support and `--from DIR` offline installation for
  `weavon setup --fonts`.
- Pandoc compatibility mode stays unchanged by these changes.

### Security, multilingual support, and bug fixes

- Harden multilingual and complex-script handling across CJK, Korean NFC and
  NFD, Arabic, Persian, Urdu, and Hebrew RTL, Thai, Devanagari, Vietnamese,
  Romanian, Cyrillic, Greek, and emoji ZWJ sequences across readers, writers,
  font shaping, and embedded PDF layout.
- Enforce `--sandbox` for Typst `#include`, `#import`, and `#read`, and for
  Org `#+INCLUDE:`.
- Fix a crash in `weavon lsp` and `weavon mcp` on an unfinished `.bib`
  entry.
- Fix a panic in the RST reader on a trailing backslash.
- Reject deeply nested Org and RST lists quickly, instead of a scan that
  takes quadratic time.
- Handle macOS APFS `ENOATTR` errors cleanly when reading compressed system
  files.
- Validate the arguments of `weavon mcp` tools strictly, and log the root
  folder and the authentication state of `weavon mcp --http`.
- Detect short lossless `VP8L` WebP images under 30 bytes in `weavon-archive`
  (#23), update cached PPTX media entries when native mode rasterizes reused
  SVG slides to PNG (#24), and project PDF linear gradient bands in gradient
  space under non-conformal transforms (#25).
- Close gaps in `weavon redact`, configuration trust, server binding,
  diagnostics, and `weavon merge` that a security review found.

### Speed and binary size

- Make the hot paths faster in the Markdown, CommonMark, HTML, and LaTeX
  readers and writers, the Pandoc JSON codec, the syntax highlighter, and
  the DOCX reader. JSON input that is already canonical passes through with
  one validation pass.
- Reduce the stripped macOS ARM64 `dist` binary from 9,256,784 bytes
  (9.26 MB) in v0.2.0 to 8,995,752 bytes (9.00 MB), a 2.8% drop even after
  adding embedded PDF syntax highlighting, SVG text hardening, and WebAssembly
  log support.
- Split hot code and cold code into 10 internal crates, so that the hot code
  compiles for speed and the cold code compiles for size. The
  [architecture decision record](docs/ARCHITECTURE.md#adr-hot-and-cold-split-crates)
  explains the split and the plan to remove it.
- Compact cold tables, share one sort routine for cold call sites, discard
  unused unwind data on Linux, and use smaller linker settings on Windows.

### Contributors

Thanks to @MedicV2 (PRs #9 to #19), @Felix2180 (PR #20), @OnurrUgur
(PRs #23 to #25), and @tomscytale (PR #1) for their pull requests in this
release, and thanks to everyone who reported issues.

## [0.2.0] - 2026-12-04

### Wave 2. Compatibility and shared code

- Reuse Unicode general category tables across the workspace. Use Weavon's
  own XML and ZIP parsers in document conversion and its JSON codec in the
  CLI paths that used `serde_json`.
- Match more Pandoc 3.13 cases for defaults files, structured logs, metadata,
  Markdown tables, and EPUB chapter templates. See the
  [closed cases](docs/ISSUES.md).
- Route sandboxed Lua file access through the host and bound Lua
  execution. Add `Host::fetch` for bounded HTTP requests and support
  extraction of the main article from a web page.

### Wave 3. Embedded PDF and Office files

- Extend `--pdf-engine=embedded` with subset Unicode fonts, line breaking,
  bidirectional text, math, and vector images. The engine writes tagged PDF
  and can declare PDF/A-2u and PDF/UA-1 in its metadata.
- Add the `weavon-font` and `weavon-vector` crates. Render supported SVG
  artwork in PDF and rasterize SVG where the output format requires pixels.
- Warn when the embedded engine cannot render a raw LaTeX construct. Use
  `--pdf-fallback=document` to report that the document needs an external
  engine. Convert with an external engine for content such as TikZ.
- Preserve source package parts during native DOCX-to-DOCX and
  PPTX-to-PPTX conversions. Unchanged packages can make a lossless round
  trip. Edited parts can require regeneration.
- Improve reading order and table recovery in born-digital PDFs.

### Wave 4. Filters and native bindings

- Accept `--filter FILE.wasm` in native mode. `weavon-wasm-filter` runs
  reactor modules and WASI Preview 1 command modules with limits on memory,
  instructions, and output. The interpreter blocks access to host files
  and sockets.
- Add PyO3 and Node-API modules for in-process conversion and document tree
  filters. The native modules have their own Cargo manifests. The registry
  workflows build Python wheels with the C library and bundle WebAssembly
  for npm.
- Allow explicitly configured native HTTP services to run sandboxed Lua
  filters. Keep filter limits in the conversion context.

### Wave 5. Editor and publishing tools

- Add `weavon mcp` for the Model Context Protocol, `weavon lsp` for the
  Language Server Protocol, and `weavon preview` for a local server that
  reloads the document when it changes.
- Add `weavon extract` for Markdown, JSON, or chunks. Connect an external
  optical character recognition tool to extract text from scanned PDF pages.
- Add `weavon redact` for selected sensitive data and metadata.
  Add `weavon git-setup` to configure text diffs for Office and PDF files.
- Include tables from CSV, TSV, XLSX, and JSON through `x_include`.
  Select columns, ranges, or JSON values at build time.
- Build PDF, EPUB, DOCX, and HTML books from one project file. Optionally
  write an HTML search index. Reuse compiled templates across book builds.
- Add starter templates for papers, résumés, books, slides, invoices,
  and reports.

### Wave 6. Conversion performance and release

- Load abbreviations and translations only when the conversion needs them.
  Reduce work in the DOCX reader and the syntax highlighter.
- On Apple Silicon ARM64 with macOS, the stripped `dist` binary is
  9,256,784 bytes (9.26 MB, 8.83 MiB). It is 120,736 bytes smaller than
  the v0.1.0 binary in this comparison. It links only to
  `/usr/lib/libSystem.B.dylib` on macOS.
- On the quiet 1 MB workloads, median conversion times are 15.3x to 49.7x
  as fast as Pandoc 3.13. See [the benchmark tables](https://github.com/weavon/weavon/blob/v0.2.0/docs/BENCHMARKS.md#weavon-v020)
  for times, memory use, and the v0.1.0 comparison.
- Match 65,891 of 65,937 Pandoc 3.13 baseline units (99.93%). The other
  46 units differ on purpose.
- Set the project site to [weavon.org](https://weavon.org/). Install with
  `curl -fsSL https://weavon.org/install.sh | sh`. The workspace, bindings,
  package manifests, and VS Code extension use version `0.2.0`.

## [0.1.0] - 2026-12-02

This is the first release of Weavon, a Rust document converter that is
compatible with Pandoc 3.13. Every result in this section is a measured
result of `v0.1.0`.

### Project name

The project changed its name from Randoc to Weavon before the first release.
The crates, the program, the C, WebAssembly, Python, and Node interfaces, the
configuration files, and the environment variables now use the names
`weavon`, `Weavon`, and `WEAVON_*`. The repository is
<https://github.com/weavon/weavon>.

### Installation and distribution

- On macOS and Linux, one command installs Weavon.
  `curl -fsSL https://weavon.org/install.sh | sh` detects the
  operating system and the processor, downloads the matching archive from
  the GitHub Release, checks its SHA-256 checksum, and installs `weavon`
  into `~/.local/bin`. With `--as-pandoc` the script also makes a `pandoc`
  link to `weavon`, and `--uninstall` removes both.
- On Windows, `irm https://weavon.org/install.ps1 | iex` does
  the same job. The script works in Windows PowerShell 5.1 and in
  PowerShell 7, checks the SHA-256 checksum, installs `weavon.exe`, and
  adds its folder to the user `PATH` one time.
- Rust users can install with
  `cargo binstall --git https://github.com/weavon/weavon weavon-cli`,
  because the crate metadata points to the release archives.
- GitHub Actions users can install Weavon on Linux, macOS, and Windows
  runners with `weavon/weavon@v0.1.0` and optional `as-pandoc: true`.
- Each GitHub Release has archives for 5 targets, a `.sha256` file for each
  archive, and a `SHA256SUMS.txt` file that holds all the checksums. The
  `publish.yml` workflow publishes the Python package, the npm package, the
  crates, and the VS Code extension as separate opt-in jobs using Trusted
  Publishing where supported.
- The published container image (`ghcr.io/weavon/weavon`) copies the `dist`
  release binary (`panic = "abort"`, exit code 62 on an internal error, so
  run long-lived servers with `--restart` or behind a supervisor). Building
  from source with `docker build --build-arg WEAVON_SOURCE=source .` uses
  `--profile dist-lib` (`panic = "unwind"`) so `weavon server` catches
  unexpected panics in process and returns HTTP 500 without restarting.

### Command-line tools

- `weavon init` writes a starter `weavon.yaml` with three profiles named
  `web`, `pdf`, and `llm`. If a `weavon.yaml` is already present, the
  command leaves it alone unless you add `--force`.
- `weavon setup` turns on drop-in mode. With `--as-pandoc` it makes a
  `pandoc` link to `weavon`, and on Windows that link is a hard link or a
  copy. With `--unlink` it removes the `pandoc` link, but only when the
  link points to `weavon`. With no flag it prints the drop-in status and
  the commands for drop-in mode and shell completions.
- Compat mode reads `init` and `setup` as input file names, as Pandoc does,
  so `pandoc init` still converts a file called `init`.
- `weavon completions bash|zsh|fish|powershell` prints a completion script
  for the subcommands, the options, the input and output formats, and the
  PDF engines. Weavon builds these scripts from its own option tables, and
  `weavon completions --help` shows the install command for each shell.
- `weavon doctor` reports on the `pandoc` program on the `PATH`. It tells
  you whether `pandoc` is Weavon in drop-in mode, another program, or
  missing, and it gives a hint for each case. `weavon doctor --json` adds
  the fields `pandoc_on_path` and `pandoc_is_weavon`.
- `weavon --help` starts with quick start examples and a list of the
  commands. `weavon --compat=pandoc-3.13 --help` and `pandoc --help` keep
  the help text of Pandoc 3.13.

### Formats and features

- Weavon reads all 52 input formats and writes all 77 output formats of
  Pandoc 3.13, with all 90 extensions.
- Lua 5.4.8 filters, custom readers, and custom writers run with LPeg 1.1.0,
  and all 468 names of the Pandoc 3.13 Lua interface are available.
- JSON filters work.
- Citations follow CSL 1.0.2. Weavon includes its own default style and
  locales, so `--citeproc` works without `--csl`.
- PDF output goes through the 15 external engines of `--pdf-engine`.
- `--embed-resources` and `--self-contained` embed resources in HTML output.
- Code highlighting covers all 194 of 194 Pandoc 3.13 built-in languages,
  combining 62 KDE language definitions (plus the shared Alerts helper) and
  132 original Rust definitions embedded in `clean-syntaxes.zlib`, with 0
  differences across 13,986 replay cases.
- The conversion server runs as `weavon server`, `weavon-server`, or
  `pandoc-server`, over HTTP or as a CGI program (`pandoc-server.cgi`).
- Weavon runs as `pandoc` through a link, and the first line of `--version`
  is then `pandoc 3.13`.

### Native mode and developer workflows

These features follow [ADR 34](docs/ADR.md#adr-34-developer-wishlist-native-extensions-spanned-diagnostics-llmrag-ingestion-and-semantic-diff).
Each feature that a user can see is active only in native mode. Compat mode,
which `--compat=pandoc-3.13` or the program name `pandoc` selects, keeps the
behavior of Pandoc 3.13.

- Weavon has two modes. `CompatMode` selects compat mode or native mode
  before Weavon reads a defaults file, and each extension that exists only
  in native mode has the prefix `x_`.
- The AST and core crates hold the foundations, which are the Myers
  semantic diff, `SourceMap` and `SpanTable` source spans, SARIF 2.1.0
  diagnostics, `CancelToken`, the input format sniffer, and
  `weavon::Pipeline`.
- Native subcommands cover `weavon init`, `weavon setup`, `weavon build`,
  `weavon watch`, `weavon chunk`, `weavon diff`, `weavon lint`,
  `weavon fmt`, `weavon inspect`, `weavon doctor`, `weavon completions`,
  and `weavon server`.
- Weavon finds the project configuration in `weavon.yaml` and applies named
  profiles with `--profile`. `--print-config` prints each value and where it
  came from. Keys that run programs or write files need `--trust-config`.
- Batch conversion runs in parallel (`weavon build`, `--output-dir`, `-j`).
  Weavon also sniffs the format of standard input, gives "did you mean?"
  hints, and supports `--diagnostics=human|json|sarif`.
- LLM and RAG ingestion uses `--main-content`, `--clean`, `--base-url`,
  `-t llm-markdown`, `weavon chunk`, and `--emit-llms-txt`.
- `weavon diff` writes DOCX redlines as native `<w:ins>` and `<w:del>`
  tracked changes, and it also writes CriticMarkup, HTML, Markdown, JSON, or
  PDF redlines.
- The `-f obsidian` preset turns on `x_callouts`, `x_alerts`, `x_embeds`,
  `x_block_refs`, and `x_tags`. Callouts become canonical HTML5 and DOCX
  callouts, and 5 static site writers are new (`docusaurus-mdx` with
  `x_mdx_safe`, `mkdocs-md`, `hugo-md`, `starlight-md`, and `myst-md`).
- `x_include` transcludes files. It stays inside the project root and stops
  at cycles and at a size budget.
- `x_crossref` numbers figures, tables, equations, listings, and sections
  before `--citeproc` runs.
- `x_diagrams` draws Mermaid flowcharts and sequence diagrams, Graphviz DOT,
  and D2 as SVG with pure-Rust renderers and a content-hash cache.
- Citation lockfiles are new.
  `--resolve-citations=off|lockfile|update` resolves `doi:`, `arxiv:`,
  `pmid:`, and `isbn:` keys through `weavon-citations.lock.json`, and the
  `lockfile` mode makes no network request.
- DOCX, EPUB, ODT, and PPTX output is byte-identical on each run when
  `SOURCE_DATE_EPOCH` is set.
- `--preserve-yaml-types` keeps the source text of a YAML scalar, so `3.10`
  stays `3.10`.
- Native mode handles more XLSX and PPTX input. The XLSX reader
  resolves absolute part paths (from `openpyxl` and `pandas`) and joins
  rich-text runs, and the PPTX reader reads the shapes inside group shapes.
- `weavon watch` converts again when a file that the conversion reads
  changes. With `--sandbox` it watches only the input files and
  `weavon.yaml`. It writes the output to a new temporary file and then
  renames that file.

### Embedding, sandbox, and limits

These features start Phase 3 of docs/VISION.md.

- The `weavon-c` crate provides a C ABI (`cdylib` and `staticlib`) with the
  header `include/weavon.h`. Its functions are `weavon_convert`,
  `weavon_diff`, `weavon_chunk`, `weavon_lint`, `weavon_result_free`, and a
  version function. Each call runs with `PureHost::sandboxed()` (no files, no
  network, and no processes), with 64 MiB input and output limits, on its own
  thread with an 8 MiB stack. A panic gives `WEAVON_ERR_PANIC`.
  `weavon_result_free` takes a pointer to the result and clears it, so a
  second call does nothing.
- The `weavon` crate has Cargo features. The default feature `all-formats`
  turns on `format-markdown`, `format-html`, `format-latex`,
  `format-office`, `format-epub`, `format-xml`, `format-academic`,
  `format-wiki`, `format-markup`, and `citeproc`.
- The workers of `weavon build` share file bytes and parsed bibliographies
  through `weavon::cache::BatchCache`. The cache keeps only regular files, at
  most 16 MiB for each file and 512 MiB in total. Each worker has its own
  working directory and environment (`ScopedNativeHost`).
- `PolicyHost` in `weavon-core` lets an embedder limit a host to read roots,
  write roots, a URL host allow list, and a process allow list.
- Lua filters have a deadline and a cancel hook.
- `Limits::max_macro_expansions` limits LaTeX macro expansion. The default
  stays 1,000,000, and the error code is `E_LATEX_MACRO_LIMIT`.
- `x_diagrams` SVGs go into the media bag for DOCX, ODT, PPTX, and EPUB
  output, and text writers keep `data:` URI images.

### Embedded PDF engine and native server

These features start Phase 4 of docs/VISION.md.

- An embedded PDF 1.7 engine in pure Rust is available as
  `--pdf-engine=embedded` in native mode. It writes the PDF directly from
  the document tree. Because it needs no TeX Live and runs no external
  program, it works with `--sandbox` and with an empty `PATH`. The crate has
  `#![forbid(unsafe_code)]`. The engine writes `/Outlines` bookmarks,
  internal and external links, tables with repeated header rows, code
  blocks, callouts, footnotes, and page numbers. It uses the standard PDF
  fonts Helvetica and Courier with the WinAnsi encoding, so it embeds no
  font data. With `SOURCE_DATE_EPOCH` set, the PDF bytes are the same on
  each run. Raw LaTeX gives the warning `W_PDF_UNSUPPORTED_RAW_LATEX`.
- `weavon diff old.md new.md -o redline.pdf` writes a PDF redline that draws
  insertions and deletions as colored, underlined, and struck-through text.
- `weavon-server` and `weavon-c` write PDF inside the process. In native
  mode, `weavon_convert` with the output format `pdf` uses the embedded
  engine.
- `weavon server` and `weavon-server` have native routes. `GET /healthz`
  gives the health state, and `GET /metrics` gives Prometheus counters
  (`weavon_requests_total`, `weavon_conversions_total`,
  `weavon_errors_total`, `weavon_timeouts_total`, and `weavon_in_flight`).
  `POST /v1/convert`, `/v1/diff`, `/v1/chunk`, and `/v1/lint` take the raw
  request body, with no JSON wrapper and no Base64, and give the raw output
  bytes. `/v1/convert?to=pdf` and `/v1/diff` with `"to": "pdf"` write PDF.
  Each error has a JSON body, and `weavon server --help` lists these routes.
  `--compat=pandoc-3.13` turns them off.
- Server conversions stop cooperatively. Each conversion job has a
  `CancelToken`, which the server cancels when the request deadline passes
  or when the server stops. The long loops in the PDF layout, the semantic
  diff, and the chunker check the token.
- `pandoc-server`, `pandoc-server.cgi`, and `--compat=pandoc-3.13` keep the
  routes, the bytes, and the help text of Pandoc 3.13.

### Images, accessible PDF, SVG math, and WebAssembly

These features continue Phase 4 of docs/VISION.md.

- The embedded PDF engine compresses its content streams with Flate. The
  compressed bytes depend only on the input, so `SOURCE_DATE_EPOCH` output
  stays the same on each run.
- The embedded PDF engine embeds images. A JPEG file goes into the PDF
  without change. A PNG file is decoded, and its transparent pixels go into
  a `/SMask` soft mask. The `width` and `height` attributes set the size. An
  image that the engine cannot read gives the warning
  `W_PDF_IMAGE_FALLBACK`, and the PDF shows the alt text instead. Limits on
  pixels, decoded bytes, image count, and decode attempts keep broken or
  very large images from using too much memory.
- Each embedded PDF carries `PDF/UA` tags for accessibility. The file has a
  structure tree with headings, paragraphs, lists, tables, links, notes, and
  figures with alt text, an XMP metadata stream, and the document language.
  Page numbers, rules, and repeated table headers are artifacts.
- In native mode, HTML conversion can turn TeX math into SVG, so the HTML
  needs no MathJax. You can ask for it with `--math-svg`,
  `--math-method=svg` (with `mathsvg` as an alias), `html-math-method: svg`
  (or `mathsvg`) in a defaults file, `math=svg` on the server, or
  `"math": "svg"` in WASM. `--compat=pandoc-3.13` refuses these options.
- The WebAssembly crate `weavon-wasm` comes with an ESM wrapper
  (`crates/weavon-wasm/js/weavon.mjs`, with TypeScript types) that gives
  `convert`, `convertBytes`, `diff`, `chunk`, `lint`, and `sniffFormat`.
  Each call runs in a sandbox with no files, no network, and no processes.
  With the tuned `dist` profile, the core bundle for Markdown and HTML is
  4,415,781 bytes raw (4.21 MiB) and 1,952,445 bytes (1.86 MiB) gzipped,
  converting 100 KB Markdown to HTML in 9.62 ms and 100 KB CommonMark to
  HTML in 6.48 ms in Node.js v22.23.2. Adding `--features pdf` (PDF writer
  and PDF reader) gives 4,899,614 bytes raw (4.67 MiB) and 2,133,909 bytes
  (2.04 MiB) gzipped. The `dist-wasm` profile shrinks the core bundle to
  1,798,658 bytes (1.72 MiB) gzipped at 1.42x slower speed, so the website
  playground and Node bindings keep `dist`.

### PDF input, bindings, and editor plugins

- The opt-in Cargo feature `reader-pdf` reads born-digital PDF files
  (`weavon_pdf::read_pdf`). The reader parses PDF 1.0 to 1.7, with classic
  cross-reference tables, cross-reference streams, and object streams. A
  tagged PDF gives its blocks from the structure tree, and an untagged page
  gives headings, paragraphs, lists, tables, and code blocks from the
  layout.
- A page with images and no text can go to an OCR engine through the
  `PdfPageFallback` hook (`read_pdf_with_fallback`). With no hook, the page
  gives the warning `W_PDF_SCANNED_PAGE_NEEDS_OCR`.
- The PDF reader limits its work on hostile input on each surface, even when
  the caller sets no deadline. Budgets for each document limit the content
  tokens, the lexed content bytes, the form XObject runs, the kept text, the
  text runs, the decoded stream bytes, the parse work, the font work, and
  the text of the `/ToUnicode` CMaps. A page or a document above a budget
  gives the warning `W_PDF_PAGE_TRUNCATED`, and the reader keeps the text
  before the limit.
- PDF input is a native feature. `--compat=pandoc-3.13` gives the error of
  Pandoc 3.13 for `-f pdf`, `-f PDF`, and `-f pdf+smart` on the command
  line, the server, the C ABI, WASM, Python, and Node.
- The Python package in `bindings/python` calls the C ABI through `ctypes`,
  with no subprocess and no dependency. It gives `convert`, `diff`, `chunk`,
  `lint`, a typed Pandoc AST, `walk` for filters written in Python, and a
  drop-in `pypandoc` module, and each error that it raises is a
  `WeavonError`.
- The Node package in `bindings/node` runs the `dist` WebAssembly module
  inside the process, with no subprocess and no npm dependency. It gives the
  same operations, a typed AST with builders, `walk`, `transform`,
  TypeScript types, and the `weavon/vite` plugin for Vite and Rollup. A
  panic traps inside the WebAssembly instance while the Node process
  continues, and the Vite plugin resets automatically.
- Editor and repository integrations ship in `plugins/vscode` (VS Code
  extension), `plugins/weavon.nvim` (Neovim plugin), and `.pre-commit-hooks.yaml`
  (`weavon-lint`, `weavon-fmt`, and `weavon-fmt-write`).
- CI tests the installers, the ecosystem suites, the Python package with
  `weavon-c`, both WASM bundles, the Node package and Vite plugin, and the
  VS Code extension.

### Panics, binary size, and performance

All size and speed optimizations keep `--compat=pandoc-3.13` output
byte-equal to Pandoc 3.13.

- The `dist` CLI profile sets `panic = "abort"`, removes unwind tables and
  landing pads (saving about 2.2 MB), tunes `opt-level = "s"` on the 11 hot
  crates with `opt-level = 3` on `zlib-rs`, and targets
  `MACOSX_DEPLOYMENT_TARGET=12.0` on macOS. The panic hook prints a
  diagnostic and exits with code 62 on an internal error, while Lua errors
  never unwind Rust frames.
- The `dist-lib` profile inherits `dist` and keeps `panic = "unwind"` for
  the C ABI (`weavon-c`), Python bindings (`bindings/python`), and
  source-built Docker images (`docker build --build-arg WEAVON_SOURCE=source .`),
  and can also be used for `weavon server` builds that prefer in-process
  `catch_unwind` HTTP 500 recovery over supervisor restarts (see
  [`docs/SERVER.md`](docs/SERVER.md)).
- The stripped ARM64 `dist` binary is 9,377,504 bytes (8.94 MiB, 9.38 MB),
  and the shipped ARM64 binary before `strip` is 9,432,128 bytes (9.43 MB).
  The stripped binary is 20.8 times smaller than Pandoc 3.13 (195.35 MB),
  18.6% smaller than Carta 0.0.16 binary alone (11.52 MB), and 42.7% smaller
  than Carta plus its required `syntax/` directory (16.37 MB).
- Compact 32-byte AST nodes using `CompactString` cut allocation overhead
  and peak memory across readers and writers. Embedded syntax definitions,
  CSL styles, CSL locales, and templates stay compressed in the binary and
  decompress on first use.
- On a quiet Apple M1 (21 interleaved `posix_spawn` runs, all 11 outputs
  byte-equal to Pandoc 3.13), Weavon beats Pandoc 3.13 by 16.8x to 46.1x in
  wall time and 4.2x to 17.5x in peak RSS, beats Carta 0.0.16 on all 11
  cases in speed (1.13x to 1.77x faster default, 1.22x to 1.67x with
  `--mathml`) and peak RSS (1.04x to 3.66x lower), and beats ferrodoc 1.0.1
  on all 10 supported cases in speed (1.20x to 3.82x faster) and peak RSS
  (1.04x to 3.00x lower). Cold start (`--version`) takes 2.65 ms and
  2.5 MiB RSS. Five-run interleaved peak RSS medians confirm Weavon uses the
  least memory on the three tightest cases as well.
- [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md) gives the method, medians,
  instruction counts, commands, and raw data.

### Compatibility results

- In the conformance harness, 65,891 of 65,937 units are equal (99.93%), with
  0 regressions.
- In the Pandoc 3.13 test suite, 2,228 of 2,231 tests pass. The 3 failures are
  the GPL shell completion scripts.
- In the real-document corpus, 690 of 690 units are equal.
- In the server parity suite, 25 of 25 groups are equal over HTTP and CGI
  (50 of 50 checks).
- In the full server matrix, 67,813 of 67,828 units are equal over HTTP and
  CGI (99.98%). The 15 other units differ on purpose, as rows I-JSON-01,
  I-SERVER-04, and I-CLI-09 of `docs/ISSUES.md` explain.

### Known differences

Some formats, options, and default data give different results from Pandoc
3.13. The [README](README.md) lists the differences that users can see, and
[`docs/ISSUES.md`](docs/ISSUES.md) lists all known differences.

[Unreleased]: https://github.com/weavon/weavon/compare/v0.3.3...HEAD
[0.3.3]: https://github.com/weavon/weavon/releases/tag/v0.3.3
[0.3.2]: https://github.com/weavon/weavon/releases/tag/v0.3.2
[0.3.1]: https://github.com/weavon/weavon/releases/tag/v0.3.1
[0.3.0]: https://github.com/weavon/weavon/releases/tag/v0.3.0
[0.2.0]: https://github.com/weavon/weavon/releases/tag/v0.2.0
[0.1.0]: https://github.com/weavon/weavon/releases/tag/v0.1.0
