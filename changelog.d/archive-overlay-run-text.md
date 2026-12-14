### Added

- `weavon-archive` adds `RawEntry`, `Archive::raw_entry`, `Archive::raw_entries`, and `ArchiveWriter::copy_raw`. They copy a ZIP entry byte for byte.
- `weavon-archive` adds `zip::ArchiveOverlay`. It replaces, adds, or removes the entries of a DOCX, PPTX, XLSX, ODT, or EPUB package within the archive limits, and copies each other entry byte for byte.
- `weavon-archive` adds `xml::Splices`, a set of byte-range edits that do not overlap.
- `weavon-archive` adds the `ooxml` module. `extract_run_text` reads the text of Word and DrawingML runs. `RunText::plan_replace` replaces text that can cross run boundaries and edits only the runs that the text is in.
