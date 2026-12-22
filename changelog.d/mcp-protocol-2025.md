### Changed

- With protocol version `2025-06-18`, `tools/list` of `weavon mcp` gives a typed `outputSchema` for each tool. The complete list has at most 3,300 tokens. The names, descriptions and input schemas have at most 1,000 tokens.
- Each tool that `weavon mcp` lists has a `title` and the hints `destructiveHint` and `idempotentHint`, together with `readOnlyHint` and `openWorldHint`. Only `edit` is not read-only.
