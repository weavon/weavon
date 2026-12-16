# WebAssembly plugin packs

This folder is a Cargo workspace for the plugin modules of ADR 0013 ([`docs/adr/0013-pack-signatures.md`](../../docs/adr/0013-pack-signatures.md)). Each module targets `wasm32-unknown-unknown` and uses the plugin interface `weavon-plugin-1`. The root `Cargo.toml` excludes this workspace, so the plugins and the `Cargo.lock` of this folder do not change the build of the `weavon` program.

| Path | Content |
| --- | --- |
| `weavon-plugin-sdk/` | Safe wrappers of the plugin interface, and a runner for host tests |
| `mail/` | The mail plugin, its `plugin.json` descriptor, and its tests |
| `deny.toml` | The licence policy of the plugin dependencies |

## Build and test

Install the target once with `rustup target add wasm32-unknown-unknown`. Then run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-mail
cargo test --manifest-path plugins/packs/Cargo.toml
```

The module is `target/wasm32-unknown-unknown/release/weavon_plugin_mail.wasm`. The tests in `mail/tests/wasm.rs` build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The other tests run the plugin on the host through `weavon_plugin_sdk::run_on_bytes`.

## Write a plugin

1. Make a `cdylib` crate with `#![forbid(unsafe_code)]`.
2. Write an entry function of type `weavon_plugin_sdk::Entry`. It reads the input through `Input` and writes Pandoc JSON through `Output`.
3. Export the entry with `weavon_plugin_sdk::export_plugin!(entry)`.

Only `weavon-plugin-sdk/src/abi.rs` has unsafe code. It declares the three host functions and is compiled only for WebAssembly. The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure` of the entry.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin. |
| `Malformed` | 2 | The input breaks a rule of its format. |
| `Limit` | 3 | The input passes a cap of the plugin. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |

## The mail plugin

The plugin finds the format from the first bytes of the input.

| Input | Output |
| --- | --- |
| Outlook `.msg` (MS-CFB, MS-OXMSG) | One message |
| TNEF `winmail.dat` (MS-OXTNEF) | One message |
| RFC 5322 message, such as `.eml` or one Maildir file | One message |
| mbox (RFC 4155, mboxrd quoting) | Each message under a level 1 heading |
| Maildir folders in a tar archive | Each file in a `cur` or `new` folder, under a level 1 heading |

One message gives the metadata `title`, `author`, `date`, and `message-id`. The body has a definition list of the header fields, the text of the message, and a table of the attachments. An HTML body becomes plain text. Lines that start with `>` become block quotes.

The descriptor does not claim the extension `dat`, because many other files use it. Select the format `tnef` by name for a `winmail.dat` file.

### Caps

| Cap | Value |
| --- | --- |
| `.msg` file | 64 MiB, 1,024 directory entries |
| One `.msg` stream or TNEF value | 4 MiB |
| One RFC 5322 message | 8 MiB |
| Messages in an mbox file or a tar archive | 10,000 |
| Attachments of one message | 1,024 |
| Recipients of one message | 2,048 |
| TNEF attribute records | 65,536 |

### Fuel

The host gives a plugin 50,000,000 fuel units by default and 25,000,000 in a sandboxed run. These numbers are from the release module.

- A `.msg` file uses fuel that grows with the square of its attachments. `CfbArchive::read_stream` finds each stream with a search from the start of the directory. A `.msg` file with 10 attachments uses about 10.8 million units, and a file with 20 attachments uses about 34.2 million.
- A plain text body uses about 280 units for each byte. Most of this fuel writes the Pandoc JSON, which is about 7 bytes for each byte of text.
- A base64 attachment uses about 118 units for each byte, because `weavon_archive::message` decodes each part.

### Not read

- A compressed RTF body (`PidTagRtfCompressed`) is not read. The plugin reads the plain text body or the HTML body.
- An attached message is a row of the attachment table. Its contents are not shown.
- 8-bit strings in a code page other than UTF-8 are read as Windows-1252.
