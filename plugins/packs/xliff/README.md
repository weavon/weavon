# The xliff plugin

The `xliff` plugin reads translation files as tables of segments. It reads XLIFF 1.2 and 2.0, gettext PO and POT, and TMX files, and writes Pandoc JSON through the plugin interface `weavon-plugin-1`. The module is `xliff.wasm`, and a signed pack (ADR 0013) holds it with `plugin.json`. The `weavon` program does not contain the plugin.

## Build and test

Run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-xliff
cargo test --manifest-path plugins/packs/Cargo.toml -p weavon-plugin-xliff
```

The module is `plugins/packs/target/wasm32-unknown-unknown/release/xliff.wasm`. The tests in `tests/wasm.rs` build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The tests in `src/tests.rs` run the plugin on the host. Each input file in `tests/fixtures/` has the outline of its output in a `.txt` file with the same name.

The fuzz target `xliff_read` runs with `scripts/fuzz.sh plugins/packs/xliff xliff_read`.

## Formats

The interface gives no format name to the module, so the module finds the format from the content.

| Format | Extensions | Recognised by | Output |
| --- | --- | --- | --- |
| `xliff` | `xlf`, `xliff` | the root element `xliff` with a version 1 or version 2 value | a level 1 heading, a list of facts, and one table for each `file` element |
| `po` | `po`, `pot` | the first keyword, for example `msgid` | the header fields and one table |
| `tmx` | `tmx` | the root element `tmx` | the header fields and one table |

The extension `pot` also belongs to the PowerPoint templates of the `legacy-office` plugin. When the two plugins are installed, select the format of a gettext template by name.

```sh
weavon -f po messages.pot -o messages.html
```

The text is UTF-8, UTF-16, or UTF-32. The plugin also reads ISO-8859-1 and Windows-1252 when the file names that encoding. Text in a different encoding ends with the failure `Malformed`.

## Tables

Each row is one segment. A table leaves out a column that has no content.

| Format | Columns |
| --- | --- |
| XLIFF | ID, Group, Source, Target, State, Notes |
| PO | Context, Source, Translation, State, Notes, References |
| TMX with no more languages than `MAX_LANGUAGE_COLUMNS` in `src/tmx.rs` | ID, one column for each language with the source language first, Notes |
| TMX with more languages | ID, Language, Text, Notes, with one row for each language |

- **XLIFF.** A unit of XLIFF 1.2 with `seg-source` gives one row for each segment. The state column also shows `approved` and `do not translate`. The notes column has the name of the unit, its notes, and the comments of its marks.
- **PO.** The forms of a plural message are lines of the same cell. The state is `fuzzy` or `obsolete`. The notes column has the comments, the source text before a change, and the flags, for example `c-format`.
- **TMX.** The notes column has the notes and the properties of the unit and its languages.

A placeholder for the code of the original document becomes inline code. The text of the code is the original code, the text that the file gives for it, or its identifier in braces, for example `{1}`. Bold, italic, and underlined text keeps its format when XLIFF names the format.

## Statuses

The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure`.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin. |
| `Malformed` | 2 | The input breaks a rule of its format. |
| `Limit` | 3 | The input passes a cap of the plugin. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |

## Caps

An input that passes a cap ends with the failure `Limit`.

| Cap | Constant |
| --- | --- |
| Size of the input | `MAX_INPUT_BYTES` in `src/lib.rs` |
| Table rows of the output | `MAX_ROWS` in `src/lib.rs` |
| Elements in elements of an XML file | `MAX_DEPTH` in `weavon-plugin-kit/src/xml.rs` |

## Fuel

The plugin asks the host for its fuel before each step, and a file that needs more fuel than the limit of the host ends with `Limit`. `weavon` sets a limit of 500 million, and `weavon --sandbox` sets the restricted limit of 25 million. The default limit of the Rust library `weavon_wasm_filter` is 50 million. The fuel grows in proportion to the number of segments. The table is for segments with ten words in the source and the target together.

| Format | Fuel for each segment | Restricted limit, 25 million | Library default, 50 million |
| --- | --- | --- | --- |
| XLIFF | approximately 39,000 | 565 segments | 1,130 segments |
| PO | approximately 26,000 | 850 messages | 1,700 messages |
| TMX | approximately 38,500 | 585 segments | 1,180 segments |

Approximately two fifths of the fuel of an XML file are for the XML parse. The release profile builds this module and the shared crates for speed (`opt-level = 3`).

## Not read

- The suggestions of a translation memory in XLIFF (`alt-trans` and `matches`), binary units, and the metadata module.
- The skeleton of an XLIFF file. The plugin does not make the original document again.
- The previous context and the previous plural of a PO message.
- The usage counts, dates, and authors of the units of a TMX file.
