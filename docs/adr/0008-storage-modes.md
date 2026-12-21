# 0008. Storage modes

Status. Accepted. Recorded on 2026-12-09. The modes are accepted. The command names in the table come from [0001](0001-commands.md). When a name changes there, the row in this record follows the new name. The raw copy of container entries, the byte-range splice and the two `edit` rows for them come with [0012](0012-revisions-and-anchors.md), which is proposed. They bind when the owner accepts 0012.

## Context

The commands of [0001](0001-commands.md) use a document in different ways. A conversion reads the full document and writes a new one. A search in a large PDF needs only one page at a time. An edit of a signed PDF must not change the bytes that the signature covers. One way to hold a document in memory cannot serve each of these uses. A storage mode is one way to hold a document while a command works on it.

When this record was written, on 2026-12-09, the code on `origin/main` had no storage mode. No type or option named one, and each command read its full input. The three modes were the target.

## Decision

Weavon has three storage modes. The mode depends on the command and on the input format together.

### WholeDocument

`WholeDocument` holds the full document in memory. For a conversion, that is the document tree and its typed layers of [0005](0005-four-planes.md). For a PDF operation that writes a new file, it is the full set of PDF objects.

It applies when any part of the output can depend on any part of the input. Each conversion uses this mode. For example, a table of contents, a footnote list, a citation list and a filter each read the full tree. Compat mode always uses this mode, because Pandoc gives each filter the full tree.

### WindowedStream

`WindowedStream` holds one window of the input at a time, for example one page or one sheet. Weavon reads the next window after it releases the previous one. Memory depends on the size of the largest window, not on the size of the file.

Only PDF, XLSX, PPTX, CSV and JSON Lines input can use this mode. The reader of another format needs the full text. For example, a Markdown link reference at the end of a file changes a link on the first line.

A window can give a small state to the next window. For example, the heading path of a chunk on page 5 can come from a heading on page 3. The state has a fixed upper size.

A locator of [0002](0002-locators.md) names the window of each result.

### EditOverlay

`EditOverlay` keeps the bytes of the source file and holds each change beside them. The writer copies the bytes that did not change and adds the changes.

It applies when a command changes a document and each byte that the change does not touch must stay the same. For example, a PDF signature covers a byte range of the file. A change that the writer adds after that range, as a PDF incremental update, keeps the earlier signature valid.

An overlay has one of three forms. The form depends on the input format.

| Form | Formats | What the writer copies and what it changes |
| --- | --- | --- |
| PDF incremental update | PDF | The writer copies each byte of the source and adds the changed objects after the end of the file. |
| Raw copy of container entries | DOCX, PPTX, XLSX, ODT, EPUB | `weavon-archive` copies each ZIP entry that the edit does not touch, with its compressed bytes and its CRC (cyclic redundancy check) unchanged. It writes new bytes only for the changed entries and for the package parts that list them. These are `[Content_Types].xml` and the relationship parts in DOCX, PPTX and XLSX, `META-INF/manifest.xml` in ODT, and the package document in EPUB. |
| Byte-range splice | Markdown, HTML, LaTeX and the other text formats | The writer copies the source text and replaces only the byte ranges of the changed blocks. Each byte outside these ranges stays the same. |

[0012](0012-revisions-and-anchors.md) gives the checks of an edit that writes in place, and the receipt that maps each old locator to its new locator.

`redact` never uses this mode. An incremental update keeps the original bytes in the file (ISO 32000-1, 7.5.6), so the redacted text would stay in the file.

### Mode of each command

| Command | Mode |
| --- | --- |
| convert, `build`, `diff`, `check`, `inspect --ast` | `WholeDocument` |
| `grep`, `read`, `extract`, `index`, `inspect` with no `--ast` | `WindowedStream` for PDF, XLSX, PPTX, CSV and JSON Lines. `WholeDocument` for the other formats |
| `edit --fmt` on Markdown | `WholeDocument`. The formatter parses the full text and compares the tree before and after. |
| `edit`, also with `--sign`, on a PDF | `EditOverlay` |
| `edit` with no `--fmt` on DOCX, PPTX, XLSX, ODT or EPUB | `EditOverlay`, as a raw copy of container entries |
| `edit` with no `--fmt` on Markdown, HTML, LaTeX or another text format | `EditOverlay`, as a byte-range splice |
| `fill` on a PDF form | `EditOverlay` |
| `fill` on a document template | `WholeDocument`. Each output is a new document. |
| `redact` | `WholeDocument`. Weavon writes a new file that keeps no earlier revision and no unused object. Never `EditOverlay` |
| `pdf` rotation and page labels | `EditOverlay` |
| `pdf` split and merge | `WholeDocument`. Weavon writes a new file from copied objects. |
| `serve`, `mcp` | The mode of the route or the tool that each request names |
| `lsp` | `WholeDocument` for each open document |
| `setup` | No document |

## Reasons

- A conversion needs the full tree, because Pandoc semantics let each part of the output read each part of the input.
- A file of many gigabytes can be larger than the memory of the machine. A window keeps memory bounded by the window.
- A window that knows nothing of the earlier windows cannot give a heading path, and the chunk schema of [0002](0002-locators.md) has `heading_path`.
- A full rewrite of a signed PDF makes each earlier signature invalid. An overlay keeps the signed bytes.
- An edit of one paragraph in a Word file or one block in a Markdown file must not change the rest of the file. A raw copy and a splice keep each untouched byte, so a byte comparison of the two files shows only the edit.
- A redaction that leaves the original bytes in the file is not a redaction. `weavon redact --verify` reads each stream of the output, and it would find the text.
- The server and the MCP server only carry requests, so the mode belongs to the operation of each request.

## Rejected options

- **One mode for each command.** `extract` on a PDF and `extract` on a Markdown file need different modes.
- **`WholeDocument` for each command.** A search in a very large file would need memory for the full file.
- **`WindowedStream` for conversions.** A table of contents or a citation list needs the full document.
- **`WindowedStream` for each format.** A Markdown or HTML reader needs the full text.
- **A full rewrite for each edit.** Each earlier signature of a PDF would become invalid, and each unchanged byte of the file could change.
- **`EditOverlay` for `redact`.** The redacted text would stay in the earlier bytes of the file.
