### Added

- Lay out common raw HTML in embedded PDF output: `<img src alt width height>`
  becomes an image, `<a href>` becomes a link, and `<div>`, `<figure>` and
  `<figcaption>` are block containers with paragraphs and a caption. HTML
  tables stay unsupported and keep their warning.

### Fixed

- `weavon audit` no longer reports every raw HTML block as dropped for the
  embedded PDF engine, which lays out the supported HTML and warns about the
  rest.
