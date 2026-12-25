# LaTeX files for the Weavon TeX engine

The files in this folder are LaTeX and PGF files for `crates/weavon-tex`. They have the MIT licence, and [`NOTICE.md`](NOTICE.md) names the sources of each file.

## The PGF driver

`pgfsys-weavon.def` is the part of PGF that writes a picture for one output format. PGF and TikZ use it when `\pgfsysdriver` has its name before PGF loads:

```latex
\def\pgfsysdriver{pgfsys-weavon.def}
\documentclass{article}
\usepackage{tikz}
```

The driver writes each operation in a `\special`, and `weavon-tex` changes the operations into typed paths, colors, transformations, clips, patterns and shadings. The driver works in the DVI mode and in the PDF mode, where `\pdfoutput` is 1. In the PDF mode, a document can also use `pgfsys-pdftex.def`, which is the default of PGF.

| Part of the PGF system layer | State |
| --- | --- |
| Paths, lines, fills, clips and scopes | Complete |
| Colors in the models `rgb`, `cmy`, `cmyk` and `gray` | Complete |
| Opacity of lines and fills | Complete |
| Patterns | Complete. The place of the first tile is one inch from the left edge and one inch from the top edge of the page. |
| Horizontal, vertical and radial shadings | Complete. All colors change to `rgb`. |
| Marked positions, for example for the option `remember picture` | Complete. A document needs two runs, and the second run reads the `.aux` file of the first run. |
| Functional shadings, blend modes and transparency groups | Not supported. PGF gives a warning. |
| Fadings and animations | Not supported. They have no effect. |

`crates/weavon-tex/tools/draw.py` compares the documents in `crates/weavon-tex/tests/drawings/` with the output of `pdflatex`.

## The packages in `shims/`

Many papers load packages that have only the GPL licence, so Weavon does not contain these packages. The folder `shims/` has seven packages with the same names and the MIT licence. Put the folder before the other folders in the file search, and a document loads them with its normal `\usepackage` commands.

| Package | Commands |
| --- | --- |
| `comment` | The environment `comment`, `\includecomment`, `\excludecomment`, `\specialcomment`, `\generalcomment`, `\processcomment`, `\ProcessCutFile` and `\CommentCutFile` |
| `nicefrac` | `\nicefrac` and the options `nice` and `ugly` |
| `units` | `\unit`, `\unitfrac`, `\nicefrac` and the options `tight`, `loose`, `nice` and `ugly` |
| `mathrsfs` | `\mathscr`, with the fonts `eusm` when the fonts `rsfs` are not available |
| `CJK` | The environments `CJK` and `CJK*`, `\CJKfamily`, `\CJKglue`, `\CJKtilde`, `\standardtilde`, `\nbs`, `\CJKkern`, `\CJKchar`, `\Unicode`, `\CJKspace`, `\CJKnospace`, `\CJKbold`, `\CJKnormal`, `\CJKhangulchar`, `\CJKlatinchar`, `\CJKCJKchar` and `\CJKenc` |
| `CJKutf8` | The commands of `CJK` |
| `xy` | `\xymatrix` and its setup, `\ar`, `\xy` and the environment `xy` with positions, objects, connections, curves and frames, `\newdir`, `\txt`, `\save`, `\restore`, `\entrymodifiers`, `\everyentry`, `\SelectTips` and `\UseTips`. The files `weavon-xyarrows.sty` and `weavon-xymatrix.sty` belong to this package. |

The packages have these limits:

- `CJK` and `CJKutf8` read UTF-8 only. A character has a square as its box, and the page has its code point and not a glyph, so the names of the fonts have no effect. All characters have the same height. `\CJKcaption` gives a warning.
- `xy` gives a warning for the options `poly`, `knot`, `graph`, `arc`, `2cell`, `web`, `barr` and `v2`, for a curve with more than two control points, for a part of a circle, and for a name of a tip or a line that it does not know. It gives an error for an arrow with turns and for the actions of a path. It does not define `\xygraph` and the other commands of these options.
- A matrix of `xy` that has a direction such as `@dr` and entries of different sizes can have distances that differ by 2pt from the original package.

`crates/weavon-tex/tools/latex.py` compares the documents in `crates/weavon-tex/tests/shims/` with the output of `latex` and the original packages.
