### Changed

- `weavon --help` shows examples. Use `weavon help all` for the full list and `weavon help old` for older command names.
- `weavon --help --json` adds a `tree` of available commands and keeps the `commands` array.
- Shell completion asks the installed program for commands, options and values.
- `weavon check --json` includes the schema name and version, findings and audit results.
