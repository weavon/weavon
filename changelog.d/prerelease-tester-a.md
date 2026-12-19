### Fixed

- Read CSV, TSV, Jupyter notebook, Pandoc JSON, native, OPML and CSL JSON files with their readers in the injection check of `weavon check` and MCP `check`. Before, the check passed an instruction in these files. A file that its reader refuses gives `W_SHIELD_INCOMPLETE`.
