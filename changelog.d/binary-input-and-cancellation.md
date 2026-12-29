### Added

- Read local PDF, XLSX and DOCX files by offset. Binary readers can implement `read_source` to request only the bytes they need.

### Fixed

- Stop conversion workers and filters on interruption and clear the progress display.
- Enforce the memory limit while writing JSON, extracting media and preparing chunked HTML. Keep the previous output when staging fails.
- Break ties between link suggestions in document order. Report unreadable folders and refused sandbox fonts in path order.
- Honor a fixed timestamp in a sandboxed DOCX comparison and in the LaTeX `\today` command.
- Stop reading long LaTeX table cells and open conditionals promptly when a conversion times out.
- Write deeply nested ANSI block quotes without copying the indentation at each level.
