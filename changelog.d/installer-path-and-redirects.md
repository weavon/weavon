### Fixed

- `install.sh` writes the install folder as literal text in the shell profile, also when the folder name has a quote, a dollar sign or a backslash.
- `install.sh` adds its `PATH` line when the profile names the install folder only in a comment or as a part of a longer path.
- `install.sh` refuses `--version=` and `--dir=` without a value, and stops before the download when the install folder needs `HOME` and `HOME` is not set.
- `install.sh` follows a relative redirect when it downloads with `wget`.
- `install.ps1` reads `WEAVON_NO_MODIFY_PATH`, and refuses a redirect from HTTPS to a different scheme.
