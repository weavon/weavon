### Fixed

- `weavon mcp` picks the input format as the command line does: the `from` argument first, then the file extension, then the content. A text file named `.docx` no longer converts as Markdown.
- The library functions `convert_bytes` and `read_bytes` use the same rule in native mode, so the file extension of `source_name` counts.
- A legacy binary Office file (`.doc`, `.xls`, `.ppt`) gets a refusal that names the file type and the program that saves it in a format that Weavon reads. In native mode, a `.doc` file that holds HTML or RTF converts.
- Compat mode maps the extensions `.doc`, `.xls`, `.odp`, `.ods`, `.odf`, `.djvu`, `.zip` and `.lhs` as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does, and treats `.0` as an unknown extension. The input and output errors for the format `doc` match.
