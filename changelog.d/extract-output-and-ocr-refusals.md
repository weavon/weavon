### Fixed

- `weavon extract -o` and `weavon extract --stream -o` refuse an output below a folder that is a symbolic link, and an output whose last part is `.` or `..`, with exit code 6. Before, they wrote into the target of the link, and `-o new/..` made the folder `new`.
- `weavon extract --schema -o`, `weavon inspect --citations -o` and `weavon build --to vault` refuse an output that is a named pipe, a symbolic link, a folder or a device, with exit code 6, and replace a regular file in one step. Before, a named pipe stopped the command and a link made it write to the target of the link.
- `weavon extract --envelope` also scans the text that the OCR program returns for a scanned page, with the installed OCR pack or with `--ocr`. Before, the envelope of a scan always said `verdict="clean"`.
