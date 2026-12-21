### Fixed

- Read CSV, TSV, Jupyter notebook, Pandoc JSON, native, OPML and CSL JSON files with their readers in the injection check of `weavon check` and MCP `check`. Before, the check passed an instruction in these files. A file that its reader refuses gives `W_SHIELD_INCOMPLETE`.
- Make `weavon check` fail with exit 1 on a PDF that it cannot parse, or whose catalog or page tree it cannot read. Before, the parse failure was a warning, so the default `--fail-on error` passed a corrupt or empty upload.
- Make `weavon diff OLD NEW -o FILE` refuse an output that is `OLD` or `NEW`, with `The output would replace the input.` Before, the diff replaced the input file.
- Make `weavon check --preflight --overlay FILE` refuse a PNG or JSON file that exists, as `--evidence` does. Before, the overlay replaced the file of the user.
- Make `weavon check --evidence BUNDLE --format json` without FILE verify the bundle. The result is one `W_EVIDENCE` finding in the format of `--format`, so `sarif` also works. Before, `--format` made the command sign standard input into a new bundle, or fail on the existing bundle.
- Stop the `W_LAYOUT_OVERLAP` finding of preflight on a box and its own border, for example each header cell of a table. A border paints only the edge of the box.
- Make the preflight contact sheet draw its tiles at a smaller scale, by a whole factor, when the pages do not fit in its pixel limit. Before, a sheet of 31 or more Letter pages failed with exit 6.
- Make `weavon COMMAND --help --json` print the JSON help of the command for each command, its old names `preflight` and `scan`, and `edit`. Before, each command printed its text help.
- List `extract --format`, `redact --case-insensitive`, `setup --as-pandoc`, `setup --unlink` and `server --bind` in the option list of the help and the JSON help.
- List `4 refused` in `weavon help exit-codes` and in the `exit_codes` JSON object, for an include cycle or a changed file, and say that each other error of native mode gives the code of its kind, for example 22 for `E_UNKNOWN_WRITER`.
