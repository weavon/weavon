# MCP and LSP servers

Weavon exposes document tools over the Model Context Protocol (`weavon mcp`, protocol `2025-06-18`, `2025-03-26`, or `2024-11-05`) on stdio and Streamable HTTP, and exposes editor diagnostics, outlines, and formatting over the Language Server Protocol (`weavon lsp`) on stdio.

## Sub-features

- `mcp-stdio` completes JSON-RPC `initialize`, lists all 8 tools (`convert`, `extract`, `chunk`, `diff`, `lint`, `inspect`, `fmt`, `resolve_citations`), and executes `convert` and `lint` inside `--sandbox`.
- `mcp-http-auth` rejects unauthenticated requests to `/mcp` with HTTP 401 when `--token` is configured.
- `mcp-http-session` initializes a Streamable HTTP session with `Authorization: Bearer <token>`, returns `Mcp-Session-Id`, and executes `tools/call` within that session.
- `lsp-initialize` advertises `documentSymbolProvider`, `documentFormattingProvider`, `hoverProvider`, and other capabilities over `Content-Length` framed JSON-RPC.
- `lsp-diagnostics-and-symbols` publishes `textDocument/publishDiagnostics` (`W001`, `W002`) on `textDocument/didOpen`, returns heading symbols on `textDocument/documentSymbol`, and exits 0 after `shutdown` and `exit`.

## How to get to it (user POV)

- Run `weavon mcp --sandbox` from an MCP client over standard input and output.
- Run `weavon mcp --http 127.0.0.1:<port> --token <secret> --sandbox` and connect an HTTP MCP client to `http://127.0.0.1:<port>/mcp`.
- Configure an editor to launch `weavon lsp` over stdio for Markdown files.

## Driving it with verify-weavon

Preconditions:

- `WEAVON_BIN` points to a compiled `weavon` binary built with `+server`.
- `.claude/skills/verify/scripts/verify-weavon doctor` reports `"healthy": true`.

- **Run MCP suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive mcp`. The driver runs a complete stdio session (`initialize`, `notifications/initialized`, `tools/list`, `tools/call` for `convert` and `lint`), launches an isolated `mcp --http` server with `--token`, confirms HTTP 401 without a token, confirms HTTP 200 with a bearer token and `Mcp-Session-Id`, and stops the HTTP server. All 4 checks report `PASS` and transcripts are saved in `<evidence-dir>/mcp/`.
- **Run LSP suite.** Execute `.claude/skills/verify/scripts/verify-weavon drive lsp`. The driver sends `Content-Length` framed `initialize`, `initialized`, `textDocument/didOpen`, `textDocument/documentSymbol`, `shutdown`, and `exit`. All 4 checks report `PASS`, confirming diagnostics `W001` and `W002`, symbol `Top`, and exit code 0, with the transcript saved in `<evidence-dir>/lsp/lsp-transcript.json`.
- **Manual MCP HTTP launch.** Run `.claude/skills/verify/scripts/verify-weavon launch --service mcp-http --token my-secret`, query the printed `url`, and run `cleanup` when finished.

## Gotchas

- `weavon mcp` uses newline-delimited JSON-RPC on stdio, while `weavon lsp` uses HTTP-style `Content-Length: N\r\n\r\n` framing. Mixing the two framings causes hangs or parse errors.
- Streamable HTTP MCP requests should include `Accept: application/json, text/event-stream` and pass the returned `Mcp-Session-Id` header on follow-up `tools/call` requests.
- `weavon lsp` sends `textDocument/publishDiagnostics` asynchronously right after `textDocument/didOpen`. Read that notification before waiting for the reply to a subsequent request, or dispatch incoming messages by `id` vs `method`.
