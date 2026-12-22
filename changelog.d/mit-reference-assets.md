### Added

- `--print-default-data-file init.lua` prints a start file for the user data folder. It defines a `trace` helper for Lua scripts.
- `--print-default-data-file creole.lua` prints a sample custom reader and writer for Creole 1.0 wiki text.

### Changed

- ODT files without a reference document have a font, a heading scale, shaded code, and table rules in compatibility mode also. Styles have names that LibreOffice shows correctly, and percentage widths match the page.
- PPTX files without a reference document have bold titles, colored bullets, a table style with rules and a header fill, and `Courier New` for code.
- The default EPUB style sheets cover title pages, figures, captions, task lists, columns, line blocks, small caps, and notes.

### Fixed

- Native ODT output does not write an empty country for a document language that has no region.
