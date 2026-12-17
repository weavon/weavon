### Added

- `weavon setup --plugins list --from DIR --root-key FILE` lists the WebAssembly plugins of a signed plugin index in `DIR`. Weavon checks the signature of `index.json` with the root public keys of `FILE`, and refuses a root key that is not a valid Ed25519 point. It also refuses an index older than the index that the plugin pack folder keeps, and a different index with the same `sequence`. Each line gives the name, the version, and whether the pack file is present. The list changes no file.
- The plugin pack folder is `--dir`, else `packs` in `--data-dir`, else `WEAVON_PACK_PATH`, else `packs` in the default data folder. `weavon setup --data-dir DIR` also sets the data folder of `--fonts`.
- `weavon-core` adds `FsPackStore::check_index`. It checks an index as `FsPackStore::accept_index` does, and changes no file.

### Changed

- `weavon setup` refuses an empty `--dir`, `--data-dir`, `--from`, or `--root-key`, the use of `--dir` with `--data-dir`, and a second action, also when the two actions are the same.
