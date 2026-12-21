### Fixed

- `weavon chunk -o`, `weavon diff -o`, `weavon redact -o` (also with `--verify`) and `weavon fmt --write` now write only to a new file or a regular file. They stop with exit code 6 before they write or make a folder when the output is a FIFO, a device, a folder, a symbolic link, a path through a symbolically linked folder, or a name that ends in `.` or `..`. They replace an existing file in one step, so an interrupted write leaves the old file or the new file.
- An output path with `..` after a folder that does not exist stops with exit code 6 before the command writes a file or makes a folder. This applies to `weavon chunk`, `diff`, `redact`, `extract`, `inspect --citations`, `build --to vault` and `extract --overlay`.
- `weavon fmt --write` checks each file before it writes the first one, so a refused file leaves all files as they were.
- `weavon redact --verify -o` writes nothing and makes no folder when the check fails. When the check passes, it writes the output the same way as `weavon redact -o` and keeps the mode of the file that it replaces.
- A file that an output replaces keeps its mode, and the new file is private until it takes that mode.
