### Fixed

- In compat mode, the DOCX, ODT, EPUB, PPTX and XLSX readers accept and refuse a damaged ZIP archive as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does, with the same message and exit code. Examples are an archive with a wrong CRC, a wrong data descriptor or an unknown compression method. The size, entry and ratio limits apply in each mode.
