### Fixed

- Read page locators in BibLaTeX citation suffixes as Pandoc does. This includes roman numerals with other text, locators after `;`, and labels in formatted text. Remove one leading punctuation character and all braces from the suffix.
- Select Babel names from language tags as Pandoc does, for example `en_GB`, `zh-Hant-HK` and `en-US-u-co-phonebk`.
- Write Beamer frames as Pandoc does when a div starts with a heading, holds a rule or changes the list steps.
- Give a frame the option `fragile` when it holds code, also in a title or a note.
- Write tables with no rows, no columns or a caption without text, and line breaks in table cells, as Pandoc writes them.
- Split emphasis at a note with more than one paragraph also in headings, table cells and line blocks.
- Write code at the end of a note, and code after a note in a note, as Pandoc writes it.
- Write headings that hold notes, and lists in definitions, as Pandoc writes them.
