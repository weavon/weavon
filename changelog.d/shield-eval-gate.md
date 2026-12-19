### Fixed

- The injection check no longer reports benign text that CSS hides, such as the preview line of a newsletter. A clean document gets no finding.
- The injection check finds more ways to tell an AI model to drop its instructions, such as text that sets aside the rules of the operator, text that calls the earlier rules a test, and text that addresses the language model by name.
- The injection check reads hidden HTML elements that are next to each other as one text, and it reads a `<dialog>` without `open` as hidden.
- The injection check reads unused reStructuredText substitutions, AsciiDoc blocks of a condition that is false, Org subtrees with the `noexport` tag, and LaTeX macros that the document never uses as hidden text. It scans the HTML of a reStructuredText `raw` block as HTML.
- The injection check reads LaTeX escapes such as `\_` in hidden text as the characters that LaTeX prints.
- The injection check reads the input and error messages of XLSX data validation, and it reads PDF text below 3 points as invisible.
