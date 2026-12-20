### Fixed

- On Windows, the MCP `edit` tool with `in_place` waits for a file that another program reads or replaces, for about half a second, and no longer reports `permission denied` at once. It checks the SHA-256 again before each attempt.
