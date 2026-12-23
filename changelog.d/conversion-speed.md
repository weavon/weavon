### Changed

- Start a conversion with less work. The program reads its option names without the compressed lookup tables, and it decompresses the embedded templates, the locales and the MIME types faster.
- Read CommonMark and HTML faster, write JSON faster, and use fewer instructions for each memory allocation.
