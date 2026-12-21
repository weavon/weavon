### Changed

- The `weavon` program has the Cargo features `pdf-edit`, `office-edit` and `index` by default. The release binaries and `cargo install weavon-cli` now have `weavon edit`, the PDF edits of `weavon pdf`, `weavon index`, `weavon grep`, `weavon read`, `weavon extract --stream`, `--pages`, `--overlay` and `--schema`, and DOCX edits in the MCP tool `edit`. `cargo install weavon-cli --no-default-features` still builds a program without them.
- `weavon extract FILE.pdf` reads scanned pages with the installed OCR pack when you do not give `--ocr`. Install the OCR pack once with `weavon setup ocr` to read scanned documents offline. With no OCR pack, `extract` works as before and does not need `WEAVON_PACK_ROOT_KEY`.

### Fixed

- `weavon extract -o` refuses a pipe, a symbolic link, a folder, and a device, as `weavon extract --stream -o` does. It writes a temporary file and renames it to the output file only after the whole write. Before, the command waited without end on a pipe, and wrote through a symbolic link.
