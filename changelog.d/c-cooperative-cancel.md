### Fixed

- Stop a large conversion soon after a cancel or a `timeout_ms` deadline. The Markdown writer and the DOCX writer now check the cancel token and the deadline while they write blocks. The embedded PDF writer now checks them while it checks the PDF/UA rules of its output and while it writes the file again without the PDF/UA claim. Before, a cancelled conversion to Markdown, DOCX, or PDF could run to the end of the writer.
