### Added

- `weavon-tex` builds boxes, paragraphs, formulas, alignments and pages with the metrics of TeX fonts. `Engine::next_page` gives each page as a typed list of characters, rules and specials with their positions, which are the same as the positions of `etex`.
- `Engine::save_format` and `Engine::load_format` of `weavon-tex` save and load the state after a program such as `latex.ltx`, so a document does not have to run the LaTeX kernel first. A load checks the version, the digest and each value of the format.
