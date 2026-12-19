### Fixed

- Read CSV, TSV, Jupyter notebook, Pandoc JSON, native, OPML and CSL JSON files with their readers in the injection check of `weavon check` and MCP `check`. Before, the check passed an instruction in these files. A file that its reader refuses gives `W_SHIELD_INCOMPLETE`.
- Make `weavon check` fail with exit 1 on a PDF that it cannot parse, or whose catalog or page tree it cannot read. Before, the parse failure was a warning, so the default `--fail-on error` passed a corrupt or empty upload.
