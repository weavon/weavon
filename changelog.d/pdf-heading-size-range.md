### Fixed

- Keep the size of a heading in a PDF between 4 pt and 96 pt, the range of the body text, when a style sheet asks for a different size. The line height of a heading has limits too. A heading with `font-size: 0` had no size in the PDF, and one with `line-height: 0` covered the text below it.
