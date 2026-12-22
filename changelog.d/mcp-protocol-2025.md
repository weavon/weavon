### Added

- `weavon mcp --root DIR` gives documents as MCP resources. `resources/templates/list` lists `weavon://doc/{path}` and `weavon://doc/{path}#{locator}`, and `resources/read` returns the text of the document or of the part. A DOCX, PDF or other binary document gives Markdown. The root folder and the limits of `read` apply. The resource methods need `initialize` first and are off with `--sandbox`.
- With protocol version `2025-06-18`, the results of `find` and `edit` have a `resource_link` for each document that has a match and for the file that the edit wrote.

### Changed

- With protocol version `2025-06-18`, `tools/list` of `weavon mcp` gives an `outputSchema` for each tool with the type of each member that the tool adds to its result. The complete list has at most 1,800 tokens.
- Each tool that `weavon mcp` lists has a `title`, `readOnlyHint` and `openWorldHint`. The tool `edit` also has `destructiveHint` and `idempotentHint`, because it is the only tool that writes files.

### Fixed

- `weavon mcp --root DIR` refuses a symbolic link that takes the place of a file during a read. On Linux and macOS, it also refuses a symbolic link or a different folder that takes the place of a folder during a call of `find`, `read` or `edit`.
- On Linux and macOS, the tool `edit` makes its temporary file, its undo copy and its lock in the folder that it opened at the start of the edit. When that folder is no longer at its path, `edit` refuses the edit.
- On Linux and macOS, `weavon mcp --root DIR` gives access only to the folder that was the root when the server started. When a different folder takes its place, or the place of a folder above it, the tools refuse each file path until the first folder is back in its place or you start the server again. The server also refuses to start when `DIR` is not a folder.
