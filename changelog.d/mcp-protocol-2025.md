### Added

- `weavon mcp --root DIR` gives documents as MCP resources. `resources/templates/list` lists `weavon://doc/{path}` and `weavon://doc/{path}#{locator}`, and `resources/read` returns the text of the document or of the part. A DOCX, PDF or other binary document gives Markdown. The root folder and the limits of `read` apply.
- With protocol version `2025-06-18`, the results of `find` and `edit` have a `resource_link` for each document that has a match and for the file that the edit wrote.

### Changed

- With protocol version `2025-06-18`, `tools/list` of `weavon mcp` gives a typed `outputSchema` for each tool. The complete list has at most 3,300 tokens. The names, descriptions and input schemas have at most 1,000 tokens.
- Each tool that `weavon mcp` lists has a `title` and the hints `destructiveHint` and `idempotentHint`, together with `readOnlyHint` and `openWorldHint`. Only `edit` is not read-only.
