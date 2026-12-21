### Fixed

- `weavon build` with files or folders embeds only files in the project, the folders of the inputs, the resource path, and the data folders. A file that an option names, such as `--css` or `--reference-doc`, still works. If a style sheet outside the project names fonts or images, add its folder with `--resource-path`.
- `weavon redact` reads a style sheet or a cover image that the front matter names only from the folder of the document. A document from standard input has no folder, so `weavon redact -` reads no style sheet, cover image, or other image file that the document names. A PDF without its style sheet gets the warning `W_PDF_CSS_UNAVAILABLE`.
- `weavon redact --verify` checks each image in a `data:` address by its bytes and not by its media type. The check knows ICO, AVIF, HEIC, and JPEG XL images too. It also checks the images inside SVG files of a DOCX, EPUB, or ODT output.
- `weavon redact` warns about an SVG image that contains an image it did not clean. It stops when a DOCX output contains a malformed JPEG, PNG, or GIF image.
- In native mode, Weavon refuses a ZIP-based file, such as DOCX or EPUB, when one of its entries is encrypted. The flag in the central directory or in the local header of the entry is sufficient. Before, it refused the file only when it read that entry.
- `weavon check --checks injection` finds an instruction with encoded spaces in the host, the path, the query, or the fragment of an address. It decodes two levels of percent-encoding and reads `+` as a space. The words of a search, such as `?q=`, do not count.
