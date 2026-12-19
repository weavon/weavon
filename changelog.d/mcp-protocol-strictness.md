### Fixed

- The MCP server refuses a request whose `id` is `null` or a number with a fraction or an exponent. An MCP request id is a string or an integer.
- The MCP server refuses `tools/call` on standard input before an `initialize` request.
- The MCP server refuses a message in which a JSON object has the same key two times, so the server and a gateway always read the same arguments.
- A JSON request with a bad string escape or an unpaired surrogate now gets the error `a JSON string has a bad escape or an unpaired surrogate` from `weavon mcp`, `weavon lsp`, and the HTTP API of `weavon server`. The Pandoc JSON reader keeps the Pandoc error text.
- An MCP `edit` with an `address` now names the block, for example `e.md#b3`, in the error when the block does not hold `old` or holds it more than one time.
