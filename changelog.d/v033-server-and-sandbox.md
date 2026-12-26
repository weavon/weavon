### Fixed

- `weavon server` and `weavon mcp --http` answer `/healthz` also while other clients send their requests slowly or not at all. `weavon mcp --http` needs no token for this request.
- `weavon mcp --http` returns HTTP 405 for `POST /healthz` even when the request has a body.
- `weavon mcp --http` answers a web page of a different local port with the status 403.
- `weavon server` and `weavon mcp --http` give the status 400, 417, 431 or 501 for a request that they cannot read.
- `weavon lsp` gives an error for a request before `initialize`, and for a position or a range that is not valid.
- With `--sandbox`, citation files and links in the media folder, the build folder and the diagram cache stay inside the permitted folders. The error for such a file does not show its content.
- With `--sandbox`, a DOCX output with an SVG image does not start `rsvg-convert`.
- `--extract-media` does not overwrite an input file, a configuration file or a file outside the media folder. In native mode, it also keeps each file that already exists.
- The memory limit of `--sandbox` also applies to the functions of Weavon that a Lua filter calls, and a Lua filter cannot leave code that runs in the next conversion.
- An EPUB chapter, a DOCX note and a DOCX link that expand to a very large document stop with an error at the memory limit.
- `weavon merge` refuses a field value that adds a folder to the output name, and a name that Windows reserves, for example `CON`.
