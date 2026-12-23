# 0012. Revisions and anchors

Status. Proposed. Recorded on 2026-12-14. It binds the locators of [0002](0002-locators.md) to a revision of the source, and it adds the receipt of an edit. It changes no rule and no test vector of 0002. The owner must accept it before it binds.

## Context

The `edit` command of [0001](0001-commands.md) and the edit tools of `weavon mcp` change a document at the place that a locator names. A program often reads a document, chooses a change, and sends the edit later. An agent can do this over many turns. Between the read and the edit, the file can change. A different program can save it, or an earlier edit of the same agent can move its blocks.

A locator of [0002](0002-locators.md) is positional. `notes.md#b12` names the twelfth block of the file as it is now. When an edit inserts a block before block 12, `b12` names a different block. A later edit that uses the old locator changes the wrong block, and no error tells the program.

An identifier made from the content does not solve this problem. One such identifier is the SHA-256 of the block text and an ordinal. The ordinal counts the earlier blocks with the same text. A contract often holds repeated clauses with the same text, for example a notice clause in each schedule. This sequence shows the failure.

1. A contract has two clauses with the same text. A program reads the identifier `HASH/2` of the second clause, and it plans to change that clause.
2. A different edit inserts a third copy of the clause above the two clauses.
3. The program sends its edit for `HASH/2`. `HASH/2` now names the clause that was first. The text matches the hash, so the check passes, and the edit changes the wrong clause with no error.

When this record was written, on 2026-12-14, Weavon on `origin/main` had no `edit` command and no MCP tool that edited a document at a locator. No output held a revision. Each rule below was the target.

## Decision

### Revision

1. A revision names one state of one source file as Weavon analyzed it. It has three parts.

   ```rust
   pub struct Revision {
       pub source: SourcePath,
       pub digest: Sha256,
       pub analysis: AnalysisId,
   }
   ```

   - `source` is the path of the file, as the user or the tool call gave it.
   - `digest` is the SHA-256 of the bytes of the file.
   - `analysis` is an `AnalysisId`. Two runs with the same `digest` and the same `AnalysisId` give the same blocks, the same block numbers and the same pages.

2. An `AnalysisId` is a text that a program compares as a whole and does not parse. It changes when the `segmentation_version` of [0003](0003-stability.md) changes. On a format whose pages Weavon computes, for example DOCX, it also changes when the layout code, the font set or the page settings change.
3. In JSON, a revision has the fields `source`, `source_sha256` and `analysis_id`. `source_sha256` holds 64 lower-case hexadecimal digits.

### Selection

4. A selection is a locator of [0002](0002-locators.md) bound to a revision, with an optional anchor hint.

   ```rust
   pub struct Selection {
       pub locator: Locator,
       pub revision: Revision,
       pub anchor: Option<AnchorHint>,
   }

   pub struct AnchorHint {
       pub anchor: NativeAnchor,
       pub content_sha256: Sha256,
   }

   pub enum NativeAnchor {
       DocxParagraph { para_id: u32 },
       PptxShape { slide_id: u32, shape_id: u32 },
       HtmlId { document: Option<String>, id: String },
       XlsxName { name: String },
   }
   ```

5. In JSON, a selection has these fields.

   | Field | Required | JSON type | Content |
   | --- | --- | --- | --- |
   | `locator` | Yes | string | A locator of [0002](0002-locators.md) |
   | `source_sha256` | On each MCP edit tool, and for a DOCX page | string | The `digest` of the revision |
   | `analysis_id` | On each MCP edit tool, and for a DOCX page | string | The `AnalysisId` of the revision |
   | `anchor` | No | object | The anchor hint of rules 10 to 13, with the fields `kind`, `value` and `content_sha256` |

6. Each output that prints a locator also prints the revision of that locator. A program stores the two together.

### Positional locators

7. The forms `pN`, `pN/bM`, `bM`, `hNUMBER` and `SHEET/CELL:CELL` are positional. A positional locator is valid only for the revision of its selection.
8. Before Weavon reads or changes the place of a selection, it computes the revision of the current file. When the `digest` or the `AnalysisId` differs from the selection, the locator is stale. Weavon refuses it with the error `E_ADDRESS_STALE`, by the diagnostics of [0011](0011-errors.md). The diagnostic has the `loc` of the locator, and its message names the expected and the current SHA-256. Rule 12 gives the one exception.
9. On the command line, `--expect-sha256 HEX` gives the `digest` of each selection, and `--analysis-id ID` gives the `AnalysisId`. When the command line gives no revision, Weavon binds each locator to the revision that it reads at the start of the run. The receipt of rule 21 names that revision. An MCP edit tool has no such default. Each selection of the call must give `source_sha256` and `analysis_id`.

### Native anchors

10. A native anchor is an identifier that the source format stores in the file. Weavon uses only these anchors.

    | Format | Anchor | Valid when |
    | --- | --- | --- |
    | DOCX | The `w14:paraId` of a paragraph | No other paragraph of the document has the same value |
    | PPTX | The slide `id` of `p:sldIdLst` and the shape `id` of `p:cNvPr` | The shape `id` occurs once on that slide |
    | HTML, EPUB | The `id` attribute of an element. In EPUB, also the path of the content document | The `id` occurs once in that document |
    | XLSX | A defined name of the workbook (a named range) | The name has one range |

11. An anchor is a hint, not an address. `content_sha256` is the SHA-256 of the UTF-8 text that `weavon read` prints for the anchored part, in the revision where the program read it.
12. When rule 8 finds a stale locator and the selection has an anchor hint, Weavon finds the anchor in the current file. Weavon computes the SHA-256 of the text of the anchored part and compares it with `content_sha256`. When they are equal, Weavon uses the anchored part, and the receipt gives its current locator. When they differ, Weavon refuses the selection with `E_ADDRESS_STALE`.
13. When the anchor is missing in the current file, or when two or more parts have it, Weavon refuses the selection with `E_ADDRESS_STALE`. Weavon never uses the nearest part, the next part or the first match. For a duplicate anchor, the `secondary` items of the diagnostic give the locator of each candidate.
14. When the locator is not stale and the selection has an anchor hint, the anchor must name the same part as the locator. When it names a different part, Weavon refuses the selection.

### DOCX pages

15. A DOCX file has no fixed pages. Rule 9 of [0002](0002-locators.md) stays as it is. Weavon refuses the locator text `notes.docx#p2` alone, and the test vector of that input keeps its result.
16. A DOCX page is valid only in a selection that gives both `source_sha256` and `analysis_id`. The `AnalysisId` then names the layout code, the font set and the page settings that made the pages, by rule 2. A selection with a DOCX page and no revision is an error.
17. A DOCX block locator `bM` does not depend on pages. Its `AnalysisId` changes with the `segmentation_version`, and it does not change with the fonts or the layout.

### Writes

18. Each edit writes a copy by default, on the command line and in `weavon mcp`. The source file does not change.
19. An edit replaces the source only with two inputs. The first input is an explicit request, `--in-place` on the command line or `"in_place": true` in an MCP call. The second input is the expected SHA-256 of the source, `--expect-sha256 HEX` or `"expect_sha256"`. Weavon refuses `--in-place` with no expected SHA-256.
20. An in-place edit does these steps in this order. When a step before the rename fails, Weavon deletes the temporary file, keeps the source, and refuses the edit.
    1. Compare the SHA-256 of the source with the expected SHA-256. A difference gives `E_ADDRESS_STALE`.
    2. Write the result to a temporary file in the folder of the source, and sync the file to the disk.
    3. Open the temporary file again and read it with the reader of its format. Check that each target holds the new content. Check that each part outside the targets holds the same content as in the source revision.
    4. Take the lock of the edit. When a different Weavon edit keeps the lock, refuse the edit.
    5. Write the bytes of the source to an undo copy in the same folder, sync the copy, and read it again. The name of the copy holds the SHA-256 of the source and ends with `.undo`. When a file with this name holds other data, refuse the edit.
    6. On Unix, sync the folder, so that the undo copy is on the disk before the source changes. `weavon mcp` continues with no sync when the permissions or the file system do not allow one.
    7. Read the source again at the path that the rename uses. A difference from step 1 gives `E_ADDRESS_STALE`.
    8. Rename the temporary file over the source in one atomic step.
    9. On Unix, sync the folder again by the rule of step 6, and release the lock. The undo copy stays. When this sync fails, the source already holds the result, and Weavon reports the error.
21. Each edit returns a receipt, the root object `"weavon.receipt"` of [0003](0003-stability.md).

    | Field | Required | JSON type | Content |
    | --- | --- | --- | --- |
    | `schema`, `schema_version` | Yes | string | `"weavon.receipt"` and `"1.0"` |
    | `input` | Yes | object | The revision of the source before the edit, by rule 3 |
    | `output` | Yes | object | The revision of the written file, by rule 3 |
    | `write` | Yes | string | `"copy"` or `"in_place"` |
    | `mappings` | Yes | array | One object for each address that changes, with the fields `old` and `new` |

22. A mapping has the locator `old` in the input revision and the locator `new` in the output revision. A part that the edit deletes has `new` set to `null`. A part that the edit inserts has `old` set to `null`. A part that moves has both. For example, an insert of one block before block 12 of `notes.md` gives the mapping `{"old": "notes.md#b12", "new": "notes.md#b13"}`, and a mapping for each later block. An address that has no mapping names the same part in both revisions.
23. Rules 19 and 20 bind each edit that takes a selection. `edit --fmt` takes no selection, so rule 15 of [0001](0001-commands.md) stays as it is for `edit --fmt --in-place`.

## Reasons

- A revision makes a stale locator an error. With no revision, an edit after a change of the file changes the wrong part with no error.
- A content hash with an ordinal fails on repeated text, as the Context shows. Contracts, forms and slide decks repeat text often.
- The `AnalysisId` is part of the revision, because a new block division gives new block numbers for the same bytes.
- A native anchor survives an edit elsewhere in the file. The text digest proves that the anchor still names the same text.
- The digest covers the text and not the bytes of the part. Word changes attributes such as `w:rsidR` when it saves a file, and the text stays the same.
- An error for a missing or duplicate anchor lets the program read the document again. A guess changes a part that the program never read.
- A Word paragraph keeps its `w14:paraId` through a save, but a copy and paste can repeat it. So a duplicate is an error and not a choice.
- DOCX pages depend on the fonts and the layout. A page with its `AnalysisId` names one layout. A bare page names different text on two machines, as 0002 says.
- A copy by default keeps the source when an edit is wrong. An agent can make a wrong edit, and the MCP default is the same as the command-line default.
- The two checks of the SHA-256 find a change by a different program before the write and during the write. The read of the temporary file finds a writer error before the rename.
- The undo copy is complete before the rename. So an edit that stops at any step leaves the source, or the result with its undo copy. This decides the crash case that the later records of [0001](0001-commands.md) name.
- Explicit mappings let a program update its stored locators with no knowledge of the block rules of each format.

## Rejected options

- **A content hash with an occurrence ordinal as the identifier.** An insert of an identical clause moves the ordinals, and the edit changes the wrong clause with no error.
- **Native anchors as the only address.** Markdown, PDF, CSV and plain text have no native anchor, and a copy and paste repeats a `w14:paraId`.
- **The nearest match for a missing or duplicate anchor.** Weavon would change a part that the program did not choose.
- **A new search for the old text after a change of the file.** Repeated text gives two or more matches, and a search picks one of them.
- **A SHA-256 of the bytes of the anchored part.** A save in Word changes the bytes of a paragraph with no change of its text, so valid edits would fail.
- **A bare `pN` locator on DOCX.** The pages change with the installed fonts, as 0002 says.
- **In-place edits by default in `weavon mcp`.** One wrong tool call would overwrite the only copy of the file.
- **`--in-place` with an optional `--expect-sha256` for an edit with a selection.** A locator from an earlier read could name a different part of a changed file.
- **A rename with no second read.** A writer error would replace the source with a broken file.
- **A receipt that gives only the edited address.** Each program would need the shift rules of each format to update its stored locators.

## Not decided

- **The default name of the copy.** The owner decides the path that an MCP edit tool writes when the call gives no output path.
- **A range form of mappings.** An insert near the start of a long document gives one mapping for each later block. The owner decides if a later minor version adds a range form.
- **Symbolic links and file modes.** The later records of [0001](0001-commands.md) name these questions for `--in-place`. This record does not decide them.
