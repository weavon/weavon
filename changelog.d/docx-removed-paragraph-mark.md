### Fixed

- In compat mode, the DOCX reader moves the text of a paragraph whose mark `--track-changes` removes to the next paragraph that is not a heading, as Pandoc does. A heading keeps its own text, and text with no next paragraph is dropped.
- The DOCX reader gives an empty list item for an empty list paragraph, as Pandoc does. Before, it gave an item with an empty paragraph, or dropped the item when it was the first one.
- In compat mode with `--track-changes=all`, a heading gets no `paragraph-insertion` or `paragraph-deletion` span, as Pandoc does.
