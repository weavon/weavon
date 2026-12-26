### Fixed

- Detect and redact PDF text across line-end hyphens, font ligatures, Unicode equivalent forms, tiling patterns, escaped XMP markup, and percent-encoded URIs while keeping unaffected drawings, surrounding XMP text, and numeric-prefix compound hyphens intact.
- Report matching PDF `--term` counts in `weavon redact -t pdf --report` for both `--dry-run` and written outputs when PDF redaction matches through Unicode case folding, line breaks, or hyphen normalization.
