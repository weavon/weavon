### Fixed

- Two MCP `edit` calls with `in_place` at the same time no longer replace the change of each other. One call writes the file, and the other call gets `E_ADDRESS_STALE`.
- The MCP tool `check` refuses an unknown `from` format for each value of `checks`, and reads a `from` format with extension changes such as `docx+styles`.
