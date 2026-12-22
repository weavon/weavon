### Fixed

- Break the line at a `w:br` outside a run when native mode reads a Word file. Weavon dropped the break and joined the two parts of the text.
- Read text and list labels in Symbol, Wingdings, Wingdings 2, Wingdings 3, and Webdings as the Unicode symbols that Word shows. A PDF of a Word file showed `?` for many of them.
- Match the symbols and the list bullets of Pandoc for these fonts in compat mode.
