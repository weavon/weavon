### Fixed

- A PDF that `weavon redact` or `weavon pdf redact` writes keeps PDF/UA-1. The boxes over the removed areas are artifacts, and a figure or a formula that loses its description gets the description `Redacted`.
- `weavon pdf redact --rect` also removes the description of a picture or a drawing that it removes.
- `weavon redact --term` and `weavon pdf redact --term` accept a term that is also in the license text of an embedded font. They remove the names of that font and keep its glyphs.
- `weavon redact` also finds a match in the form fields, the annotations, the marked content and the metadata of a PDF, and removes it from each of these places. It writes no file when a match remains.
- `weavon redact` and `weavon pdf redact` remove a term from each property list of the page content and from each name that is not a word of the PDF syntax, such as the name of an image or of a font.
- `weavon redact` and `weavon pdf redact` remove a date, a language or a typed XMP property when a part of it matches a term. The metadata stays valid.
