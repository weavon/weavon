### Added

- `weavon mcp` runs the tool `find`. It searches a file, or the text files of a folder in the root in name order, and gives each matching line with its ADR 0002 address, for example `notes/a.md#b3`.
- `weavon mcp` runs the tool `check`. It gives the findings of `lint` with the address of each block, and a `fix` when one is known. A `fix` has the kind `edit` only when the finding has a `location`.
- `tools/list` does not give `find` and `check` yet. A client calls them by name with `tools/call`.

### Changed

- `inspect` also gives the `revision` of the source and the `parts` of the document. Each part and each heading of `outline` has its address when the format has block addresses.
