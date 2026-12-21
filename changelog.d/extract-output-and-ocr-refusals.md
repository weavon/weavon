### Fixed

- `weavon extract -o` and `weavon extract --stream -o` refuse an output below a folder that is a symbolic link, and an output whose last part is `.` or `..`, with exit code 6. Before, they wrote into the target of the link, and `-o new/..` made the folder `new`.
- `weavon extract --schema -o`, `weavon inspect --citations -o` and `weavon build --to vault` refuse an output that is a named pipe, a symbolic link, a folder or a device, with exit code 6, and replace a regular file in one step. Before, a named pipe stopped the command and a link made it write to the target of the link.
- `weavon extract --envelope` also scans the text that the OCR program returns for a scanned page, with the installed OCR pack or with `--ocr`. Before, the envelope of a scan always said `verdict="clean"`.

### Changed

- With `--json`, `weavon extract` gives the error `E_OCR_PACK_REFUSED` with the reason when the installed OCR pack or its folder does not pass the checks, and `E_OCR_FAILED` when the OCR program fails on a page. Standard error holds only that JSON object. Before, both cases gave `E_OCR_PACK_MISSING`, and a failed OCR program also wrote a text warning first. `E_OCR_PACK_MISSING` now means only that no OCR pack is installed.
- With `--json`, `weavon extract --ocr-max-pages` writes no text warning to standard error for the scanned pages that it skips. `--format=json` still lists each skipped page in `diagnostics`.
