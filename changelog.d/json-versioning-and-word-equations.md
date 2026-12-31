### Changed

- Add additive `schema`, `schema_version`, and `status` fields across native JSON responses (`inspect`, `doctor`, `extract`, `read`, `check`, `redact`, `build`, `merge`, `index`, `diff --matrix`, `pdf info`, `pdf forms`, and JSON error records) while leaving Pandoc AST JSON and NDJSON streams unchanged.
- Emit distinct machine-readable error codes (`E_NO_MATCH`, `E_AMBIGUOUS`, `E_ADDRESS_STALE`, and `E_PARTIAL`) for missing, ambiguous, stale, and incomplete native operations.
- Qualify compatibility mode parity in the Python, Node.js, and conformance documentation by reporting exact-byte, order-independent JSON data, and archive-content parity separately.

### Fixed

- Match <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> output for Word OMML equations across plain upright runs (`m:sty="p"`), decimal script bases, empty delimiters, arrows and slash fences, prescripts, underbrace and overbrace group characters, omitted limits and radical degrees, normal-text escapes, and styled alignment tabs.
