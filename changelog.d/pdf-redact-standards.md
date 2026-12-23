### Fixed

- A PDF that `weavon redact` or `weavon pdf redact` writes keeps PDF/UA-1. The boxes over the removed areas are artifacts, and a figure or a formula that loses its description gets the description `Redacted`.
- `weavon pdf redact --rect` also removes the description of a picture or a drawing that it removes.
- `weavon redact --term` and `weavon pdf redact --term` accept a term that is also in the license text of an embedded font. They remove the names of that font and keep its glyphs.
- `weavon redact` also finds a match in the form fields, the annotations, the marked content, the metadata, the names, the scripts, the XFA form, the attached text files and the comments of a PDF, and removes it from each of these places. It writes no file when a match remains, and it names each attached file that is not text.
- `weavon redact` and `weavon pdf redact` remove a term from each property list of the page content and from each name that is not a word of the PDF syntax, such as the name of an image or of a font.
- `weavon redact` and `weavon pdf redact` remove a date, a language or a typed XMP property when a part of it matches a term. The metadata stays valid.
- `weavon redact` removes the comments and the Exif, XMP, Photoshop and ICC segments of each JPEG image in a PDF. It also removes the comments and the metadata boxes of each JPEG 2000 image.
- `weavon redact --verify` and `weavon pdf verify-redaction` read each stream, name and comment of a PDF, and they read the XMP metadata with and without its comments.
- `weavon redact` and `weavon pdf redact` find a term in the XMP metadata when a comment divides it, and they remove each comment that holds a term.
- `weavon redact` and `weavon pdf redact` find a term in an XFA form or a rich text when a tag for bold, italic or another style divides it.
- `weavon redact` and `weavon pdf redact` give new names in one pass when many names of a PDF hold a term.
- `weavon redact` and `weavon pdf redact` read each part of a JPEG and of a JPEG 2000 image, also in an inline image. They write no file when a match remains in a JPEG 2000 image.
- `weavon redact --scrub-metadata` also empties the metadata of each page, form, image and font of a PDF, and `--verify` reads them.
- `weavon redact` and `weavon pdf redact` find a term that a comment or an inline element of HTML divides in rich text, metadata and binary data.
- `weavon pdf verify-redaction` tells you that the space of a removed text can keep its width, and that the check does not read text in the pixels of an image.
