### Added

- The WebAssembly module, the Node.js package and the Python package take `readFile` and `fetch` callbacks (`read_file` and `fetch` in Python). Without a callback, a conversion has no access to files or to the network.
- The three packages run a function of the host language or a WebAssembly filter as a document filter. A Lua filter needs the native addon or the native extension, and the WebAssembly module gives an error for it.
- The three packages take a template, a reference document, a bibliography, a citation style, and the other options of a conversion. The `weavon.compat` module of Python takes them as Pandoc options.
- `edit` changes the text of a document at an address in the three packages.
- The Node.js and Python packages read and write each format of the program, and `formats` lists the names.
- A call takes a cancel token and a time limit. In Node.js without the native addon, such a call runs in a worker thread.
- `createWeavonOnDemand` starts with a small WebAssembly module and loads the complete module on the first call that needs it.
- A Python wheel that you build from the repository contains the native extension.

### Changed

- The WebAssembly module makes a new instance after an internal error, so the next call works.

### Fixed

- `Document.parse` of the Node.js addon takes the same options as the WebAssembly module.
- An error of a `progress` callback does not change the `CancelToken` of the caller.
- `Document.toFormat` and `Document.to_format` write the metadata of a standalone `native`, `xml` or `llm-markdown` output.
- A `SOURCE_DATE_EPOCH` option gives a standalone LaTeX output its trailer identifier.
- `formatsAsync` works without an argument on the WebAssembly module.
- A stopped call on a Python `Document` releases the document.
