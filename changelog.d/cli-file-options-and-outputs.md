### Fixed

- An option that names a file, such as `--metadata-file`, `--include-in-header`, `--defaults`, `--template`, `--abbreviations`, `--epub-metadata`, or `--lua-filter`, refuses a device and a named pipe without a writer, also with `--sandbox`. The message says that the file is not a regular file. `/dev/null`, `/dev/stdin`, a process substitution, and a named pipe with a writer still work.
- `weavon extract` and `weavon chunk` refuse an output that is the input file, also through a link or a relative path.
- `--compat` stays the value of an option such as `--metadata`, `--variable`, or `--term` when it comes after that option.
- `--compat`, `--json`, and `--error-format` also stay the value of the last option in a group of short options, such as `-sM`.
