### Changed

- `weavon pdf fill` draws the check mark of a check box that has no appearance as a line, so the mark needs no font.

### Fixed

- `weavon pdf fill` keeps PDF/A and PDF/UA-1 in a file that claims them. Each new value shows in an embedded font.
- `weavon pdf fill --flatten` keeps each value of a tagged form in a `Form` structure element with the role, the state and the name of the field.
- `weavon pdf fill --flatten` shows a password field as asterisks in an embedded font, and no character of the password stays in the file.
- A wrapped value in the font that `weavon pdf fill` adds shows a space between the words of a line.
- `--pdf-check` also checks the fonts of form fields and other annotations.
