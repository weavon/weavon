### Fixed

- A PDF that `weavon redact` or `weavon pdf redact` writes keeps PDF/UA-1. The boxes over the removed areas are artifacts, and a figure or a formula that loses its description gets the description `Redacted`.
- `weavon pdf redact --rect` also removes the description of a picture or a drawing that it removes.
- `weavon redact --term` and `weavon pdf redact --term` accept a term that is also in the license text of an embedded font. They remove the names of that font and keep its glyphs.
