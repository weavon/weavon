### Fixed

- Use the same Unicode letter classes across Rust versions. Native Markdown and Org citations keep combining marks in keys such as `हिन्दी`.
- Show printable characters in YAML errors as Pandoc does.
- Report an incomplete injection check when a ZIP archive contains an entry absent from its directory.
- Show the file and original line of lint findings in included text, including selected lines and nested files.
