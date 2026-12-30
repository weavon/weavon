### Fixed

- Do not link a bare URI or an e-mail address in the label of a Markdown link when `autolink_bare_uris` is on, as Pandoc does. `[https://example.org](https://example.org)` gave a link in a link in `markdown_github`.
- Do not link a bare URI directly before a raw `</a>` tag, so `<a href="x">https://example.org</a>` keeps one HTML link.
