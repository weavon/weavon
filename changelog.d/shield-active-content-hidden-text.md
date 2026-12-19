### Changed

- `weavon check --checks injection` gives an error, and exit code 1, for each active content finding in HTML, EPUB and PDF input. Scripts, event handlers, `javascript:` links, scripted EPUB pages and the PDF `SubmitForm`, `GoToR` and `ImportData` actions were warnings before.
- `--envelope` on `weavon convert`, `weavon extract` and `weavon chunk` now scans the input. The open line gives the real `verdict`, `complete` and `findings` values of the scan.

### Fixed

- The injection check finds an instruction in a hidden channel when it is written with spaced letters, split by hyphens, in ROT13 or reversed.
- The injection check gives a note for text that CSS hides from a person, and a warning for a visible sentence that starts by telling an AI model to ignore its instructions.
- The injection check finds a visible instruction that puts private data in the address of a Markdown image.
- A finding message no longer ends with two periods when the excerpt ends with a period.
