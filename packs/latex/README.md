# LaTeX files for the Weavon TeX engine

The files in this folder are LaTeX and PGF files for `crates/weavon-tex`. They have the MIT licence, and [`NOTICE.md`](NOTICE.md) names the sources of each file.

## The PGF driver

`pgfsys-weavon.def` is the part of PGF that writes a picture for one output format. PGF and TikZ use it when `\pgfsysdriver` has its name before PGF loads:

```latex
\def\pgfsysdriver{pgfsys-weavon.def}
\documentclass{article}
\usepackage{tikz}
```

The driver writes each operation in a `\special`, and `weavon-tex` changes the operations into typed paths, colors, transformations, clips, patterns and shadings.

| Part of the PGF system layer | State |
| --- | --- |
| Paths, lines, fills, clips and scopes | Complete |
| Colors in the models `rgb`, `cmy`, `cmyk` and `gray` | Complete |
| Opacity of lines and fills | Complete |
| Patterns | Complete. The place of the first tile is one inch from the left edge and one inch from the top edge of the page. |
| Horizontal, vertical and radial shadings | Complete. All colors change to `rgb`. |
| Functional shadings, blend modes, transparency groups and marked positions | Not supported. PGF gives a warning. |
| Fadings and animations | Not supported. They have no effect. |

`crates/weavon-tex/tools/draw.py` compares the documents in `crates/weavon-tex/tests/drawings/` with the output of `pdflatex`.
