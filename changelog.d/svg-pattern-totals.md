### Fixed

- The embedded PDF engine counts the content of nested SVG patterns against the size limit of the image.
- SVG patterns that repeat too many shapes in total give the warning `W_SVG_FEATURE_UNSUPPORTED`, and the image shows the fallback color.
- The embedded PDF engine gives the warning `W_SVG_FEATURE_UNSUPPORTED` when an SVG image fills text with a pattern, because the PDF shows this text in one color.
- The PPTX writer reports each SVG image that has no PNG copy, as the DOCX writer does.
