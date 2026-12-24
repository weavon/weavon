### Added

- The scene model of `weavon-scene` holds the shapes, background, layout, master, theme and speaker notes of a slide.
- The scene model holds the cells, merged ranges, cell styles, conditional formats and print setup of a sheet.
- The scene model holds shape geometry, fills, outlines and text fit, and the wrap side, wrap distance and wrap outline of a floating Word drawing.

### Changed

- `Fill` of `weavon-scene` is an enum. `Fill::solid` makes a fill of one colour.
- `Line` of `weavon-scene` has a `paint` in place of a `color`.
- `TextBoxFormat` of `weavon-scene` holds its fill and its outline in `shape`, and `writing_mode` replaces `vertical`.
