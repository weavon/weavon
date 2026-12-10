### Fixed

- The DOCX reader keeps a `Definition Term` or `Definition` paragraph with no partner as a Div with the class `Definition-Term` or `Definition`, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does. Before, it wrote a plain paragraph or a definition list entry with no definition.
- With `+empty_paragraphs`, the DOCX reader drops the empty paragraphs at the start of the body, as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does.
