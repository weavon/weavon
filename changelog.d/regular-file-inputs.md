### Fixed

- A command that reads a document refuses a device and a named pipe without a writer, and the message says that the input is not a regular file. `/dev/null`, `/dev/stdin`, a process substitution, and a named pipe with a writer still work.
