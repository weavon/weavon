### Changed

- Add additive `schema`, `schema_version`, and `status` fields across native JSON responses (`inspect`, `inspect config`, `doctor`, `selftest`, `help`, `help licenses`, `extract`, `read`, `check`, `check access`, `check archive`, `redact`, `verify redaction`, `build`, `merge`, `index`, `grep`, `inspect --citations`, `diff --matrix`, `pdf info`, `pdf forms`, and JSON error records), reconcile `--help --json` schema names with emitted responses, and preserve Pandoc AST JSON, NDJSON streams, legacy integer versions, and legacy JSON arrays.
- Emit distinct machine-readable error codes (`E_NO_MATCH`, `E_AMBIGUOUS`, `E_ADDRESS_STALE`, and `E_PARTIAL`) across single edits, multi-operation `edit apply`, locator resolution, and partial folder reads in `grep` and `inspect --citations`.
- Document the conformance harness parity levels in `docs/ISSUES.md` by reporting exact-byte, order-independent JSON data, and archive-content parity separately.

### Fixed

- Match <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> output for Word OMML equations across plain upright runs (`m:sty="p"`), decimal script bases, empty delimiters, arrows and slash fences, prescripts, underbrace and overbrace group characters, omitted limits and radical degrees, normal-text escapes and Unicode spaces, and styled alignment tabs.
