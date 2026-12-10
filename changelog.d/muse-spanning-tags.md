### Fixed

- In the Muse reader, `<verbatim>`, `<code>` and `<math>` run to their close tag across blank lines and blocks, and `<class>` runs to its close tag across lines, as in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
- In compat mode, a Muse `<verbatim>`, `<code>`, `<math>` or `<class>` tag without a close tag gives the parse error of Pandoc. Native mode keeps the tag as text.
- A Muse comment line or `<comment>` tag ends a paragraph.
