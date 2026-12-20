### Fixed

- `weavon build` with files or folders embeds only files in the project, the folders of the inputs, the resource path, and the data folders. A file that an option names, such as `--css` or `--reference-doc`, still works. If a style sheet outside the project names fonts or images, add its folder with `--resource-path`.
- `weavon redact` reads a style sheet or a cover image that the front matter names only from the folder of the document. A PDF without its style sheet gets the warning `W_PDF_CSS_UNAVAILABLE`.
- `weavon redact --verify` checks each image in a `data:` address by its bytes and not by its media type. It also checks the images inside SVG files of a DOCX, EPUB, or ODT output.
- `weavon redact` warns about an SVG image that contains an image it did not clean. It stops when a DOCX output contains a malformed JPEG, PNG, or GIF image.
- In native mode, Weavon refuses a ZIP-based file, such as DOCX or EPUB, when one of its entries is encrypted. Before, it refused the file only when it read that entry.
- `weavon check --checks injection` finds an instruction with encoded spaces in the host, the path, or the fragment of an address.
