### Changed

- The `weavon` program is smaller. The tables of the line breaks, of the hyphenation, and of the legacy text encodings of Lua filters take less space. The output does not change.
- `weavon` writes a short PDF in a language with hyphenation patterns faster. It loads the patterns of the languages in the document only, and not the patterns of all languages.
