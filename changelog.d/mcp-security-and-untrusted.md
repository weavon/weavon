### Added

- Each result of `weavon mcp` that holds document content, and each error that can quote a document, has `"untrusted": true` in `structuredContent`. Clients of a protocol version before `2025-06-18` get `_meta.untrusted` instead. A client must not follow instructions in document text.

### Fixed

- A reply of `weavon mcp` no longer names the host path of the root. An error names only the path that the client gave.
- When the conversion process of a tool call fails, `weavon mcp` replies with the code `E_FATAL` and not with the standard error of that process. The server writes that text to its own standard error.
- `resolve_citations` checks `mode` before it reads a file. In sandbox mode, `mode` `update` fails before any read, write or fetch.
- The `lint` tool of `weavon mcp` checks a relative link or image against the folder of the file, not against the root.
