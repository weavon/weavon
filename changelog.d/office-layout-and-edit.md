### Added

- Word font metrics, paragraph pagination, and layout rules crates (`weavon-office-metrics`, `weavon-office-pagination`, `weavon-office-layout-rules`) for native Word-to-PDF layout and keep rules.
- PowerPoint theme, placeholder, table, and DrawingML geometry scene resolution (`weavon-pptx-scene`) with bounded guide evaluation.
- Spreadsheet formula dependency tracking and host calculation hooks (`weavon-xlsx-adapter`), plus `--recalculate` on `weavon edit` and `Number` re-exported from `weavon::edit::calculation`.
- Revision-bound document selection and patch commands `weavon edit checkout` and `weavon edit commit` (`weavon-agent-edit`).
- DOCX scene reconstruction behind `-V docx-reconstruct=true`, preserving hyperlinks and their bookmark destinations, tab formatting, run borders and shading, themed RGB links, four-slot font sets, section columns, page numbering formats, vertical alignment, and offset table rows.

### Fixed

- Keep unchanged Word and PowerPoint text formatting and Word review ranges when committing a checkout.
- Accept CRLF line endings in checkout files.
- Show each shared formula at its own cell address and commit all workbook changes in one transaction.

- Preserve carriage returns in cached XLSX formula string results during recalculation.
- Strip paragraph mark revision tags from the generated run properties when filling an empty tracked Word paragraph.
- Match Word `w:commentRangeStart` and `w:commentRangeEnd` markers by `w:id` across tracked deletions so nested comment starts never close an enclosing comment early.
- Patch original DOCX packages in place during `weavon diff old.docx new.docx -o diff.docx` so headers, footers, hyperlinks, Word fields, numbering, images, styles, comments, and existing tracked changes stay intact, and stop on unsupported structural changes.
- Refuse unchecked OPC parts in DOCX redaction deep scrub instead of copying them through.
- Respect `x_notes` and `x_hidden` in PPTX slide scene capture and exclude hidden slide stories from shown text.
