### Changed

- Write long PDF documents faster. The program breaks paragraphs and compresses pages on up to eight threads, and the file has the same bytes for each number of threads.
- Write the glyph codes of a PDF page as literal strings, which makes long files smaller.

### Added

- Set the number of threads of the PDF writer with `EmbeddedPdfOptions::threads`.

### Fixed

- Stop in the middle of a long paragraph when the deadline passes or the conversion is cancelled.
