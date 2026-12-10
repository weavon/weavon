### Fixed

- The Muse reader reads directives as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. A value continues on the next lines up to a blank line or the next `#` line, a name can be empty or hold `-`, and directives must start on the first line.
- A bad Muse directive, such as `#` alone or `#title` with no value, stops with the parse error of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->, with the file name and the line in that file.
- A Muse table cell ends at one to three bars with white space before them and white space or the line end after them, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->. A row with leading spaces now starts with an empty cell, and each header row goes to the table head.
- A Muse anchor such as `#top` starts only in the first column of a source line. Anchors now work in `<quote>`, `<verse>` and `<right>` blocks and on the later lines of a footnote or a heading, and an indented `#name` stays text.
- Muse white space is a space or a tab, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->. A wide space such as U+3000 stays in the text, and a note definition needs a space or a tab after its number.
