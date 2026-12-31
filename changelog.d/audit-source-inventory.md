### Added

- Loss reports now include an independent source inventory with five explicit states (`kept`, `changed`, `omitted_on_purpose`, `lost`, and `not_checked`) verified against the written output bytes.
- Native conversions accept `--fail-on` with `--loss-report` and `--loss-report-file`, and `--fail-on any` exits with status 1 when source content is lost or left unchecked, including unverified PDF page layout and unrecognized package parts.

### Fixed

- DOCX readers in native mode and Office loss scanners now resolve XML elements and attributes by their active namespace URI rather than by prefix spelling, keeping comments and tracked changes visible when prefixes are renamed.
- Missing DOCX and ODT headers and footers now appear as `lost` in loss reports instead of passing silently.
