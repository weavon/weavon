### Added

- `weavon-pages` adds `render_page_svg` and `render_overlay_svg`. They draw a page as SVG in display space, with the boxes of an extraction above it. Each box keeps its locator, kind, and reading order in `data-` attributes. The SVG escapes all text, and a byte limit stops a render before its buffer passes the limit.
- `weavon-pages` adds `rect_to_pixels` and `PageBoxes::pdf_rect_to_display`. They map a PDF box to display space and to the pixels of a raster of the page, for each rotation and crop box.
- `weavon-pages` adds `DocumentSummaryBuilder`. It observes each page once in fixed memory and gives a `DocumentSummary` with the body font size of the whole document, the repeated running headers and footers, the median page size, the main writing direction, and a fingerprint.
