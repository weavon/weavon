### Fixed

- `weavon check --checks injection` now limits the values, the comments and the drawing operations that it keeps from a PDF. When it reaches a limit, it gives `W_SHIELD_INCOMPLETE`. It also gives this code when an object stream has two objects at one offset.
- The injection check now reads the `rdf:about` value of PDF metadata, the attribute values of the XML parts that it reads as metadata, and the files `[Content_Types].xml`, `settings.xml` and `META-INF/manifest.xml` of Office documents.
- The injection check now gives `W_SHIELD_INCOMPLETE` for a composite PDF font whose map to Unicode is empty.
- The injection check now finds PDF text in white on a white area that is partly transparent, text in a clip path or a form box with no area, text under a shape that the operators `v` and `y` draw, and invisible text over an image with one color.
- The injection check now reads the theme colors of DOCX text and shading.
