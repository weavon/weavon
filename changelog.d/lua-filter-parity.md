### Changed

- Lua filters that change elements in place use less processor time, mostly in deeply nested documents.

### Fixed

- An argument error of a `pandoc.List` function now names the function and the line of the filter, as in Pandoc.
- The traceback of a filter that sets a read-only property, or that sets an attribute to a wrong value, now has the frames that Pandoc shows.
- In Lua filters, `element:walk()` without a filter returns the element.
- `pandoc.walk_block` and `pandoc.walk_inline` accept the same values as Pandoc, for example a string or a list of inlines.
- When a filter function inside `walk` returns a wrong value, the error is a `PandocError` object, as in Pandoc.
- `pandoc.template.default()` without a format uses the global `FORMAT`.
- `pandoc.json.encode` checks the result of a `__tojson` metamethod and writes it in the normal form of Pandoc. Its errors tell where the wrong value is.
- `pandoc.WriterOptions` fills in the default URL when `html_math_method` is `mathjax`, `katex` or `webtex` without a URL.
- In restricted and sandboxed mode, `pandoc.List` keeps a protected metatable and gives the error of `setmetatable`.
- In restricted and sandboxed mode, an argument error of a `pandoc.List` function also names the function when `pcall` starts it.
- The `..` operator of a `pandoc.List` reads the length of each list one time, before it copies the items, as in Pandoc.
- The `pandoc.List` functions `find`, `find_if` and `includes` accept each start position.
- `pandoc.json.encode` counts its working memory and the digits that it writes toward the limits of a filter.
