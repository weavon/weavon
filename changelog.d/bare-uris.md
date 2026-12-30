### Fixed

- End a bare URI in RST where Pandoc ends it. The link in `[http://example.org/x]` or `'http://example.org/x'` no longer takes in the closing bracket or quotation mark.
- Link a bare URI with any scheme that Pandoc knows, such as `ssh://` and `doi:`, in RST and in Markdown with `autolink_bare_uris`. RST linked nine schemes and Markdown linked eight.
- Escape the characters `<>|"{}[]^` and the grave accent in the target of a bare URI in RST, as Pandoc does.
