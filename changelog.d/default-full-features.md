### Changed

- `weavon extract FILE.pdf` reads scanned pages with the installed OCR pack when you do not give `--ocr`. Install the OCR pack once with `weavon setup ocr` to read scanned documents offline. With no OCR pack, `extract` works as before and does not need `WEAVON_PACK_ROOT_KEY`.
