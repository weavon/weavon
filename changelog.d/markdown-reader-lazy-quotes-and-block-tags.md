### Fixed

- The Markdown reader removes the leading spaces of a lazy block quote line, as Pandoc does.
- The Markdown reader ends a table cell, a heading, and other one-line texts at a block tag such as `<div>`, as Pandoc does.
