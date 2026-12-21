### Fixed

- `weavon check --checks audit` and `weavon check --preflight` report a `W_LAYOUT_UNSUPPORTED` warning for a DOCX paragraph in a positioned frame (`w:framePr`) and for each Word section whose number of columns the PDF does not keep.
