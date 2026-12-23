### Changed

- `--pdf-standard=pdfa-2u` and `--pdf-standard=pdfa-2b` also claim PDF/UA-1 when the document passes the built-in check.

### Fixed

- A PDF with `--pdf-prepend` or `--pdf-append` pages keeps the structure tags of each file in page order, and it claims PDF/UA-1 when each file claims it. The warning `W_PDF_ASSEMBLY_UNTAGGED` names a file that does not claim it, and `--pdf-standard=pdfua-1` gives an error only for such a file.
- A PDF with `--pdf-prepend` or `--pdf-append` pages claims PDF/A-2 only when each file claims it and the combined file passes the built-in check. The warning `W_PDF_ASSEMBLY_NON_PDFA` names a file that does not claim it, and an explicit `--pdf-standard=pdfa-2u` or `--pdf-standard=pdfa-2b` gives an error.
- `--pdf-check=pdfua-1` reads the marked content of the form XObjects that a page draws, and it needs a structure tag for each visible annotation.
- `--pdf-check=pdfa-2u` and `--pdf-check=pdfa-2b` check the flags and the appearance of each annotation. They also check that each XMP property belongs to a schema and has a value of the correct type, and that each extension schema has a full description.
- `--pdf-check=pdfa-2u` and `--pdf-check=pdfa-2b` check the transfer functions, the halftones, the blend modes and the rendering intents. They also refuse an image with interpolation, a form with PostScript and metadata of an image that is not valid.
- `--pdf-check` refuses XMP metadata with a document type, with a character data section or with a form that is not valid RDF.
