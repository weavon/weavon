### Fixed

- The Markdown reader keeps the folders of `\graphicspath` in a title, an author, a date, a table cell, a line block, and a definition term, also after a raw TeX block, as Pandoc does.
- The Markdown reader ends a one-line text at a raw TeX block, such as `\section{x}` of any length, as Pandoc does.
- The Markdown reader reads `\par` as a raw block that ends the text before it, as Pandoc does.
- The Markdown reader ends a raw TeX block before an unknown command that has text after it on its line, as Pandoc does.
- The Markdown reader reads `\hl{x}` as inline text at the start of a paragraph, as Pandoc does.
- The Markdown reader no longer reads a bracket in a code span as the end of a link in a one-line text.
- The Markdown reader stops at the deadline while it searches for block tags and reads raw TeX or long paragraphs.
- The LaTeX reader stops at the deadline and at a cancellation while it reads. The raw TeX of a Markdown document has the deadline, the cancellation, and the limits of its conversion.
