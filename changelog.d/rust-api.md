### Changed

- Use `CompatMode::Pandoc` for every Pandoc compatibility mode in Rust. The command line still accepts the versioned names.
- Use `SpanTable` for node positions and get file IDs from `SourceMap`.
- Build template values with `TemplateDoc` and access Office source data through methods on `Context` and `OfficeShadow`.
- See the [Rust upgrade guide](docs/UPGRADE-0.4.md) for the new import paths and the replacement of each removed function.

### Removed

- Remove the deprecated Rust functions `Error::uncaught_io`, `weavon_docx::word_fonts` and `weavon_layout::set_skip_drop_on_exit`, and the array `weavon_ast::API_VERSION`.

### Fixed

- Use the last definition of a repeated Word style when laying out a DOCX document.
