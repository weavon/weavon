### Added

- Lay out formulas in an embedded PDF with the OpenType `MATH` table when a font of the document has one, for example STIX Two Math or Latin Modern Math. Fences, radicals, braces, and arrows then grow with the glyphs of the font.
- Draw color emoji and other color glyphs in an embedded PDF. The engine reads the `COLR`, `sbix`, and `CBDT` tables, and it selects an installed emoji font such as Apple Color Emoji or Noto Color Emoji.
- Add the Cargo feature `shaper-harfrust` to `weavon-pdf`. The embedded PDF engine then shapes Arabic, Hebrew, Devanagari, Bengali, Tamil, Thai, Khmer, and other complex scripts with all `GSUB` and `GPOS` lookups of the font. The release programs do not use the feature.
- Set Chinese and Japanese text in vertical lines in an embedded PDF. The metadata field `writing-mode: vertical-rl`, or the same CSS property on `body`, starts the lines at the top right of the page. Punctuation takes its vertical form, Latin words lie on their side, and a number of one or two digits stands upright in one cell.
- Put ruby annotations at the right of a vertical line, centered on their base.

### Changed

- Draw the text of a font as outlines when the license field of the font does not permit a copy of the font in the PDF. The text stays searchable, and the warning `W_PDF_FONT_OUTLINED` names the font.
- Put a complete font in the PDF when the license field of the font does not permit a subset.

### Fixed

- Keep each drawn math symbol, such as the gradient sign, in the text that a PDF reader extracts from an embedded PDF.
- Keep the kerning between two words of one line that use different fonts in an embedded PDF.
- Read the full width of an `/ActualText` span that has more than one string, so that the text after the span gets no wrong space.
- Keep emphasis marks that are characters, such as `※`, free of the line above in an embedded PDF.
