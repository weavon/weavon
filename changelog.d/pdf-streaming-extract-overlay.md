### Added

- With the `pdf-edit` feature, `weavon extract FILE.pdf --stream` writes each heading, paragraph, equation, list, table, code block, figure, running header, and running footer of a PDF as a JSON line. Each line has the page, the box, and the locator of the block, such as `book.pdf#p12/b3`. Weavon reads one page at a time and does not keep the pages that it wrote. `--pages 2,5-7` selects pages, which keep their numbers. An error on a page leaves no partial `-o` file and no SVG file.
- `weavon extract FILE.pdf --overlay PATH` draws the same blocks as numbered boxes on one SVG file for each page. PATH is a folder or a `.svg` file. Weavon does not replace a file that exists. `--json` lists the files as a JSON object.
- `weavon_understand` finds equations on their own lines as `BlockKind::Equation`, and `PageUnderstanding::overlay_boxes` gives the boxes of a page for `weavon_pages::render_overlay_svg`.

### Changed

- `weavon_pdf::stream_pdf_pages` takes the password of the file as its second argument.
