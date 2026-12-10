### Fixed

- In compat mode, the DOCX reader reads `word/styles.xml`, `word/numbering.xml`, `word/footnotes.xml`, `word/endnotes.xml` and `word/comments.xml` at these paths, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. Notes keep their text when `word/_rels/document.xml.rels` is missing or broken.
- In compat mode, the DOCX reader takes the relationships of the main part from `word/_rels/` and resolves their targets against `word/`, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does.
- In compat mode, a `w:hyperlink` whose relationship is missing stays a link with an empty target, `w:anchor=""` gives the target `#`, and a `w:hyperlink` with neither attribute is dropped, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- In compat mode with `--track-changes=all`, the DOCX reader keeps the `comment-end` span of a comment that has no definition, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does.
