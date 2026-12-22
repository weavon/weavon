### Added

- `weavon-tex` builds boxes, paragraphs, formulas, alignments and pages with the metrics of TeX fonts. `Engine::next_page` gives each page as a typed list of characters, rules and specials with their positions, which are the same as the positions of `etex`.
- `Engine::save_format` and `Engine::load_format` of `weavon-tex` save and load the state after a program such as `latex.ltx`, so a document does not have to run the LaTeX kernel first. A load checks the version, the digest and each value of the format.
- The PGF driver `packs/latex/pgfsys-weavon.def` and the typed drawings of `weavon-tex` show the pictures of PGF and TikZ, with paths, colors, transformations, clips, patterns, shadings and opacity. A drawing also has the colors that the package `xcolor` names with its option `prologue`.
- The folder `packs/latex/shims` has the packages `comment`, `nicefrac`, `units`, `mathrsfs`, `CJK`, `CJKutf8` and `xy` with the MIT licence for `weavon-tex`. A document that loads one of these packages runs without the original package.
- `weavon-tex` has the commands of pdfTeX that the LaTeX package `microtype` needs, with characters in the margins of a line (`\pdfprotrudechars`), letter space (`\letterspacefont`), `\pdfmatch` and `\partokencontext`. The commands for font expansion have no effect.
- `weavon-tex` has `\pdfsavepos`, and the PGF driver uses it for the option `remember picture` of TikZ. A picture can thus use a node of a different picture and the corners of the page after two runs.
