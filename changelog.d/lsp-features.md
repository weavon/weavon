### Added

- The language server accepts incremental text changes, so an editor sends only the changed part of a document.
- The language server renames heading identifiers, labels, citation keys and footnotes, together with each use in the workspace. It gives an error when the target or the new name is not valid.
- The language server gives folding ranges, semantic tokens and workspace symbols.
- The language server shows inlay hints for the author and the year of a citation, the start of a footnote, and a link to an identifier that its file does not have.
- The formatting request of the language server also works for reStructuredText, Org, Djot, AsciiDoc, CommonMark and GitHub Markdown. A document that the writer cannot keep in full stays as it is.
- Definitions, references and hover of the language server find identifiers and bibliography keys in the workspace files that no editor opened.

### Changed

- The language server takes the bibliography files of a document from its metadata, as the converter does.
