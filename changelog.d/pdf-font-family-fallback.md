### Fixed

- Try each family of a CSS `font-family` list per glyph in embedded PDF output,
  then the platform fallback, so a character that the first family lacks uses a
  later family or system font that has it instead of `?` and
  `W_PDF_GLYPH_MISSING` (#192).
