### Changed

- Loss reports count recorded events. Version 2 of the JSON report gives the highest recorded severity or `no_recorded_events`.
- Native PPTX exports omit speaker notes and hidden slides. Use `-f pptx+x_notes` or `-f pptx+x_hidden` to include them.
- Python and Node conversions stop when PDF fonts lack characters. Use the calls that return diagnostics for a preview.

### Fixed

- Redaction errors name unmatched `--term` arguments in text output.
- Report incomplete text extraction for unread PDF pages and skipped document bodies. Strict conversion stops before writing empty output.
