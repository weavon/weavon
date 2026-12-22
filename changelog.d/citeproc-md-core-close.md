### Added

- Give the Balochi (`bal-PK`) and Brahui (`brh-PK`) locales of the Cargo feature `full-csl-locales` all the terms of a full locale. No native speaker has examined these terms yet.

### Fixed

- Read a Markdown citation group as one text, so that a semicolon in a quotation, code, math, a link or a nested bracket does not split the group.
- Read a locator on the line after an author-in-text citation, and keep the space before a locator in the text of the citation.
- Read a citation key with paired braces, and read a citation after an emphasis or an ellipsis.
- With `autolink_bare_uris`, end a URI at the same bracket, punctuation mark or Unicode symbol as Pandoc.
- Read a citation in each level of deeply nested citation groups, and apply the limit on expanded text to nested author-in-text citations.
- Read link destinations, link titles, nested brackets, open emphasis and citation groups in less time.
- Join the text in an emphasis that opens with three marks and closes with one or two, for example `***a]*`, as Pandoc does.
- Read a CSL style whose document type declaration has a comment or an instruction as Pandoc reads it.
- With `--citeproc`, print the `year` of a BibTeX or BibLaTeX entry that is no date, for example `in press`, the range `1996_2004` or an empty text, as Pandoc prints it.
- Read an empty date field of a BibTeX or BibLaTeX entry, for example `date = {}`, as an empty date and not as a missing field, as Pandoc does.
