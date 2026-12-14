### Added

- New crate `weavon-pages`, with no dependencies. It holds positioned pages (glyph runs, paths, images, annotations, marked content and structure nodes) in the coordinates of the shown page, and maps the page boxes and the `/Rotate` value of a PDF page to those coordinates. Its page list keeps the summary of each page in memory and writes the pages over a memory budget to a spill store that the caller gives.
