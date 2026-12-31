### Fixed

- Recover body text after an unclosed braced argument on an unknown LaTeX command and scope `\endinput` to the active included file so following sections stay intact.
- Emit a `W_LATEX_CONTENT_SKIPPED` warning in native mode when an unknown LaTeX command skips substantive body text, causing `--fail-if-warnings` to refuse writing output while keeping comment-only files valid.

### Added

- Report `completeness`, `missing_pages`, `missing_sections`, and `intentional_omissions` in `weavon extract --format=json` and `weavon read --json`, separating genuinely empty documents, intentional omissions such as excluded speaker notes, token-budget truncation, and unreadable or missing pages and sections.
- Name affected page numbers in `weavon index` failure reports for scanned or truncated PDF pages.
