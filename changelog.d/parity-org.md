### Fixed

- Write the text of an Org link with all its spaces, also at its ends.
- Write each block of a caption in Org output, not only its first block.
- Give an Org code block with the class `numberLines` the same language as Pandoc gives it.
- Write the name, the attributes and the other classes of an Org drawer or admonition block when its Div has more than one class.
- Keep Org list items together or apart as Pandoc does when an item is empty or starts with a list.
- Number the notes inside Org notes in the same order as Pandoc.
- Write empty Org table rows, and the caption of a table without columns.
- End the result of `pandoc.write` for Org without a line break when the text ends with plain text, a raw block or a notebook result, as Pandoc does.
