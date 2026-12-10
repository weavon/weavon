### Fixed

- The DOCX writer keeps each SVG image as SVG and adds a PNG copy for readers that cannot show SVG. In compat mode, `rsvg-convert` makes the copy with the `--dpi` value, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. Native mode makes the copy with the built-in renderer.
- In compat mode, the DOCX writer reports each image that it cannot fetch and each SVG that `rsvg-convert` cannot convert in the order of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->, and shows the error output of `rsvg-convert`.
- In native mode, the DOCX writer warns when it cannot convert an SVG image to PNG.
