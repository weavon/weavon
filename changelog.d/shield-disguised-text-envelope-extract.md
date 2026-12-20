### Changed

- `weavon check --checks injection` and its alias `weavon scan` now read an instruction to an AI model in more forms of text. They read quoted text that is a command, letters that look like Latin letters, letters with separators between them, text in adjacent HTML comments, escaped text in CSS, and text in base32, in percent-encoding, and in base64 with spaces.
- The check also reports more invisible characters, more PDF actions, comments in PDF object streams, and the theme colors of a DOCX file. It gives `W_SHIELD_INCOMPLETE` when a PDF font does not map the characters of a page to Unicode.

### Fixed

- `--envelope` now also checks the bibliography files and the citation style that `--citeproc` reads. The `verdict`, `complete` and `findings` values cover these files.
- `weavon extract --format chunks` now rejects `--max-tokens 0` and an `--overlap` that is not smaller than `--max-tokens`. The command exits with code 6, as `weavon chunk` does.
