### Fixed

- `weavon pdf redact` writes one total advance for each run of removed glyphs, so the widths of the removed glyphs no longer tell the removed text.
- `weavon pdf redact` keeps font programs and CID maps, so a CJK term no longer damages a subset font that other text uses.
- `weavon pdf fill` draws a value outside WinAnsi in an embedded font from Arimo or an installed font pack. When no font has a glyph for each character, the fill stops with an error and writes no file. It no longer writes `?`.
- `weavon redact --verify` finds a term in a URL query where a `+` stands for each space.
- A DOCX or PPTX conversion and `weavon edit` refuse a ZIP entry name that is absolute, has a drive letter or a backslash, or has a `..` segment.
- `weavon edit set-cell --value 99` writes a number cell. Use `--type text` to keep the value as text. A cell edit also removes the stored result of each formula, so no program shows a stale result.
