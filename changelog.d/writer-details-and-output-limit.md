### Fixed

- Keep adjacent strings apart in the XML writer, as Pandoc does.
- Write an image file name such as `logo@2x.png` as it is in Texinfo, and escape a comma in the code of an image text.
- Keep the `role` of links in the DocBook reader and the exact text of authors in the FB2 reader, as Pandoc does.
- Define the `raw-latex` role in a standalone reStructuredText page when raw TeX is only in the caption of a table.
- Respect the output size limit in the ANSI, BBCode, ConTeXt, ICML, Texinfo, XML, Typst, reStructuredText and wiki writers.
