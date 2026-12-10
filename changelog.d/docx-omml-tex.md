### Fixed

- The DOCX reader writes the TeX of a Word equation as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes it. This covers the spaces around signs, function names, styled runs, plain text runs, accents, delimiters, fractions, scripts, limits, matrices, equation arrays and the TeX name of each character. `tools/math-parity/omml_diff.py` compares 1,871 equations with Pandoc.
