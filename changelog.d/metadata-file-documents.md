### Fixed

- `--metadata-file` now gives the error of Pandoc for a file whose first YAML document is empty and has another document after it. The error of a file that is not a YAML object names line 1, column 1, as Pandoc does.
