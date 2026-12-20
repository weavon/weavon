### Fixed

- A command that reads a document refuses a device and a named pipe without a writer, and the message says that the input is not a regular file. `/dev/null`, `/dev/stdin`, a process substitution, and a named pipe with a writer still work.
- The Python adapters `WeavonLoader`, `WeavonReader`, and `WeavonMarkItDown` and the Node.js adapters `WeavonLoader` and `WeavonReader` read a path only when it names a regular file within the input limit.
- The methods of the Node.js `WeavonClient` refuse `timeoutMs` with the message of the top-level function, for example `timeoutMs needs convertAsync.` for `convert`.
