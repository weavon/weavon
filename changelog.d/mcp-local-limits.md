### Fixed

- `weavon mcp` converts a long DOCX file that it refused before with "DOCX XML DOM allocation exceeded limit". The XML limit is now a memory budget for each document, `Limits::max_xml_memory`, and not a node count for each part. A reader charges each XML element, attribute and text node at its size in memory, and all parts of one document share the budget. The budget is 1 GiB on the command line, 16 MiB in `weavon server` and 4 times `--max-input` in `weavon mcp`.
- `weavon mcp` sends a response that is larger than 16 MiB. The response limit is now 12 times `--max-input` and 1 MiB, so a response holds an output of the largest size.
- The `resolve_citations` tool of `weavon mcp` refuses an inline `bibliography` that is larger than the input limit, as the other tools refuse a larger document.
- A DOCX file whose styles, numbering, notes, comments or relationships go past the XML budget gets the budget refusal. Before, Weavon left out that part without a message.
- `weavon mcp` reads a password-protected DOCX, PPTX, XLSX, ODT or EPUB file with the reader of its extension when the call has no `from`. Before, it read the file as Markdown and refused it as binary data, and now it says that the file is encrypted.

### Added

- `weavon mcp --max-input MIB` sets the largest input document in mebibytes, for a file path and for inline input. The default value is 64. The output limit is 2 times this value, and a package can unpack to 4 times this value. A message can be 6 times this value and 1 MiB, and a larger message gets an error reply. The library gives this profile as `Limits::local_server`.
