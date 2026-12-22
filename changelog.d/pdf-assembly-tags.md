### Changed

- `--pdf-standard=pdfa-2u` and `--pdf-standard=pdfa-2b` also claim PDF/UA-1 when the document passes the built-in check.

### Fixed

- A PDF with `--pdf-prepend` or `--pdf-append` pages keeps the structure tags of each file in page order, and it claims PDF/UA-1 when each file claims it. The warning `W_PDF_ASSEMBLY_UNTAGGED` names a file that does not claim it, and `--pdf-standard=pdfua-1` gives an error only for such a file.
- `--pdf-check=pdfua-1` reads the marked content of the form XObjects that a page draws.
