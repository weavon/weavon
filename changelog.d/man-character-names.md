### Fixed

- Read more groff character names in man and mdoc, including `\[lB]`, `\[rB]` and `\(:o`.
- Read `\C'name'` escapes from the man writer. Native mode keeps malformed escapes as text. Pandoc mode reports a parse error.
