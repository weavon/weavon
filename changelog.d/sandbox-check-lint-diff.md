### Added

- `weavon lint --sandbox` and `weavon diff --sandbox` read only the inputs, and only from the current folder. `weavon diff --matrix` also accepts the option.

### Fixed

- `weavon check --sandbox` reads no file that the document includes. The error of an include that fails gives its code, for example `E_INCLUDE_READ`.
