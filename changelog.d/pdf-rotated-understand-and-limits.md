### Fixed

- `weavon extract --stream` and `--overlay` find the headings, paragraphs, tables and figures of PDF pages that have a `/Rotate` value of 90, 180 or 270. The boxes match the page as a viewer shows it.
- `weavon check` and the conversion of a PDF have limits for their memory and their work. A file and its embedded files share one limit for decoded data.
- `weavon check` reports an error when a limit stops the PDF checks before they are complete. The code is `W_PDF_CHECK_PDF.LIMITS` or `W_SHIELD_INCOMPLETE`.
- A relative `pdf-css` path in the front matter works from each working folder. The PDF engine looks in the folders of `--resource-path`, then beside the first input file, and then in the working folder.
