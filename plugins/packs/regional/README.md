# The regional plugin

The `regional` plugin reads the documents of three East Asian office formats: Hangul word processor `.hwp` (HWP 5.0), OFD `.ofd` (GB/T 33190), and Ichitaro `.jtd`. It writes Pandoc JSON through the plugin interface `weavon-plugin-1`. The module is `regional.wasm`, and a signed pack (ADR 0013) holds it with `plugin.json`. The `weavon` program does not contain the plugin.

## Build and test

Run these commands from the repository root.

```sh
cargo build --manifest-path plugins/packs/Cargo.toml --target wasm32-unknown-unknown --release -p weavon-plugin-regional
cargo test --manifest-path plugins/packs/Cargo.toml -p weavon-plugin-regional
```

The module is `plugins/packs/target/wasm32-unknown-unknown/release/regional.wasm`. The tests in `tests/wasm.rs` build the release module and run it in `weavon_wasm_filter` with `PluginLimits::restricted()`. The damaged files also run with `PluginLimits::default()`. The tests in `src/tests.rs` run the plugin on the host. The builders in `tests/fixtures/` write each test input from the description of its format, and `tests/fixtures/damage.rs` writes the damaged files.

The fuzz target `regional_read` runs with `scripts/fuzz.sh plugins/packs/regional regional_read`. This command writes its seeds.

```sh
cargo run --manifest-path plugins/packs/regional/fuzz/Cargo.toml --bin make_seeds
```

`regional/tools/cp932_table.py` writes the table of code page 932 from the mapping file of the Unicode Consortium.

## Formats

The interface gives no format name to the module, so the module finds the format from the content of the file.

| Format | Extensions | Recognised by | Description of the format |
| --- | --- | --- | --- |
| `hwp` | `hwp`, `hwt` | the stream `FileHeader` of a compound file, with version 5 | Hancom, HWP document file format 5.0 |
| `ofd` | `ofd` | the entry `OFD.xml` of a ZIP archive | GB/T 33190-2016 |
| `jtd` | `jtd`, `jtt` | the stream `DocumentText` of a compound file | the public descriptions that the [notice](NOTICE.md) names |

The property set of an HWP or Ichitaro document (MS-OLEPS) gives the metadata `title`, `subject`, `author`, `keywords`, `description`, and `date`. The description of an Ichitaro document has no field in the metadata, because Ichitaro writes its own version there.

## Hangul documents

| Hangul | Output |
| --- | --- |
| An outline paragraph, and the styles `개요 1` to `개요 10` | a heading. A level above 6 becomes 6. |
| A numbered paragraph or a paragraph with a bullet | an ordered list or a bullet list, with the start number of the level |
| Bold, italic, underlined, struck-out, raised, and lowered text | the same emphasis |
| A table, with its caption, its merged cells, and the tables in its cells | a table. The first row is the header when Hangul repeats it on each page. |
| An equation | LaTeX mathematics. An equation in its own paragraph is a display formula. |
| A hyperlink | a link. A link to a place in the document is plain text. |
| A footnote or an endnote | a note |
| A text box, or the text in a shape | its paragraphs, after the paragraph with its anchor |
| A phonetic guide | the base text with the guide in parentheses |
| The number of a figure, a table, or an equation | the number that the document stores |

A distribution document has its text in an encrypted form together with the key, so that each reader can open it. The plugin decrypts it. A document with a password, with rights management, or with a certificate ends with the failure `Encrypted`.

## OFD documents

An OFD page has text at positions and straight lines. It has no paragraphs and no tables. The plugin finds them from the positions.

| OFD | Output |
| --- | --- |
| Text on one line | one line, with a space for each wide gap |
| A full line and the line below it | one paragraph |
| Two columns with long lines | the left column, and then the right column |
| Text in a grid of straight lines | a table with merged cells. A frame around one text gives no table. |
| Text with the title of an outline entry, or with a larger size than the body text | a heading |
| A template page | its text and its lines, together with those of the page |

The metadata has `title`, `author`, `subject`, `abstract`, `keywords`, and `date`, and these fields.

| Field | Content |
| --- | --- |
| `ofd-id` | the identifier of the document |
| `ofd-data` | the custom data of the document. An electronic invoice stores the invoice number and the amounts there. |
| `ofd-tags` | the values that the custom tags name. The tags of an electronic invoice name its number, its buyer, and its amounts. |
| `ofd-warnings` | the rules of GB/T 33190 that the document breaks |

The warnings name a missing file, a file that is not correct XML, a missing attribute or element (`Version`, `DocType`, `DocID`, `DocRoot`, `PageArea`), an identifier that two objects of a page have, a template or a tagged object that does not exist, and a page that has an image and no text. The plugin does not verify signatures.

## Ichitaro documents

The plugin reads the paragraphs, the tables that ruled lines draw, bold, italic, and underlined text, and phonetic guides. It joins the text of a cell that continues on the next line. The format stores no heading that the public descriptions explain, so the output has no headings.

## Statuses

The status of `weavon_plugin_run` is 0 for success, or the status of the `Failure`.

| `Failure` | Status | Meaning |
| --- | --- | --- |
| `UnknownFormat` | 1 | The input is in no format of the plugin, for example an HWP 3.0 document or an HWPX document. |
| `Malformed` | 2 | The input breaks a rule of its format. |
| `Limit` | 3 | The input passes a cap of the plugin. |
| `Input` | 4 | The host refused a read. |
| `Output` | 5 | The host refused a write. |
| `Encrypted` | 6 | The document has a password or rights management. |

A structure that only adds a format, such as a style or a list, can break its rules. Then the plugin reads the text without that format. A page of an OFD document that the plugin cannot read gives a warning, and the output has the other pages.

## Caps

An input that passes a cap ends with the failure `Limit`.

| Cap | Constant |
| --- | --- |
| Size of the input | `MAX_INPUT_BYTES` in `src/lib.rs` |
| Storages and streams of a compound file | `MAX_STREAMS` in `src/lib.rs` |
| Entries of a ZIP archive | `MAX_ENTRIES` in `src/lib.rs` |
| One stream or ZIP entry, before and after decompression | `MAX_STREAM_BYTES` in `src/lib.rs` |
| All streams or ZIP entries that the plugin reads, after decompression | `MAX_TOTAL_BYTES` in `src/lib.rs` |
| All streams of a compound file that the plugin reads, before decompression | the length of the file |
| Compression ratio of all HWP streams that the plugin reads | `MAX_RATIO` in `src/lib.rs` |
| One XML file of an OFD document | `MAX_XML_BYTES` in `weavon-plugin-kit/src/xml.rs` |
| Characters of the document text | `MAX_TEXT_CHARS` in `src/lib.rs` |
| Places in the grids of all tables | `MAX_TABLE_CELLS` in `src/lib.rs` |
| Formulas of all equations | `MAX_FORMULA_BYTES` in `src/lib.rs` |
| Tables, text boxes, and notes in each other | `MAX_NESTING` in `src/lib.rs` |
| Pages of an OFD document | `MAX_PAGES` in `src/lib.rs` |
| Elements of the tag files of an OFD document, the pieces of text that the tags name, and the texts of the tags | `MAX_TAGS` and `MAX_TAG_BYTES` in `src/lib.rs` |
| Streams of an Ichitaro text store, and the pieces of its text | `MAX_STREAMS` in `src/jtd/store.rs` |
| Changes of the style in an Ichitaro text, and reads of its text store | `MAX_STYLES` and `MAX_STORE_READS` in `src/jtd/store.rs` |
| Data records of an HWP stream | `MAX_RECORDS` in `src/hwp/record.rs` |
| List numberings of an HWP document | `MAX_NUMBERINGS` in `src/hwp/styles.rs` |
| Steps that can give no text, for example an empty block of deflate data | `Work` in `weavon-plugin-kit/src/work.rs` |

These caps do not end the run. An equation with more groups in each other than `MAX_DEPTH` in `src/hwp/equation.rs` stays a script. A drawing with more lines than `MAX_SEGMENTS`, or a grid with more places than `MAX_PLACES`, in `src/rules.rs` gives text and no table.

## Fuel and memory

The host stops a plugin that uses more fuel than its limit, and the result is `PluginError::OutOfFuel`. `weavon` sets a limit of 500 million, and `weavon --sandbox` sets the restricted limit of 25 million. The default limit of the Rust library `weavon_wasm_filter` is 50 million. A plugin that uses more memory than its limit gives `PluginError::MemoryLimit`. With `PluginLimits::restricted()`, a large stream can need more memory than the limit before it passes `MAX_STREAM_BYTES`. The result is then `Limit`. A Hangul document with too many paragraphs in one list, table, or note for the memory also ends with `Limit`.

The plugin reads the fuel limit of the host at the start of the run. The steps that can give no text have a budget that scales with this limit (`Work` in `weavon-plugin-kit/src/work.rs`). Examples of these steps are a stream, a record, an entry of a ZIP archive, a block of compressed data, and the decryption of a distribution document. Each step takes its measured fuel from the budget. The plugin also asks the host for the fuel that is left before it makes the next part of a paragraph, and before it writes a block. A file that needs more fuel ends with `Limit`.

| Content | Fuel | `weavon --sandbox`, 25 million | `weavon`, 500 million |
| --- | --- | --- | --- |
| One word of a Hangul document with simple paragraphs | approximately 1,100 | 20,700 words | 425,000 words |
| One word of an Ichitaro document with simple paragraphs | approximately 1,500 | 15,700 words | 319,000 words |
| One cell of a Hangul table with one short word | approximately 6,400 | 3,500 cells | 32,000 cells |
| One byte of the compressed text of a distribution document | approximately 180 | 90,000 | 1,800,000 |
| One OFD page with 40 lines of 20 characters | approximately 1.5 million | 15 pages | 320 pages |

Most of the fuel of an OFD document is for the decompression and the scan of its XML files. An OFD invoice with one page and its tags uses 8 million to 15 million. A document with several invoice pages can need more fuel than the restricted limit gives.

The release profile builds this module for speed (`opt-level = 3`).

## Not read

- Pictures, charts, drawings, and embedded objects.
- Headers, footers, page numbers, hidden comments, bookmarks, and master pages of an HWP document.
- The numbers of outline paragraphs. A list with the Korean letters 가, 나, 다 has decimal numbers.
- Annotations, attachments, and signatures of an OFD document, and text that is a picture.
- Headers, footers, notes, text boxes, and lists of an Ichitaro document.
- HWPX documents, and HWP documents of the versions before HWP 5.
- Ichitaro documents with no stream `DocumentText`, and the compressed form `.jttc`.
- Encrypted documents, because the plugin has no password.

## Notice

본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다. Hancom asks for this sentence, which says that the plugin follows the public HWP documents of Hancom. The [notice](NOTICE.md) names the other sources.
