### Added

- `weavon-docx` adds the `edit` module. `index_docx` lists the paragraphs of the body, header, footer, footnote, endnote, and comment parts of a DOCX file, with the `w14:paraId`, the text, and the SHA-256 of the text of each paragraph.
- `weavon-docx` adds `edit_docx_text`. It replaces text in the whole document, in one part, in one paragraph by its block number, or in the paragraph with one `w14:paraId`. The new text keeps the formatting of the run where the old text starts. A missing, repeated, or changed `w14:paraId` is the error `E_ADDRESS_STALE`, as ADR 0012 tells.
- `weavon-docx` adds `fill_docx_template` and `lint_docx_template`. A template has `{{key}}` and `{{a.b}}` tags, sections that keep, drop, or repeat paragraphs or table rows, and inverted sections. A tag can cross run boundaries.
- Each edit and each fill copies every ZIP entry that it does not change byte for byte. Before it returns, it opens the written file again, checks the copied entries, parses each changed part, and checks the new text. It returns a receipt with the revision before and after the edit.
