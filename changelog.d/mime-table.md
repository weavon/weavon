### Fixed

- The file type of each extension is the type that <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> gives, for 1,151 extensions. For example, `a.diff` is `text/x-diff`, and `a.yaml` and `a.heic` have no known type, as in Pandoc. The type sets the HTML element of an image, the data URI of `--embed-resources`, and the media names of EPUB, ODT and DOCX.
