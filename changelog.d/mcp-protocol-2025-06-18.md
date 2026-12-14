### Added

- `weavon mcp` speaks MCP protocol version `2025-06-18`. A client of that version gets each tool result as a JSON object in `structuredContent`, with `schema` and `schema_version`, and the same object as text in `content`. A tool that fails returns a `weavon.diagnostics` object with a stable `E_` code.
- `tools/list` gives an `outputSchema` for each tool to `2025-06-18` clients, and the hints `readOnlyHint`, `destructiveHint`, `idempotentHint` and `openWorldHint` to `2025-03-26` clients and later.

### Changed

- Over Streamable HTTP, `weavon mcp` reads the `MCP-Protocol-Version` header of each request. It refuses an unknown version, a second header, and a version that is not the version of the session with status 400. Clients of `2025-03-26` get the same tool results as before.
- An `initialize` request with an unknown or missing `protocolVersion` now gets `2025-06-18`, not `2025-03-26`.
- A `2025-06-18` session of `weavon mcp` refuses a JSON-RPC batch with error -32600, and Streamable HTTP gives status 400. Clients of `2025-03-26` and `2024-11-05` can still send batches. No version accepts an `initialize` request in a batch.
- The response limit of `weavon mcp` now holds a `2025-06-18` result with an output of the largest size in which each byte has the longest JSON escape.
