### Changed

- MCP lists eight tools. Use diff to compare documents and help to get fields and examples. Existing calls still work.
- MCP convert returns `E_BINARY` for binary output. Save the conversion with edit instead.
- MCP find rejects a zero limit. An unknown address returns a null fix.
- To replace a file through MCP, grant both `--allow-write` and `--allow-in-place` and send the source revision.
- The language server ignores stale edits, reports diagnostic versions and completes anchors and footnotes.

### Fixed

- The MCP HTTP listener stops promptly when you interrupt it.
