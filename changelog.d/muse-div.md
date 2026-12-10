### Fixed

- The Muse reader reads `<div>` regions as divs, with their `id`, `class` and other attributes, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- A Muse region needs a close tag with the same indent. A region without one is text. Inside a region or a list, `* text` is not a heading, and indented text is not a quote.
- A note line inside a Muse region is text.
