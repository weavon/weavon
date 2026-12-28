# The legacy-office plugin

The `legacy-office` plugin reads the binary documents of Microsoft Office 97 to 2003: Word `.doc`, Excel `.xls`, and PowerPoint `.ppt`. It writes Pandoc JSON through the plugin interface `weavon-plugin-1`. The module is `legacy_office.wasm`, and a signed pack (ADR 0013) holds it with `plugin.json`. The `weavon` program does not contain the plugin.

## Build and test

Run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-legacy-office
cargo test --manifest-path plugins/packs/Cargo.toml -p weavon-plugin-legacy-office
```

The module is `plugins/packs/target/wasm32-unknown-unknown/release/legacy_office.wasm`. The tests in `tests/wasm.rs` build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The tests in `src/tests.rs` run the plugin on the host. The builders in `tests/fixtures/` write each test input from the Microsoft Open Specifications, and `tests/fixtures/damage.rs` writes the damaged files.

The fuzz target `legacy_office_read` runs with `scripts/fuzz.sh plugins/packs/legacy-office legacy_office_read`. This command writes its seeds.

```sh
cargo run --manifest-path plugins/packs/legacy-office/fuzz/Cargo.toml --bin make_seeds
```

## Formats

Each document is a compound file (MS-CFB). The interface gives no format name to the module, so the module finds the format from the streams of the file.

| Format | Extensions | Recognised by the stream | Specification |
| --- | --- | --- | --- |
| `doc` | `doc`, `dot` | `WordDocument` | MS-DOC |
| `xls` | `xls`, `xlt` | `Workbook` or `Book`, with BIFF8 records | MS-XLS |
| `ppt` | `ppt`, `pps`, `pot` | `PowerPoint Document` | MS-PPT |

The property sets of a document (MS-OLEPS) give the metadata `title`, `subject`, `author`, `keywords`, `description`, `date`, `category`, `manager`, and `company`. The plugin decodes UTF-8, UTF-16, and the code pages 1250 to 1258. It leaves out a field in a different code page when the field is not plain ASCII.

## Word documents

| Word | Output |
| --- | --- |
| The styles `Heading 1` to `Heading 9`, and the styles that are based on them | a heading |
| The styles `Title` and `Subtitle` at the start of the document | the metadata `title` and `subtitle` |
| The styles `Quote`, `Intense Quote`, and `Block Text` | a block quote |
| A paragraph in a list | a bullet list or an ordered list, with the number style and the start number of the level |
| Bold, italic, underlined, struck-out, raised, and lowered text | the same emphasis, when the style of the paragraph does not have it |
| A table, with its merged cells and the tables in its cells | a table |
| A `HYPERLINK` field | a link. A link to a bookmark goes to an empty span with the name of the bookmark. |
| Each other field | the result that the document stores |
| A footnote or an endnote | a note |
| A text box | its paragraphs, after the paragraph with its anchor |
| A character of the font `Symbol` or `Wingdings` | the Unicode character, when Unicode has one |

The rows that Word repeats on each page are the header of a table. When no row repeats, the first row is the header if the table has a special format for its first row. The plugin leaves out hidden text and text that a tracked change deletes.

## Excel workbooks

Each worksheet gives a level 2 heading with the identifier `sheet-N` and one table. The first row is the header of the table. The table ends at the last row and at the last column with text. When most places of a sheet are empty, the table also leaves out each row and each column with no text.

A cell gives its text, or the last value that Excel stored for its formula. Dates, times, durations, percentages, and numbers with leading zeros follow the number format of the cell. Each other number gives its value. Merged cells give one cell with a span.

## PowerPoint presentations

Each slide gives a level 2 heading with the identifier `slide-N`. The text of the heading is the title of the slide, or `Slide N`. The texts, the lists, the links, and the tables of the slide come after the heading. The speaker notes are in a division with the class `notes`. The plugin reads the newest edit of the presentation, and leaves out the placeholders for the date, the footer, and the slide number.

## Statuses

The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure`.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin, for example a document of Word 95 or Excel 95. |
| `Malformed` | 2 | The input breaks a rule of its format. |
| `Limit` | 3 | The input passes a cap of the plugin. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |
| `Encrypted` | 6 | The document has a password. |

A structure that only adds a format, such as a style or a list, can break its rules. Then the plugin reads the text without that format.

## Caps

An input that passes a cap ends with the failure `Limit`.

| Cap | Constant |
| --- | --- |
| Size of the input | `MAX_INPUT_BYTES` in `src/lib.rs` |
| Storages and streams of the file | `MAX_ENTRIES` in `src/lib.rs` |
| One stream | `MAX_STREAM_BYTES` in `src/lib.rs` |
| All streams that the plugin reads | `MAX_TOTAL_BYTES` in `src/lib.rs` |
| Characters of the document text | `MAX_TEXT_CHARS` in `src/lib.rs` |
| Places in the grids of all tables | `MAX_TABLE_CELLS` in `src/lib.rs` |
| Tables in the cells of tables | `MAX_TABLE_DEPTH` in `src/doc/story.rs` |
| Fields in fields | `MAX_DEPTH` in `src/doc/field.rs` |
| Groups in groups of shapes | `MAX_GROUP_DEPTH` in `src/ppt/slide.rs` |
| Shared strings of a workbook | `MAX_SHARED_STRINGS` in `src/xls/strings.rs` |
| Merged ranges of a sheet | `MAX_MERGES` in `src/xls/sheet.rs` |
| Records that the plugin visits in a workbook | `MAX_RECORDS` in `src/xls/record.rs` |

## Fuel

The plugin asks the host for its fuel before each step, and a file that needs more fuel than the limit of the host ends with `Limit`. `weavon` sets a limit of 500 million, and `weavon --sandbox` sets the restricted limit of 25 million. The default limit of the Rust library `weavon_wasm_filter` is 50 million. The fuel of the plugin grows in proportion to the size of the output.

| Content | Fuel | Restricted limit, 25 million | Library default, 50 million |
| --- | --- | --- | --- |
| One word of a Word document with simple paragraphs | approximately 1,270 | 18,400 words | 37,300 words |
| One cell of a sheet with whole numbers | approximately 3,300 | 6,300 cells | 12,700 cells |
| One cell of a sheet with decimal numbers | approximately 4,200 | 5,000 cells | 10,100 cells |

A Word document with many changes of format uses more fuel for each word. The release profile builds this module for speed (`opt-level = 3`). At `opt-level = "z"`, the module is smaller, but it uses 1.2 to 1.5 times the fuel.

## Not read

- Pictures, charts, drawings, and embedded objects.
- Headers, footers, and comments of a Word document.
- Chart sheets, macro sheets, cell comments, and hyperlinks of a workbook. The font of a cell gives no emphasis.
- Text on a notes page that is not in the placeholder for the notes.
- Macros.
- The formats before Office 97.
- Encrypted documents, because the plugin has no password.

The [notice](NOTICE.md) names the source of the table for the font `Symbol`.
