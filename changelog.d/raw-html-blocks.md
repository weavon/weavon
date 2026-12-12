### Added

- Lay out common raw HTML in embedded PDF output: `<img src alt width height>`
  becomes an image, `<a href>` becomes a link, and `<div>`, `<figure>` and
  `<figcaption>` are block containers with paragraphs and a caption. HTML
  tables stay unsupported and keep their warning.
