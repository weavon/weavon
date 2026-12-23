### Fixed

- An edit in place in `weavon mcp` reads the source again after it writes the undo copy. When a different program changed the file before that read, or put a symbolic link in its place, Weavon refuses the edit and keeps the file of the other program.
- On Unix, an edit in place in `weavon mcp` syncs the folder after it writes the undo copy and after it replaces the file. When the permissions or the file system do not allow this sync, the edit continues without it.
- On Unix, `weavon mcp` refuses an edit in place when a symbolic link takes the place of the folder of the file before the edit replaces the file.
