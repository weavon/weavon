### Added

- `--compat=pandoc-3.15` selects compat mode. `pandoc-3.14` and `pandoc-3.13` stay as aliases. The Rust library has `CompatMode::Pandoc` and `CompatMode::Pandoc3_15`, the C library has `WEAVON_MODE_COMPAT_PANDOC`, and the Python package has `CompatMode.PANDOC` and `CompatMode.PANDOC_3_15`.
- `weavon_ast::PANDOC_API_VERSION` gives the API version of the document model, and `weavon_ast::OrderedMap` is a map that keeps the order of its keys.

### Changed

- JSON output, JSON filters and Lua filters now give API version 1.24, as Pandoc 3.15 does. The JSON reader accepts versions 1.23 and 1.24. `--filter-api=1.24` names the default version of JSON filters, and `1.23` stays as an alias.
- Metadata keeps the order of the source in JSON, native and Markdown output, in templates, and in Lua filters. The order was alphabetical before.
- `Meta`, `MetaValue::MetaMap` and the template `Context` hold an `OrderedMap` in place of a `BTreeMap`. Code that builds them from a `BTreeMap` can use `.into()`.
- The JSON reader takes the last value of a repeated key and gives the error messages of Pandoc.
- When `--citation-abbreviations` occurs more than once, the last file applies.
- DOCX and PPTX output write the document properties in the order of Pandoc, and `category` is a core property.
- The resolution of a PNG image is rounded to the nearest number of dots per inch. The fraction was dropped before.

### Deprecated

- `weavon_ast::API_VERSION` keeps its old value. Use `weavon_ast::PANDOC_API_VERSION`.
