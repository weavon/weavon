### Added

- Read the `siunitx` commands for units, quantities, angles, lists and ranges in math.
- The C header has the constant `WEAVON_MODE_COMPAT_PANDOC_3_15`.

### Fixed

- Put Hebrew and Arabic text in PDF math in the correct order, also with digits and Latin letters.
- Keep a symbol as text in a PDF when a color font also has it as an emoji.
- Give a warning for Syriac, N'Ko, Adlam, Mongolian, Balinese, Javanese and Chakma text in a PDF, because the letters do not join.
