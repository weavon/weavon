### Changed

- `weavon extract FILE.pdf` reads scanned pages with the installed OCR pack when you do not give `--ocr`. Install the OCR pack once with `weavon setup ocr` to read scanned documents offline. With no OCR pack, `extract` works as before and does not need `WEAVON_PACK_ROOT_KEY`.

### Fixed

- `weavon extract -o` refuses a pipe, a symbolic link, a folder, and a device, as `weavon extract --stream -o` does. It writes a temporary file and renames it to the output file only after the whole write. Before, the command waited without end on a pipe, and wrote through a symbolic link.
