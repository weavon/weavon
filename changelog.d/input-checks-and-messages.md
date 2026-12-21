### Fixed

- `weavon build` accepts a `css` or `pdf-css` file with a brace in its name, for example `theme{1}.css`, and reads it only from the project folder.
- `weavon build` gives a plain error when an EPUB target has CSS text in `css`. Use a `.css` file for an EPUB target.
- `weavon pdf stamp` accepts a size from 0.0001 to 14,400 points and a position from -14,400 to 14,400 points. It gives an error for other values.
- `weavon pdf repair` and the other `weavon pdf` commands name the check that the edited file does not pass. `weavon pdf repair` also names the damage in the input.
- `weavon redact` redacts the text and the attributes of SVG images in a DOCX file, and a metadata scrub removes their `metadata` element. It omits an SVG image that it cannot read or clean, and the report counts that image.
- `weavon redact` prints a warning when a DOCX file has embedded files or SVG images that the output omits. The report counts them in `omitted_parts`.
- `weavon redact --verify` also checks that the title and the custom properties of the input are not in the metadata of the output.
- `weavon redact` gives a plain error for an output format that it cannot write, for example `xlsx`.
- The notebook reader names the cell and the field that it cannot read. Compat mode keeps the Pandoc message.
- `POST /v1/chunk` returns HTTP 400 when `overlap` is not less than `max_tokens`.
- `weavon mcp --http` returns HTTP 400 for a request head that is not valid.
- `weavon read --max-tokens 0` gives an error, the same as `weavon chunk`.
