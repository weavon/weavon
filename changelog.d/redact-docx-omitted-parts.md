### Fixed

- `weavon redact` counts the comments and tracked changes of a DOCX input in `Comments and change markers`, and reports the headers, footers, and custom XML parts that the rebuilt output omits. Without `--report`, it prints a warning when it omits such parts.
