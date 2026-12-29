### Added

- Support `@page :blank`, `@page :nth(An+B)` and page counter resets on `@page :nth(An+B of name)` rules.
- Draw all 16 page margin boxes. Margin boxes accept `width`, `height`, `vertical-align`, `padding`, `margin`, `line-height`, `white-space`, `overflow`, `text-overflow`, `background` and four-sided borders.
- Draw the page background, border and padding of `@page` rules.
- Read `attr()`, `content(first-letter)`, commas and multiple values in `string-set`, and add page-context `counter-reset` and `counter-increment` counters for `counter(name)`.

### Fixed

- Show `string(name, start)` from a `string-set` element only when that element starts the page, and carry the value from the previous page otherwise.
