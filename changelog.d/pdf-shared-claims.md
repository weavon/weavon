### Fixed

- `weavon pdf merge` keeps a PDF/A or PDF/UA claim only when each source makes the claim and the merged file passes the built-in check.
- `weavon redact` keeps the PDF/A claim of a PDF when it removes the metadata.
- `weavon pdf extract`, `weavon pdf reorder` and `weavon pdf merge` remove the PDF/UA-1 claim when the new page list breaks a rule of PDF/UA-1, for example when the first heading is not at level 1. A message gives the reason.
- `weavon pdf fill`, `weavon pdf stamp`, `weavon pdf redact` and `weavon redact` remove a PDF/A-2 or PDF/UA-1 claim that the edit breaks, for example when a redaction removes the whole title. A message gives the reason.
- `weavon pdf set-info`, `weavon pdf rotate`, `weavon pdf crop`, `weavon pdf optimize` and `weavon pdf repair` also remove a PDF/A-2 or PDF/UA-1 claim that the new file does not satisfy.
- Each `weavon pdf` command removes the name of a standard from XMP metadata that has no valid claim, for example metadata with a document type or with two parts of PDF/A.
- The PDF/A-2 check also reads the filters and the metadata of each object, the entries of the catalog and the header of each JPEG 2000 image. It permits the filter `/Crypt` only with the name `/Identity`.
- The PDF/UA-1 check also reads the language of the document, of each structure element and of each marked content, also in appearances and glyphs. It follows the complete `/RoleMap`.
- Each `weavon pdf` command keeps a claim of PDF/A-2a only for a tagged file.
- A new PDF has the PDF/UA-1 claim only when the `lang` of the document is a language tag.
