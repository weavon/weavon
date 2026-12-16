### Added

- Native mode detects the encoding of each text input, each `x_include` file, and each `x_charts` data source. It reads UTF-8, UTF-16, and UTF-32 with a byte order mark, and UTF-16 without one. Bytes that are not UTF-8 read as Windows-1252 with the warning `W_NOT_UTF8_ENCODED`, so curly quotes, dashes, and the euro sign stay correct. Bytes that break the encoding of their byte order mark stop the conversion with the byte offset. Bytes that are not UTF-8 and have a zero byte or the header of a binary file, such as PNG, gzip, or ELF, stop the conversion as binary data. Standard input in UTF-16 or UTF-32 gets its format from its text. Compat mode keeps the Latin-1 fallback of Pandoc.

### Fixed

- `--quiet` with `--diagnostics` now keeps only the errors.
