### Fixed

- `weavon pdf merge` keeps a PDF/A or PDF/UA claim only when each source makes the claim and the merged file passes the built-in check.
- `weavon redact` keeps the PDF/A claim of a PDF when it removes the metadata.
- `weavon pdf extract`, `weavon pdf reorder` and `weavon pdf merge` remove the PDF/UA-1 claim when the new page list breaks a rule of PDF/UA-1, for example when the first heading is not at level 1. A message gives the reason.
- `weavon pdf fill`, `weavon pdf stamp`, `weavon pdf redact` and `weavon redact` remove a PDF/A-2 or PDF/UA-1 claim that the edit breaks, for example when a redaction removes the whole title. A message gives the reason.
