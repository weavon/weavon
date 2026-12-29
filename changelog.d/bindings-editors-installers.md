### Fixed

- Validate Python compatibility modes, filter paths, and managed document representations, and resolve `Document.parse` type hints at runtime.
- Respect relative Node addon paths, escaped file URLs, input size budgets, and conditional lint return types.
- Discard stale formatting and diagnostics in VS Code, Neovim, and Vim, keep live preview running across `:e` while stopping it on buffer deletion, warn when an explicit lint run becomes stale, and reject VS Code LSP startup at once when the server exits early.
- Roll back failed `install.sh` and `install.ps1` upgrades, fall back when `TMPDIR` does not exist, keep `PATH` entries clean on separator characters, and reject duplicate hashes or invalid calendar dates in `packaging/update_manifests.py`.
