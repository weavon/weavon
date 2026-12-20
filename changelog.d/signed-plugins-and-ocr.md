### Added

- `weavon setup plugin NAME --from DIR` and `weavon setup --plugins NAMES --from DIR` install WebAssembly plugins from the signed index in `DIR` with no network connection. `all` installs each plugin, and `list` shows the plugins and changes no file. Weavon checks the index with the root key of `--root-key FILE` or `WEAVON_PACK_ROOT_KEY`. It checks the size, the SHA-256, the signature, the licences, and `plugin.json` of each pack. It refuses an index older than the last accepted index.
- A conversion uses an installed plugin when no built-in reader has the format of `-f` or the file extension. `weavon --list-input-formats` shows the formats of the plugins. `--compat=pandoc` does not change.
- `weavon setup ocr --from DIR` and `weavon setup --models ocr --from DIR` install the signed OCR pack for this computer. `weavon setup` shows the command that starts it.
- `--undo` removes a plugin or the OCR pack.
- `WEAVON_PACK_PATH` names the pack folder, and `WEAVON_PACK_URL` names an `https` folder to install from.
- `weavon-core` adds `FsPackStore::check_index`, `FsPackStore::kept_index`, `FsPackStore::installed_names`, `FsPackStore::remove_pack`, `install_pack_with`, `PackManifest::to_json`, and `Host::open_regular_file`.
