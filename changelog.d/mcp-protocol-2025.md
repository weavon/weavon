### Added

- `weavon mcp --root DIR` gives documents as MCP resources. `resources/templates/list` lists `weavon://doc/{path}` and `weavon://doc/{path}#{locator}`, and `resources/read` returns the text of the document or of the part. A DOCX, PDF or other binary document gives Markdown. The root folder and the limits of `read` apply. The resource methods need `initialize` first and are off with `--sandbox`.
- With protocol version `2025-06-18`, the results of `find` and `edit` have a `resource_link` for each document that has a match and for the file that the edit wrote.

### Changed

- With protocol version `2025-06-18`, `tools/list` of `weavon mcp` gives an `outputSchema` for each tool with the type of each member that the tool adds to its result. The complete list has at most 1,800 tokens.
- Each tool that `weavon mcp` lists has a `title`, `readOnlyHint` and `openWorldHint`. The tool `edit` also has `destructiveHint` and `idempotentHint`, because it is the only tool that writes files.

### Fixed

- `weavon mcp --root DIR` refuses a symbolic link that takes the place of a file during a read. On Linux and macOS, it also refuses a symbolic link that takes the place of a folder, and a different folder that takes the place of the root folder during a read.
