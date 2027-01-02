### Added

- Support CSS `orphans` and `widows` on paragraphs, `break-before: avoid`, and `tr { break-inside: auto | avoid }` in embedded PDF output.
- Report `margin-break` as unsupported CSS with `W_PDF_CSS_IGNORED` while keeping the native page-top margin discard behavior.

### Fixed

- Keep flex rows and multi-column sections paginating across pages with their `break-inside: avoid` blocks moved to the next page or column when they fit.
