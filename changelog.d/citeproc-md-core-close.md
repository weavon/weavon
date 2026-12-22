### Added

- Give the Balochi (`bal-PK`) and Brahui (`brh-PK`) locales of the Cargo feature `full-csl-locales` all the terms of a full locale. No native speaker has examined these terms yet.

### Fixed

- Read a Markdown citation group as one text, so that a semicolon in a quotation, code, math, a link or a nested bracket does not split the group.
- Read a locator on the line after an author-in-text citation, and keep the space before a locator in the text of the citation.
- Read a citation key with paired braces, and read a citation after an emphasis or an ellipsis.
- With `autolink_bare_uris`, end a URI before a bracket that has no partner in the URI.
- Read a CSL style whose document type declaration has an unclosed comment or instruction as Pandoc reads it.
- With `--citeproc`, print the `year` of a BibTeX or BibLaTeX entry that is no date, for example `in press` or the range `1996_2004`, as Pandoc prints it.
