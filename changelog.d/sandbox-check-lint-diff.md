### Added

- `weavon lint --sandbox` and `weavon diff --sandbox` read only the inputs, and only from the current folder. `weavon diff --matrix` also accepts the option.

### Fixed

- `weavon check --sandbox` reads no file that the document includes. The error of an include that fails gives its code, for example `E_INCLUDE_READ`.
- `weavon check --sandbox` reads `FILE` and the files of `--source`, `--trust`, and `--signing-key` only from the current folder. The same rule applies to the folder of `--data-dir`, to a font file of `-V` or `-M`, and to a Lua script of `-f` or `-t`.
- `weavon check --sandbox` does not read the default user data folder or the folders of `PANDOC_DATA_DIRS`. To use font packs, give `--data-dir` a folder in the current folder.
- `weavon check --sandbox` uses no installed plugin pack, and no command uses the installed OCR pack with `--sandbox`.
