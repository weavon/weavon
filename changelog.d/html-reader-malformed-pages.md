### Fixed

- The HTML reader writes MathML that Pandoc does not read as the text of its elements, as Pandoc does.
- The HTML reader uses the `name` attribute as the identifier of each element that has no `id` attribute, as Pandoc does.
- The HTML reader reads the notes, lists, tables, headings, and code blocks of malformed pages as Pandoc does.
- The HTML reader keeps the alternative text of an image in a `code` element as code, and it reads a `style` element after white space as inline content with `raw_html`, as Pandoc does.
- The HTML reader reads the metadata of a page with an unfinished list one time.
