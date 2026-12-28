### Fixed

- Apply EPUB covers and fonts from trusted project files and profiles. Warn when a key only works in a defaults file (#634).
- Use project or profile input files when the command supplies none. Warn when a conversion would read standard input despite a `chapters` list (#635).
- Refuse a URL or a path outside the project folder in the input, cover and font keys of `weavon.yaml` during `weavon build` (#634, #635).
- Read EPUB covers and fonts from `data:` URIs in any letter case, even outside the project folder (#634).
- Honor an explicit `--epub-cover-image` even when the project names the same file (#634).
- Apply `--ignore-args` to `weavon build`, `weavon watch` and `--output-dir` (#635).
