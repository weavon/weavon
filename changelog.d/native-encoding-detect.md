### Added

- Native mode detects the encoding of each text input and each `x_include` file. It reads UTF-8, UTF-16, and UTF-32 with a byte order mark, and UTF-16 without one. Bytes that are not UTF-8 read as Windows-1252 with the warning `W_NOT_UTF8_ENCODED`, so curly quotes, dashes, and the euro sign stay correct. Bytes that break the encoding of their byte order mark stop the conversion with the byte offset. Compat mode keeps the Latin-1 fallback of Pandoc.
