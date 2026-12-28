# WebAssembly plugin packs

This folder is a Cargo workspace for the plugin modules of ADR 0013 ([`docs/adr/0013-pack-signatures.md`](../../docs/adr/0013-pack-signatures.md)). Each module targets `wasm32-unknown-unknown` and uses the plugin interface `weavon-plugin-1`. The root `Cargo.toml` excludes this workspace, so the plugins and the `Cargo.lock` of this folder do not change the build of the `weavon` program.

| Path | Content |
| --- | --- |
| `weavon-plugin-sdk/` | Safe wrappers of the plugin interface, and a runner for host tests |
| `weavon-plugin-kit/` | The output, XML, ZIP, and markup parts that the plugins share, and the helpers of their tests |
| `mail/` | The mail plugin, its `plugin.json` descriptor, and its tests |
| `iwork/` | The iWork plugin, its `plugin.json` descriptor, and its tests |
| `ebooks/` | The ebooks plugin, its `plugin.json` descriptor, and its tests |
| `exports/` | The exports plugin, its `plugin.json` descriptor, and its tests |
| `xml/` | The xml plugin, its `plugin.json` descriptor, and its tests |
| `legacy-office/` | The legacy-office plugin, its `plugin.json` descriptor, and its tests |
| `apiref/` | The apiref plugin, its `plugin.json` descriptor, and its tests |
| `xliff/` | The xliff plugin, its `plugin.json` descriptor, and its tests |
| `regional/` | The regional plugin, its `plugin.json` descriptor, and its tests |
| `study/` | The study plugin, its `plugin.json` descriptor, and its tests |
| `provenance/` | The provenance plugin, its `plugin.json` descriptor, and its tests |
| `deny.toml` | The licence policy of the plugin dependencies |

## Build and test

Install the target once with `rustup target add wasm32-unknown-unknown`. Then run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-mail
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-iwork
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-ebooks
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-exports
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-xml
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-legacy-office
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-apiref
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-xliff
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-regional
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-study
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-provenance
cargo test --manifest-path plugins/packs/Cargo.toml
```

The `plugin-packs` job of CI runs `python3 -B scripts/gate.py --profile plugin-packs`. It checks the format, builds each module for `wasm32-unknown-unknown`, and runs clippy on the host and on `wasm32-unknown-unknown`, rustdoc, and the tests. The `cargo-deny` check of the gate also reads `deny.toml` of this folder.

The modules are `mail.wasm`, `iwork.wasm`, `ebooks.wasm`, `exports.wasm`, `xml.wasm`, `legacy_office.wasm`, `apiref.wasm`, `xliff.wasm`, `regional.wasm`, `study.wasm`, and `provenance.wasm` in `plugins/packs/target/wasm32-unknown-unknown/release/`, the files that the `plugin.json` descriptors name. The tests in `tests/wasm.rs` of each plugin build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The other tests run the plugin on the host through `weavon_plugin_sdk::run_on_bytes`.

## Install a plugin

`weavon setup plugin NAME --from DIR` installs the pack `NAME.wvpk` of the signed index in `DIR`. The pack holds `plugin.json` and each module that the file names. [Signed plugins and the OCR pack](../../docs/NATIVE_FEATURES.md#signed-plugins-and-the-ocr-pack) tells how a conversion uses the plugin. This command builds the mail plugin, signs it with a test key, installs it, and converts a message.

```sh
cargo test -p weavon-cli --test plugin_conversion -- --ignored
```

## Write a plugin

1. Make a `cdylib` crate with `#![forbid(unsafe_code)]`.
2. Write an entry function of type `weavon_plugin_sdk::Entry`. It reads the input through `Input` and writes Pandoc JSON through `Output`.
3. Export the entry with `weavon_plugin_sdk::export_plugin!(entry)`.

The crate `weavon-plugin-kit` has a Pandoc JSON writer, bounded XML and ZIP readers, and a converter from XML elements to Pandoc blocks. Its feature `testing` adds the helpers that run a release module in `weavon_wasm_filter`.

Only `weavon-plugin-sdk/src/abi.rs` has unsafe code. It declares the four host functions and is compiled only for WebAssembly. The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure` of the entry.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin. |
| `Malformed` | 2 | The input breaks a rule of its format. |
| `Limit` | 3 | The input passes a cap of the plugin, or it needs more fuel or memory than the host gives. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |
| `Encrypted` | 6 | The input is encrypted, for example a book with DRM, and the plugin has no key. |

### The fuel of a run

The host gives each run a fuel limit and a memory limit. It stops a run that uses all of its fuel, and the user then gets `PluginError::OutOfFuel` and no status of the plugin. `weavon` sets a fuel limit of 500 million, and `weavon --sandbox` sets the restricted limit of 25 million. The default limit of the Rust library `weavon_wasm_filter` is 50 million. So a plugin asks the host for its fuel with the import `remaining_fuel` of `weavon-plugin-1`, and it ends with `Limit` before the host stops it.

- `Input::scale` changes a budget that fits the restricted limit to the fuel at the start of the run. A run with more fuel can thus read a larger file. A run in `weavon --sandbox` keeps the budget for the restricted limit.
- `proceed` in `weavon-plugin-sdk/src/fuel.rs` asks for the fuel and the memory of the next step. When they are not sufficient, it stops the run. Each later question then gets the same answer, and the run ends with `Limit`, whatever the entry gives.
- `fueled` puts this question before each item of an iterator. Use it for each loop whose length comes from the input.
- `has_room` stops the run when an allocation fails. Use it with `try_reserve` for a size that comes from the input.
- `check_fuel` in `weavon-plugin-kit/src/work.rs` gives the failure `Limit` when the fuel is not sufficient, and it does not stop the run. Use it for a step that the plugin can omit.
- `Kept` in the same file holds a value until the end of the run. In WebAssembly, a drop of the value does nothing, because the host releases all the memory of the run in one step. In a native program, a drop releases the memory.
- A plugin that has less than 300,000 fuel at its start ends with `Limit` before it reads the input.

A plugin can only read the fuel. It cannot get more fuel than the limit of the host. When the host answers 0 or a negative number, the plugin uses the budget for the restricted limit. A Weavon that does not have the import refuses the module before the run, because each import of a WebAssembly module is necessary.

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

The extension `dat` belongs to the format `concordance` of the provenance plugin. Select the format `tnef` by name for a `winmail.dat` file.

### Caps

An input that passes a cap ends with the failure `Limit`. The constants are in `mail/src/lib.rs` unless the table names a different file.

| Cap | Constant |
| --- | --- |
| Size of a `.msg` file | `MAX_MSG_BYTES` |
| Directory entries of a `.msg` file | `MAX_ENTRIES` in `mail/src/msg.rs` |
| One `.msg` stream or TNEF value | `MAX_VALUE_BYTES` |
| One RFC 5322 message | `MAX_MESSAGE_BYTES` |
| Header of a message or of one part | `MAX_HEADER_BYTES` and `MAX_FIELDS` in `mail/src/rfc5322.rs` |
| Parts of a message | `MAX_PARTS` and `MAX_DEPTH` in `mail/src/rfc5322.rs` |
| Messages in an mbox file or a tar archive | `MAX_MESSAGES` |
| Attachments of one message | `MAX_ATTACHMENTS` |
| Recipients of one message | `MAX_RECIPIENTS` |
| TNEF attribute records | `MAX_RECORDS` in `mail/src/tnef.rs` |

### Fuel

The section [The fuel of a run](#the-fuel-of-a-run) gives the limits of the hosts. An input that needs more fuel ends with `Limit`.

- A `.msg` file uses fuel that grows with its directory entries and its stream bytes.
- The other formats use fuel in proportion to the input size. For a text body, most of the fuel writes the Pandoc JSON. The plugin counts the decoded bytes of an attachment and does not keep them. A base64 attachment still uses fuel for each input byte, so a message with a large attachment can need more fuel than `PluginLimits::restricted()` gives.

### Not read

- A compressed RTF body (`PidTagRtfCompressed`) is not read. The plugin reads the plain text body or the HTML body.
- An attached message is a row of the attachment table. The plugin does not read its contents.
- 8-bit strings in a code page other than UTF-8 are read as Windows-1252.

## The iwork plugin

The plugin reads one Apple iWork package. The package is a ZIP archive with its parts at the top, or in one document folder such as `Report.pages/`. Other files next to the folder, such as `README.txt` or `__MACOSX/`, do not change the output. An archive with two document folders ends with the failure `Malformed`. The parts tell the plugin which program made the package.

| Package | Recognised by | Output |
| --- | --- | --- |
| Keynote `.key` | `Index/Slide*.iwa` or `Index/MasterSlide*.iwa` | Each slide under a level 1 heading, with its text, its tables, and a `notes` division |
| Numbers `.numbers` | A sheet in `Index/Document.iwa` | Each sheet under a level 1 heading, with its tables |
| Pages `.pages` | Each other package with `.iwa` files | The body text with its headings and tables |
| iWork '09 | `index.xml` or `index.apxl` | The paragraphs |

An `.iwa` file is a sequence of Snappy chunks that hold Protocol Buffers messages. The plugin has its own Snappy decoder and its own Protocol Buffers reader. A paragraph is a heading when its style, or a parent style, has the name `Title`, `Heading`, or `Heading N`. A table cell gives its text, number, date, duration, or Boolean value.

The XML of an iWork '09 package is UTF-8, or UTF-16 with a byte order mark.

A package with a preview image and no text that the plugin can read gives a notice. The metadata `iwork-preview` names the image.

### Caps

An input that passes a cap ends with the failure `Limit`. The constants are in `iwork/src/lib.rs` unless the table names a different file. The plugin reads the central directory of the archive and each part that it needs at their offsets, so its memory does not depend on the size of the package.

| Cap | Constant |
| --- | --- |
| Size of the package | `MAX_INPUT_BYTES` |
| Entries of the package | `MAX_ENTRIES` |
| Central directory of the package | `ZIP` in `iwork/src/package.rs` |
| One entry, before and after decompression | `MAX_ENTRY_BYTES` |
| All entries after decompression | `ZIP` in `iwork/src/package.rs` |
| Compression ratio of one entry | `ZIP` in `iwork/src/package.rs` |
| Snappy chunks of one `.iwa` file | `MAX_CHUNKS` |
| One Snappy chunk after decompression | `MAX_CHUNK_BYTES` |
| One `.iwa` file after decompression | `MAX_IWA_BYTES` |
| All `.iwa` files after decompression | `MAX_TOTAL_IWA_BYTES` |
| Objects of the package | `MAX_OBJECTS` |
| The XML of an iWork '09 package | `MAX_XML_BYTES` |
| Cells of one table | `MAX_TABLE_CELLS` |
| Words and spaces of one table cell, table name, slide title, or sheet name | `MAX_INLINES` |

A paragraph with more than `MAX_INLINES` words and spaces does not end with `Limit`. The plugin continues its text in a new paragraph.

### Fuel

The fuel of a run grows in proportion to the object count of the package and the word count of the document. The `.iwa` files keep each style, text, shape, and table as an object. With `PluginLimits::restricted()`, approximately 7,800 objects or 10,600 words use all of the fuel. The library default permits approximately two times those counts.

### Not read

- Bold, italic, links, lists, footnotes, headers, and footers are not read. Each paragraph is plain text.
- A table has no header row.
- Heading detection knows only the English style names.
- A table cell in a record format other than version 5 is empty.
- An `Index.zip` file inside a document bundle and an `index.xml.gz` file are not read.
- An iWork '09 package gives only its paragraphs. A Keynote '09 package also gives the text of its master slides.

## The ebooks plugin

The plugin reads Kindle books (MOBI, KF8 or AZW3, and PalmDOC), comic book archives (CBZ), XPS and OpenXPS documents, and Final Draft screenplays (FDX). [`ebooks/README.md`](ebooks/README.md) gives its formats, caps, and fuel.

## The exports plugin

The plugin reads Evernote exports (ENEX), Slack workspace exports, and Discord data packages. [`exports/README.md`](exports/README.md) gives its formats, caps, and fuel.

## The xml plugin

The plugin reads DITA, S1000D, Akoma Ntoso, XBRL, and Inline XBRL documents. [`xml/README.md`](xml/README.md) gives its formats, caps, and fuel.

## The legacy-office plugin

The plugin reads the binary Word, Excel, and PowerPoint documents of Office 97 to 2003 (DOC, XLS, and PPT). [`legacy-office/README.md`](legacy-office/README.md) gives its formats, caps, and fuel.

## The apiref plugin

The plugin reads the definitions of interfaces (OpenAPI, AsyncAPI, GraphQL, and Protocol Buffers) and SQL schemas, and writes a reference document. [`apiref/README.md`](apiref/README.md) gives its formats, caps, and fuel.

## The xliff plugin

The plugin reads translation files (XLIFF, gettext PO and POT, and TMX) as tables of segments. [`xliff/README.md`](xliff/README.md) gives its formats, caps, and fuel.

## The regional plugin

The plugin reads the documents of Hangul word processor (HWP), OFD (GB/T 33190), and Ichitaro (JTD). [`regional/README.md`](regional/README.md) gives its formats, caps, and fuel.

## The study plugin

The plugin reads Anki packages as tables of notes, and quiz files as questions with an answer sheet and an answer key. [`study/README.md`](study/README.md) gives its formats, caps, and fuel.

## The provenance plugin

The plugin reads load files of legal productions (Concordance, Opticon, and EDRM XML), BagIt bags, PREMIS and METS metadata, C2PA Content Credentials, and audit trails. It checks each file and gives the results. [`provenance/README.md`](provenance/README.md) gives its formats, caps, and fuel.
