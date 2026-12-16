### Added

- `Template::render_doc_until` and `Template::render_around_until` render a template until a stop check returns `true`. `Context::render_template_limited` renders template fields within byte limits and stops on a cancel or the deadline.

### Fixed

- Stop the ODT, EPUB, and PPTX writers soon after a cancel or a `timeout_ms` deadline. They now check the cancel token and the deadline while they compress each part of the archive, as the DOCX writer does. Before, the ZIP writer compressed a large part to its end.
- Stop a template render soon after a cancel. Before, the template engine checked only the deadline. The AsciiDoc, Djot, EPUB, man, ms, OPML, Textile, Muse, txt2tags, Haddock, and Vim help writers checked neither.
- Write a DOCX file with many images and links in less time. Before, the sort of the relationships took time that grew with the number of images times the number of links.
- Find the column of a source position in time that does not grow with the length of its line. Before, the JSON and SARIF lint output of many findings on one long line took time that grew with the number of findings times the length of the line.
