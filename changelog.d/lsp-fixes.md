### Fixed

- The language server reads each bibliography file in one pass, also when an entry has no closing brace.
- The language server sends no message after a change or a save of a document that is not open.
- The language server reads a document in Org, reStructuredText, AsciiDoc, MediaWiki or Djot when a line starts with a letter outside ASCII, for example `É`.
- A rename in the language server keeps the values of attributes, and changes an identifier from `id=name`.
