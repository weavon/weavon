### Fixed

- The Markdown reader keeps the folders of `\graphicspath` in a title, an author, a date, a table cell, a line block, and a definition term.
- The Markdown reader ends a one-line text at a raw TeX block, such as `\section{x}` of any length or `\par`, as Pandoc does.
- The Markdown reader no longer reads a bracket in a code span as the end of a link in a one-line text.
- The Markdown reader stops at the deadline in the search for block tags and raw TeX blocks of a one-line text.
