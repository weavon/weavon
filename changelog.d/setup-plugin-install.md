### Added

- `weavon setup plugin NAME --from DIR --root-key FILE` installs a signed WebAssembly plugin pack from a local folder, and `weavon setup --plugins all` installs each plugin of the index. Weavon checks the signature of `index.json` with the root keys of `--root-key`, refuses an index with a lower `sequence` than the last index that it accepted, and checks the signature, the SHA-256 and the licences of each pack before the pack goes into the pack folder. A second run changes nothing.
- The pack folder is the folder of `--dir`, else `WEAVON_PACK_PATH`, else `<data-dir>/packs`. `weavon setup --data-dir DIR` sets the data folder of `--fonts` and of the plugins.
- `weavon-core` adds `FsPackStore::accept_index`. It keeps the last accepted index in the file `index.signed` of the pack folder.
