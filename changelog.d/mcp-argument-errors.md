### Fixed

- The MCP server now says that a path is outside the workspace root, with the fix `--root DIR`, when a tool call names a file outside `--root`. It refuses a tool call that gives both `path` and `input`. The schema of each integer argument now has a minimum of 0, and the refusal of a negative value says that the argument must be an integer of 0 or more.
