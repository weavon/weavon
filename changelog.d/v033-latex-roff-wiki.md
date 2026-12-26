### Fixed

- Read `\resizebox`, `\scalebox`, `\rotatebox` and `adjustbox` with block content in LaTeX, and keep the content of `\csname` groups, rules and centered lines, as Pandoc 3.15 does.
- Read a LaTeX table with an unknown column type as Pandoc 3.15 does, and keep a URL with `&` in one cell.
- Read each language command of LaTeX that Pandoc 3.15 knows.
- Read `mdoc` functions on more than one line and the SYNOPSIS section, and keep the spacing mode of `.Sm` in them.
- Write `man` and `ms` tables with cells that span rows or columns, bold header cells, and rows with too many cells.
- Read a MediaWiki table row that starts with a comment or a template.
