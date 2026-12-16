### Added

- `weavon mcp` runs the tool `edit`. It replaces `old` with `new` in a UTF-8 file of the root. By default it writes a copy to `NAME.edited.EXT` or to the path in `output`, and a copy never replaces a file that exists. It changes the file itself only with `in_place` and the current SHA-256 of the file in `expect_sha256`. `output` must end with a file name in a folder that exists. With `dry_run`, it checks the place to write and writes nothing. The result gives the line and the address of each change. Like the result of each other tool, it has `"untrusted": true`. `edit` needs `--root`, and it needs `--allow-write` unless `dry_run` is set.
- `edit` keeps the permission bits of the file and does not copy the setuid, setgid or sticky bit. It refuses to change a file that has no write permission for its owner, and each copy has write permission for its owner. On a file system with no hard links, such as FAT or exFAT, `edit` writes the copy as a new file.

### Changed

- `tools/list` gives the six tools `find`, `inspect`, `read`, `edit`, `check` and `convert`, in at most 1,200 tokens. It no longer gives `extract`, `chunk`, `diff`, `lint`, `fmt` and `resolve_citations`, but `tools/call` still runs them with the same arguments.
- The `outputSchema` of each tool is now `{"type":"object"}`. The `schema` member of each result names its root object.
- `weavon mcp --help` lists the six tools, and it tells that `--allow-write` permits `edit` to write files.
