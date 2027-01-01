### Added

- Native HTML to PDF conversions now apply `<style>` blocks from `<head>` and `<body>` in document order before explicit `--css` overrides, evaluate `media` attributes for print output, and report unsupported rules or properties through `W_PDF_CSS_IGNORED`.
- Embedded PDF table rendering now applies CSS cell padding, cell borders, cell and row text alignment, and table display and margin rules.
