### Fixed

- Tag the heading of a table of contents, a list of figures and a list of tables as a caption in a PDF. PDF/UA-1 permits only entries, lists and a caption in these lists, and the heading was a paragraph. `--pdf-check` now checks this rule and names each element that does not agree with it.
