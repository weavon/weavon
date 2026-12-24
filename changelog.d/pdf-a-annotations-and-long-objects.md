### Added

- Add the function `check_pdfa_2a` to `weavon-pdf`. It checks PDF/A-2a apart from PDF/UA-1.

### Fixed

- Refuse a PDF/A-2 file with an annotation appearance that the standard does not permit.
- Check each part of a long object in a PDF/A file, so a valid file no longer fails with `pdf.limits`.
- Write a PDF for a document with many links.
