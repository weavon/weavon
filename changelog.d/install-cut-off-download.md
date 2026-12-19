### Fixed

- `install.sh` runs nothing when the download of the script stops before the end. Before this change, `curl | sh` could run the first part of a cut-off script.
