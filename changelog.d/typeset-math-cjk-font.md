### Added

- Lay out formulas in an embedded PDF with the OpenType `MATH` table when a font of the document has one, for example STIX Two Math or Latin Modern Math. Fences, radicals, braces, and arrows then grow with the glyphs of the font.
- Draw color emoji and other color glyphs in an embedded PDF. The engine reads the `COLR`, `sbix`, and `CBDT` tables, and it selects an installed emoji font such as Apple Color Emoji or Noto Color Emoji.

### Changed

- Draw the text of a font as outlines when the license field of the font does not permit a copy of the font in the PDF. The text stays searchable, and the warning `W_PDF_FONT_OUTLINED` names the font.
- Put a complete font in the PDF when the license field of the font does not permit a subset.

### Fixed

- Keep each drawn math symbol, such as the gradient sign, in the text that a PDF reader extracts from an embedded PDF.
