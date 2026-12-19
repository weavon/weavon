### Fixed

- `weavon check --verify-key` accepts a key file in uppercase hexadecimal.
- `weavon check --evidence` writes the `SOURCE_DATE_EPOCH` value as the `timestamp` of `record.json`, and stops with exit code 6 when the value is not a whole number.
- `weavon check --evidence -` stops with exit code 6, because standard input cannot be a bundle file.
- `weavon check --evidence LINK` names a symbolic link as the cause when it refuses the bundle.
