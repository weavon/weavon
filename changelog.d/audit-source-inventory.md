### Added

- Loss reports include an independent source inventory with five explicit states (`kept`, `changed`, `omitted_on_purpose`, `lost`, and `not_checked`) verified against the written output bytes.
- Native conversions accept `--fail-on` with `--loss-report` and `--loss-report-file`, and `--fail-on any` exits with status 1 when source content is lost or left unchecked, including unverified PDF page layout and unrecognized package parts.

### Fixed

- DOCX readers in native mode and Office loss scanners resolve XML elements and attributes by active namespace URI instead of prefix spelling, so renamed prefixes keep comments and tracked changes visible.
- Missing DOCX and ODT headers and footers appear as `lost` in loss reports instead of passing silently.
