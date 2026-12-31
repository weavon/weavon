### Changed

- Native PDF conversion stops when fonts lack visible characters. Use `-V pdf-font=FILE` to supply a font or `--allow-missing-glyphs` for a preview. In Pandoc mode, missing characters in the TeX log give warnings unless you use `--fail-if-warnings`.
