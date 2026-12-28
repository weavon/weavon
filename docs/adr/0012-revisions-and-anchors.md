# 0012. Revisions and anchors

Status. Accepted. Recorded on 2026-12-14, accepted on 2026-12-25. This record binds the locators of [0002](0002-locators.md) to a source revision and defines separate receipts for edits and redactions. It changes no rule or test vector of 0002.

## Context

The `edit` command of [0001](0001-commands.md) and the edit tools of `weavon mcp` change a document at the place that a locator names. A program often reads a document, chooses a change, and sends the edit later. An agent can do this over many turns. Between the read and the edit, the file can change. A different program can save it, or an earlier edit of the same agent can move its blocks.

A locator of [0002](0002-locators.md) is positional. `notes.md#b12` names the twelfth block of the file as it is now. When an edit inserts a block before block 12, `b12` names a different block. A later edit that uses the old locator changes the wrong block, and no error tells the program.

An identifier made from the content does not solve this problem. One such identifier is the SHA-256 of the block text and an ordinal. The ordinal counts the earlier blocks with the same text. A contract often holds repeated clauses with the same text, for example a notice clause in each schedule. This sequence shows the failure.

1. A contract has two clauses with the same text. A program reads the identifier `HASH/2` of the second clause, and it plans to change that clause.
2. A different edit inserts a third copy of the clause above the two clauses.
3. The program sends its edit for `HASH/2`. `HASH/2` now names the clause that was first. The text matches the hash, so the check passes, and the edit changes the wrong clause with no error.

When this record was written, on 2026-12-14, Weavon on `origin/main` had no `edit` command and no MCP tool that edited a document at a locator. No output held a revision.

The rules below define the contract for edits that use selections. The core types and their JSON output are in `crates/weavon-core/src/revision.rs` and `crates/weavon-core/src/spine.rs`. The `weavon edit` command for Office files writes the file without printing a core receipt.
The [MCP edit tool](../MCP.md) returns its own result. With protocol version `2025-06-18`, the result has `schema` set to `"weavon.mcp.edit"`, `schema_version` set to `"1.0"`, and `untrusted` set to `true`. It includes `old_sha256`, `new_sha256`, `output_path`, `in_place`, `dry_run`, `changes`, and an optional `undo_path`.

## Decision

### Revision

1. A revision names one state of one source file as Weavon analyzed it. It has three fields, defined in `crates/weavon-core/src/revision.rs`.

   ```rust
   pub struct Revision {
       pub source_id: String,
       pub digest: Sha256Digest,
       pub analysis: AnalysisId,
   }

   pub struct AnalysisId {
       pub segmentation_version: String,
       pub fingerprint: Option<Sha256Digest>,
   }
   ```

   - `source_id` is the identifier of the source, for example the path as the user or the tool call gave it.
   - `digest` is the `Sha256Digest` of the bytes of the file.
   - `analysis` is an `AnalysisId`. Two runs with the same `digest` and the same `analysis` give the same blocks, the same block numbers, and the same pages.

2. `AnalysisId` holds `segmentation_version`, the string defined in [0003](0003-stability.md), and an optional `fingerprint` (`Option<Sha256Digest>`). Examples include `"docx-edit-1"` in `crates/weavon-docx/src/edit.rs`, `"office-edit-1"` in `crates/weavon-office/src/edit/types.rs`, and `"understand-3"` in `crates/weavon-understand/src/lib.rs`. On a format whose pages or blocks depend on extra settings, such as fonts, layout code, page settings, or an optical character recognition model, `fingerprint` records the SHA-256 digest of those settings. Programs compare `analysis` as a value and never parse `segmentation_version`.
3. In JSON (`Revision::json` in `crates/weavon-core/src/revision.rs`), a revision has the fields `source_id`, `digest`, and `analysis`, in that order. `digest` holds 64 lowercase hexadecimal digits. `analysis` is an object with `segmentation_version`, and `fingerprint` only when present.

   This example shows the `weavon-core` revision. The MCP `read` response uses `source`, `source_sha256`, and a string `analysis_id` for its revision.

   ```json
   {
     "source_id": "notes.md",
     "digest": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
     "analysis": {
       "segmentation_version": "1"
     }
   }
   ```

### Selection

4. A selection binds a locator of [0002](0002-locators.md) to a `Revision` and an optional expected content digest in `crates/weavon-core/src/revision.rs`. An optional `AnchorHint` in `crates/weavon-core/src/spine.rs` pairs a `NativeAnchor` with the SHA-256 of the anchored text.

   ```rust
   pub struct Selection {
       pub revision: Revision,
       pub locator: Locator,
       pub expected_digest: Option<Sha256Digest>,
   }

   pub struct AnchorHint {
       pub anchor: NativeAnchor,
       pub content_sha256: Sha256Digest,
   }
   ```

   `NativeAnchor::docx_paragraph` and `NativeAnchor::pptx_shape` take numeric identifiers. The constructors `html_id`, `epub_id`, and `xlsx_name` validate their string arguments.

5. A structured selection in JSON has these fields. The Rust method `Spine::resolve` takes the optional anchor hint separately from the `Selection`.

   | Field | Required | JSON type | Content |
   | --- | --- | --- | --- |
   | `locator` | Yes | string | A locator of [0002](0002-locators.md) |
   | `revision` | On structured edit and resolution calls, and for a DOCX page | object | The revision of rule 3 (`source_id`, `digest`, `analysis`) |
   | `expected_digest` | No | string | Optional 64-character lowercase SHA-256 digest of the selected part's text |
   | `anchor` | No | object | The `AnchorHint` of rules 10 to 13 (`AnchorHint::to_json` in `crates/weavon-core/src/spine.rs`), with keys `kind` (`"docx_paragraph"`, `"pptx_shape"`, `"html_id"`, or `"xlsx_name"`), `value`, and `content_sha256` |

6. Each output that prints a locator also prints the revision of that locator. A program stores the two together.

### Positional locators

7. The forms `pN`, `pN/bM`, `bM`, `hNUMBER`, and `SHEET/CELL:CELL` (and single-cell `SHEET/CELL`) are positional. A positional locator is valid only for the revision of its selection.
8. `Spine::resolve` returns `E_LOCATOR_NOT_FOUND` if the revision or locator names another source, or if a current locator has no entry. A change to `digest` or `analysis` makes the locator stale. Unless rule 12 applies, Weavon returns `E_ADDRESS_STALE`. The [diagnostic](0011-errors.md) gives the locator in `loc` and names the expected and current digests and analyses.
9. On the command line, `--expect-sha256 HEX` supplies the expected source digest. For a copy with no expected digest, Weavon binds each locator to the revision it reads at the start of the run. The receipt of rule 21 names that revision. An MCP text edit with `address` requires `expect_sha256` and `analysis_id`. An MCP DOCX edit takes neither `address` nor `analysis_id`. Structured resolution calls must include the full `revision` in each selection.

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
14. For a current locator, the hint must identify the same part and match its text digest. For both current and relocated selections, any `expected_digest` must match the resolved text. A mismatch gives `E_ADDRESS_STALE`.

### DOCX pages

15. A DOCX file has no fixed pages. Rule 9 of [0002](0002-locators.md) stays as it is. Weavon refuses the locator text `notes.docx#p2` alone, and the test vector of that input keeps its result.
16. A DOCX page is valid only in a selection that gives a `revision` with both `digest` and `analysis`. For DOCX pages, `analysis.fingerprint` names the digest of the layout code, the font set, and the page settings that produced the pages, by rule 2. A selection with a DOCX page and no revision is an error.
17. A DOCX block locator `bM` does not depend on pages. Its `analysis` uses `segmentation_version: "docx-edit-1"` (`SEGMENTATION_VERSION` in `crates/weavon-docx/src/edit.rs`) with no layout `fingerprint`, so it does not change with the fonts or the layout.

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
21. A selection edit returns a `"weavon.receipt"` object. It follows the version rules of [0003](0003-stability.md). `crates/weavon-core/src/revision.rs` defines these types.

    ```rust
    pub struct Receipt {
        pub base: Revision,
        pub result: Revision,
        pub changes: Vec<EditChange>,
        pub moves: Vec<AddressMove>,
    }

    pub enum EditChange {
        Replaced { locator: Locator, before: Sha256Digest, after: Sha256Digest },
        Inserted { locator: Locator, after: Sha256Digest },
        Removed { locator: Locator, before: Sha256Digest },
    }

    pub struct AddressMove {
        pub old: Locator,
        pub new: Locator,
    }
    ```

    | Field | Required | JSON type | Content |
    | --- | --- | --- | --- |
    | `schema`, `schema_version` | Yes | string | `"weavon.receipt"` and `"1.0"` |
    | `base` | Yes | object | The revision of the source before the edit, by rule 3 (`source_id`, `digest`, `analysis`) |
    | `result` | Yes | object | The revision of the written file, by rule 3 (`source_id`, `digest`, `analysis`) |
    | `changes` | Yes | array | One object per changed part in edit order, with `change` (`"replace"`, `"insert"`, or `"remove"`), `address`, and `before`, `after`, or both |
    | `moves` | Yes | array | One object per unchanged part whose locator shifted, with non-null `old` and `new` locators |

    `Receipt::to_json` writes `schema`, `schema_version`, `base`, `result`, `changes`, and `moves` in that order on one line with a final newline.

    ```json
    {
      "schema": "weavon.receipt",
      "schema_version": "1.0",
      "base": {
        "source_id": "notes.md",
        "digest": "1111111111111111111111111111111111111111111111111111111111111111",
        "analysis": { "segmentation_version": "1" }
      },
      "result": {
        "source_id": "notes.md",
        "digest": "2222222222222222222222222222222222222222222222222222222222222222",
        "analysis": { "segmentation_version": "1" }
      },
      "changes": [
        {
          "change": "insert",
          "address": "notes.md#b12",
          "after": "3333333333333333333333333333333333333333333333333333333333333333"
        }
      ],
      "moves": [
        { "old": "notes.md#b12", "new": "notes.md#b13" }
      ]
    }
    ```

22. The receipt must list each changed part in `changes` and each unchanged part that shifted in `moves`. A replacement records the address in the base revision and both content digests. A removal records the base address and `before`. An insertion records the result address and `after`. Each move pairs `old` in the base with `new` in the result. An address absent from both lists names the same unchanged part in both revisions. In the example, the new block takes position 12 and the original block 12 moves to 13.

    `Spine::diff_moves` identifies a move only when both revisions have a unique matching anchor, the text digest stays the same, and the position changes. A different file path alone does not count. For parts without unique anchors, the editor must track shifts as it applies the edit.

23. Rules 19 and 20 bind each edit that takes a selection. `edit --fmt` takes no selection, so rule 15 of [0001](0001-commands.md) stays as it is for `edit --fmt --in-place`.

### Redaction receipts

24. `redact` must never emit `"weavon.receipt"`. [0008](0008-storage-modes.md) forbids `EditOverlay` for redaction because it keeps the original bytes. An edit receipt would also expose digests of the input and the replaced or removed content. A reader who knows the template could test guesses against those digests. Input and output sizes can also reveal the length of removed text.
25. This record defines `"weavon.redaction_receipt"` version `"1.0"` for sharing redaction results. It is separate from the `"weavon.redact"` report defined in [0003](0003-stability.md). A receipt must omit raw input digests and byte sizes, removed text and its length, per-target hashes of removed content, original geometry, and free-text check details.
    - The required fields are `schema`, `schema_version`, `weavon_version`, `output` (`format`, `digest_sha256`, `byte_size`, and `page_count` for PDFs), `profile`, `policy`, aggregate closed-enum `counts`, and machine-checked `verification`.
    - The optional fields are an opaque `job_id` and a caller-keyed `input_commitment_hmac_sha256`. The receipt never contains the secret key.
    - `verification` carries a closed three-state `verdict` (`"passed_width_safe"`, `"passed_layout_preserved_width_unsafe"`, or `"failed"`) and check items with closed-enum `detail_code` values and optional integer counts instead of free text.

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
- Explicit `changes` and `moves` arrays let a program update its stored locators with no knowledge of the block rules of each format. They also keep per-part content digests separate from positional shifts.
- A separate non-leaking `"weavon.redaction_receipt"` schema keeps `"weavon.receipt"` useful for ordinary edits without leaking redacted inputs through raw `base.digest`, `before` hashes, input byte sizes, or free-text check messages.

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
- **Reusing `"weavon.receipt"` for `redact`.** Its `base.digest` and `before` content hashes enable offline dictionary attacks against redacted fields on known templates.

## Not decided

- **A shared default name for copies.** The MCP tool adds `.edited` before the extension or at the end of a name without an extension. This record does not require other tools to use that rule.
- **A range form of `moves`.** An insert near the start of a long document gives one `AddressMove` for each later block. The owner decides if a later minor version adds a range form.
- **Symbolic links and file modes.** The later records of [0001](0001-commands.md) name these questions for `--in-place`. This record does not decide them.
