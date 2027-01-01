### Fixed

- Word drop-cap frames (`w:framePr` with `w:dropCap`) no longer apply the drop-cap font size to the merged body paragraph in PDF output, and explicit `w:dropCap="none"` overrides cancel inherited style drop caps.
- Word tables inherit Word's default 5.4 pt left and right cell margins when a file omits `w:tblCellMar`, honor `w:type="nil"` margin clears, `w:tblPrEx` row exceptions, and per-cell `w:tcMar` overrides, and clamp oversized horizontal and vertical cell margins against the cell width, available page height after repeated headers and footers, and exact row heights so cell text stays visible inside its cell and page bounds.
- Horizontal `<ruby>` annotations measure glyph ink bounds to clear both base glyphs and preceding-line descenders while keeping constant line pitch on 1.4x CJK lines.
- Wide Markdown pipe tables with uniform separator widths reclaim unused space above short columns' single-line natural widths using value-owned `ColSpecs` provenance across clones, Lua filters, and cached book builds, while explicit Markdown, HTML `<colgroup>` and `<col>`, and JSON AST column widths stay exact whenever column minimums fit.
