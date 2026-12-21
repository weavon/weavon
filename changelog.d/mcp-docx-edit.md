### Added

- The `edit` tool of `weavon mcp` edits DOCX files. It replaces `old` with `new` in the body of a `.docx` file, also when the text crosses runs with different formatting. The new text takes the formatting of the run where the match starts. Each other ZIP entry stays byte for byte the same, and `edit` checks the written package before it writes the file. The rules of a text file also apply to a DOCX file. `edit` writes a copy by default, and it changes the file only with `in_place` and `expect_sha256`. Each change gives the address of the changed block, the same address that `find` and `read` give. A build without the `office-edit` feature, such as a build with `--no-default-features`, names the feature in its refusal.

### Fixed

- In a DOCX file, `weavon edit` now keeps each byte when the new text is the same as the old text. Before, the edit removed the formatting of each run after the first run of the match.
