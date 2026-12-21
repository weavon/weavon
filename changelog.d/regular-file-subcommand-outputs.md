### Fixed

- `weavon chunk -o`, `weavon diff -o`, `weavon redact -o` (also with `--verify`) and `weavon fmt --write` now write only to a new file or a regular file. They stop with exit code 6 before they write or make a folder when the output is a FIFO, a device, a folder, a symbolic link, a path through a symbolically linked folder, or a name that ends in `.` or `..`. They replace an existing file in one step, so an interrupted write leaves the old file or the new file.
