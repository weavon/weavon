### Fixed

- On Windows, each MCP tool that reads a file now waits for a file that another program reads or replaces, for about half a second. Before, only `edit` waited, and `read`, `find`, `inspect` and `check` reported `permission denied` at once. A `find` in a folder waits for about half a second in total.
