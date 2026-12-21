### Fixed

- `weavon pdf redact` keeps the character maps of the fonts when the term is also a word of the map syntax, for example `range`. Text search and text extraction continue to work. It removes the term from the comments, the strings, and the longer mappings of a map.
- `weavon pdf verify-redaction` reads the page text of each earlier revision with its fonts. It lists replaced page content that no revision shows as not checked.
- `weavon pdf redact` and `weavon pdf verify-redaction` read XMP metadata in UTF-16 and UTF-32, and strings and streams in UTF-16LE.
- `weavon pdf redact` renames each destination that holds the term, and each PDF name that holds the term and needs an escape, for example `/Jane#20Roe`. `weavon pdf verify-redaction` reads the names of each object.
- `weavon pdf redact` and `weavon pdf verify-redaction` read the comments and the application data of JPEG images behind other filters. The redaction removes each segment that holds the term. It stops when another image format holds the term.
- `weavon pdf redact` and `weavon pdf verify-redaction` read the text in tiling patterns and soft masks, and terms with accents in text with one byte for each character. A second redaction of a file keeps each changed name unique.
