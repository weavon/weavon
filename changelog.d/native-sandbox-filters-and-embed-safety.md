### Changed

- Refuse external non-Wasm JSON filters and external `wasmtime` fallback under native `--sandbox` while keeping in-process `.wasm` filters, sandboxed `--lua-filter`, and `--compat=pandoc` filters working.
- Scrub the child environment for native external filters and OCR helpers, keeping only standard system and POSIX locale variables (variables such as `PYTHONPATH` are cleared in native mode and preserved in `--compat=pandoc`).
- Require a `#!` shebang on native executable filter scripts, remove bare current-directory filter lookup ahead of `PATH` in native mode, and cap retained native filter standard error at one mebibyte while draining excess output so chatty filters still complete.
- Reject `..` traversal, absolute paths, and symbolic links outside the template directory in native template partials while keeping `--compat=pandoc` behavior unchanged.

### Fixed

- Fall back to passive base64 `<img>` elements for `.inline-svg` expansion when an SVG uses disallowed elements, malformed attribute names, event handlers, active URL schemes, unbalanced tags, declarations, processing instructions, unsafe `<style>` or comment content, or fails a post-render reparse check, including in `--sandbox` conversions.
- Confine live preview reads to the watched root folder, bound MCP edit counts against the output size limit, refuse symbolic links in sandboxed Lua `io.open`, escape closing style tags in embedded stylesheets, and escape active markup in JavaScript email obfuscation.
