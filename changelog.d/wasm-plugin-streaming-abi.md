### Added

- `weavon-wasm-filter` runs WebAssembly plugins of the interface `weavon-plugin-1` (ADR 0013) with `run_plugin` and `run_plugin_to_writer`. A plugin reads its input at offsets with `read_at` and writes its output with `write` while it runs, so a plugin with one WebAssembly memory page can read an input of many gigabytes. Fuel counts each byte that `read_at` copies, and `PluginLimits` sets the read, memory and output limits. The `--filter` interfaces do not change.
