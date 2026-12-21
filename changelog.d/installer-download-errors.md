### Fixed

- `install.sh` reports the URL of a release file that it cannot download, also with the `curl` program of macOS 26. The installer asks a busy server up to 4 times.
- `install.sh` accepts a relative folder such as `--dir ./mybin` or `--dir ../mybin`. It writes the full path without `.`, `..` and extra slashes in the shell profile, so a new shell finds `weavon` from each folder, and `--uninstall` removes the entry for each spelling of the folder.
- `zsh install.sh` finds the Linux build when `ldd` does not name its C library.
- `install.sh` refuses an install folder with a carriage return in its name.
