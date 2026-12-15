### Added

- `weavon mcp` runs the tool `read`. It gives a document, or the block at an ADR 0002 address such as `notes/a.md#b3`, with the `revision` of the source. The text stops at a token limit, 4000 tokens by default or the value of `tokens`, and `truncated` is `true` when the text stops early.
- `tools/list` does not give `read` yet. A client calls it by name with `tools/call`.
