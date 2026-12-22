### Fixed

- The HTML reader writes MathML that Pandoc does not read as the text of its elements, as Pandoc does.
- The HTML reader uses the `name` attribute as the identifier of each element that has no `id` attribute, as Pandoc does.
- The HTML reader reads the notes, lists, tables, headings, and code blocks of malformed pages as Pandoc does.
