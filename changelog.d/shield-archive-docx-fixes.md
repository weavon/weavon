### Fixed

- In compat mode, refuse a DOCX, ODT, EPUB, or PPTX file when a central directory entry of its ZIP archive needs a ZIP version above 2.0, as Pandoc does. The message is `This archive requires zip >= 2.0 to extract.` When an archive has more than one fault, the reader now reports the fault that Pandoc reports.
- Stop a conversion to DOCX soon after a cancel or a deadline while the writer fills the template and compresses the parts. Before, a cancel of a large Markdown to DOCX conversion waited until the writer had compressed all of `word/document.xml`.
- Write a DOCX file with many links in time that grows linearly with the number of links. Before, each link searched all earlier link targets.
- Build the `weavon` crate and its tests with `--no-default-features` and no warning.

### Added

- `weavon-archive` adds `ArchiveWriter::write_deflated_checked`. It calls a check of the caller while it compresses an entry, and it drops the entry when the check fails.

### Changed

- `weavon_archive::zip::Malformed` is now `#[non_exhaustive]` and has the new variant `VersionNeeded`.
