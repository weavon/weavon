### Added

- The Rust library, the C ABI, the Python package, the Node.js package, the WebAssembly module and the MCP server take the addresses that `weavon grep` and `weavon read` use. `extract` and the MCP tool `read` give the section of a numbered heading or clause (`contract.docx#h4.2`), a slide or page (`deck.pptx#p3`), a block on it (`report.pdf#p14/b3`) and a cell range (`book.xlsx#Summary/A1:C4`). `inspect` lists these addresses, and a heading with a number that no other heading has also gets `section`.
- `inspect` and `extract` of the Rust library, the C ABI and the Python package and the MCP tools `inspect` and `read` read OpenDocument spreadsheets (`.ods`). The WebAssembly module, which the Node.js package uses for these calls, reads DOCX, PPTX, XLSX and ODS files when it is built with the Cargo feature `office`. The packaged module does not have this feature.
- The MCP tool `inspect` takes the address of a page, a section or a cell range and lists only its blocks.

### Changed

- The PDF, PPTX and XLSX blocks that `inspect` and the framework adapters give have addresses. `b1` on such a document is still an error, and the message now names the correct form.

### Fixed

- The MCP tools take `from` in each letter case and with extension changes for Base64 input, for example `DOCX` or `xlsx+east_asian_line_breaks`.
- The MCP tool `edit` refuses each PDF file. Before, it changed the bytes of a PDF file that had only ASCII characters.
