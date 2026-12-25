### Fixed

- The program gives the deprecation warning for `markdown_github` one time, before it opens the input, as Pandoc does.
- Standalone XML output ends with a line feed, as in Pandoc.
- The program reads the files of `--syntax-definition` one time when the document has no code to highlight.
