### Added

- `weavon pdf info --json` writes the facts of a PDF file as JSON, and `weavon diff --json` writes the diff document as JSON.
- `--error-format=text` selects the default error format. Another value than `text` or `json` is an error that names the two values.
- `weavon --version` and `weavon doctor` name the `pdf-edit`, `office-edit`, and `index` features of the build.

### Changed

- `missing_required` of `weavon extract --schema` lists each required field that `data` does not hold, also when a conflict is the cause.
- The index file of `weavon index` has format version 3. The next run of `weavon index` writes an older index again.
- `weavon edit` gives exit code 1 when it cannot write the output, as other commands do.

### Fixed

- `--json` and `--error-format=json` stay the value of an option such as `--author`, `--term`, `--replacement`, `--text`, or `--replace` when they come after that option.
- The JSON help lists the options that `build`, `watch`, `edit`, and `pdf` take. The help of `extract`, `inspect`, and `build` names `--schema`, `--citations`, and `--to vault` when the build has the `index` feature, as the default build does.
- `weavon redact` refuses an output that is the input file, also through a symbolic link.
- `weavon inspect --citations` reads the `doi` and `arxiv` keys of the document metadata.
- Two `-o` options that reach one new file through symbolic links are refused.
- `weavon pdf crop` refuses a box whose left side is not less than the right side, or whose bottom is not less than the top.
- `weavon pdf` and `weavon edit` name the file and the cause when a file is missing, exists, or is a symbolic link.
- `weavon fmt` gives exit code 92 for text that is not UTF-8, and it refuses a `--columns` width of 0.
- An encrypted PDF input without a password gives a hint to use `--password-env`, and the JSON error of a missing file no longer gives a command that reads the same file as the fix.
